//! How a test opens a plain connection to PostgreSQL, or a store. The tests in `tests/` include this file by its path.

use std::time::Duration;

use sqlx::{Connection, PgConnection};

/// How often [`retrying`] tries, and how long it waits between two tries.
const TRIES: usize = 5;
const PAUSE: Duration = Duration::from_millis(100);

/// A plain connection (auto-commit) to the database at `url`, opened as by [`retrying`].
pub async fn connect(url: &str) -> Result<PgConnection, sqlx::Error> {
    retrying(|| PgConnection::connect(url)).await
}

/// Calls `open`, which opens a connection or a store, again a few times and briefly while it fails with
/// [`never_answered`]. Any other error is returned at once, so a test that expects a refusal of the store can use it
/// too.
pub async fn retrying<T, E, Fut>(open: impl Fn() -> Fut) -> Result<T, E>
where
    E: std::error::Error + 'static,
    Fut: Future<Output = Result<T, E>>,
{
    for _ in 1..TRIES {
        match open().await {
            Err(e) if never_answered(&e) => eprintln!("connecting to PostgreSQL again: {e}"),
            opened => return opened,
        }
        tokio::time::sleep(PAUSE).await;
    }
    open().await
}

/// Whether `error` is, or comes from, a connection that failed below PostgreSQL's own answers: refused, reset or
/// garbled, as a port forwarder does now and then. Around a plain connection that is before PostgreSQL answered.
/// Around a store it is also a connection lost later in the open, such as in the middle of a migration, which the
/// next try starts again. Of a store's errors only an unavailable store has such a source. An error of PostgreSQL
/// itself, such as a wrong password, is none.
fn never_answered(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |e| e.source())
        .any(|e| matches!(e.downcast_ref(), Some(sqlx::Error::Io(_) | sqlx::Error::Protocol(_))))
}
