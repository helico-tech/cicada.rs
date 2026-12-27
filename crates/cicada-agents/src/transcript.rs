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

use async_trait::async_trait;
use cicada::prelude::*;
use cicada::runtime::{ActorSystem, OpError};
use cicada_actors::{FlowState, FlowStatus};
use cicada_containers::log_reader::{
    self, JobLog, LogError, LogEvent, LogJob, LogPlaces, LogReader, Look, Position, ReadLine, ReadText,
};
use cicada_containers::{
    Container, ContainerError, CopyFile, LineRule, LogCursor, LogEnd, LogLine, LogPage, LogStream, OpenFile,
    OutputError, OutputStore, StoredFile, StoredLine,
};
use cicada_sandbox::AgentEvent;
use futures::Stream;
use serde::Deserialize;
use serde_json::Value;

use crate::container::AgentContainer;
use crate::end::{Stored, read_capped};
use crate::run::{Runs, SETUP, Setup};

/// The most follows of containers' logs one [`AgentRuns`](crate::AgentRuns) holds at once for its transcript readers:
/// a reader past them asks the container for new lines at each interval.
pub const MAX_FOLLOWS: usize = log_reader::MAX_FOLLOWS;

/// The most bytes of a run's `/out/transcript.jsonl` a reader reads, 32 MiB: the agent can write that file, so a larger
/// one is left unread, and the events come from the stored log ([`Transcript::oversized_file`]).
pub const MAX_TRANSCRIPT_BYTES: usize = 32 * 1024 * 1024;

/// The file of every stored event of a run, whole, in its `/out`.
const TRANSCRIPT_FILE: &str = "/out/transcript.jsonl";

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

    fn keeps(&self) -> Option<LineRule> {
        let host = self.0.keeps();
        Some(Arc::new(move |line| is_stored(line) && host.as_ref().is_none_or(|keeps| keeps(line))))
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

    async fn open_file(&self, container: &str, path: &str) -> Result<Option<OpenFile>, OutputError> {
        self.0.open_file(container, path).await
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

impl From<LogError> for TranscriptError {
    fn from(error: LogError) -> Self {
        match error {
            LogError::Outputs(e) => Self::Outputs(e),
            LogError::Runtime(e) => Self::Runtime(e),
            LogError::Follow(e) => Self::Follow(e),
            LogError::Actors(e) => Self::Actors(e),
            LogError::Job(why) => Self::Run(why),
        }
    }
}

/// What a reader shares with its [`AgentRuns`](crate::AgentRuns).
#[derive(Clone)]
pub(crate) struct Readers {
    /// The runtime and the store of the runs' containers.
    pub(crate) places: LogPlaces,
    /// The store of the runs' `/out`.
    pub(crate) outputs: Arc<dyn OutputStore>,
    pub(crate) prefix: String,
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
        log: LogReader::new(readers.places, Position::START),
        run: Run {
            outputs: readers.outputs,
            prefix: readers.prefix,
            system: system.clone(),
            address: run,
            container: None,
            oversized: None,
            no_file: false,
            file: None,
            runs: PhantomData,
        },
        last: from_seq.saturating_sub(1),
        oversized: false,
        ready: VecDeque::new(),
        done: false,
    };
    let stream = futures::stream::unfold(reader, |mut reader| async move {
        let item = reader.next().await?;
        Some((item, reader))
    });
    Ok(Some(Transcript { items: Box::pin(stream), oversized: None }))
}

/// A reader of one run's transcript: the events in the log of its container, and those of its transcript file.
struct Reader<R> {
    log: LogReader,
    run: Run<R>,
    /// The last `seq` given.
    last: u64,
    /// The notice of an oversized transcript file was given.
    oversized: bool,
    /// The items read and not yet given.
    ready: VecDeque<Result<Item, TranscriptError>>,
    /// The log was read to its end.
    done: bool,
}

/// The run whose transcript is read, as the reader of its container's log looks at it.
struct Run<R> {
    outputs: Arc<dyn OutputStore>,
    prefix: String,
    system: ActorSystem,
    address: ActorAddress,
    /// The container's actor and its name, which is its key in the output store, once the run saved it.
    container: Option<(ActorAddress, String)>,
    /// The size of the run's transcript file, when that is over the cap.
    oversized: Option<u64>,
    /// The ended run left no transcript file that can be read: its outputs were stored before its end.
    no_file: bool,
    /// The run's transcript file, and how far it was read.
    file: Option<(Vec<u8>, usize)>,
    runs: PhantomData<fn() -> R>,
}

impl<R: Runs> LogJob for Run<R> {
    /// Reads the run and its container's actor. Once the run ended, its transcript file takes the place of the log's
    /// rest, unless there is none or it is too large.
    async fn look(&mut self) -> Result<Look, LogError> {
        let run = self.system.get_actor(&self.address).await.map_err(LogError::Actors)?;
        // Without its run, what the container left is the transcript.
        let mut ended = run.is_none();
        if let Some(run) = run {
            // Its input and output as JSON: only its status and its setup matter here.
            let state: FlowState<Value, Value> = serde_json::from_value(run.state).map_err(unreadable)?;
            if self.container.is_none()
                && let Some(setup) = state.result::<Setup>(SETUP)
            {
                let key = setup.map_err(unreadable)?.container;
                let address = Container::<AgentContainer<R>>::named(key.clone()).address().map_err(unreadable)?;
                self.container = Some((address, format!("{}{key}", self.prefix)));
            }
            ended = matches!(state.status, FlowStatus::Done | FlowStatus::Cancelled | FlowStatus::Failed);
        }
        let Some((container, name)) = &self.container else {
            return Ok(if ended { Look::Stop } else { Look::Wait });
        };
        let mut must_answer = false;
        if ended && !self.no_file {
            // The store's listing comes first, so a file over the cap is never read.
            let listed = self.outputs.files(name).await.map_err(LogError::Outputs)?;
            let file = read_capped(&*self.outputs, name, &listed, TRANSCRIPT_FILE, MAX_TRANSCRIPT_BYTES).await;
            match file.map_err(LogError::Outputs)? {
                Stored::Read(contents) => {
                    self.file = Some((contents, 0));
                    return Ok(Look::Stop);
                }
                Stored::Missing => {}
                Stored::TooLarge(size) => self.oversized = Some(size),
            }
            self.no_file = true;
        } else if !ended {
            let container = self.system.get_actor(container).await.map_err(LogError::Actors)?;
            let Some(container) = container else { return Ok(Look::Wait) };
            // Without a pin to another node the container is here, as far as this node knows.
            must_answer = container.pinned_to.is_none_or(|pin| pin == *self.system.node_id());
        }
        let name = Some((name.clone(), self.prefix.clone()));
        Ok(Look::Read(JobLog { name, in_runtime: !ended, must_answer, in_store: true, ended, ..JobLog::default() }))
    }
}

fn unreadable(why: impl fmt::Display) -> LogError {
    LogError::Job(why.to_string())
}

impl<R: Runs> Reader<R> {
    /// The next item, or the stream's last error, or `None` at its end.
    async fn next(&mut self) -> Option<Result<Item, TranscriptError>> {
        loop {
            if let Some(item) = self.ready.pop_front() {
                return Some(item);
            }
            if self.done {
                self.file()?;
                continue;
            }
            let event = self.log.next(&mut self.run).await;
            // Once, and before the events of the stored log, also when that then fails.
            if let Some(size) = self.run.oversized.filter(|_| !self.oversized) {
                self.oversized = true;
                self.ready.push_back(Ok(Item::Oversized(size)));
            }
            match event {
                Some(Ok(LogEvent::Line(ReadLine { text: ReadText::Line(line), live, .. }))) => {
                    if line.stream == LogStream::Out {
                        self.take(&line.text, live);
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(error)) => self.ready.push_back(Err(error.into())),
                None => self.done = true,
            }
        }
    }

    /// Takes the next event of the transcript file, `None` at its end: one at a time, so the reader holds the file once
    /// and not every line of it again.
    fn file(&mut self) -> Option<()> {
        let (contents, mut at) = self.run.file.take()?;
        while at < contents.len() && self.ready.is_empty() {
            let rest = &contents[at..];
            let end = rest.iter().position(|byte| *byte == b'\n').unwrap_or(rest.len());
            let line = rest[..end].strip_suffix(b"\r").unwrap_or(&rest[..end]);
            at += end + 1;
            self.take(&String::from_utf8_lossy(line), false);
        }
        if at < contents.len() {
            self.run.file = Some((contents, at));
        }
        Some(())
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
            self.ready.push_back(Ok(Item::Line(TranscriptLine::new(head.seq, text))));
        }
    }
}

#[cfg(test)]
mod tests {
    use cicada_containers::{FolderOutputStore, MemoryOutputStore};
    use futures::StreamExt;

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

    #[tokio::test]
    async fn a_file_comes_in_the_parts_of_the_store_inside() {
        let root = tempfile::tempdir().unwrap();
        let store = EventsOnly(Arc::new(FolderOutputStore::new(root.path())));
        store.put_file("agent-1", &CopyFile::new("/out/a", vec![7; 200_000])).await.unwrap();
        let file = store.open_file("agent-1", "/out/a").await.unwrap().unwrap();
        assert!(file.size == 200_000 && file.contents.count().await > 1);
    }
}
