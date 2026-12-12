//! The runner's wait for its door's `GET /ready`, over a plain HTTP/1.1 connection with no client library.

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::Instant;

/// The longest the runner waits for its door: 5 minutes, room for the pull of the door's image on a new node.
pub(crate) const READY_LIMIT: Duration = Duration::from_secs(5 * 60);

/// The time between two tries.
const TRY_EVERY: Duration = Duration::from_millis(500);

/// The longest one try takes, from its connect to its status line.
const TRY_LIMIT: Duration = Duration::from_secs(2);

/// The most bytes of a status line read.
const STATUS_LINE_BYTES: u64 = 256;

/// Asks `GET /ready` of the door at `authority` (`<host>:<port>`) every 500 ms, each try at most 2 seconds with the
/// host looked up again, until it answers `204`; `false` when it has not within `limit`.
pub(crate) async fn wait_ready(authority: &str, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        if let Ok(Ok(204)) = tokio::time::timeout(TRY_LIMIT.min(left), status(authority)).await {
            return true;
        }
        tokio::time::sleep(TRY_EVERY.min(deadline.saturating_duration_since(Instant::now()))).await;
    }
}

/// The status of one `GET /ready` at `authority`; `Err` when it cannot connect, or the answer has no status line.
async fn status(authority: &str) -> std::io::Result<u16> {
    let mut stream = TcpStream::connect(authority).await?;
    let request = format!("GET /ready HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut line = String::new();
    BufReader::new(stream.take(STATUS_LINE_BYTES)).read_line(&mut line).await?;
    // `HTTP/1.1 204 No Content`
    let mut parts = line.split_ascii_whitespace();
    match (parts.next(), parts.next().and_then(|code| code.parse().ok())) {
        (Some(version), Some(code)) if version.starts_with("HTTP/") => Ok(code),
        _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "no status line")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    /// A door on a free local port that answers each request with `answer(n)`, `n` from 0: a status, or `None` to
    /// hold the connection open without an answer. Gives its `<host>:<port>` and the count of requests.
    async fn door(answer: impl Fn(usize) -> Option<u16> + Send + 'static) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let authority = listener.local_addr().unwrap().to_string();
        let count = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&count);
        tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let n = counted.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0; 1024];
                let _ = stream.read(&mut buf).await;
                match answer(n) {
                    Some(code) => {
                        let _ = stream
                            .write_all(format!("HTTP/1.1 {code} X\r\ncontent-length: 0\r\n\r\n").as_bytes())
                            .await;
                    }
                    None => held.push(stream),
                }
            }
        });
        (authority, count)
    }

    #[tokio::test]
    async fn a_door_that_becomes_ready_is_waited_for() {
        let (authority, count) = door(|n| Some(if n < 2 { 503 } else { 204 })).await;
        let started = Instant::now();
        assert!(wait_ready(&authority, Duration::from_secs(10)).await);
        assert_eq!(count.load(Ordering::SeqCst), 3);
        assert!(started.elapsed() >= 2 * TRY_EVERY, "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn a_door_that_never_answers_204_times_out_at_the_limit() {
        let (authority, count) = door(|_| Some(503)).await;
        let started = Instant::now();
        assert!(!wait_ready(&authority, Duration::from_millis(1200)).await);
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(1200) && waited < Duration::from_secs(3), "{waited:?}");
        assert!(count.load(Ordering::SeqCst) >= 2);
    }

    #[tokio::test]
    async fn a_door_that_is_not_there_times_out_at_the_limit() {
        // A port that was free a moment ago: each connect is refused at once.
        let authority = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().to_string();
        assert!(!wait_ready(&authority, Duration::from_millis(700)).await);
        assert!(!wait_ready("door.invalid:8080", Duration::from_millis(700)).await, "a host that is not found");
    }

    #[tokio::test]
    async fn a_try_that_hangs_is_cut_at_2_seconds() {
        let (authority, count) = door(|n| (n > 0).then_some(204)).await;
        let started = Instant::now();
        assert!(wait_ready(&authority, Duration::from_secs(10)).await);
        let waited = started.elapsed();
        assert!(waited >= TRY_LIMIT && waited < TRY_LIMIT + Duration::from_secs(2), "{waited:?}");
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }
}
