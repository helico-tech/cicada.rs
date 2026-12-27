//! A run's transcript (ADR 0103): its agent container's log, kept in the output store without `delta` events by
//! [`EventsOnly`], and read from a `seq` by [`AgentRuns::transcript`](crate::AgentRuns::transcript): from the store and
//! a follow of the container while the run works, and from `/out/transcript.jsonl` once it ended, unless the agent made
//! that file larger than [`MAX_TRANSCRIPT_BYTES`].

use std::collections::VecDeque;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use async_trait::async_trait;
use cicada::address::{AddressError, TypeName};
use cicada::prelude::*;
use cicada::runtime::{ActorSystem, OpError};
use cicada_actors::{FlowState, FlowStatus};
use cicada_containers::log_reader::{
    self, JobLog, LogError, LogEvent, LogJob, LogPlaces, LogReader, Look, MAX_ERRORS, Position, ReadLine, ReadText,
};
use cicada_containers::{
    ContainerError, ContainerRuntime, CopyFile, FileContents, LineRule, LogCursor, LogEnd, LogLine, LogPage, LogStream,
    OpenFile, OutputError, OutputStore, StoredFile, StoredLine,
};
use cicada_sandbox::AgentEvent;
use futures::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::run::{Runs, SETUP, START, Setup};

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
    cut: bool,
}

impl Transcript {
    /// The size in bytes of the run's `/out/transcript.jsonl` when it is over [`MAX_TRANSCRIPT_BYTES`], so the reader
    /// left it unread and gives the events of the stored log, where a long event is cut. `None` until the stream came
    /// to the file, which is after the run's end: ask again at the stream's end.
    pub fn oversized_file(&self) -> Option<u64> {
        self.oversized
    }

    /// Whether the reader knows at the stream's end that events are missing, as the run left no transcript file that it
    /// can read. The stored log then stops before the `lastSeq` of the run's end; or, for an end without one, at its
    /// cap, or the output store has nothing of the run. False until then: ask at the stream's end.
    pub fn is_cut(&self) -> bool {
        self.cut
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
                Some(Ok(Item::Cut)) => self.cut = true,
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
    /// The last item of a transcript that is known to miss events.
    Cut,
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
    /// The type name of the runs' containers.
    pub(crate) containers: &'static str,
    /// The runtime and the store of the runs' containers.
    pub(crate) places: LogPlaces,
    /// The store of the runs' `/out`.
    pub(crate) outputs: Arc<dyn OutputStore>,
    pub(crate) prefix: String,
}

impl Readers {
    /// Of the runs `R`, whose containers have the names `prefix…` in `runtime`, if this node has one, and their `/out`
    /// and their log in `outputs`.
    pub(crate) fn new<R: Runs>(
        runtime: Option<Arc<dyn ContainerRuntime>>,
        outputs: Arc<dyn OutputStore>,
        prefix: String,
        interval: Duration,
        follows: Arc<Semaphore>,
    ) -> Self {
        let store: Arc<dyn OutputStore> = Arc::new(EventsOnly(Arc::clone(&outputs)));
        let places = LogPlaces { runtime, store: Some(store), interval, follows };
        Readers { containers: R::CONTAINER_TYPE, places, outputs, prefix }
    }
}

/// A run's state as its readers need it: its input and output are JSON, as only its status and its setup matter.
pub(crate) type RunState = FlowState<Value, Value>;

/// Whether the run of `state` has ended.
pub(crate) fn is_ended(state: &RunState) -> bool {
    matches!(state.status, FlowStatus::Done | FlowStatus::Cancelled | FlowStatus::Failed)
}

/// The address of the actor of the container `key`, whose type is `containers`.
pub(crate) fn container_address(containers: &str, key: &str) -> Result<ActorAddress, AddressError> {
    ActorAddress::of(&TypeName::parse(containers)?, key)
}

/// The key of the container of the run of `state`, once the run saved it: after the containers' prefix it is the name
/// of the container and of its outputs.
pub(crate) fn container_key(state: &RunState) -> Result<Option<String>, serde_json::Error> {
    Ok(state.result::<Setup>(SETUP).transpose()?.map(|setup| setup.container))
}

/// The transcript of the run at `run` from `from_seq`, or `None` when the run is absent.
pub(crate) async fn read(
    readers: Readers,
    system: &ActorSystem,
    run: ActorAddress,
    from_seq: u64,
) -> Result<Option<Transcript>, TranscriptError> {
    if system.get_actor(&run).await.map_err(TranscriptError::Actors)?.is_none() {
        return Ok(None);
    }
    let reader = Reader {
        log: LogReader::new(readers.places, Position::START),
        run: Run {
            containers: readers.containers,
            outputs: readers.outputs,
            prefix: readers.prefix,
            system: system.clone(),
            address: run,
            container: None,
            oversized: None,
            no_file: false,
            file: None,
            last_seq: None,
            removed: false,
        },
        last: from_seq.saturating_sub(1),
        seen: 0,
        cut: false,
        told: false,
        oversized: false,
        ready: VecDeque::new(),
        done: false,
        errors: 0,
    };
    let stream = futures::stream::unfold(reader, |mut reader| async move {
        let item = reader.next().await?;
        Some((item, reader))
    });
    Ok(Some(Transcript { items: Box::pin(stream), oversized: None, cut: false }))
}

/// A reader of one run's transcript: the events in the log of its container, and those of its transcript file.
struct Reader {
    log: LogReader,
    run: Run,
    /// The last `seq` given.
    last: u64,
    /// The highest `seq` read, also of the events that the viewer has.
    seen: u64,
    /// The log ended before its last lines.
    cut: bool,
    /// The viewer was told how it ended: nothing follows.
    told: bool,
    /// The notice of an oversized transcript file was given.
    oversized: bool,
    /// The items read and not yet given.
    ready: VecDeque<Result<Item, TranscriptError>>,
    /// The log was read to its end.
    done: bool,
    /// The failed reads of the transcript file since the last event given.
    errors: u32,
}

/// The transcript file of an ended run, read part by part: a reader holds what is left of a part and the line it is at.
struct EventFile {
    parts: FileContents,
    /// What was read and not yet dropped.
    read: Vec<u8>,
    /// How many bytes of `read` were given.
    given: usize,
}

impl EventFile {
    fn new(parts: FileContents) -> Self {
        Self { parts, read: Vec::new(), given: 0 }
    }

    /// The next line, without its newline; `None` at the end of the file.
    async fn line(&mut self) -> Result<Option<Vec<u8>>, OutputError> {
        let mut searched = self.given;
        loop {
            if let Some(at) = self.read[searched..].iter().position(|byte| *byte == b'\n') {
                let line = self.read[self.given..searched + at].to_vec();
                self.given = searched + at + 1;
                // Once this is most of it, so that dropping costs no more than reading did and a long line does not stay.
                if self.given * 2 > self.read.len() {
                    self.drop_given();
                }
                return Ok(Some(line));
            }
            self.drop_given();
            searched = self.read.len();
            match self.parts.next().await {
                Some(part) => self.read.extend_from_slice(&part?),
                None => return Ok(Some(std::mem::take(&mut self.read)).filter(|line| !line.is_empty())),
            }
        }
    }

    /// Moves what is left to a buffer of its own size.
    fn drop_given(&mut self) {
        if self.given > 0 {
            self.read = self.read.split_off(self.given);
            self.given = 0;
        }
    }
}

/// The run whose transcript is read, as the reader of its container's log looks at it.
struct Run {
    containers: &'static str,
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
    /// The run's transcript file, while it is read.
    file: Option<EventFile>,
    /// The `seq` of the ended run's last event, when its runner said it.
    last_seq: Option<u64>,
    /// The ended run had a container, and the store has nothing of it any more.
    removed: bool,
}

impl LogJob for Run {
    /// Reads the run and its container's actor. Once the run ended, its transcript file takes the place of the log's
    /// rest, unless there is none or it is too large.
    async fn look(&mut self) -> Result<Look, LogError> {
        let run = self.system.get_actor(&self.address).await.map_err(LogError::Actors)?;
        // Without its run, what the container left is the transcript.
        let mut ended = run.is_none();
        let mut ran = false;
        if let Some(run) = run {
            let state: RunState = serde_json::from_value(run.state).map_err(unreadable)?;
            if self.container.is_none()
                && let Some(key) = container_key(&state).map_err(unreadable)?
            {
                let address = container_address(self.containers, &key).map_err(unreadable)?;
                self.container = Some((address, format!("{}{key}", self.prefix)));
            }
            ended = is_ended(&state);
            let end = |name: &str| state.output.as_ref().and_then(|end| end.get(name));
            self.last_seq = end("lastSeq").and_then(Value::as_u64);
            ran = state.journal.iter().any(|entry| entry.id() == START)
                && end("outcome").and_then(Value::as_str) != Some("notStarted");
        }
        let Some((container, name)) = &self.container else {
            return Ok(if ended { Look::Stop } else { Look::Wait });
        };
        let mut must_answer = false;
        if ended && !self.no_file {
            // The store's listing comes first, so a file over the cap is never read.
            let listed = self.outputs.files(name).await.map_err(LogError::Outputs)?;
            // The run stores its record before it asks for its container.
            self.removed = ran && listed.is_empty();
            let size = listed.iter().find(|file| file.path == TRANSCRIPT_FILE).map(|file| file.size);
            self.oversized = size.filter(|size| *size > MAX_TRANSCRIPT_BYTES as u64);
            if size.is_some() && self.oversized.is_none() {
                self.file = open(&*self.outputs, name).await.map_err(LogError::Outputs)?;
                if self.file.is_some() {
                    return Ok(Look::Stop);
                }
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

/// The transcript file of the container `name`, opened.
async fn open(outputs: &dyn OutputStore, name: &str) -> Result<Option<EventFile>, OutputError> {
    Ok(outputs.open_file(name, TRANSCRIPT_FILE).await?.map(|file| EventFile::new(file.contents)))
}

fn unreadable(why: impl fmt::Display) -> LogError {
    LogError::Job(why.to_string())
}

impl Reader {
    /// The next item, or the stream's last error, or `None` at its end.
    async fn next(&mut self) -> Option<Result<Item, TranscriptError>> {
        loop {
            if let Some(item) = self.ready.pop_front() {
                return Some(item);
            }
            if self.done {
                if !self.file().await {
                    // The number of the last event decides: past the cap of a log there can be lines of stderr alone.
                    let cut = match self.run.last_seq {
                        Some(last) => self.seen < last,
                        None => self.cut || self.run.removed,
                    };
                    return (!std::mem::replace(&mut self.told, true) && cut).then_some(Ok(Item::Cut));
                }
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
                Some(Ok(LogEvent::End { cut })) => self.cut = cut,
                Some(Ok(_)) => {}
                Some(Err(error)) => {
                    self.told = true;
                    self.ready.push_back(Err(error.into()));
                }
                None => self.done = true,
            }
        }
    }

    /// Takes the next event of the transcript file; false when there is no file, or no more of it. A read that breaks
    /// off, as that of an object store does when the viewer stops reading for minutes, starts again: `last` drops the
    /// events that the viewer has.
    async fn file(&mut self) -> bool {
        let Some(mut file) = self.run.file.take() else { return false };
        loop {
            let error = match file.line().await {
                Ok(Some(line)) => {
                    let line = line.strip_suffix(b"\r").unwrap_or(&line);
                    self.take(&String::from_utf8_lossy(line), false);
                    if self.ready.is_empty() {
                        continue;
                    }
                    self.errors = 0;
                    self.run.file = Some(file);
                    return true;
                }
                Ok(None) => return true,
                Err(error) => error,
            };
            self.errors += 1;
            let name = self.run.container.as_ref().map(|(_, name)| name.as_str());
            let Some(name) = name.filter(|_| error.is_retryable() && self.errors < MAX_ERRORS) else {
                self.told = true;
                self.ready.push_back(Err(TranscriptError::Outputs(error)));
                return true;
            };
            tokio::time::sleep(log_reader::backoff(self.errors)).await;
            file = match open(&*self.run.outputs, name).await {
                Ok(Some(file)) => file,
                Ok(None) => {
                    self.run.removed = true;
                    return true;
                }
                Err(error) => EventFile::new(Box::pin(futures::stream::iter([Err(error)]))),
            };
        }
    }

    /// Takes the stdout line `text` when it is an event after the last `seq` given: a `delta` only when `live`.
    fn take(&mut self, text: &str, live: bool) {
        // An event is an object; serde would read `Head` from an array too.
        if !text.trim_start().starts_with('{') {
            return;
        }
        let Ok(head) = serde_json::from_str::<Head>(text) else { return };
        self.seen = self.seen.max(head.seq);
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

    /// Lines that end within a part, at its edge and across several parts, and a last one without a newline.
    #[tokio::test]
    async fn the_lines_of_a_file_do_not_depend_on_its_parts() {
        let long = "x".repeat(1000);
        let text = format!("one\n\ntwo\r\n{long}\nthree");
        for size in [1, 2, 3, 4, 5, 7, 100, 2000] {
            let parts: Vec<_> = text.as_bytes().chunks(size).map(|part| Ok(part.to_vec())).collect();
            let mut file = EventFile::new(Box::pin(futures::stream::iter(parts)));
            for expected in ["one", "", "two\r", &long, "three"] {
                assert_eq!(file.line().await.unwrap().as_deref(), Some(expected.as_bytes()), "parts of {size}");
                assert!(file.read.capacity() <= 2 * size.max(1000), "no more than a part and a line");
            }
            assert_eq!(file.line().await.unwrap(), None);
        }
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
