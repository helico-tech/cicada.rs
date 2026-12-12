//! Opens of the same new file at once: SQLite answers `PRAGMA journal_mode = WAL` on a fresh file busy without waiting
//! the busy timeout, and the open tries again within it.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::common::TempDb;
use crate::store::sqlite::{SqliteOptions, SqliteStore, db_error, schema, while_busy};
use crate::store::{Backend, StoreError, StoreResult};
use crate::testing::VirtualClock;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Connection, SqliteConnection};
use tokio::sync::Barrier;

/// Opens of each new file.
const OPENS: usize = 8;

/// The files of one run; `CICADA_OPEN_RACE_FILES` raises it, as `PROPTEST_CASES` does for the randomised tests.
fn files() -> usize {
    std::env::var("CICADA_OPEN_RACE_FILES").ok().and_then(|n| n.parse().ok()).unwrap_or(10)
}

/// Opens `file` `OPENS` times at once and returns the errors.
async fn open_at_once(file: &Path) -> Vec<StoreError> {
    let start = Arc::new(Barrier::new(OPENS));
    let opens: Vec<_> = (0..OPENS)
        .map(|_| {
            let (file, start) = (file.to_owned(), start.clone());
            tokio::spawn(async move {
                start.wait().await;
                SqliteStore::open(&file, SqliteOptions::default()).await
            })
        })
        .collect();
    let mut errors = Vec::new();
    for open in opens {
        match open.await.expect("the open does not panic") {
            Ok(store) => store.close().await,
            Err(e) => errors.push(e),
        }
    }
    errors
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn opens_of_a_new_file_at_once_all_succeed() {
    let files = files();
    let mut failed = Vec::new();
    for _ in 0..files {
        let db = TempDb::new();
        let errors = open_at_once(&db.file).await;
        if errors.is_empty() {
            assert_eq!(db.pragma("user_version").await, schema::VERSION.to_string());
            assert_eq!(db.pragma("journal_mode").await, "wal");
        }
        failed.extend(errors.into_iter().map(|e| format!("{e:?}")));
    }
    assert!(failed.is_empty(), "{} of {} opens failed: {failed:#?}", failed.len(), files * OPENS);
}

/// A raw connection to `db` that waits for no lock.
async fn impatient(db: &TempDb) -> SqliteConnection {
    let options = SqliteConnectOptions::new().filename(&db.file).busy_timeout(Duration::ZERO);
    SqliteConnection::connect_with(&options).await.expect("a raw connection")
}

/// An existing store file whose write lock a raw connection holds until it is dropped.
async fn locked_store() -> (TempDb, SqliteConnection) {
    let db = TempDb::new();
    db.open(Arc::new(VirtualClock::default())).await.close().await;
    let mut holder = db.raw().await;
    sqlx::raw_sql("BEGIN IMMEDIATE").execute(&mut holder).await.expect("the write lock");
    (db, holder)
}

#[tokio::test]
async fn a_busy_try_runs_again_and_none_starts_after_the_timeout() {
    let (db, _holder) = locked_store().await;
    let timeout = Duration::from_millis(300);
    let tries = Mutex::new(Vec::new());
    let began = Instant::now();
    let result: StoreResult<()> = while_busy(timeout, || async {
        tries.lock().unwrap().push(Instant::now());
        let mut c = impatient(&db).await;
        let result = sqlx::raw_sql("BEGIN IMMEDIATE").execute(&mut c).await.map(drop).map_err(db_error);
        c.close().await.expect("closed");
        result
    })
    .await;
    let error = result.expect_err("the file stays locked");
    assert!(error.is_unavailable(), "{error:?}");
    assert!(error.to_string().contains("database is locked"), "{error}");
    // Measured from the first try, not from `began`: `while_busy` starts its clock after `began` and before the first
    // try, so a correct try is under the timeout from the first try too, while a late one is over it but for the
    // moment between `while_busy`'s clock and the first try.
    let tries = tries.into_inner().unwrap();
    let since_first: Vec<_> = tries.iter().map(|at| at.duration_since(tries[0])).collect();
    assert!(since_first.len() >= 3, "a busy try runs again: {since_first:?}");
    assert!(since_first.iter().all(|at| *at < timeout), "no try starts after the timeout: {since_first:?}");
    assert!(began.elapsed() >= timeout, "it tries until the timeout");
}

#[tokio::test]
async fn an_error_that_is_not_busy_ends_the_tries_at_once() {
    let errors: [fn() -> StoreError; 2] =
        [|| StoreError::Invalid("refused".into()), || StoreError::unavailable("gone")];
    for error in errors {
        let mut tries = 0;
        let result: StoreResult<()> = while_busy(Duration::from_secs(5), || {
            tries += 1;
            async move { Err(error()) }
        })
        .await;
        assert!(result.is_err());
        assert_eq!(tries, 1, "{:?} is not tried again", error());
    }
}

#[tokio::test]
async fn an_open_of_a_file_locked_past_the_busy_timeout_fails_as_unavailable() {
    let (db, holder) = locked_store().await;
    let busy_timeout = Duration::from_millis(200);
    let options = SqliteOptions { busy_timeout, ..SqliteOptions::default() };
    let began = Instant::now();
    let error = SqliteStore::open(&db.file, options.clone()).await.expect_err("the file is locked");
    assert!(error.is_unavailable(), "{error:?}");
    assert!(error.to_string().contains("database is locked"), "{error}");
    assert!(began.elapsed() >= busy_timeout);
    holder.close().await.expect("closed");
    SqliteStore::open(&db.file, options).await.expect("the open succeeds once the lock is gone").close().await;
}
