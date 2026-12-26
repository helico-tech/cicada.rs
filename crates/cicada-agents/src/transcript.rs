//! A run's transcript (ADR 0103): its agent container's log, kept in the output store without `delta` events by
//! [`EventsOnly`], and read from a `seq` by [`AgentRuns::transcript`](crate::AgentRuns::transcript): from the store and
//! a follow of the container while the run works, and from `/out/transcript.jsonl` once it ended, unless the agent made
//! that file larger than [`MAX_TRANSCRIPT_BYTES`].

use std::collections::VecDeque;
use std::fmt;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use async_trait::async_trait;
use cicada::prelude::*;
use cicada::runtime::{ActorSystem, OpError};
use cicada_actors::{FlowState, FlowStatus};
use cicada_containers::{
    Container, ContainerError, ContainerRuntime, ContainerStatus, CopyFile, ErrorKind, LogCursor, LogEnd, LogFollow,
    LogLine, LogPage, LogStream, OutputError, OutputErrorKind, OutputStore, StoredFile, StoredLine,
};
use cicada_sandbox::AgentEvent;
use futures::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::container::AgentContainer;
use crate::end::{Stored, read_capped};
use crate::run::{Runs, SETUP, Setup};

/// The most follows of containers' logs one [`AgentRuns`](crate::AgentRuns) holds at once for its transcript readers:
/// a reader past them reads the store, as on another node.
pub const MAX_FOLLOWS: usize = 32;

/// The most bytes of a run's `/out/transcript.jsonl` a reader reads, 32 MiB: the agent can write that file, so a larger
/// one is left unread, and the events come from the stored log ([`Transcript::oversized_file`]).
pub const MAX_TRANSCRIPT_BYTES: usize = 32 * 1024 * 1024;

/// The file of every stored event of a run, whole, in its `/out`.
const TRANSCRIPT_FILE: &str = "/out/transcript.jsonl";
/// The stored lines a reader reads at once.
const PAGE_LINES: u32 = 500;
/// The wait after the first error in a row; it doubles with each further one.
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
/// The longest wait after errors.
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// The errors in a row that end a stream: the sixth is its last item.
const MAX_ERRORS: u32 = 6;

/// Whether the output store keeps `line`: every line but a stdout line that is an event of kind `delta`.
fn is_stored(line: &LogLine) -> bool {
    line.stream != LogStream::Out
        || serde_json::from_str::<AgentEvent>(&line.text).ok().is_none_or(|event| event.body.is_stored())
}

/// The output store of the agent containers: the host's, without the `delta` events. It drops from each page it
/// appends the stdout lines that parse as an event of kind `delta`, and passes everything else, and every other call,
/// through. The page's cursor is stored as it came, so a page of `delta`s alone stores its cursor alone.
pub(crate) struct EventsOnly(pub(crate) Arc<dyn OutputStore>);

#[async_trait]
impl OutputStore for EventsOnly {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        self.0.log_end(container).await
    }

    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        if page.lines.iter().all(is_stored) {
            return self.0.append_logs(container, after, page).await;
        }
        let kept = page.lines.iter().filter(|line| is_stored(line)).cloned().collect();
        let mut stored = LogPage::new(kept, page.next);
        stored.cut = page.cut;
        self.0.append_logs(container, after, &stored).await
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.0.read_logs(container, from, limit).await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        self.0.put_file(container, file).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.0.files(container).await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.0.read_file(container, path).await
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.0.remove(container).await
    }
}

/// One event of a run's transcript: its `seq` and its line as the agent container wrote it, one JSON object, so the
/// fields of a newer image survive.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptLine {
    /// The event's number in its run.
    pub seq: u64,
    /// The event's JSON, as written.
    pub line: String,
}

impl TranscriptLine {
    /// The event `seq` with its JSON `line`.
    pub fn new(seq: u64, line: impl Into<String>) -> Self {
        Self { seq, line: line.into() }
    }
}

/// Why a transcript cannot be read: the last item of its stream, or the answer of
/// [`AgentRuns::transcript`](crate::AgentRuns::transcript). A viewer reads again from the last `seq` it got.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum TranscriptError {
    /// The output store failed. In the stream, only `Unavailable` can be retried.
    #[error("the output store: {0}")]
    Outputs(OutputError),
    /// The container runtime failed. Only `DaemonUnavailable` can be retried.
    #[error("the container runtime: {0}")]
    Runtime(ContainerError),
    /// A broken follow of the container's log was the sixth consecutive failure.
    #[error("the follow of the container's log: {0}")]
    Follow(ContainerError),
    /// The actors' store failed. In the stream, only unavailability can be retried.
    #[error("the actors' store: {0}")]
    Actors(OpError),
    /// The run's key is not a valid key, or its state does not decode.
    #[error("the run: {0}")]
    Run(String),
}

/// The stream of a run's transcript, from [`AgentRuns::transcript`](crate::AgentRuns::transcript): each event once, in
/// `seq` order, until the run has ended and its last event was given, or an error as its last item.
pub struct Transcript {
    items: Items,
    oversized: Option<u64>,
}

impl Transcript {
    /// The size in bytes of the run's `/out/transcript.jsonl` when it is over [`MAX_TRANSCRIPT_BYTES`], so the reader
    /// left it unread and gives the events of the stored log, where a long event is cut. `None` until the stream came
    /// to the file, which is after the run's end: ask again at the stream's end.
    pub fn oversized_file(&self) -> Option<u64> {
        self.oversized
    }

    /// What the reader gives, the notice of an oversized file in its place among the lines.
    pub(crate) fn into_items(self) -> Items {
        self.items
    }
}

impl Stream for Transcript {
    type Item = Result<TranscriptLine, TranscriptError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match ready!(self.items.as_mut().poll_next(cx)) {
                Some(Ok(Item::Line(line))) => return Poll::Ready(Some(Ok(line))),
                Some(Ok(Item::Oversized(size))) => self.oversized = Some(size),
                Some(Err(error)) => return Poll::Ready(Some(Err(error))),
                None => return Poll::Ready(None),
            }
        }
    }
}

/// The stream of what a reader gives.
pub(crate) type Items = Pin<Box<dyn Stream<Item = Result<Item, TranscriptError>> + Send>>;

/// What a reader gives.
pub(crate) enum Item {
    /// The next event.
    Line(TranscriptLine),
    /// The transcript file, of so many bytes, is over the cap: the events after this come from the stored log. Once.
    Oversized(u64),
}

/// What a reader looks at in an event's line. Its other fields, which the agent can make large and deeply nested, are
/// skipped without building them.
#[derive(Deserialize)]
struct Head {
    seq: u64,
    kind: String,
}

/// What a reader shares with its [`AgentRuns`](crate::AgentRuns).
#[derive(Clone)]
pub(crate) struct Readers {
    pub(crate) runtime: Arc<dyn ContainerRuntime>,
    pub(crate) store: Arc<dyn OutputStore>,
    pub(crate) prefix: String,
    pub(crate) interval: Duration,
    pub(crate) follows: Arc<Semaphore>,
}

/// The transcript of the run at `run` from `from_seq`, or `None` when the run is absent.
pub(crate) async fn read<R: Runs>(
    readers: Readers,
    system: &ActorSystem,
    run: ActorAddress,
    from_seq: u64,
) -> Result<Option<Transcript>, TranscriptError> {
    if system.get_actor(&run).await.map_err(TranscriptError::Actors)?.is_none() {
        return Ok(None);
    }
    let reader = Reader::<R> {
        readers,
        system: system.clone(),
        run,
        last: from_seq.saturating_sub(1),
        name: None,
        container: None,
        stored: 0,
        cursor: None,
        permit: None,
        no_follow: false,
        errors: 0,
        oversized: false,
        ready: VecDeque::new(),
        state: State::Look,
        runs: PhantomData,
    };
    let stream = futures::stream::unfold(reader, |mut reader| async move {
        let item = reader.next().await?;
        Some((item, reader))
    });
    Ok(Some(Transcript { items: Box::pin(stream), oversized: None }))
}

/// Where a reader is.
enum State {
    /// Read the run and its container, and choose the source.
    Look,
    /// Wait, then look.
    Wait(Duration),
    /// Read the stored lines from the next one, up to `until` lines or the end, then go on.
    Stored { until: Option<u64>, then: Then },
    /// Give the lines of a follow of the container.
    Follow { follow: LogFollow, gave: bool },
    /// The run ended: read the end's sources.
    Ended,
    /// Give the lines of the transcript file from the byte `at` on.
    File { contents: Vec<u8>, at: usize },
    /// The stream has ended.
    Done,
}

/// What a reader does after the stored lines.
enum Then {
    /// Follow the container from the cursor.
    Follow(Option<LogCursor>),
    /// Wait the interval, then look.
    Wait,
    /// End the stream.
    End,
}

/// An error, and whether a later try may cure it.
struct Failure {
    error: TranscriptError,
    retry: bool,
}

impl Failure {
    fn outputs(error: OutputError) -> Self {
        Self { retry: error.kind == OutputErrorKind::Unavailable, error: TranscriptError::Outputs(error) }
    }

    fn runtime(error: ContainerError) -> Self {
        Self { retry: error.kind == ErrorKind::DaemonUnavailable, error: TranscriptError::Runtime(error) }
    }

    fn actors(error: OpError) -> Self {
        Self { retry: matches!(&error, OpError::Store(e) if e.is_unavailable()), error: TranscriptError::Actors(error) }
    }

    fn run(why: impl fmt::Display) -> Self {
        Self { retry: false, error: TranscriptError::Run(why.to_string()) }
    }
}

/// The wait after `errors` errors in a row: 1 second, doubling, at most 30.
fn backoff(errors: u32) -> Duration {
    1u32.checked_shl(errors.saturating_sub(1))
        .and_then(|factor| FIRST_BACKOFF.checked_mul(factor))
        .map_or(MAX_BACKOFF, |wait| wait.min(MAX_BACKOFF))
}

/// A reader of one run's transcript.
struct Reader<R> {
    readers: Readers,
    system: ActorSystem,
    run: ActorAddress,
    /// The last `seq` given.
    last: u64,
    /// The container's name, its key in the output store, once the run saved it.
    name: Option<String>,
    /// The container's actor.
    container: Option<ActorAddress>,
    /// The stored lines read so far.
    stored: u64,
    /// The cursor to follow on from, once a follow was opened.
    cursor: Option<Option<LogCursor>>,
    /// The reader's place among the follows of its `AgentRuns`, while it follows.
    permit: Option<OwnedSemaphorePermit>,
    /// The runtime cannot follow the container's log: read the store.
    no_follow: bool,
    /// Failures since a stored or followed line or a completed poll of the store alone.
    errors: u32,
    /// The notice of an oversized transcript file was given.
    oversized: bool,
    /// The items read and not yet given.
    ready: VecDeque<Item>,
    state: State,
    runs: PhantomData<fn() -> R>,
}

impl<R: Runs> Reader<R> {
    /// The next item, or the stream's last error, or `None` at its end.
    async fn next(&mut self) -> Option<Result<Item, TranscriptError>> {
        loop {
            if let Some(item) = self.ready.pop_front() {
                return Some(Ok(item));
            }
            let result = match std::mem::replace(&mut self.state, State::Done) {
                State::Done => return None,
                State::Wait(wait) => {
                    tokio::time::sleep(wait).await;
                    self.state = State::Look;
                    Ok(())
                }
                State::Look => self.look().await,
                State::Stored { until, then } => self.stored(until, then).await,
                State::Follow { follow, gave } => self.follow(follow, gave).await,
                State::Ended => self.ended().await,
                State::File { contents, at } => {
                    self.file(contents, at);
                    Ok(())
                }
            };
            if let Err(failure) = result {
                self.errors += 1;
                if !failure.retry || self.errors >= MAX_ERRORS {
                    self.state = State::Done;
                    self.permit = None;
                    return Some(Err(failure.error));
                }
                self.state = State::Wait(backoff(self.errors));
            }
        }
    }

    /// Reads the run and its container's actor, and chooses: the end's sources once the run ended; a wait while it
    /// has no container's actor; else the store, and on this node a follow of the container.
    async fn look(&mut self) -> Result<(), Failure> {
        let Some(run) = self.system.get_actor(&self.run).await.map_err(Failure::actors)? else {
            // The run was deleted: what its container left is its transcript.
            self.state = if self.name.is_some() { State::Ended } else { State::Done };
            return Ok(());
        };
        // Its input and output as JSON: only its status and its setup matter here.
        let state: FlowState<Value, Value> = serde_json::from_value(run.state).map_err(Failure::run)?;
        if self.name.is_none()
            && let Some(setup) = state.result::<Setup>(SETUP)
        {
            let setup = setup.map_err(Failure::run)?;
            let container = Container::<AgentContainer<R>>::named(setup.container.clone());
            self.container = Some(container.address().map_err(Failure::run)?);
            self.name = Some(format!("{}{}", self.readers.prefix, setup.container));
        }
        if matches!(state.status, FlowStatus::Done | FlowStatus::Cancelled | FlowStatus::Failed) {
            self.state = if self.name.is_some() { State::Ended } else { State::Done };
            return Ok(());
        }
        let wait = State::Wait(self.readers.interval);
        let Some(container) = &self.container else {
            self.state = wait;
            return Ok(());
        };
        let Some(record) = self.system.get_actor(container).await.map_err(Failure::actors)? else {
            self.state = wait;
            return Ok(());
        };
        let here = record.pinned_to.as_ref().is_none_or(|pin| pin == self.system.node_id());
        if here && !self.no_follow && self.permit.is_none() {
            self.permit = Arc::clone(&self.readers.follows).try_acquire_owned().ok();
        }
        if self.permit.is_none() {
            self.state = State::Stored { until: None, then: Then::Wait };
            return Ok(());
        }
        let name = self.name.clone().unwrap_or_default();
        match self.cursor {
            // The store first, to its cursor, then the follow from that cursor, so no line falls between the two.
            None => {
                let end = self.readers.store.log_end(&name).await.map_err(Failure::outputs)?;
                self.state = State::Stored { until: Some(end.lines), then: Then::Follow(end.read_from()) };
            }
            Some(cursor) => match self.readers.runtime.inspect(&name).await.map_err(Failure::runtime)? {
                ContainerStatus::Running => self.open(cursor).await?,
                // An image still pulling, a created container, or one that ended before its run did.
                _ => self.state = wait,
            },
        }
        Ok(())
    }

    /// Reads a page of stored lines from the next one, at most to line `until`.
    async fn stored(&mut self, until: Option<u64>, then: Then) -> Result<(), Failure> {
        let limit = until.map_or(PAGE_LINES, |until| until.saturating_sub(self.stored).min(PAGE_LINES.into()) as u32);
        let mut lines = Vec::new();
        if limit > 0 {
            let name = self.name.as_deref().unwrap_or_default();
            lines = self.readers.store.read_logs(name, self.stored, limit).await.map_err(Failure::outputs)?;
        }
        let before = self.stored;
        let more = limit > 0 && lines.len() == limit as usize;
        for stored in lines {
            self.stored = stored.number + 1;
            if stored.line.stream == LogStream::Out {
                self.take(&stored.line.text, false);
            }
        }
        // An empty page completes a stored-only poll, but does not advance a reader preparing to follow.
        if self.stored > before || matches!(then, Then::Wait) {
            self.errors = 0;
        }
        if more {
            self.state = State::Stored { until, then };
            return Ok(());
        }
        match then {
            Then::Follow(cursor) => self.open(cursor).await?,
            Then::Wait => self.state = State::Wait(self.readers.interval),
            Then::End => self.state = State::Done,
        }
        Ok(())
    }

    /// Opens a follow of the container from `cursor`.
    async fn open(&mut self, cursor: Option<LogCursor>) -> Result<(), Failure> {
        let name = self.name.as_deref().unwrap_or_default();
        match self.readers.runtime.follow_logs(name, cursor).await {
            Ok(follow) => {
                self.cursor = Some(cursor);
                self.state = State::Follow { follow, gave: false };
            }
            // No container yet: an image still pulling.
            Err(e) if e.kind == ErrorKind::Conflict => self.state = State::Wait(self.readers.interval),
            Err(e) if e.kind == ErrorKind::Unsupported => self.unsupported(),
            Err(e) => return Err(Failure::runtime(e)),
        }
        Ok(())
    }

    /// Gives the next line of the follow; after its end, looks again.
    async fn follow(&mut self, mut follow: LogFollow, gave: bool) -> Result<(), Failure> {
        match follow.next().await {
            Some(Ok(followed)) => {
                self.cursor = Some(Some(followed.next));
                self.errors = 0;
                if followed.line.stream == LogStream::Out {
                    self.take(&followed.line.text, true);
                }
                self.state = State::Follow { follow, gave: true };
            }
            Some(Err(e)) if e.kind == ErrorKind::Unsupported => self.unsupported(),
            // A lost follow: after the wait, look again, from the last cursor.
            Some(Err(e)) => return Err(Failure { error: TranscriptError::Follow(e), retry: true }),
            // A follow that gave nothing waits before the next, so a runtime that ends follows at once costs no loop.
            None if gave => self.state = State::Look,
            None => self.state = State::Wait(self.readers.interval),
        }
        Ok(())
    }

    /// The runtime cannot follow this container's log: read the store, as on another node.
    fn unsupported(&mut self) {
        self.no_follow = true;
        self.permit = None;
        self.state = State::Look;
    }

    /// The run ended: the events of `/out/transcript.jsonl` after the last `seq`, else the stored log's. The store's
    /// listing comes first, so a file over the cap is never read.
    async fn ended(&mut self) -> Result<(), Failure> {
        self.permit = None;
        let name = self.name.as_deref().unwrap_or_default();
        let store = &*self.readers.store;
        let listed = store.files(name).await.map_err(Failure::outputs)?;
        let file = read_capped(store, name, &listed, TRANSCRIPT_FILE, MAX_TRANSCRIPT_BYTES).await;
        self.state = match file.map_err(Failure::outputs)? {
            Stored::Read(contents) => State::File { contents, at: 0 },
            Stored::Missing => State::Stored { until: None, then: Then::End },
            Stored::TooLarge(size) => {
                // Once, also when the stored log then fails and the reader comes here again.
                if !std::mem::replace(&mut self.oversized, true) {
                    self.ready.push_back(Item::Oversized(size));
                }
                State::Stored { until: None, then: Then::End }
            }
        };
        Ok(())
    }

    /// Takes the next event of the transcript file `contents` from the byte `at` on: one at a time, so the reader holds
    /// the file once and not every line of it again.
    fn file(&mut self, contents: Vec<u8>, mut at: usize) {
        while at < contents.len() && self.ready.is_empty() {
            let rest = &contents[at..];
            let end = rest.iter().position(|byte| *byte == b'\n').unwrap_or(rest.len());
            let line = rest[..end].strip_suffix(b"\r").unwrap_or(&rest[..end]);
            at += end + 1;
            self.take(&String::from_utf8_lossy(line), false);
        }
        self.state = if at < contents.len() { State::File { contents, at } } else { State::Done };
    }

    /// Takes the stdout line `text` when it is an event after the last `seq` given: a `delta` only when `live`.
    fn take(&mut self, text: &str, live: bool) {
        // An event is an object; serde would read `Head` from an array too.
        if !text.trim_start().starts_with('{') {
            return;
        }
        let Ok(head) = serde_json::from_str::<Head>(text) else { return };
        if head.seq > self.last && (live || head.kind != "delta") {
            self.last = head.seq;
            self.ready.push_back(Item::Line(TranscriptLine::new(head.seq, text)));
        }
    }
}

#[cfg(test)]
mod tests {
    use cicada_containers::MemoryOutputStore;

    use super::*;

    #[tokio::test]
    async fn a_page_with_a_delta_keeps_its_cut() {
        let store = EventsOnly(Arc::new(MemoryOutputStore::new()));
        let time = cicada::time::from_micros(0);
        let delta = r#"{"seq":1,"time":"2025-11-24T16:00:00Z","kind":"delta","text":"pi","of":"message"}"#;
        let lines = [delta, "kept"].map(|text| LogLine::new(time, LogStream::Out, text));
        let mut page = LogPage::new(lines.to_vec(), "0:2".parse().unwrap());
        page.cut = true;
        assert_eq!(store.append_logs("agent-1", None, &page).await.unwrap(), 1);
        let end = store.log_end("agent-1").await.unwrap();
        assert_eq!((end.cursor, end.lines, end.bytes, end.cut), (Some(page.next), 1, 4, true));
    }
}
