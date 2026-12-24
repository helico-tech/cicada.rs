//! Shared helpers for tests against a real PostgreSQL: the database from `CICADA_PG_URL`, one fresh schema per test.

#![allow(dead_code)]

use std::collections::hash_map::RandomState;
use std::future::Future;
use std::hash::{BuildHasher, Hasher};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use sqlx::{AssertSqlSafe, PgConnection};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::connect::{connect, retrying};
use crate::store::{Backend, StoreError};
use sqlx::postgres::PgConnectOptions;

use crate::store::postgres::{PostgresOptions, PostgresStore};

/// The test database URL, or `None` (with a note) when `CICADA_PG_URL` is unset.
pub fn pg_url() -> Option<String> {
    match std::env::var("CICADA_PG_URL") {
        Ok(url) if !url.trim().is_empty() => Some(url),
        _ => {
            eprintln!("CICADA_PG_URL is unset: skipping a PostgreSQL test");
            None
        }
    }
}

/// `url` with another user and password.
pub fn url_as(url: &str, user: &str, password: &str) -> String {
    let (scheme, rest) = url.split_once("://").expect("a PostgreSQL URL");
    let host = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    format!("{scheme}://{user}:{password}@{host}")
}

/// A [`TestDb`] for this test, or returns from the test when `CICADA_PG_URL` is unset.
macro_rules! test_db {
    ($prefix:literal) => {
        match $crate::tests::postgres::common::TestDb::new($prefix).await {
            Some(db) => db,
            None => return,
        }
    };
}

pub(crate) use test_db;

/// How many PostgreSQL tests hold a database at once. Every PostgreSQL test of the crate runs in one test binary, so
/// they share this limit. A conformance case holds its store's pool (4 connections) and at most `MAX_PEERS` (16) peers
/// with a pool of 1 each, which it opens once and reuses in every round (`Env::concurrently` in `conformance/env.rs`
/// panics above it), so four tests at once stay below the 100 connections of the CI database, PostgreSQL's default.
/// The docker-compose database allows 500.
const PARALLEL_TESTS: usize = 4;

static RUNNING: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(PARALLEL_TESTS)));

/// A place under the shared limit, held for as long as the permit lives.
pub async fn permit() -> OwnedSemaphorePermit {
    RUNNING.clone().acquire_owned().await.expect("the semaphore is never closed")
}

static SCHEMAS: AtomicU32 = AtomicU32::new(0);

/// A fresh schema in the test database, taken under the shared limit. Stores opened through it are closed and the
/// schema is dropped by [`Self::cleanup`]; when that never ran (a failed test), `Drop` still drops the schema.
pub struct TestDb {
    pub url: String,
    pub schema: String,
    stores: Mutex<Vec<Arc<PostgresStore>>>,
    cleaned: AtomicBool,
    _running: OwnedSemaphorePermit,
}

impl TestDb {
    /// A fresh schema once the shared limit allows it, or `None` when `CICADA_PG_URL` is unset.
    pub async fn new(prefix: &str) -> Option<Self> {
        let url = pg_url()?;
        let running = permit().await;
        let random = RandomState::new().build_hasher().finish() & 0xFF_FFFF;
        let schema =
            format!("{prefix}_{}_{}_{random:06x}", std::process::id(), SCHEMAS.fetch_add(1, Ordering::SeqCst) + 1);
        Some(Self { url, schema, stores: Mutex::new(Vec::new()), cleaned: AtomicBool::new(false), _running: running })
    }

    /// The settings tests use: this schema, a small pool.
    pub fn config(&self) -> PostgresOptions {
        PostgresOptions { schema: self.schema.clone(), max_pool_size: 4, ..Default::default() }
    }

    /// Opens a store on this schema with [`Self::config`].
    pub async fn open(&self) -> Arc<PostgresStore> {
        self.open_with(self.config()).await
    }

    /// Opens a store on this schema with `config`.
    pub async fn open_with(&self, config: PostgresOptions) -> Arc<PostgresStore> {
        let store = Arc::new(open_store(&self.url, config).await.expect("store opens"));
        self.stores.lock().unwrap().push(store.clone());
        store
    }

    /// A plain connection (auto-commit) for set-up and inspection.
    pub async fn connect(&self) -> PgConnection {
        connect(&self.url).await.expect("test database reachable")
    }

    /// Runs `statement` on a plain connection.
    pub async fn sql(&self, statement: &str) {
        let mut c = self.connect().await;
        sqlx::raw_sql(AssertSqlSafe(statement.to_owned()))
            .execute(&mut c)
            .await
            .unwrap_or_else(|e| panic!("{statement}: {e}"));
    }

    /// Closes every store opened through this and forgets them.
    pub async fn close_stores(&self) {
        let stores: Vec<_> = std::mem::take(&mut *self.stores.lock().unwrap());
        for store in stores {
            store.close().await;
        }
    }

    /// Closes the stores and drops the schema.
    pub async fn cleanup(&self) {
        self.close_stores().await;
        let mut c = self.connect().await;
        drop_schema(&mut c, &self.schema).await;
        self.cleaned.store(true, Ordering::SeqCst);
    }
}

/// Opens a store that must open: one broken connection does not fail the test.
pub async fn open_store(url: &str, config: PostgresOptions) -> Result<PostgresStore, StoreError> {
    retrying(|| PostgresStore::connect(url, config.clone())).await
}

/// A relay in front of the test database that counts the round trips through it: how often a client sends after it was
/// answered. The count is the same on a slow and a fast way to the server. It relays until the test's runtime ends. It
/// can also break connections as a faulty port forwarder does ([`Self::break_next`]).
pub struct RoundTrips {
    /// The test database's URL through the relay.
    pub url: String,
    count: Arc<AtomicUsize>,
    connections: Arc<AtomicUsize>,
    broken: Arc<AtomicUsize>,
}

impl RoundTrips {
    /// A relay to the database of `url`.
    pub async fn to(url: &str) -> Self {
        let options = PgConnectOptions::from_str(url).expect("a PostgreSQL URL");
        let server = (options.get_host().to_owned(), options.get_port());
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
        let port = listener.local_addr().expect("bound").port();
        let count = Arc::new(AtomicUsize::new(0));
        let (connections, broken) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (counter, accepted, to_break) = (count.clone(), connections.clone(), broken.clone());
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                accepted.fetch_add(1, Ordering::SeqCst);
                let n = to_break.load(Ordering::SeqCst);
                if n > 0 && to_break.compare_exchange(n, n - 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                    // Read first: closing with unread bytes would reset the connection and lose the answer.
                    let _ = client.read(&mut [0; 1024]).await;
                    let _ = client.write_all(&[0]).await;
                    continue;
                }
                let server = TcpStream::connect((server.0.as_str(), server.1)).await.expect("test database reachable");
                tokio::spawn(relay(client, server, counter.clone()));
            }
        });
        let (login, rest) = url.rsplit_once('@').expect("a URL with a user");
        let path = rest.find('/').map_or("", |at| &rest[at..]);
        Self { url: format!("{login}@127.0.0.1:{port}{path}"), count, connections, broken }
    }

    /// The round trips so far.
    pub fn count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    /// The connections accepted so far, broken ones too.
    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// Answers the next `n` connections with one byte `0x00` and closes them; relays the ones after them.
    pub fn break_next(&self, n: usize) {
        self.broken.store(n, Ordering::SeqCst);
    }
}

/// Copies between `client` and `server` until one of them closes, and counts the round trips.
async fn relay(mut client: TcpStream, mut server: TcpStream, count: Arc<AtomicUsize>) {
    let (mut sent, mut answered) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
    let mut waiting = false;
    loop {
        let copied = tokio::select! {
            n = client.read(&mut sent) => match n {
                Ok(n) if n > 0 => {
                    if !waiting {
                        count.fetch_add(1, Ordering::SeqCst);
                    }
                    waiting = true;
                    server.write_all(&sent[..n]).await
                }
                _ => return,
            },
            n = server.read(&mut answered) => match n {
                Ok(n) if n > 0 => {
                    waiting = false;
                    client.write_all(&answered[..n]).await
                }
                _ => return,
            },
        };
        if copied.is_err() {
            return;
        }
    }
}

async fn drop_schema(c: &mut PgConnection, schema: &str) {
    sqlx::raw_sql(AssertSqlSafe(format!("SET lock_timeout = '10s'; DROP SCHEMA IF EXISTS \"{schema}\" CASCADE")))
        .execute(c)
        .await
        .unwrap_or_else(|e| panic!("dropping schema {schema}: {e}"));
}

impl Drop for TestDb {
    fn drop(&mut self) {
        if self.cleaned.load(Ordering::SeqCst) {
            return;
        }
        let (url, schema) = (self.url.clone(), self.schema.clone());
        let _ = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            runtime.block_on(async {
                if let Ok(mut c) = connect(&url).await {
                    drop_schema(&mut c, &schema).await;
                }
            });
        })
        .join();
    }
}

/// Waits until `condition` holds, polling every 20 ms; panics after `limit`.
pub async fn eventually<F, Fut>(limit: Duration, what: &str, mut condition: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let wait = async {
        while !condition().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    if tokio::time::timeout(limit, wait).await.is_err() {
        panic!("timed out after {limit:?} waiting for: {what}");
    }
}
