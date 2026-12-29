//! A run's transcript (`specs/agent-run`, ADR 0103), on virtual time with the fake runtime and the in-memory output
//! store: no `delta` in the store, with and without the archiver; the reader after the end, elsewhere and while it
//! waits; the follow on the run's node, its ends and its cap; and the errors.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use cicada::ActorRef;
use cicada::runtime::ActorSystem;
use cicada_actors::{
    FlowMsg, FlowRun, Permits, PermitsActor, PermitsState, Placement, PlacementActor, PlacementMsg, PlacementState,
};
use cicada_agents::{
    AgentRun, AgentRuns, Author, Catalog, MAX_FOLLOWS, MAX_TRANSCRIPT_BYTES, RunRequest, RunSpec, Runs, Transcript,
    TranscriptError, TranscriptLine,
};
use cicada_containers::{
    ArchiveSettings, Call, ContainerRuntime, ContainerSettings, ContainerStatus, CopyFile, ErrorKind, FakeRuntime,
    LogCursor, LogEnd, LogLine, LogPage, LogStream, MemoryOutputStore, Method, OpenFile, OutputError, OutputErrorKind,
    OutputStore, StoredFile, StoredLine,
};
use cicada_test::TestActors;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tower::ServiceExt;

const MIB: u64 = 1024 * 1024;
const PREFIX: &str = "agent-";
/// The store's own text in its errors, which a `failed` event must not carry.
const BUCKET: &str = "bucket s3://transcripts-secret";

struct TestRuns;

impl Runs for TestRuns {
    const TYPE: &'static str = "test.agent-run";
    const CONTAINER_TYPE: &'static str = "test.agent-container";
}

type Run = AgentRun<TestRuns>;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn catalog() -> Arc<Catalog> {
    let config = json!({
        "images": {"node-agent": {"reference": "registry.example.com/agents/node:1", "pull": "never"}},
        "limits": {
            "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4096 * MIB, "outputBytes": 100 * MIB},
            "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8192 * MIB, "outputBytes": 1024 * MIB}
        }
    });
    Arc::new(Catalog::new(serde_json::from_value(config).unwrap()).unwrap())
}

fn spec(image: &str) -> RunSpec {
    serde_json::from_value(json!({"harness": {"kind": "command", "argv": ["sh", "-c", "make test"]},
        "image": image, "prompt": "Run the tests"}))
    .unwrap()
}

/// The event `seq` of `kind`: a `thought`, a `delta`, or a `cut` thought.
fn event(seq: u64, kind: &str) -> String {
    let time = "2026-12-12T10:00:00.000Z";
    match kind {
        "delta" => json!({"seq": seq, "time": time, "kind": "delta", "text": "pi", "of": "message"}),
        "cut" => json!({"seq": seq, "time": time, "kind": "thought", "text": "the st", "cut": true}),
        _ => json!({"seq": seq, "time": time, "kind": "thought", "text": format!("thought {seq}")}),
    }
    .to_string()
}

fn line(stream: LogStream, text: &str) -> LogLine {
    LogLine::new(cicada::time::from_micros(1_765_533_600_000_000), stream, text)
}

/// The output store of a test host: the in-memory one, whose reads of logs and files fail with the queued kinds first.
#[derive(Clone, Default)]
struct Flaky {
    store: MemoryOutputStore,
    files: Failures,
    logs: Failures,
    /// How often the files of a container were listed.
    listed: Arc<AtomicUsize>,
    /// A cursor that still counts lines gone by the time the reader asks for them.
    stale_end: Arc<Mutex<Option<LogEnd>>>,
}

#[derive(Clone, Default)]
struct Failures(Arc<Mutex<VecDeque<OutputErrorKind>>>);

impl Failures {
    fn fail(&self, kind: OutputErrorKind, times: usize) {
        self.0.lock().unwrap().extend(std::iter::repeat_n(kind, times));
    }

    fn failure(&self) -> Result<(), OutputError> {
        match self.0.lock().unwrap().pop_front() {
            Some(kind) => Err(OutputError::new(kind, format!("the store failed: {BUCKET}"))),
            None => Ok(()),
        }
    }
}

#[async_trait]
impl OutputStore for Flaky {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        self.logs.failure()?;
        if let Some(end) = *self.stale_end.lock().unwrap() {
            return Ok(end);
        }
        self.store.log_end(container).await
    }

    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        self.store.append_logs(container, after, page).await
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.logs.failure()?;
        self.store.read_logs(container, from, limit).await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        self.store.put_file(container, file).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.listed.fetch_add(1, Ordering::Relaxed);
        self.store.files(container).await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.files.failure()?;
        self.store.read_file(container, path).await
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.store.remove(container).await
    }
}

/// A test node with the runs, its fake runtime and its output store.
struct Node {
    test: TestActors,
    runs: AgentRuns<TestRuns>,
    fake: FakeRuntime,
    store: Flaky,
}

impl Node {
    /// A node hosting the runs; `pooled`, with one permit and one place on this node, which pins the containers here.
    async fn new(pooled: bool) -> Node {
        Node::with_settings(pooled, ContainerSettings::new(PREFIX).unwrap()).await
    }

    /// The same with `settings` for the containers.
    async fn with_settings(pooled: bool, settings: ContainerSettings) -> Node {
        let (fake, store) = (FakeRuntime::new(), Flaky::default());
        let mut runs = AgentRuns::<TestRuns>::new(catalog(), Arc::new(fake.clone()), settings, Arc::new(store.clone()));
        if pooled {
            runs = runs.with_permits(Permits::named("agents")).with_placement(Placement::named("dockers"), ["docker"]);
        }
        let (flow, containers) = (runs.flow(), runs.containers());
        let test = TestActors::builder()
            .with(move |node| {
                let node = node.host(flow).host(containers);
                if pooled { node.host(PermitsActor).host(PlacementActor) } else { node }
            })
            .build()
            .await
            .unwrap();
        if pooled {
            test.create(&Permits::named("agents"), &PermitsState::new(1, 10).unwrap()).await;
            test.create(&Placement::named("dockers"), &PlacementState::new(secs(3600), 10, 10, 10).unwrap()).await;
            let here = test.system().node_id().as_str().to_owned();
            test.send(&Placement::named("dockers"), PlacementMsg::offer(here, "i1", ["docker"], 1).unwrap()).await;
            test.run_until_idle().await;
        }
        Node { test, runs, fake, store }
    }

    /// The runs of a node on another host: with the same store, and a runtime without their containers.
    fn elsewhere(&self) -> AgentRuns<TestRuns> {
        let settings = ContainerSettings::new(PREFIX).unwrap();
        AgentRuns::new(catalog(), Arc::new(FakeRuntime::new()), settings, Arc::new(self.store.clone()))
    }

    /// Runs the archiver of the runs' containers, with its default interval, until the test ends.
    fn archive(&mut self) {
        let archiver = self.runs.archiver(ArchiveSettings::new()).unwrap();
        tokio::spawn(archiver.run(std::future::pending()));
    }

    /// Creates the run `key` of the image `image` and runs it until it waits.
    async fn start(&self, key: &str, image: &str) {
        let run = FlowRun::<Run>::named(key);
        self.test.create(&run, &FlowRun::<Run>::initial(RunRequest::new(spec(image), Author::new("ann", ["a"])))).await;
        self.test.send(&run, FlowMsg::Continue).await;
        self.test.run_until_idle().await;
    }

    /// The name of the container of the run `key`, its output store's key.
    async fn name(&self, key: &str) -> String {
        let state: cicada_actors::FlowState<RunRequest, Value> = self.test.state(&FlowRun::<Run>::named(key)).await;
        let setup: Value = state.result("setup").unwrap().unwrap();
        format!("{PREFIX}{}", setup["container"].as_str().unwrap())
    }

    /// Writes `events` on the stdout of the container `name`.
    fn write(&self, name: &str, events: &[String]) {
        for text in events {
            self.fake.push_log(name, line(LogStream::Out, text));
        }
    }

    /// Gives the container `name` the transcript file `events`, when there is one, ends it and lets the run finish.
    async fn finish(&self, name: &str, transcript: Option<&[String]>) {
        if let Some(events) = transcript {
            self.fake.put_file(name, CopyFile::new("/out/transcript.jsonl", events.join("\n")));
        }
        self.fake.exit_with(name, ContainerStatus::Exited { code: 0 });
        self.test.advance_time_by(secs(30)).await;
    }

    /// The transcript of the run `key` from `from` on this node.
    async fn transcript(&self, key: &str, from: u64) -> Option<Transcript> {
        self.runs.transcript(self.test.system(), key, from).await.unwrap()
    }

    /// The routes of the runs on this node.
    fn routes(&self) -> axum::Router {
        self.runs.routes(self.test.system().clone()).into()
    }

    /// The texts of the stored log of the container `name`.
    async fn stored(&self, name: &str) -> Vec<String> {
        let lines = self.store.store.read_logs(name, 0, 1000).await.unwrap();
        lines.into_iter().map(|stored| stored.line.text).collect()
    }

    fn fail_opens(&self, times: usize) {
        for _ in 0..times {
            self.fake.fail_next(Method::FollowLogs, ErrorKind::DaemonUnavailable);
        }
    }

    fn follows(&self) -> Vec<Option<LogCursor>> {
        let calls = self.fake.calls();
        calls
            .into_iter()
            .filter_map(|call| match call {
                Call::FollowLogs { cursor, .. } => Some(cursor),
                _ => None,
            })
            .collect()
    }
}

/// A viewer that reads a transcript in a task of its own.
struct Viewer {
    items: mpsc::UnboundedReceiver<Result<TranscriptLine, TranscriptError>>,
    seqs: Vec<u64>,
    error: Option<TranscriptError>,
    ended: bool,
}

impl Viewer {
    fn new(mut transcript: Transcript) -> Viewer {
        let (sender, items) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(item) = transcript.next().await {
                if sender.send(item).is_err() {
                    return;
                }
            }
        });
        Viewer { items, seqs: Vec::new(), error: None, ended: false }
    }

    /// What the viewer has got so far, after letting the other tasks run without moving time.
    async fn seen(&mut self) -> &[u64] {
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
        loop {
            match self.items.try_recv() {
                Ok(Ok(line)) => {
                    assert_eq!(serde_json::from_str::<Value>(&line.line).unwrap()["seq"], line.seq);
                    self.seqs.push(line.seq);
                }
                Ok(Err(error)) => self.error = Some(error),
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    self.ended = true;
                    break;
                }
            }
        }
        &self.seqs
    }
}

/// Reads `transcript` to its end, waiting as long as it does.
async fn read_all(transcript: Transcript) -> (Vec<u64>, Option<TranscriptError>) {
    let items: Vec<_> = transcript.collect().await;
    let mut seqs = Vec::new();
    let mut error = None;
    for item in items {
        match item {
            Ok(line) => seqs.push(line.seq),
            Err(e) => error = Some(e),
        }
    }
    (seqs, error)
}

/// Scenario: No delta in the store, without the archiver: the container actor stores the log at the end.
#[tokio::test(start_paused = true)]
async fn the_container_actor_stores_no_delta() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought"), event(2, "delta"), event(3, "thought")]);
    node.fake.push_log(&name, line(LogStream::Err, "warning: slow"));
    node.write(&name, &["not an event".into()]);
    node.finish(&name, None).await;
    assert_eq!(
        node.stored(&name).await,
        [event(1, "thought"), event(3, "thought"), "warning: slow".into(), "not an event".into()]
    );
}

/// A run that printed ten times the cap in `delta` events, which the store drops, ends as fast as one with any others.
#[tokio::test(start_paused = true)]
async fn deltas_past_the_cap_do_not_hold_up_the_end() {
    let mut settings = ContainerSettings::new(PREFIX).unwrap();
    settings.stored_log_lines = 2_000;
    let node = Node::with_settings(false, settings).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought")]);
    node.write(&name, &(2..=20_000).map(|seq| event(seq, "delta")).collect::<Vec<_>>());
    node.finish(&name, None).await;
    assert_eq!(node.stored(&name).await, [event(1, "thought")]);
    assert!(node.store.log_end(&name).await.unwrap().cut);
    // The 4 pages of the cap, the one past it and the look at its first line.
    let reads = node.fake.calls().iter().filter(|call| matches!(call, Call::LogsSince { .. })).count();
    assert!(reads <= 6, "{reads} reads of the log");
}

/// Scenario: No delta in the store, with the archiver, while the run works and after.
#[tokio::test(start_paused = true)]
async fn the_archiver_stores_no_delta() {
    let mut node = Node::new(false).await;
    node.archive();
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought"), event(2, "delta"), event(3, "delta")]);
    node.test.advance_time_by(secs(5)).await;
    assert_eq!(node.stored(&name).await, [event(1, "thought")], "a page of deltas alone stores its cursor");
    node.write(&name, &[event(4, "delta"), event(5, "thought")]);
    node.test.advance_time_by(secs(5)).await;
    assert_eq!(node.stored(&name).await, [event(1, "thought"), event(5, "thought")]);
    node.write(&name, &[event(6, "delta"), event(7, "thought")]);
    node.finish(&name, None).await;
    assert_eq!(node.stored(&name).await, [event(1, "thought"), event(5, "thought"), event(7, "thought")]);
}

/// Scenario: Late viewer. A cut line on stdout is whole in the file, and a broken last line is skipped.
#[tokio::test(start_paused = true)]
async fn a_late_viewer_reads_the_transcript_file() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought"), event(2, "delta"), event(3, "cut")]);
    let file = [event(1, "thought"), event(3, "thought"), event(4, "thought"), r#"{"seq": 5, "ti"#.into()];
    node.finish(&name, Some(&file)).await;

    let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
    assert_eq!((seqs, error.is_none()), (vec![1, 3, 4], true));
    let mut whole = node.transcript("r1", 3).await.unwrap();
    assert_eq!(whole.next().await.unwrap().unwrap(), TranscriptLine::new(3, event(3, "thought")), "whole, not cut");
    assert_eq!(read_all(whole).await.0, [4]);
    assert!(node.follows().is_empty(), "no follow of an ended run");
}

/// Scenario: An ended run without its transcript file: the stored log, skipping what does not parse.
#[tokio::test(start_paused = true)]
async fn an_ended_run_without_its_transcript_file_reads_the_stored_log() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought"), "plain text".into(), event(2, "delta"), event(3, "thought")]);
    node.write(&name, &[r#"{"seq": 4, "ti"#.into()]);
    node.finish(&name, None).await;
    let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
    assert_eq!((seqs, error.is_none()), (vec![1, 3], true));

    node.store.store.remove(&name).await.unwrap();
    let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
    assert_eq!((seqs.len(), error.is_none()), (0, true), "both gone: nothing more");
}

/// The `end` of the route for the run `r1`, after the last event `last`.
async fn end_of(node: &Node, last: Option<&str>) -> Frame {
    let mut got = read_body(get(&node.routes(), &path("r1"), last).await).await;
    got.pop().unwrap()
}

fn cut() -> Frame {
    named("end", r#"{"cut":true}"#)
}

/// A log that reached its cap: `end` says that events are missing, but not when the transcript file has them all.
#[tokio::test(start_paused = true)]
async fn the_end_says_that_a_log_was_cut_at_its_cap() {
    let events: Vec<String> = (1..=5).map(|seq| event(seq, "thought")).collect();
    for file in [false, true] {
        let mut settings = ContainerSettings::new(PREFIX).unwrap();
        settings.stored_log_lines = 3;
        let node = Node::with_settings(false, settings).await;
        node.start("r1", "node-agent").await;
        let name = node.name("r1").await;
        node.write(&name, &events);
        node.finish(&name, file.then_some(&events)).await;
        let mut transcript = node.transcript("r1", 1).await.unwrap();
        let mut seqs = Vec::new();
        while let Some(line) = transcript.next().await {
            assert!(!transcript.is_cut(), "only at the end");
            seqs.push(line.unwrap().seq);
        }
        assert_eq!((seqs.len(), transcript.is_cut()), if file { (5, false) } else { (3, true) });
        let expected = if file { named("end", "{}") } else { cut() };
        for last in [None, Some("3")] {
            assert_eq!(end_of(&node, last).await, expected, "{file} {last:?}");
        }
    }
}

/// Outputs that go while somebody reads, and before somebody connects again.
#[tokio::test(start_paused = true)]
async fn the_end_says_that_the_outputs_were_removed() {
    let mut node = Node::new(false).await;
    node.archive();
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought"), event(2, "thought")]);
    node.test.advance_time_by(secs(5)).await;
    let mut away = node.elsewhere().transcript(node.test.system(), "r1", 1).await.unwrap().unwrap();
    for seq in [1, 2] {
        assert_eq!(away.next().await.unwrap().unwrap().seq, seq);
    }
    node.finish(&name, None).await;
    node.store.store.remove(&name).await.unwrap();
    assert!(away.next().await.is_none() && away.is_cut());
    for last in [None, Some("2")] {
        assert_eq!(end_of(&node, last).await, cut());
    }
}

/// The runner says the number of its last event, so a log that stops before it misses events.
#[tokio::test(start_paused = true)]
async fn the_end_says_that_the_stored_log_stops_before_the_last_event() {
    for (last_seq, expected) in [(2, named("end", "{}")), (3, cut())] {
        let node = Node::new(false).await;
        node.start("r1", "node-agent").await;
        let name = node.name("r1").await;
        node.write(&name, &[event(1, "thought"), event(2, "thought")]);
        let end = json!({"format": 1, "outcome": "completed", "exitCode": 0, "lastSeq": last_seq});
        node.fake.put_file(&name, CopyFile::new("/out/end.json", end.to_string()));
        node.finish(&name, None).await;
        for last in [None, Some("2"), Some("9")] {
            assert_eq!(end_of(&node, last).await, expected, "{last_seq} {last:?}");
        }
    }
}

/// What the cap left out after the last event is a line of stderr, so no event is missing.
#[tokio::test(start_paused = true)]
async fn the_end_of_a_log_that_was_cut_after_its_last_event_misses_nothing() {
    for (last_seq, expected) in [(Some(2), named("end", "{}")), (None, cut())] {
        let mut settings = ContainerSettings::new(PREFIX).unwrap();
        settings.stored_log_lines = 2;
        let node = Node::with_settings(false, settings).await;
        node.start("r1", "node-agent").await;
        let name = node.name("r1").await;
        node.write(&name, &[event(1, "thought"), event(2, "thought")]);
        node.fake.push_log(&name, line(LogStream::Err, "bye"));
        let mut end = json!({"format": 1, "outcome": "completed", "exitCode": 0});
        if let Some(last_seq) = last_seq {
            end["lastSeq"] = json!(last_seq);
        }
        node.fake.put_file(&name, CopyFile::new("/out/end.json", end.to_string()));
        node.finish(&name, None).await;
        assert!(node.store.store.log_end(&name).await.unwrap().cut);
        assert_eq!(end_of(&node, None).await, expected, "{last_seq:?}");
    }
}

/// The stored log is read in pages of 1000 lines, and the file that is not there is looked for once.
#[tokio::test(start_paused = true)]
async fn a_long_log_looks_for_the_transcript_file_once() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &(1..=5000).map(|seq| event(seq, "thought")).collect::<Vec<_>>());
    node.finish(&name, None).await;
    let before = node.store.listed.load(Ordering::Relaxed);
    let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
    assert_eq!((seqs.len(), error.is_none()), (5000, true));
    assert_eq!(node.store.listed.load(Ordering::Relaxed) - before, 1);
}

/// A transcript file over the cap, such as one line the agent made huge, is never read: the events come from the stored
/// log, also for a viewer that followed the run, and the stream says why.
#[tokio::test(start_paused = true)]
async fn a_transcript_file_over_the_cap_is_answered_from_the_stored_log() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought")]);
    let mut live = node.transcript("r1", 1).await.unwrap();
    assert_eq!(live.next().await.unwrap().unwrap().seq, 1);
    assert_eq!(live.oversized_file(), None);
    node.write(&name, &[event(2, "cut")]);
    let (head, tail) = (r#"{"seq":3,"time":"2026-12-12T10:00:00.000Z","kind":"thought","text":""#, r#""}"#);
    let huge = format!("{head}{}{tail}", "x".repeat(MAX_TRANSCRIPT_BYTES));
    let size = huge.len() as u64;
    node.finish(&name, Some(&[huge])).await;

    // A read of the file would end the stream with this error.
    node.store.files.fail(OutputErrorKind::Other, 1);
    let mut late = node.transcript("r1", 1).await.unwrap();
    for (transcript, expected) in [(&mut live, vec![2]), (&mut late, vec![1, 2])] {
        let mut seqs = Vec::new();
        while let Some(line) = transcript.next().await {
            seqs.push(line.unwrap().seq);
        }
        assert_eq!(seqs, expected);
        assert_eq!(transcript.oversized_file(), Some(size));
    }
    assert!(node.store.files.failure().is_err(), "the file was not read");
}

/// A file of exactly the cap is read. The store lists it with its size, so the edge is the file's own length.
#[tokio::test(start_paused = true)]
async fn a_transcript_file_of_the_cap_is_read() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let first = event(1, "thought");
    let padding = " ".repeat(MAX_TRANSCRIPT_BYTES - first.len() - 1);
    node.finish(&name, Some(&[first, padding])).await;
    let mut transcript = node.transcript("r1", 1).await.unwrap();
    assert_eq!(transcript.next().await.unwrap().unwrap().seq, 1);
    assert!(transcript.next().await.is_none());
    assert_eq!(transcript.oversized_file(), None);
}

/// A line nested deeper than a JSON value can be built is given as it is: the reader looks at its `seq` and `kind`
/// alone. A `delta` in the file is dropped, however deep.
#[tokio::test(start_paused = true)]
async fn a_deeply_nested_line_is_given_without_building_its_value() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let nested = |seq: u64, kind: &str| {
        let (open, close) = ("[".repeat(1_000_000), "]".repeat(1_000_000));
        format!(r#"{{"seq":{seq},"time":"2026-12-12T10:00:00.000Z","kind":"{kind}","name":"x","input":{open}{close}}}"#)
    };
    let deep = nested(2, "toolCall");
    assert!(serde_json::from_str::<Value>(&deep).is_err(), "too deep for a value");
    let file = [event(1, "thought"), deep.clone(), nested(3, "delta"), event(4, "thought")];
    node.finish(&name, Some(&file)).await;
    let lines: Vec<_> = node.transcript("r1", 1).await.unwrap().map(Result::unwrap).collect().await;
    assert_eq!(lines.iter().map(|line| line.seq).collect::<Vec<_>>(), [1, 2, 4]);
    assert!(lines[1].line == deep, "as the agent wrote it");
}

/// An output store whose reads of a file break off after so many bytes, with the queued errors first.
#[derive(Clone)]
struct Breaking {
    store: MemoryOutputStore,
    breaks: Arc<Mutex<VecDeque<(usize, OutputErrorKind)>>>,
}

#[async_trait]
impl OutputStore for Breaking {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        self.store.log_end(container).await
    }

    async fn append_logs(&self, name: &str, after: Option<&LogCursor>, page: &LogPage) -> Result<u64, OutputError> {
        self.store.append_logs(name, after, page).await
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.store.read_logs(container, from, limit).await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        self.store.put_file(container, file).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.store.files(container).await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.store.read_file(container, path).await
    }

    async fn open_file(&self, container: &str, path: &str) -> Result<Option<OpenFile>, OutputError> {
        let Some(file) = self.store.read_file(container, path).await? else { return Ok(None) };
        let next = self.breaks.lock().unwrap().pop_front();
        let (length, error) = next.map_or((file.contents.len(), None), |(at, kind)| (at, Some(kind)));
        let parts: Vec<_> = file.contents[..length].chunks(10).map(|part| Ok(part.to_vec())).collect();
        let error = error.map(|kind| Err(OutputError::new(kind, "broke off")));
        let size = file.contents.len() as u64;
        Ok(Some(OpenFile::new(file.path, size, file.mode, futures::stream::iter(parts.into_iter().chain(error)))))
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.store.remove(container).await
    }
}

/// A read of the transcript file that breaks off goes on after the last event given, and gives none twice. Six times in
/// a row without a new event end the stream, and so does an error that no retry cures.
#[tokio::test(start_paused = true)]
async fn a_read_of_the_file_that_breaks_off_goes_on() {
    use OutputErrorKind::{Other, Unavailable};
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let events: Vec<String> = (1..=4).map(|seq| event(seq, "thought")).collect();
    let length = events[0].len() + 1;
    node.finish(&name, Some(&events)).await;
    let breaking = Breaking { store: node.store.store.clone(), breaks: Arc::default() };
    let settings = ContainerSettings::new(PREFIX).unwrap();
    let store = Arc::new(breaking.clone());
    let runs = AgentRuns::<TestRuns>::new(catalog(), Arc::new(FakeRuntime::new()), settings, store);
    let cases = [
        (vec![(length + 5, Unavailable), (0, Unavailable), (3 * length - 1, Unavailable)], vec![1, 2, 3, 4], None),
        // A new event starts the count again.
        ([vec![(0, Unavailable); 5], vec![(length, Unavailable); 5]].concat(), vec![1, 2, 3, 4], None),
        (vec![(2 * length, Unavailable); 5], vec![1, 2, 3, 4], None),
        (vec![(2 * length, Unavailable); 6], vec![1, 2], Some(Unavailable)),
        (vec![(length, Other)], vec![1], Some(Other)),
    ];
    for (breaks, expected, kind) in cases {
        breaking.breaks.lock().unwrap().extend(breaks.clone());
        let (seqs, error) = read_all(runs.transcript(node.test.system(), "r1", 1).await.unwrap().unwrap()).await;
        let error = error.map(|error| match error {
            TranscriptError::Outputs(error) => error.kind,
            other => panic!("{other}"),
        });
        assert_eq!((seqs, error), (expected, kind), "{breaks:?}");
        assert!(breaking.breaks.lock().unwrap().is_empty(), "{breaks:?}");
    }

    // Removed while it is read: the end says that events are missing.
    breaking.breaks.lock().unwrap().push_back((length, Unavailable));
    let mut transcript = runs.transcript(node.test.system(), "r1", 1).await.unwrap().unwrap();
    assert_eq!(transcript.next().await.unwrap().unwrap().seq, 1);
    breaking.store.remove(&name).await.unwrap();
    assert!(transcript.next().await.is_none());
    assert!(transcript.is_cut());
}

/// Only a JSON object is an event: an array of a `seq` and a kind is skipped, in the file and in the stored log.
#[tokio::test(start_paused = true)]
async fn a_line_that_is_an_array_is_skipped() {
    let node = Node::new(false).await;
    let lines = [event(1, "thought"), r#"[2,"thought"]"#.into(), r#" [3,"thought"]"#.into(), event(4, "thought")];
    for (key, file) in [("r1", Some(&lines[..])), ("r2", None)] {
        node.start(key, "node-agent").await;
        let name = node.name(key).await;
        node.write(&name, &lines);
        node.finish(&name, file).await;
        let (seqs, error) = read_all(node.transcript(key, 1).await.unwrap()).await;
        assert_eq!((seqs, error.is_none()), (vec![1, 4], true), "{key}");
    }
}

/// Scenario: Absent and refused runs.
#[tokio::test(start_paused = true)]
async fn an_absent_run_is_none_and_a_refused_one_empty() {
    let node = Node::new(false).await;
    assert!(node.transcript("nope", 1).await.is_none());
    node.start("r1", "unknown").await;
    let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
    assert_eq!((seqs.len(), error.is_none()), (0, true));
}

/// A viewer that saw the live container still finds the transcript file after the run is deleted.
#[tokio::test(start_paused = true)]
async fn an_open_transcript_keeps_the_container_name_when_the_run_disappears() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought")]);
    let mut transcript = node.transcript("r1", 1).await.unwrap();
    assert_eq!(transcript.next().await.unwrap().unwrap().seq, 1);

    node.finish(&name, Some(&[event(1, "thought"), event(2, "thought")])).await;
    node.test.system().delete_actor(&FlowRun::<Run>::named("r1").address().unwrap()).await.unwrap();
    assert!(node.transcript("r1", 1).await.is_none());
    assert_eq!(transcript.next().await.unwrap().unwrap().seq, 2);
    assert!(transcript.next().await.is_none());
    assert!(!transcript.is_cut());
}

/// Scenario: A log stored by an older node: its `delta`s and stderr lines are not given.
#[tokio::test(start_paused = true)]
async fn a_log_stored_by_an_older_node_gives_no_delta_and_no_stderr() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought"), event(2, "delta")]);
    node.fake.push_log(&name, line(LogStream::Err, &event(3, "thought")));
    node.write(&name, &[event(4, "thought")]);
    // An older node's archiver stored the page as it came.
    let page = node.fake.logs_since(&name, None, 100).await.unwrap();
    node.store.store.append_logs(&name, None, &page).await.unwrap();
    assert_eq!(node.stored(&name).await.len(), 4);
    node.finish(&name, None).await;
    assert_eq!(read_all(node.transcript("r1", 1).await.unwrap()).await.0, [1, 4]);
}

/// Scenario: Another node. The run's container is pinned to the test node; the viewer reads on another, whose runtime
/// does not have it.
#[tokio::test(start_paused = true)]
async fn a_viewer_on_another_node_reads_the_store_until_the_end() {
    let mut node = Node::new(true).await;
    node.archive();
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let other = ActorSystem::builder(node.test.store().clone()).build();
    assert_ne!(other.node_id(), node.test.system().node_id());
    let mut viewer = Viewer::new(node.elsewhere().transcript(&other, "r1", 1).await.unwrap().unwrap());

    node.write(&name, &[event(1, "thought"), event(2, "delta")]);
    assert!(viewer.seen().await.is_empty(), "nothing before the archiver stores it");
    node.test.advance_time_by(secs(4)).await;
    assert_eq!(viewer.seen().await, [1], "within two intervals");
    node.write(&name, &[event(3, "cut")]);
    node.test.advance_time_by(secs(4)).await;
    assert_eq!(viewer.seen().await, [1, 3]);
    assert!(!viewer.ended);

    node.finish(&name, Some(&[event(1, "thought"), event(3, "thought"), event(4, "thought")])).await;
    node.test.advance_time_by(secs(4)).await;
    assert_eq!(viewer.seen().await, [1, 3, 4]);
    assert!(viewer.ended && viewer.error.is_none());
    assert!(node.follows().is_empty(), "no follow on another node");
}

/// Where a container is, its runtime says, and not the pin of its actor: a viewer on another node of the same host
/// follows, and one of a run without a pin on a node of another host reads the store.
#[tokio::test(start_paused = true)]
async fn the_runtime_says_whether_a_viewer_follows() {
    for pooled in [true, false] {
        let mut node = Node::new(pooled).await;
        node.archive();
        node.start("r1", "node-agent").await;
        let name = node.name("r1").await;
        let other = ActorSystem::builder(node.test.store().clone()).build();
        let mut same_host = Viewer::new(node.runs.transcript(&other, "r1", 1).await.unwrap().unwrap());
        let mut elsewhere = Viewer::new(node.elsewhere().transcript(&other, "r1", 1).await.unwrap().unwrap());
        node.write(&name, &[event(1, "thought"), event(2, "delta")]);
        assert_eq!(same_host.seen().await, [1, 2], "live, pinned: {pooled}");
        assert!(elsewhere.seen().await.is_empty(), "pinned: {pooled}");
        node.test.advance_time_by(secs(4)).await;
        assert_eq!(elsewhere.seen().await, [1], "from the store, pinned: {pooled}");
    }
}

/// Scenario: A run waiting for its container. The second run waits for the one permit.
#[tokio::test(start_paused = true)]
async fn a_run_waiting_for_its_container_waits_and_then_follows() {
    let node = Node::new(true).await;
    node.start("r1", "node-agent").await;
    node.start("r2", "node-agent").await;
    let mut viewer = Viewer::new(node.transcript("r2", 1).await.unwrap());
    node.test.advance_time_by(secs(20)).await;
    assert!(viewer.seen().await.is_empty());
    assert!(!viewer.ended, "the stream waits");

    let first = node.name("r1").await;
    node.finish(&first, None).await;
    let second = node.name("r2").await;
    node.write(&second, &[event(1, "thought")]);
    node.test.advance_time_by(secs(4)).await;
    assert_eq!(viewer.seen().await, [1]);
    node.finish(&second, None).await;
    node.test.advance_time_by(secs(4)).await;
    viewer.seen().await;
    assert!(viewer.ended && viewer.error.is_none());
}

/// Scenario: Live on the run's node. A line written before the viewer started and not yet stored comes from the
/// follow, from the store's cursor; a `delta` comes live.
#[tokio::test(start_paused = true)]
async fn a_viewer_on_the_runs_node_follows_the_container() {
    let mut node = Node::new(true).await;
    node.archive();
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought")]);
    node.test.advance_time_by(secs(3)).await;
    assert_eq!(node.stored(&name).await, [event(1, "thought")]);
    node.write(&name, &[event(2, "thought")]);

    let mut viewer = Viewer::new(node.transcript("r1", 1).await.unwrap());
    assert_eq!(viewer.seen().await, [1, 2]);
    let stored = node.store.store.log_end(&name).await.unwrap().cursor;
    assert_eq!(node.follows(), [stored], "from the store's cursor");
    node.write(&name, &[event(3, "delta"), event(4, "cut")]);
    assert_eq!(viewer.seen().await, [1, 2, 3, 4], "before the archiver's next round, without moving time");

    node.finish(&name, Some(&[event(1, "thought"), event(2, "thought"), event(4, "thought"), event(5, "thought")]))
        .await;
    node.test.advance_time_by(secs(4)).await;
    assert_eq!(viewer.seen().await, [1, 2, 3, 4, 5]);
    assert!(viewer.ended && viewer.error.is_none());
}

/// Scenario: Live on the run's node, before the container's first line: the archiver has started the stored log, which
/// holds no line yet, and the follow is from the first line, with `None`.
#[tokio::test(start_paused = true)]
async fn a_viewer_of_a_silent_container_follows_it_from_the_first_line() {
    let mut node = Node::new(true).await;
    node.archive();
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.test.advance_time_by(secs(3)).await;
    let end = node.store.store.log_end(&name).await.unwrap();
    assert!(end.cursor.is_some() && end.lines == 0, "the log was started: {end:?}");

    let mut viewer = Viewer::new(node.transcript("r1", 1).await.unwrap());
    assert!(viewer.seen().await.is_empty());
    assert_eq!(node.follows(), [None]);
    node.write(&name, &[event(1, "thought")]);
    assert_eq!(viewer.seen().await, [1]);
}

/// Scenario: A host without placement: an unpinned container is followed, as on the run's node.
#[tokio::test(start_paused = true)]
async fn a_host_without_placement_follows_the_container() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let mut viewer = Viewer::new(node.transcript("r1", 1).await.unwrap());
    node.write(&name, &[event(1, "thought")]);
    assert_eq!(viewer.seen().await, [1]);
    assert_eq!(node.follows(), [None]);
}

/// Scenario: A container that is not running yet: missing while its image would pull, then created.
#[tokio::test(start_paused = true)]
async fn a_container_that_is_not_running_yet_is_followed_once_it_runs() {
    let node = Node::new(false).await;
    node.fake.fail_next(Method::Create, ErrorKind::DaemonUnavailable);
    node.fake.fail_next(Method::Start, ErrorKind::DaemonUnavailable);
    node.fake.fail_next(Method::Start, ErrorKind::DaemonUnavailable);
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    assert_eq!(node.fake.inspect(&name).await.unwrap(), ContainerStatus::Missing);
    let mut viewer = Viewer::new(node.transcript("r1", 1).await.unwrap());
    let mut seen = Vec::new();
    for _ in 0..60 {
        let status = node.fake.inspect(&name).await.unwrap();
        if status == ContainerStatus::Running {
            break;
        }
        if !seen.contains(&status) {
            seen.push(status);
        }
        assert!(viewer.seen().await.is_empty() && !viewer.ended);
        node.test.advance_time_by(secs(1)).await;
    }
    assert_eq!(seen, [ContainerStatus::Missing, ContainerStatus::Created]);
    let tried = node.follows().len();
    assert!(tried >= 2, "looked again while it did not run: {tried}");
    node.test.advance_time_by(secs(4)).await;
    node.write(&name, &[event(1, "thought")]);
    assert_eq!(viewer.seen().await, [1]);
    assert!(!viewer.ended);
}

/// Scenario: A follow that ends while the container runs: followed again from the last cursor.
#[tokio::test(start_paused = true)]
async fn a_follow_that_ends_while_the_container_runs_is_followed_again() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let mut viewer = Viewer::new(node.transcript("r1", 1).await.unwrap());
    node.write(&name, &[event(1, "thought")]);
    assert_eq!(viewer.seen().await, [1]);
    node.fake.fail_follows(&name, ErrorKind::Other);
    node.test.advance_time_by(secs(2)).await;
    node.write(&name, &[event(2, "thought")]);
    assert_eq!(viewer.seen().await, [1, 2]);
    let follows = node.follows();
    assert_eq!(follows.len(), 2);
    let rest = node.fake.logs_since(&name, follows[1], 10).await.unwrap();
    assert_eq!(rest.lines.iter().map(|line| &line.text).collect::<Vec<_>>(), [&event(2, "thought")], "after the first");
    assert!(viewer.error.is_none());
}

/// Scenario: The container ends during a broken follow: the lines after the last `seq` come from the stored log.
#[tokio::test(start_paused = true)]
async fn the_container_ending_during_a_broken_follow_loses_no_line() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let mut viewer = Viewer::new(node.transcript("r1", 1).await.unwrap());
    node.write(&name, &[event(1, "thought")]);
    assert_eq!(viewer.seen().await, [1]);
    node.write(&name, &[event(2, "thought"), event(3, "thought")]);
    node.fake.fail_follows(&name, ErrorKind::Other);
    node.finish(&name, None).await;
    node.test.advance_time_by(secs(4)).await;
    assert_eq!(viewer.seen().await, [1, 2, 3]);
    assert!(viewer.ended && viewer.error.is_none());
}

/// Scenario: Errors. Five `Unavailable`s in a row and then an answer go on; a sixth, or another kind, ends the stream.
#[tokio::test(start_paused = true)]
async fn errors_are_tried_again_five_times() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.finish(&name, Some(&[event(1, "thought")])).await;

    node.store.files.fail(OutputErrorKind::Unavailable, 5);
    let started = tokio::time::Instant::now();
    let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
    assert_eq!((seqs, error.is_none()), (vec![1], true));
    assert_eq!(started.elapsed(), secs(1 + 2 + 4 + 8 + 16), "1 second, doubling");

    node.store.files.fail(OutputErrorKind::Unavailable, 6);
    let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
    assert!(seqs.is_empty());
    assert!(matches!(error, Some(TranscriptError::Outputs(e)) if e.kind == OutputErrorKind::Unavailable));

    node.store.files.fail(OutputErrorKind::Other, 1);
    let started = tokio::time::Instant::now();
    let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
    assert!(seqs.is_empty() && started.elapsed().is_zero());
    assert!(matches!(error, Some(TranscriptError::Outputs(e)) if e.kind == OutputErrorKind::Other));
}

/// The check for a missing transcript file succeeds on every retry. Only the stored log is unavailable.
#[tokio::test(start_paused = true)]
async fn the_fallback_log_gets_five_retries() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought")]);
    node.finish(&name, None).await;

    node.store.logs.fail(OutputErrorKind::Unavailable, 5);
    let started = tokio::time::Instant::now();
    let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
    assert_eq!(started.elapsed(), secs(31));
    assert_eq!(seqs, [1]);
    assert!(error.is_none());

    node.store.logs.fail(OutputErrorKind::Unavailable, 6);
    let started = tokio::time::Instant::now();
    let mut transcript = node.transcript("r1", 1).await.unwrap();
    let error = transcript.next().await.unwrap().unwrap_err();
    assert!(matches!(error, TranscriptError::Outputs(e) if e.kind == OutputErrorKind::Unavailable));
    assert_eq!(started.elapsed(), secs(31));
    assert!(transcript.next().await.is_none());
}

/// Six failed opens end the stream even though each cursor read works. Holding the error stream costs no slot.
#[tokio::test(start_paused = true)]
async fn six_failed_opens_free_the_follow_slot() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought")]);
    node.fail_opens(6);
    let mut transcript = node.transcript("r1", 1).await.unwrap();
    let started = tokio::time::Instant::now();
    let error = transcript.next().await.unwrap().unwrap_err();
    assert!(matches!(error, TranscriptError::Runtime(e) if e.kind == ErrorKind::DaemonUnavailable));
    assert_eq!(started.elapsed(), secs(31));
    assert_eq!(node.follows().len(), 6);

    let mut others = Vec::new();
    for _ in 0..MAX_FOLLOWS {
        let mut other = node.transcript("r1", 1).await.unwrap();
        let first = tokio::time::timeout(secs(1), other.next()).await.expect("a free slot");
        assert_eq!(first.unwrap().unwrap().seq, 1);
        others.push(other);
    }
    assert_eq!(node.follows().len(), 6 + MAX_FOLLOWS);
    assert!(transcript.next().await.is_none());
}

/// The runtime of the run's node does not answer at all: a viewer gets its error after five retries, and what is
/// stored before that.
#[tokio::test(start_paused = true)]
async fn a_runtime_that_does_not_answer_ends_the_stream() {
    for pooled in [false, true] {
        let mut node = Node::new(pooled).await;
        node.archive();
        node.start("r1", "node-agent").await;
        let name = node.name("r1").await;
        node.write(&name, &[event(1, "thought")]);
        node.test.advance_time_by(secs(4)).await;
        node.fake.fail_always(Method::List, ErrorKind::DaemonUnavailable);
        let started = tokio::time::Instant::now();
        let (seqs, error) = read_all(node.transcript("r1", 1).await.unwrap()).await;
        assert_eq!(seqs, [1]);
        assert!(matches!(error, Some(TranscriptError::Runtime(e)) if e.kind == ErrorKind::DaemonUnavailable));
        assert_eq!(started.elapsed(), secs(31));

        // It answers again: the next viewer reads on.
        node.fake.clear_failures();
        let mut viewer = Viewer::new(node.transcript("r1", 1).await.unwrap());
        node.write(&name, &[event(2, "thought")]);
        assert_eq!(viewer.seen().await, [1, 2]);
    }
}

/// With a pin to another node, an unanswered probe does not stop the reader of the stored log.
#[tokio::test(start_paused = true)]
async fn a_runtime_that_does_not_answer_for_a_remote_pin_leaves_the_stream_open() {
    let mut node = Node::new(true).await;
    node.archive();
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let other = ActorSystem::builder(node.test.store().clone()).build();
    let fake = FakeRuntime::new();
    fake.fail_always(Method::List, ErrorKind::DaemonUnavailable);
    let settings = ContainerSettings::new(PREFIX).unwrap();
    let runs = AgentRuns::<TestRuns>::new(catalog(), Arc::new(fake.clone()), settings, Arc::new(node.store.clone()));
    let mut transcript = runs.transcript(&other, "r1", 1).await.unwrap().unwrap();

    assert!(tokio::time::timeout(secs(32), transcript.next()).await.is_err());
    assert!(fake.calls().iter().any(|call| matches!(call, Call::List(_))));
    node.write(&name, &[event(1, "thought")]);
    let next = tokio::time::timeout(secs(5), transcript.next()).await.unwrap();
    assert_eq!(next.unwrap().unwrap().seq, 1);
}

/// Even an empty read before a follow and a successful open do not interrupt a series of failures.
#[tokio::test(start_paused = true)]
async fn a_follow_that_breaks_before_a_line_can_be_the_sixth_failure() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    *node.store.stale_end.lock().unwrap() = Some(LogEnd::new(None, 1, 1));
    node.fail_opens(5);
    let mut transcript = node.transcript("r1", 1).await.unwrap();
    assert!(tokio::time::timeout(secs(32), transcript.next()).await.is_err());
    assert_eq!(node.follows().len(), 6);
    node.fake.fail_follows(&name, ErrorKind::Other);
    let error = tokio::time::timeout(secs(1), transcript.next()).await.unwrap().unwrap().unwrap_err();
    assert!(matches!(error, TranscriptError::Follow(e) if e.kind == ErrorKind::Other));
    assert!(transcript.next().await.is_none());
}

/// A filtered stored line and a followed line each give the next failure its own five retries.
#[tokio::test(start_paused = true)]
async fn stored_and_followed_lines_restart_the_backoff() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought"), event(2, "thought")]);
    let first = node.fake.logs_since(&name, None, 1).await.unwrap();
    node.store.store.append_logs(&name, None, &first).await.unwrap();
    node.store.logs.fail(OutputErrorKind::Unavailable, 5);
    node.fail_opens(5);
    let mut transcript = node.transcript("r1", 2).await.unwrap();
    let started = tokio::time::Instant::now();
    assert_eq!(transcript.next().await.unwrap().unwrap().seq, 2);
    assert_eq!(started.elapsed(), secs(31 + 31));

    node.fake.fail_follows(&name, ErrorKind::Other);
    node.fail_opens(4);
    node.write(&name, &[event(3, "thought")]);
    let started = tokio::time::Instant::now();
    assert_eq!(transcript.next().await.unwrap().unwrap().seq, 3);
    assert_eq!(started.elapsed(), secs(31));

    node.fake.fail_follows(&name, ErrorKind::Other);
    assert!(futures::poll!(transcript.next()).is_pending());
    node.finish(&name, Some(&[event(2, "thought"), event(3, "thought"), event(4, "thought")])).await;
    let (rest, error) = read_all(transcript).await;
    assert_eq!(rest, [4]);
    assert!(error.is_none());
}

/// When the store is the only source for a poll, a successful empty read separates two outages.
#[tokio::test(start_paused = true)]
async fn an_empty_stored_only_poll_restarts_the_backoff() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.fake.fail_next(Method::FollowLogs, ErrorKind::Unsupported);
    node.fake.fail_next(Method::LogsSince, ErrorKind::Unsupported);
    node.store.logs.fail(OutputErrorKind::Unavailable, 5);
    let mut transcript = node.transcript("r1", 1).await.unwrap();
    assert!(tokio::time::timeout(secs(32), transcript.next()).await.is_err());

    node.store.logs.fail(OutputErrorKind::Unavailable, 5);
    node.write(&name, &[event(1, "thought")]);
    let page = node.fake.logs_since(&name, None, 1).await.unwrap();
    node.store.store.append_logs(&name, None, &page).await.unwrap();
    assert_eq!(transcript.next().await.unwrap().unwrap().seq, 1);
    assert_eq!(node.follows().len(), 1);
}

/// Scenario: Too many viewers: past the cap, a viewer asks the container for its new lines, also without an archiver.
#[tokio::test(start_paused = true)]
async fn past_the_cap_a_viewer_asks_the_container() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let mut viewers = Vec::new();
    for _ in 0..=MAX_FOLLOWS {
        let mut viewer = Viewer::new(node.transcript("r1", 1).await.unwrap());
        viewer.seen().await;
        viewers.push(viewer);
    }
    assert_eq!(node.follows().len(), MAX_FOLLOWS);
    node.write(&name, &[event(1, "thought")]);
    for viewer in &mut viewers[..MAX_FOLLOWS] {
        assert_eq!(viewer.seen().await, [1], "live");
    }
    assert!(viewers[MAX_FOLLOWS].seen().await.is_empty());
    node.test.advance_time_by(secs(2)).await;
    assert_eq!(viewers[MAX_FOLLOWS].seen().await, [1], "at the next interval");
    assert_eq!(node.follows().len(), MAX_FOLLOWS);
}

// ---- The route: a run's transcript over HTTP (`agent-transcript-route`) ----

/// The path of the run `key`'s transcript, its key as written.
fn path(key: &str) -> String {
    format!("/agent-runs/test.agent-run/{key}/transcript")
}

/// The answer of `router` to `GET path`, with a `Last-Event-ID` when given.
async fn get(router: &axum::Router, path: &str, last: Option<&str>) -> axum::response::Response {
    let mut request = axum::http::Request::get(path);
    if let Some(last) = last {
        request = request.header("last-event-id", last);
    }
    router.clone().oneshot(request.body(axum::body::Body::empty()).unwrap()).await.unwrap()
}

/// One frame of an event stream: its fields, a comment as `comment`.
#[derive(Debug, Default, PartialEq)]
struct Frame {
    id: Option<String>,
    event: Option<String>,
    data: Option<String>,
    comment: Option<String>,
}

/// The whole frames of `text`.
fn frames(text: &str) -> Vec<Frame> {
    let whole = text.rfind("\n\n").map_or("", |end| &text[..end]);
    let blocks = whole.split("\n\n").filter(|block| !block.is_empty());
    blocks
        .map(|block| {
            let mut frame = Frame::default();
            for field in block.lines() {
                let (name, value) = field.split_once(':').unwrap();
                let value = value.strip_prefix(' ').unwrap_or(value).to_owned();
                match name {
                    "" => frame.comment = Some(value),
                    "id" => frame.id = Some(value),
                    "event" => frame.event = Some(value),
                    "data" => frame.data = Some(value),
                    other => panic!("an unknown field {other}"),
                }
            }
            frame
        })
        .collect()
}

/// The `event` frame of `seq`, whose data is `text`.
fn sse_event(seq: u64, text: String) -> Frame {
    Frame { id: Some(seq.to_string()), event: Some("event".into()), data: Some(text), comment: None }
}

/// A frame `event` with `data` and no id.
fn named(event: &str, data: &str) -> Frame {
    Frame { event: Some(event.into()), data: Some(data.into()), ..Frame::default() }
}

/// The frames of a response that ends.
async fn read_body(response: axum::response::Response) -> Vec<Frame> {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    frames(std::str::from_utf8(&bytes).unwrap())
}

/// Checks a problem answer: its status, media type, problem type and instance.
async fn assert_problem(response: axum::response::Response, status: u16, kind: &str, instance: &str) {
    assert_eq!(response.status().as_u16(), status);
    assert_eq!(response.headers()["content-type"], "application/problem+json");
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let problem: cicada::api::Problem = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem.problem_type, format!("urn:cicada:problem:{kind}"));
    assert_eq!((problem.status, problem.instance.as_deref()), (status, Some(instance)));
}

/// A client that reads an event stream in a task of its own.
struct Listener {
    chunks: mpsc::UnboundedReceiver<String>,
    task: tokio::task::JoinHandle<()>,
    text: String,
    ended: bool,
}

impl Listener {
    fn new(response: axum::response::Response) -> Listener {
        let (sender, chunks) = mpsc::unbounded_channel();
        let mut body = response.into_body().into_data_stream();
        let task = tokio::spawn(async move {
            while let Some(chunk) = body.next().await {
                if sender.send(String::from_utf8(chunk.unwrap().to_vec()).unwrap()).is_err() {
                    return;
                }
            }
        });
        Listener { chunks, task, text: String::new(), ended: false }
    }

    /// The frames so far, after letting the other tasks run without moving time.
    async fn seen(&mut self) -> Vec<Frame> {
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
        loop {
            match self.chunks.try_recv() {
                Ok(chunk) => self.text.push_str(&chunk),
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    self.ended = true;
                    break;
                }
            }
        }
        frames(&self.text)
    }
}

/// Scenario: A late viewer. Every event with its `seq` as `id`, then `end`; from `from` when given.
#[tokio::test(start_paused = true)]
async fn the_route_gives_a_late_viewer_every_event_then_end() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let file = [event(1, "thought"), event(3, "thought"), event(4, "thought")];
    node.finish(&name, Some(&file)).await;
    let router = node.routes();

    let response = get(&router, &path("r1"), None).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    assert_eq!(response.headers()["cache-control"], "no-cache");
    assert_eq!(response.headers()["x-accel-buffering"], "no");
    let expected: Vec<Frame> =
        [1, 3, 4].into_iter().zip(file.clone()).map(|(seq, text)| sse_event(seq, text)).collect();
    let mut got = read_body(response).await;
    assert_eq!(got.pop(), Some(named("end", "{}")));
    assert_eq!(got, expected);

    let got = read_body(get(&router, &format!("{}?from=3", path("r1")), None).await).await;
    assert_eq!(got, [sse_event(3, file[1].clone()), sse_event(4, file[2].clone()), named("end", "{}")]);
}

/// Scenario: Resuming. `Last-Event-ID` wins over `from`, and the stream starts after it.
#[tokio::test(start_paused = true)]
async fn the_route_resumes_after_the_last_event_id() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let file: Vec<String> = (1..=10).map(|seq| event(seq, "thought")).collect();
    node.finish(&name, Some(&file)).await;
    let router = node.routes();
    let got = read_body(get(&router, &format!("{}?from=2", path("r1")), Some("7")).await).await;
    let ids: Vec<_> = got.iter().map(|frame| frame.id.as_deref()).collect();
    assert_eq!(ids, [Some("8"), Some("9"), Some("10"), None]);
    assert_eq!(got[0], sse_event(8, file[7].clone()));
}

/// Scenario: A running run. An event arrives on the open stream, a keep-alive comment follows 15 seconds without one,
/// and the run's end ends the response.
#[tokio::test(start_paused = true)]
async fn the_route_streams_a_running_runs_events() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    let router = node.routes();
    let mut listener = Listener::new(get(&router, &path("r1"), None).await);
    assert!(listener.seen().await.is_empty());
    node.write(&name, &[event(1, "thought"), event(2, "delta")]);
    assert_eq!(listener.seen().await, [sse_event(1, event(1, "thought")), sse_event(2, event(2, "delta"))]);

    node.test.advance_time_by(secs(15)).await;
    let keep_alive = Frame { comment: Some("keep-alive".into()), ..Frame::default() };
    assert_eq!(listener.seen().await.last(), Some(&keep_alive));
    assert!(!listener.ended);

    node.finish(&name, Some(&[event(1, "thought"), event(3, "thought")])).await;
    node.test.advance_time_by(secs(4)).await;
    let seen = listener.seen().await;
    assert_eq!(seen[seen.len() - 2..], [sse_event(3, event(3, "thought")), named("end", "{}")]);
    assert!(listener.ended);
}

/// Scenario: A reader error. `failed` with its message, no `end`, and the response ends.
#[tokio::test(start_paused = true)]
async fn the_route_ends_with_failed_on_a_reader_error() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.finish(&name, Some(&[event(1, "thought")])).await;
    node.store.files.fail(OutputErrorKind::Other, 1);
    let router = node.routes();
    let (log, _guard) = logging();
    let got = read_body(get(&router, &path("r1"), None).await).await;
    assert_eq!(got, [named("failed", r#"{"message":"the output store failed; see the node's log"}"#)]);
    assert!(!got[0].data.as_deref().unwrap().contains("transcripts-secret"), "{got:?}");
    let line = log.route_line();
    assert!(line.contains(" ERROR "), "{line}");
    assert!(line.contains(BUCKET), "{line}");
    assert!(line.contains(r#"runs="test.agent-run""#), "{line}");
    assert!(line.contains(&format!("run={}", FlowRun::<Run>::named("r1").address().unwrap())), "{line}");
}

/// The route ends with just one sanitized failure when the fallback log stays unavailable.
#[tokio::test(start_paused = true)]
async fn the_route_reports_the_fallback_log_failure_once() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.finish(&name, None).await;
    node.store.logs.fail(OutputErrorKind::Unavailable, 6);
    let router = node.routes();
    let mut got = read_body(get(&router, &path("r1"), None).await).await;
    got.retain(|frame| frame.comment.is_none());
    assert_eq!(got, [named("failed", r#"{"message":"the output store failed; see the node's log"}"#)]);
}

/// A transcript file over the cap: one `notice` without an id, before the stored log's events, and then `end`.
#[tokio::test(start_paused = true)]
async fn the_route_notices_a_transcript_file_over_the_cap() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let name = node.name("r1").await;
    node.write(&name, &[event(1, "thought"), event(2, "cut")]);
    node.finish(&name, Some(&["x".repeat(MAX_TRANSCRIPT_BYTES + 1)])).await;
    let router = node.routes();
    let message = "the run's transcript file is 33554433 bytes, more than the 33554432 a node reads: from here on the \
                   events come from the stored log, where a long event is cut";
    let notice = || named("notice", &json!({ "message": message }).to_string());
    let (first, second) = (sse_event(1, event(1, "thought")), sse_event(2, event(2, "cut")));
    let got = read_body(get(&router, &path("r1"), None).await).await;
    assert_eq!(got, [notice(), first, second, named("end", "{}")]);
    let got = read_body(get(&router, &path("r1"), Some("2")).await).await;
    assert_eq!(got, [notice(), named("end", "{}")], "also with no event left");
}

/// Scenario: A client that goes away. Its reader is dropped, and the viewer past the cap takes its follow place.
#[tokio::test(start_paused = true)]
async fn a_client_that_goes_away_frees_its_follow() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let router = node.routes();
    let mut listeners = Vec::new();
    for _ in 0..=MAX_FOLLOWS {
        let mut listener = Listener::new(get(&router, &path("r1"), None).await);
        listener.seen().await;
        listeners.push(listener);
    }
    assert_eq!(node.follows().len(), MAX_FOLLOWS);
    node.test.advance_time_by(secs(4)).await;
    assert_eq!(node.follows().len(), MAX_FOLLOWS, "the last one reads the store");

    let gone = listeners.remove(0);
    gone.task.abort();
    drop(gone);
    listeners[0].seen().await;
    node.test.advance_time_by(secs(4)).await;
    listeners[0].seen().await;
    assert_eq!(node.follows().len(), MAX_FOLLOWS + 1, "the place is free for another viewer");
}

/// Scenario: An absent run is a `404`, as on every route of an actor.
#[tokio::test(start_paused = true)]
async fn the_route_answers_404_for_an_absent_run() {
    let node = Node::new(false).await;
    let router = node.routes();
    let instance = format!("{}?from=2", path("nope"));
    assert_problem(get(&router, &instance, None).await, 404, "no-such-instance", &instance).await;
}

/// Scenario: The lookup fails. A closed store: `200` with one `failed` event.
#[tokio::test(start_paused = true)]
async fn the_route_answers_a_failed_lookup_with_one_failed_event() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let router = node.routes();
    node.test.store().close().await;
    let (log, _guard) = logging();
    let response = get(&router, &path("r1"), None).await;
    assert_eq!(response.status(), 200);
    let got = read_body(response).await;
    assert_eq!(got, [named("failed", r#"{"message":"the actors' store failed; see the node's log"}"#)]);
    let line = log.route_line();
    assert!(line.contains(" WARN ") && line.contains("Store is closed"), "{line}");
    assert!(line.contains(&format!("run={}", FlowRun::<Run>::named("r1").address().unwrap())), "{line}");
}

/// Scenario: Bad numbers. A `from` or `Last-Event-ID` that is not a whole number is a `400`.
#[tokio::test(start_paused = true)]
async fn the_route_answers_400_for_bad_numbers() {
    let node = Node::new(false).await;
    node.start("r1", "node-agent").await;
    let router = node.routes();
    for from in ["x", "-1", "1.5", ""] {
        let instance = format!("{}?from={from}", path("r1"));
        assert_problem(get(&router, &instance, None).await, 400, "bad-request", &instance).await;
    }
    for last in ["x", "-1", ""] {
        assert_problem(get(&router, &path("r1"), Some(last)).await, 400, "bad-request", &path("r1")).await;
    }
}

/// Scenario: A key that no actor has, or that does not decode, is a `400`, as on every route of an actor.
#[tokio::test(start_paused = true)]
async fn the_route_answers_400_for_a_refused_key() {
    let node = Node::new(false).await;
    let router = node.routes();
    for key in [".", "%2E", "%FF"] {
        assert_problem(get(&router, &path(key), None).await, 400, "bad-request", &path(key)).await;
    }
}

/// Scenario: An encoded key. A key with `/`, encoded once, finds the run, as on `/actors/{type}/{key}`.
#[tokio::test(start_paused = true)]
async fn the_route_finds_a_run_by_its_key_encoded_once() {
    let node = Node::new(false).await;
    node.start("team/r1", "node-agent").await;
    let name = node.name("team/r1").await;
    node.finish(&name, Some(&[event(1, "thought")])).await;
    let router = node.routes();
    let got = read_body(get(&router, &path("team%2Fr1"), None).await).await;
    assert_eq!(got, [sse_event(1, event(1, "thought")), named("end", "{}")]);
    let twice = path("team%252Fr1");
    assert_problem(get(&router, &twice, None).await, 404, "no-such-instance", &twice).await;
}

/// What the subscriber wrote.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    /// The route's one log line, found by its message: the runtime's own lines can carry the same error text.
    fn route_line(&self) -> String {
        let text = self.text();
        let lines: Vec<&str> = text.lines().filter(|line| line.contains("a run's transcript failed")).collect();
        assert_eq!(lines.len(), 1, "{text}");
        lines[0].to_owned()
    }
}

/// The log of this thread, which the route's stream runs on in a current-thread test.
fn logging() -> (Log, tracing::subscriber::DefaultGuard) {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    (log, tracing::subscriber::set_default(subscriber))
}
