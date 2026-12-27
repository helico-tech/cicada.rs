use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use cicada::ActorAddress;
use futures_core::Stream;
use reqwest::{Response, StatusCode, Url, header::CONTENT_TYPE};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until, timeout_at};

use crate::{ActorClient, Answer, ClientError, ClientResult};

const HEADER_WAIT: Duration = Duration::from_secs(10);
const IDLE_LIMIT: Duration = Duration::from_secs(45);
const LIFETIME: Duration = Duration::from_hours(24);
const REQUEST_LIMIT: Duration = LIFETIME.saturating_add(Duration::from_mins(1));
const BOM: &[u8] = b"\xef\xbb\xbf";

/// A best-effort change hint from [`ActorClient::changes`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Change {
    /// Read this actor's current state again. It may have been removed.
    Changed(ActorAddress),
    /// Read the whole subscribed prefix again, including on a fresh subscription.
    Resync,
}

/// A hint of [`ActorClient::projection_changes`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectionChange {
    /// The rows of `source` in the version reads serve changed, or `source` was deleted: read the rows again.
    #[non_exhaustive]
    Changed {
        /// The source actor.
        source: ActorAddress,
    },
    /// Read the rows again: the first hint of a stream, and when the version reads serve or its completeness may have
    /// changed, or hints may have been missed.
    Resync,
}

/// A boxed, `Unpin` and `Send` stream of a projection's hints, with the errors of a [`ChangeStream`]. A clean end of
/// the HTTP body yields `None`.
pub type ProjectionChangeStream = Pin<Box<dyn Stream<Item = Result<ProjectionChange, ChangeStreamError>> + Send>>;

/// What a stream of Server-Sent Events gives.
pub(crate) trait Hint: Sized + Send + 'static {
    /// The most bytes of a line, and of the data of an event.
    const LIMIT: usize = 64 * 1024;
    /// The error of a line over the limit.
    const LONG_LINE: &'static str = "line exceeds 64 KiB";
    /// The error of an event whose data are over the limit.
    const LONG_DATA: &'static str = "event data exceeds 64 KiB";

    /// Reads the event `kind` with `data`; `None` for one that this client does not know.
    fn read(kind: &[u8], data: &[u8]) -> Result<Option<Self>, ChangeStreamError>;
}

impl Hint for Change {
    fn read(kind: &[u8], data: &[u8]) -> Result<Option<Self>, ChangeStreamError> {
        Ok(match kind {
            b"changed" => Some(Change::Changed(changed(data, "address", "changed event has invalid address data")?)),
            b"resync" => Some(Change::Resync),
            _ => None,
        })
    }
}

impl Hint for ProjectionChange {
    fn read(kind: &[u8], data: &[u8]) -> Result<Option<Self>, ChangeStreamError> {
        Ok(match kind {
            b"changed" => {
                let source = changed(data, "source", "changed event has invalid source data")?;
                Some(ProjectionChange::Changed { source })
            }
            b"resync" => Some(ProjectionChange::Resync),
            _ => None,
        })
    }
}

/// The address under `key` in the `data` of a `changed` event, or the error `invalid`.
fn changed(data: &[u8], key: &str, invalid: &'static str) -> Result<ActorAddress, ChangeStreamError> {
    let data = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(data).ok();
    data.and_then(|mut data| data.remove(key))
        .and_then(|address| serde_json::from_value(address).ok())
        .ok_or(ChangeStreamError::Malformed(invalid))
}

/// The final error of an open [`ChangeStream`]. The stream ends after yielding it once.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ChangeStreamError {
    /// No body bytes arrived for 45 seconds.
    #[error("no change stream bytes within 45 s")]
    Idle,
    /// The stream has been open for 24 hours.
    #[error("change stream lifetime of 24 hours expired")]
    Lifetime,
    /// Reading the response body failed. The source has no URL and can distinguish read timeouts from other failures.
    #[error("could not read the change stream body: {0}")]
    Transport(#[source] reqwest::Error),
    /// A line was not UTF-8, a line or an event's combined data exceeded 64 KiB, or an event had invalid data.
    #[error("malformed change stream: {0}")]
    Malformed(&'static str),
}

/// A boxed, `Unpin` and `Send` stream of change hints. A clean end of the HTTP body yields `None`.
pub type ChangeStream = Pin<Box<dyn Stream<Item = Result<Change, ChangeStreamError>> + Send>>;

pub(crate) type HintStream<H> = Pin<Box<dyn Stream<Item = Result<H, ChangeStreamError>> + Send>>;

impl ActorClient {
    /// Opens `GET /changes?prefix=` for a literal address prefix (empty for all actors).
    ///
    /// The client's HTTP settings apply, with a total timeout of 24 hours and 1 minute for this request only.
    /// A non-200 response returns [`ClientError::Api`]. No headers within 10 seconds or a `200` without
    /// `text/event-stream` returns [`ClientError::Body`]. Once open, any byte, including a keep-alive, resets a
    /// 45-second idle deadline. The stream reads ahead with a bounded buffer while the caller handles a hint. The
    /// stream stops reading after 24 hours. Text that is not UTF-8, in any line, ends it with
    /// [`ChangeStreamError::Malformed`]. Open a new subscription yourself after an error or EOF. Hints carry no state
    /// and have no replay.
    ///
    /// ```no_run
    /// use cicada_client::{ActorClient, Change};
    /// use futures::StreamExt;
    ///
    /// # async fn follow(client: &ActorClient) -> Result<(), Box<dyn std::error::Error>> {
    /// let mut changes = client.changes("counter/").await?;
    /// while let Some(change) = changes.next().await {
    ///     match change? {
    ///         Change::Changed(address) => { /* Reread this address and update the view. */ }
    ///         Change::Resync => { /* Relist the prefix, across all pages. */ }
    ///         _ => {}
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn changes(&self, prefix: &str) -> ClientResult<ChangeStream> {
        let url = self.url("/changes", &[("prefix", prefix.to_owned())])?;
        Ok(read_stream(self.open_events(url).await?))
    }

    /// Opens `GET /projections/{name}/changes`: the hints of the projection `name` that the server's own runner sends,
    /// or `None` when the server declares no projection of that name (`404 no-such-projection`).
    ///
    /// The stream is read as [`Self::changes`] reads its own, with the same timeouts and errors. The first hint is
    /// [`ProjectionChange::Resync`]; read the rows ([`Self::rows`]) on it and on every later hint, after a short pause,
    /// as one commit can send several. The stream ends when the server's runner of the projection stops, after a last
    /// `Resync`, and when the server stops; it ends at once, without a hint, while the server runs no runner (not
    /// started, stopping, or its runner stopped). Wait a few seconds before opening it again after an end or an
    /// error, also after `None`, which a rolling deploy that adds the projection can answer for a while. A server
    /// without the route answers a plain `404`, an error.
    ///
    /// ```no_run
    /// use std::time::Duration;
    ///
    /// use cicada_client::{ActorClient, ProjectionChange, RowsQuery};
    /// use futures::{FutureExt, StreamExt};
    ///
    /// # async fn follow(client: &ActorClient) -> Result<(), Box<dyn std::error::Error>> {
    /// let Some(mut changes) = client.projection_changes("code-findings").await? else { return Ok(()) };
    /// while let Some(change) = changes.next().await {
    ///     match change? {
    ///         ProjectionChange::Changed { source, .. } => println!("the rows of {source} changed"),
    ///         _ => println!("read every row again"),
    ///     }
    ///     // Debounce: one commit can send several hints, so take those that came within 200 ms with this one.
    ///     tokio::time::sleep(Duration::from_millis(200)).await;
    ///     while let Some(Some(more)) = changes.next().now_or_never() {
    ///         more?;
    ///     }
    ///     if let Some(page) = client.rows("code-findings", &RowsQuery::new()).await? {
    ///         println!("{} rows of version {}", page.items.len(), page.version);
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn projection_changes(&self, name: &str) -> ClientResult<Option<ProjectionChangeStream>> {
        let url = self.url(&format!("{}/changes", crate::projections::projection_path(name)?), &[])?;
        match self.open_events(url).await {
            Ok(response) => Ok(Some(read_stream(response))),
            Err(ClientError::Api(problem))
                if problem.status == StatusCode::NOT_FOUND.as_u16()
                    && problem.problem_type == cicada::api::problem_types::NO_SUCH_PROJECTION =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// The open response of `GET url`, a stream of Server-Sent Events.
    pub(crate) async fn open_events(&self, url: Url) -> ClientResult<Response> {
        let response = self.open(url, HEADER_WAIT).await?;
        let event_stream =
            response.headers().get(CONTENT_TYPE).and_then(|header| header.to_str().ok()).is_some_and(|value| {
                value.split(';').next().unwrap_or_default().trim().eq_ignore_ascii_case("text/event-stream")
            });
        if !event_stream {
            return Err(ClientError::Body("expected a text/event-stream response".to_owned()));
        }
        Ok(response)
    }

    /// The `200` response of `GET url`, whose body may take longer than the timeout of the client; its headers, or the
    /// problem of another status, must come within `wait`.
    pub(crate) async fn open(&self, url: Url, wait: Duration) -> ClientResult<Response> {
        let request = self.http.get(url).timeout(REQUEST_LIMIT);
        let open_by = Instant::now() + wait;
        let response = timeout_at(open_by, request.send())
            .await
            .map_err(|_| ClientError::Body(format!("no response headers within {} s", wait.as_secs())))?
            .map_err(|error| ClientError::Http(error.without_url()))?;
        let status = response.status();
        if status != StatusCode::OK {
            let problem = timeout_at(open_by, response.json())
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_else(|| Answer::status_problem(status));
            return Err(ClientError::Api(problem));
        }
        Ok(response)
    }
}

pub(crate) fn read_stream<H: Hint>(source: impl ChunkSource + 'static) -> HintStream<H> {
    // Read independently of next() so idle measures the body while the caller handles a hint. Backpressure bounds
    // read-ahead to one queued hint, one awaiting delivery and the remainder of one chunk.
    let (changes, received) = mpsc::channel(1);
    let opened = Instant::now();
    tokio::spawn(async move {
        let outcome = tokio::select! {
            biased;
            _ = changes.closed() => return,
            outcome = read_changes(source, opened, &changes) => outcome,
        };
        if let Err(error) = outcome {
            let _ = changes.send(Err(error)).await;
        }
    });
    Box::pin(IncomingChanges(received))
}

struct IncomingChanges<H>(mpsc::Receiver<Result<H, ChangeStreamError>>);

impl<H> Stream for IncomingChanges<H> {
    type Item = Result<H, ChangeStreamError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

pub(crate) trait ChunkSource: Send {
    fn next_chunk(
        &mut self,
    ) -> impl Future<Output = Result<Option<impl AsRef<[u8]> + Send + use<Self>>, ChangeStreamError>> + Send;
}

impl ChunkSource for Response {
    async fn next_chunk(&mut self) -> Result<Option<impl AsRef<[u8]> + Send + use<>>, ChangeStreamError> {
        self.chunk().await.map_err(|error| ChangeStreamError::Transport(error.without_url()))
    }
}

async fn next_bytes(source: &mut impl ChunkSource) -> Result<Option<impl AsRef<[u8]> + Send>, ChangeStreamError> {
    loop {
        let chunk = source.next_chunk().await?;
        if chunk.as_ref().is_none_or(|bytes| !bytes.as_ref().is_empty()) {
            return Ok(chunk);
        }
        // An empty frame is not activity. Yield periodically so a run of them cannot starve the timers.
        tokio::task::consume_budget().await;
    }
}

async fn read_changes<H: Hint>(
    mut source: impl ChunkSource,
    opened: Instant,
    changes: &mpsc::Sender<Result<H, ChangeStreamError>>,
) -> Result<(), ChangeStreamError> {
    let mut parser = Parser::<H>::default();
    let idle = sleep_until(opened + IDLE_LIMIT);
    let lifetime = sleep_until(opened + LIFETIME);
    tokio::pin!(idle, lifetime);
    loop {
        let chunk = tokio::select! {
            biased;
            _ = &mut lifetime => return Err(ChangeStreamError::Lifetime),
            // A chunk already waiting when delivery resumes wins over the old idle deadline.
            chunk = next_bytes(&mut source) => chunk?,
            _ = &mut idle => return Err(ChangeStreamError::Idle),
        };
        let Some(chunk) = chunk else { return Ok(()) };
        idle.as_mut().reset(Instant::now() + IDLE_LIMIT);
        let mut bytes = chunk.as_ref();
        while let Some(change) = parser.consume(&mut bytes)? {
            let sent = tokio::select! {
                biased;
                _ = &mut lifetime => return Err(ChangeStreamError::Lifetime),
                sent = changes.send(Ok(change)) => sent,
            };
            if sent.is_err() {
                return Ok(());
            }
        }
    }
}

struct Parser<H> {
    line: Vec<u8>,
    seen_line: bool,
    after_cr: bool,
    event: Vec<u8>,
    data: Vec<u8>,
    hint: PhantomData<fn() -> H>,
}

impl<H> Default for Parser<H> {
    fn default() -> Self {
        Self {
            line: Vec::new(),
            seen_line: false,
            after_cr: false,
            event: Vec::new(),
            data: Vec::new(),
            hint: PhantomData,
        }
    }
}

impl<H: Hint> Parser<H> {
    /// Consumes through the first complete hint, retaining any partial line or event between reads.
    fn consume(&mut self, bytes: &mut &[u8]) -> Result<Option<H>, ChangeStreamError> {
        while !bytes.is_empty() {
            if std::mem::take(&mut self.after_cr) && bytes[0] == b'\n' {
                *bytes = &bytes[1..];
                continue;
            }
            let end = bytes.iter().position(|&byte| matches!(byte, b'\r' | b'\n')).unwrap_or(bytes.len());
            let (part, rest) = bytes.split_at(end);
            let bom_allowance = if self.seen_line { 0 } else { BOM.len() };
            if self.line.len() + part.len() > H::LIMIT + bom_allowance {
                return Err(ChangeStreamError::Malformed(H::LONG_LINE));
            }
            self.line.extend_from_slice(part);
            let line = if self.seen_line { &self.line } else { self.line.strip_prefix(BOM).unwrap_or(&self.line) };
            if line.len() > H::LIMIT {
                return Err(ChangeStreamError::Malformed(H::LONG_LINE));
            }
            *bytes = rest;
            let Some((&ending, rest)) = bytes.split_first() else { break };
            *bytes = rest;
            self.after_cr = ending == b'\r';
            self.seen_line = true;
            // A line ends at an ASCII byte, so a character that two chunks share is whole here.
            if std::str::from_utf8(line).is_err() {
                return Err(ChangeStreamError::Malformed("line is not UTF-8"));
            }

            let change = if line.is_empty() {
                self.dispatch()?
            } else {
                let mut fields = line.splitn(2, |&byte| byte == b':');
                let field = fields.next().unwrap_or_default();
                let value = fields.next().unwrap_or_default();
                let value = value.strip_prefix(b" ").unwrap_or(value);
                match field {
                    b"event" => {
                        self.event.clear();
                        self.event.extend_from_slice(value);
                    }
                    b"data" => {
                        // The trailing newline of the previous data line separates it from this line.
                        if self.data.len() + value.len() > H::LIMIT {
                            return Err(ChangeStreamError::Malformed(H::LONG_DATA));
                        }
                        self.data.extend_from_slice(value);
                        self.data.push(b'\n');
                    }
                    _ => (),
                }
                None
            };
            self.line.clear();
            if change.is_some() {
                return Ok(change);
            }
        }
        Ok(None)
    }

    fn dispatch(&mut self) -> Result<Option<H>, ChangeStreamError> {
        let change = match self.data.strip_suffix(b"\n") {
            Some(data) => H::read(&self.event, data)?,
            None => None,
        };
        self.event.clear();
        self.data.clear();
        Ok(change)
    }
}

#[cfg(test)]
mod tests;
