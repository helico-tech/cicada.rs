//! The routes of an agent run (ADR 0149) on virtual time, with the fake runtime and the in-memory output store: its
//! files, its stop, and a transcript that goes on where the reader left it, on whatever node it reads. The transcript's
//! wire is in `transcript.rs`, and the tokens are in `crates/cicada/tests`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use cicada::runtime::ActorSystem;
use cicada_actors::{FlowMsg, FlowRun, FlowState, FlowStatus, JournalEntry, Permits, PermitsActor, PermitsState};
use cicada_agents::{
    AgentRun, AgentRunRoutes, AgentRuns, Author, Catalog, FolderSecrets, RunEnd, RunOutcome, RunRequest, Runs,
    ToolCall, ToolDef, ToolError, ToolProvider,
};
use cicada_containers::{
    ArchiveSettings, Call, ContainerError, ContainerRuntime, ContainerSettings, ContainerSpec, ContainerStatus,
    ContainerSummary, CopyFile, CopyLimits, CopyOut, ErrorKind, FakeRuntime, Label, LogCursor, LogFollow, LogLine,
    LogPage, LogStream, MemoryOutputStore, NetworkRemoval, NetworkSpec, OutputStore, Swept, VolumeSpec,
};
use cicada_test::TestActors;
use futures::StreamExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const PREFIX: &str = "agent-";
const AGENT_IMAGE: &str = "registry.example.com/agents/node:1";
const DOOR_IMAGE: &str = "registry.example.com/agents/door:1";

struct TestRuns;

impl Runs for TestRuns {
    const TYPE: &'static str = "test.agent-run";
    const CONTAINER_TYPE: &'static str = "test.agent-container";
}

/// The runs of another type, on the same node.
struct OtherRuns;

impl Runs for OtherRuns {
    const TYPE: &'static str = "other.agent-run";
    const CONTAINER_TYPE: &'static str = "other.agent-container";
}

type Run = AgentRun<TestRuns>;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// What the pull of an image does: how long it takes, and whether it fails then.
type Pulls = BTreeMap<&'static str, (Duration, bool)>;

/// The fake runtime, which pulls the images of `pulls` in its creates.
struct Pulling {
    fake: FakeRuntime,
    pulls: Pulls,
}

#[async_trait]
impl ContainerRuntime for Pulling {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        if let Some((time, fails)) = self.pulls.get(spec.image.as_str()) {
            tokio::time::sleep(*time).await;
            if *fails {
                return Err(ContainerError::new(ErrorKind::ImageNotFound, "no such image"));
            }
        }
        self.fake.create(spec).await
    }
    async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        self.fake.copy_in(name, files).await
    }
    async fn start(&self, name: &str) -> Result<(), ContainerError> {
        self.fake.start(name).await
    }
    async fn start_with_files(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        self.fake.start_with_files(name, files).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
    async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError> {
        self.fake.logs(name, tail_lines).await
    }
    async fn logs_since(&self, name: &str, from: Option<LogCursor>, max: u32) -> Result<LogPage, ContainerError> {
        self.fake.logs_since(name, from, max).await
    }
    async fn follow_logs(&self, name: &str, from: Option<LogCursor>) -> Result<LogFollow, ContainerError> {
        self.fake.follow_logs(name, from).await
    }
    async fn copy_out(&self, name: &str, path: &str, limits: CopyLimits) -> Result<CopyOut, ContainerError> {
        self.fake.copy_out(name, path, limits).await
    }
    async fn stop(&self, name: &str, grace: Duration) -> Result<(), ContainerError> {
        self.fake.stop(name, grace).await
    }
    async fn remove(&self, name: &str) -> Result<(), ContainerError> {
        self.fake.remove(name).await
    }
    async fn list(&self, label: &Label) -> Result<Vec<ContainerSummary>, ContainerError> {
        self.fake.list(label).await
    }
    async fn ensure_network(&self, spec: &NetworkSpec) -> Result<(), ContainerError> {
        self.fake.ensure_network(spec).await
    }
    async fn remove_network(&self, name: &str) -> Result<NetworkRemoval, ContainerError> {
        self.fake.remove_network(name).await
    }
    async fn ensure_volume(&self, spec: &VolumeSpec) -> Result<(), ContainerError> {
        self.fake.ensure_volume(spec).await
    }
    async fn sweep(&self, label: &Label) -> Result<Swept, ContainerError> {
        self.fake.sweep(label).await
    }
}

fn catalog() -> Arc<Catalog> {
    let limits = json!({"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 1u64 << 32, "outputBytes": 1 << 26});
    let config = json!({
        "images": {"node-agent": {"reference": AGENT_IMAGE}},
        "limits": {"default": limits, "max": limits},
        "egress": {"open": {"hosts": [{"host": "docs.rs"}]}},
        "door": {"image": {"reference": DOOR_IMAGE}, "egressNetwork": "agents-egress"},
    });
    Arc::new(Catalog::new(serde_json::from_value(config).unwrap()).unwrap())
}

/// A node that runs by itself, hosts the runs and archives their logs.
struct Node {
    test: TestActors,
    fake: FakeRuntime,
    store: MemoryOutputStore,
    routes: Router,
}

/// The answer to a request: its status, its headers and its body.
type Answer = (StatusCode, HeaderMap, Vec<u8>);

async fn ask(routes: &Router, method: Method, path: &str) -> Answer {
    let request = Request::builder().method(method).uri(path).body(Body::empty()).unwrap();
    let answer = routes.clone().oneshot(request).await.unwrap();
    let (parts, body) = answer.into_parts();
    (parts.status, parts.headers, to_bytes(body, usize::MAX).await.unwrap().to_vec())
}

/// The answer to `GET path`, a `200` with JSON.
async fn read(routes: &Router, path: &str) -> Value {
    let (status, _, body) = ask(routes, Method::GET, path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap()
}

/// Asks for `method path` and checks the problem; gives its detail.
async fn refused(routes: &Router, method: Method, path: &str, status: StatusCode, kind: &str) -> String {
    let (got, _, body) = ask(routes, method.clone(), path).await;
    let problem: Value = serde_json::from_slice(&body).unwrap_or_else(|_| panic!("{method} {path}: {got}"));
    assert_eq!(got, status, "{method} {path}: {problem}");
    assert_eq!(problem["type"], format!("urn:cicada:problem:{kind}"), "{method} {path}");
    assert_eq!(problem["instance"], path);
    problem["detail"].as_str().unwrap().to_owned()
}

fn path(key: &str, route: &str) -> String {
    format!("/agent-runs/test.agent-run/{key}/{route}")
}

fn content(key: &str, file: &str) -> String {
    path(key, &format!("files/content?path={file}"))
}

/// Every route of the run `key`.
fn every_route(key: &str) -> [(Method, String); 4] {
    [
        (Method::GET, path(key, "transcript")),
        (Method::GET, path(key, "files")),
        (Method::GET, content(key, "report.json")),
        (Method::POST, path(key, "stop")),
    ]
}

fn runs<R: Runs>(runtime: Arc<dyn ContainerRuntime>, store: &MemoryOutputStore) -> AgentRuns<R> {
    AgentRuns::new(catalog(), runtime, ContainerSettings::new(PREFIX).unwrap(), Arc::new(store.clone()))
}

impl Node {
    async fn start(pulls: Pulls) -> Self {
        Self::start_with(pulls, |runs| runs).await
    }

    async fn start_with(pulls: Pulls, with: impl FnOnce(AgentRuns<TestRuns>) -> AgentRuns<TestRuns>) -> Self {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let mut runs = with(runs::<TestRuns>(Arc::new(Pulling { fake: fake.clone(), pulls }), &store));
        let archiver = runs.archiver(ArchiveSettings::new()).unwrap();
        tokio::spawn(archiver.run(std::future::pending()));
        let (flow, containers, door) = (runs.flow(), runs.containers(), runs.door());
        let test = TestActors::builder()
            .with(move |node| node.host(flow).host(containers).host(door).host(PermitsActor))
            .build()
            .await
            .unwrap();
        let routes = runs.routes(test.system().clone()).into();
        test.system().start().await.unwrap();
        Node { test, fake, store, routes }
    }

    /// Creates the run `key`, whose spec has `extra` too, and starts it.
    async fn run(&self, key: &str, extra: Value) {
        self.create(key, extra).await;
        self.test.send(&FlowRun::<Run>::named(key), FlowMsg::Continue).await;
    }

    async fn create(&self, key: &str, extra: Value) {
        self.test.create(&FlowRun::<Run>::named(key), &Self::initial(extra)).await;
    }

    fn initial(extra: Value) -> FlowState<RunRequest, RunEnd> {
        let mut spec = json!({"harness": {"kind": "command", "argv": ["make"]}, "image": "node-agent",
            "prompt": "Run the tests"});
        spec.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("ann", ["a"]));
        FlowRun::<Run>::initial(request)
    }

    async fn state(&self, key: &str) -> FlowState<RunRequest, RunEnd> {
        self.test.state(&FlowRun::<Run>::named(key)).await
    }

    /// The name of the container of the run `key`, once it runs.
    async fn running(&self, key: &str) -> String {
        loop {
            if let Some(setup) = self.state(key).await.result::<Value>("setup") {
                let name = format!("{PREFIX}{}", setup.unwrap()["container"].as_str().unwrap());
                if self.fake.inspect(&name).await.unwrap() == ContainerStatus::Running {
                    return name;
                }
            }
            tokio::time::sleep(secs(1)).await;
        }
    }

    /// The end of the run `key`, once it has one.
    async fn end(&self, key: &str) -> RunEnd {
        for _ in 0..600 {
            let state = self.state(key).await;
            if state.status == FlowStatus::Done {
                return state.output.unwrap();
            }
            tokio::time::sleep(secs(1)).await;
        }
        panic!("{key} did not end: {:?}", self.state(key).await);
    }

    async fn stop(&self, key: &str) {
        let (status, _, body) = ask(&self.routes, Method::POST, &path(key, "stop")).await;
        assert_eq!((status, body.len()), (StatusCode::NO_CONTENT, 0), "{}", String::from_utf8_lossy(&body));
    }

    /// The routes on a node that hosts none of the runs, with their output store in `outputs`.
    fn elsewhere(&self, outputs: bool) -> Router {
        let system = ActorSystem::builder(self.test.store().clone()).build();
        let settings = ContainerSettings::new(PREFIX).unwrap();
        let store = outputs.then(|| Arc::new(self.store.clone()) as Arc<dyn OutputStore>);
        AgentRunRoutes::new().runs_elsewhere::<TestRuns>(&settings, store).build(system).into()
    }

    /// Writes the events `seqs` in the log of the container `name`.
    fn write(&self, name: &str, seqs: std::ops::RangeInclusive<u64>) {
        for seq in seqs {
            let time = cicada::time::from_micros(1_765_533_600_000_000);
            self.fake.push_log(name, LogLine::new(time, LogStream::Out, event(seq)));
        }
    }
}

fn event(seq: u64) -> String {
    json!({"seq": seq, "time": "2026-12-12T10:00:00.000Z", "kind": "thought", "text": "hm"}).to_string()
}

// ---- The files ----

#[tokio::test(start_paused = true)]
async fn the_files_of_a_run_are_listed_and_read_below_out() {
    let node = Node::start(Pulls::new()).await;
    node.run("team/r1", json!({})).await;
    let name = node.running("team/r1").await;
    let list = path("team%2Fr1", "files");
    let away = node.elsewhere(true);
    for routes in [&node.routes, &away] {
        assert_eq!(read(routes, &list).await, json!({"items": [], "complete": false}));
        let file = content("team%2Fr1", "report.json");
        let why = refused(routes, Method::GET, &file, StatusCode::NOT_FOUND, "no-such-file").await;
        assert!(why.ends_with(": the files of a run are stored when its agent ends"), "{why}");
    }

    node.fake.put_file(&name, CopyFile::new("/out/report.json", r#"{"ok":true}"#));
    node.fake.put_file(&name, CopyFile::new("/out/changes/a b.html", "<p>"));
    node.fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
    node.end("team/r1").await;
    let stored: Vec<String> = node.store.files(&name).await.unwrap().into_iter().map(|file| file.path).collect();
    assert!(stored.contains(&"/cicada/run.json".to_owned()), "the record is beside /out: {stored:?}");
    let files = json!([{"path": "changes/a b.html", "size": 3}, {"path": "report.json", "size": 11}]);
    for routes in [&node.routes, &away] {
        assert_eq!(read(routes, &list).await, json!({"items": files, "complete": true}));
        let file = async |file: &str| ask(routes, Method::GET, &content("team%2Fr1", file)).await;
        let (status, headers, body) = file("report.json").await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, br#"{"ok":true}"#.as_slice()));
        assert_eq!(headers["content-type"], "text/plain; charset=utf-8");
        assert_eq!(headers["content-length"], "11");
        assert_eq!(
            headers["content-disposition"],
            "attachment; filename=\"report.json\"; filename*=UTF-8''report.json"
        );
        let (status, headers, _) = file("./changes//a%20b.html").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers["content-type"], "application/octet-stream");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        let none = content("team%2Fr1", "none.json");
        refused(routes, Method::GET, &none, StatusCode::NOT_FOUND, "no-such-file").await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_path_that_leaves_the_folder_of_the_run_is_refused() {
    let node = Node::start(Pulls::new()).await;
    node.run("r1", json!({})).await;
    let name = node.running("r1").await;
    node.fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
    node.end("r1").await;
    for file in [
        "..",
        "../cicada/run.json",
        "..%2Fcicada%2Frun.json",
        "changes/../../cicada/run.json",
        "changes/..",
        "/cicada/run.json",
        "%2Fcicada/run.json",
        "/out/report.json",
        "//report.json",
        "",
        ".",
        "./",
        "a%00b",
        "a%0Ab",
    ] {
        refused(&node.routes, Method::GET, &content("r1", file), StatusCode::BAD_REQUEST, "bad-request").await;
    }
    let why =
        refused(&node.routes, Method::GET, &content("r1", "/out/a"), StatusCode::BAD_REQUEST, "bad-request").await;
    assert_eq!(why, r#"path: "/out/a" is absolute; give the path below /out, such as report.json"#);
    let without = path("r1", "files/content");
    refused(&node.routes, Method::GET, &without, StatusCode::BAD_REQUEST, "bad-request").await;
}

// ---- The stop ----

/// The outcome of a run that is stopped `after` its start, while `pulls` go on.
async fn stopped_after(after: Duration, pulls: Pulls, extra: Value) -> RunEnd {
    let node = Node::start(pulls).await;
    node.run("r1", extra).await;
    tokio::time::sleep(after).await;
    node.stop("r1").await;
    let end = node.end("r1").await;
    let left = node.fake.list(&Label::new(cicada_containers::PREFIX_LABEL, PREFIX)).await.unwrap();
    assert!(left.is_empty(), "the container is gone: {left:?}");
    end
}

#[tokio::test(start_paused = true)]
async fn a_stop_while_the_agent_works_ends_the_run_stopped() {
    let end = stopped_after(secs(60), Pulls::new(), json!({})).await;
    assert_eq!(end.outcome, RunOutcome::Stopped);
    assert!(end.outputs.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_stop_while_the_image_of_the_agent_is_pulled_ends_the_run_stopped() {
    // Without its image there never was an agent to stop.
    for (fails, outcome) in [(false, RunOutcome::Stopped), (true, RunOutcome::NotStarted)] {
        let pulls = Pulls::from([(AGENT_IMAGE, (secs(120), fails))]);
        let end = stopped_after(secs(30), pulls, json!({})).await;
        assert_eq!(end.outcome, outcome, "{end:?}");
    }
}

/// Scenario: A stop, and a cancel, while the image of the agent is pulled. The agent never starts and leaves no
/// container and no network; a stopped run has its end, and a transcript in which nothing is missing.
#[tokio::test(start_paused = true)]
async fn a_stop_or_a_cancel_in_the_pull_of_the_agent_starts_no_agent() {
    for cancel in [false, true] {
        let node = Node::start(Pulls::from([(AGENT_IMAGE, (secs(120), false))])).await;
        node.run("r1", json!({})).await;
        tokio::time::sleep(secs(30)).await;
        if cancel {
            node.test.send(&FlowRun::<Run>::named("r1"), FlowMsg::Cancel).await;
        } else {
            node.stop("r1").await;
        }
        tokio::time::sleep(secs(120)).await;
        let state = node.state("r1").await;
        assert_eq!(state.status, if cancel { FlowStatus::Cancelled } else { FlowStatus::Done });
        let started = |call: &Call| matches!(call, Call::Start(_) | Call::StartWithFiles { .. });
        assert!(!node.fake.calls().iter().any(started), "cancel: {cancel}");
        let networks = node.fake.calls().into_iter().filter_map(|call| match call {
            Call::EnsureNetwork(network) => Some(network.name),
            _ => None,
        });
        for network in networks.collect::<Vec<_>>() {
            assert_eq!(node.fake.inspect_network(&network).await.unwrap(), None, "{network}, cancel: {cancel}");
        }
        let left = node.fake.list(&Label::new(cicada_containers::PREFIX_LABEL, PREFIX)).await.unwrap();
        assert!(left.is_empty(), "{left:?}, cancel: {cancel}");
        if !cancel {
            let end = state.output.unwrap();
            assert_eq!((end.outcome, end.reason), (RunOutcome::Stopped, None));
            let (_, _, body) = ask(&node.routes, Method::GET, &path("r1", "transcript")).await;
            assert_eq!(body, b"event: end\ndata: {}\n\n");
            assert_eq!(read(&node.routes, &path("r1", "files")).await, json!({"items": [], "complete": true}));
        }
    }
}

/// The run waits for the end of its door at most 2 minutes, however long the pull still takes, and a pull that fails
/// meanwhile does not take the place of the stop.
#[tokio::test(start_paused = true)]
async fn a_stop_while_the_image_of_the_door_is_pulled_ends_the_run_stopped() {
    for (time, fails) in [(60, false), (60, true), (600, false)] {
        let pulls = Pulls::from([(DOOR_IMAGE, (secs(time), fails))]);
        let end = stopped_after(secs(30), pulls, json!({"egress": "open"})).await;
        assert_eq!((end.outcome, end.reason), (RunOutcome::Stopped, None), "{time} {fails}: {end:?}");
        assert!(end.door_outputs.is_some());
    }
    let both = Pulls::from([(DOOR_IMAGE, (secs(90), false)), (AGENT_IMAGE, (secs(60), false))]);
    let end = stopped_after(secs(30), both, json!({"egress": "open"})).await;
    assert_eq!(end.outcome, RunOutcome::Stopped);
}

#[tokio::test(start_paused = true)]
async fn a_stop_of_a_run_that_has_ended_changes_nothing() {
    let node = Node::start(Pulls::new()).await;
    for (key, code) in [("r1", 0), ("r2", 3)] {
        node.run(key, json!({})).await;
        let name = node.running(key).await;
        node.fake.exit_with(&name, ContainerStatus::Exited { code });
        node.end(key).await;
        let before = node.state(key).await;
        node.stop(key).await;
        tokio::time::sleep(secs(60)).await;
        assert_eq!(serde_json::to_value(node.state(key).await).unwrap(), serde_json::to_value(before).unwrap());
    }
    // Neither does one of a run that is cancelled.
    node.run("r3", json!({})).await;
    node.running("r3").await;
    node.test.send(&FlowRun::<Run>::named("r3"), FlowMsg::Cancel).await;
    node.stop("r3").await;
    tokio::time::sleep(secs(60)).await;
    node.stop("r3").await;
    assert_eq!(node.state("r3").await.status, FlowStatus::Cancelled);
}

/// A stop needs no setup during or after cancellation, but a file listing still needs the container name.
#[tokio::test(start_paused = true)]
async fn a_stop_of_a_cancelling_or_ended_run_does_not_read_a_bad_setup() {
    let node = Node::start(Pulls::new()).await;
    for (key, status) in [("r1", FlowStatus::Cancelling), ("r2", FlowStatus::Cancelled)] {
        let mut state = Node::initial(json!({}));
        state.status = status;
        state.journal.push(JournalEntry::Step { id: "setup".into(), result: json!({"container": 1}), at: None });
        node.test.create(&FlowRun::<Run>::named(key), &state).await;
        node.stop(key).await;
        assert_eq!(ask(&node.routes, Method::GET, &path(key, "files")).await.0, StatusCode::INTERNAL_SERVER_ERROR);
    }
}

/// A run that waits for its permit has no container yet. Once it has one, the stop works.
#[tokio::test(start_paused = true)]
async fn a_stop_before_the_container_is_asked_for_is_a_conflict() {
    let pool = Permits::named("agents");
    let node = Node::start_with(Pulls::new(), |runs| runs.with_permits(Permits::named("agents"))).await;
    node.test.create(&pool, &PermitsState::new(1, 10).unwrap()).await;
    node.create("r0", json!({})).await;
    let not_started = |key: &'static str| {
        let routes = node.routes.clone();
        async move {
            refused(&routes, Method::POST, &path(key, "stop"), StatusCode::CONFLICT, "agent-run-not-started").await
        }
    };
    assert!(not_started("r0").await.ends_with("cancel the run with POST /flows/test.agent-run/r0/cancel"));

    node.run("r1", json!({})).await;
    node.running("r1").await;
    node.run("r2", json!({})).await;
    tokio::time::sleep(secs(30)).await;
    not_started("r2").await;
    node.stop("r1").await;
    node.running("r2").await;
    node.stop("r2").await;
    for key in ["r1", "r2"] {
        assert_eq!(node.end(key).await.outcome, RunOutcome::Stopped);
    }
}

// ---- The transcript ----

/// A reader of a transcript that is cut off and connects again.
struct Reader {
    seqs: Vec<u64>,
    ended: bool,
}

impl Reader {
    /// Reads from `routes` after the last event, until `until` is read, the transcript ends or `wait` is over; then the
    /// connection is cut.
    async fn read(&mut self, routes: &Router, until: u64, wait: Duration) {
        let mut request = Request::get(path("r1", "transcript"));
        if let Some(last) = self.seqs.last() {
            request = request.header("last-event-id", last.to_string());
        }
        let answer = routes.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        let mut frames = answer.into_body().into_data_stream();
        let _ = tokio::time::timeout(wait, async {
            while self.seqs.last() != Some(&until)
                && let Some(frame) = frames.next().await
            {
                let frame = String::from_utf8(frame.unwrap().to_vec()).unwrap();
                match frame.lines().find_map(|line| line.strip_prefix("id: ")) {
                    Some(id) => self.seqs.push(id.parse().unwrap()),
                    None if frame.starts_with(':') => {}
                    None => {
                        assert_eq!(frame, "event: end\ndata: {}\n\n");
                        self.ended = true;
                        return;
                    }
                }
            }
        })
        .await;
    }
}

/// A reader goes from the node that follows the container to one that reads the stored log, back, and to the stored log
/// after the end, also when it was cut off in the middle.
#[tokio::test(start_paused = true)]
async fn a_reader_that_connects_again_gets_each_event_once_wherever_it_reads() {
    let node = Node::start(Pulls::new()).await;
    node.run("r1", json!({})).await;
    let name = node.running("r1").await;
    let away = node.elsewhere(true);
    let mut reader = Reader { seqs: Vec::new(), ended: false };

    node.write(&name, 1..=10);
    reader.read(&node.routes, 7, secs(1)).await; // live, before the archiver's round
    assert_eq!(reader.seqs, (1..=7).collect::<Vec<_>>());
    reader.read(&away, 10, secs(5)).await; // the stored log takes over from the container's
    node.write(&name, 11..=20);
    reader.read(&away, 15, secs(5)).await;
    assert_eq!(reader.seqs.last(), Some(&15), "within two intervals of 2 seconds");
    node.write(&name, 21..=30);
    reader.read(&node.routes, 28, secs(1)).await; // and back
    assert_eq!(reader.seqs.last(), Some(&28));
    node.write(&name, 31..=40);
    node.fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
    node.end("r1").await;
    reader.read(&away, 35, secs(5)).await;
    reader.read(&node.routes, u64::MAX, secs(5)).await;
    assert_eq!(reader.seqs, (1..=40).collect::<Vec<_>>());
    assert!(reader.ended);
}

/// An agent that never started did nothing that the transcript could miss, also once its outputs are gone.
#[tokio::test(start_paused = true)]
async fn the_transcript_of_a_run_without_its_image_ends_empty() {
    let node = Node::start(Pulls::from([(AGENT_IMAGE, (secs(1), true))])).await;
    node.run("r1", json!({})).await;
    let end = node.end("r1").await;
    assert_eq!(end.outcome, RunOutcome::NotStarted);
    node.store.remove(&end.outputs.unwrap()).await.unwrap();
    let (status, _, body) = ask(&node.routes, Method::GET, &path("r1", "transcript")).await;
    assert_eq!((status, body.as_slice()), (StatusCode::OK, b"event: end\ndata: {}\n\n".as_slice()));
}

/// The node's runtime is asked for a container only when its type is hosted here, as only then it is on this machine.
#[tokio::test(start_paused = true)]
async fn a_node_that_does_not_host_the_containers_asks_no_runtime() {
    let node = Node::start(Pulls::new()).await;
    node.run("r1", json!({})).await;
    let name = node.running("r1").await;
    node.write(&name, 1..=3);
    let idle = FakeRuntime::new();
    let web = ActorSystem::builder(node.test.store().clone()).build();
    let routes: Router = runs::<TestRuns>(Arc::new(idle.clone()), &node.store).routes(web).into();
    let mut reader = Reader { seqs: Vec::new(), ended: false };
    reader.read(&routes, 3, secs(5)).await;
    assert_eq!(reader.seqs, [1, 2, 3]);
    read(&routes, &path("r1", "files")).await;
    assert!(idle.calls().is_empty(), "{:?}", idle.calls());
}

#[tokio::test(start_paused = true)]
async fn the_stop_of_the_node_ends_an_open_transcript() {
    let node = Node::start(Pulls::new()).await;
    node.run("r1", json!({})).await;
    let name = node.running("r1").await;
    node.write(&name, 1..=1);
    let mut reader = Reader { seqs: Vec::new(), ended: false };
    let started = tokio::time::Instant::now();
    let stop = async {
        tokio::time::sleep(secs(3)).await;
        node.test.system().stop().await;
    };
    tokio::join!(reader.read(&node.routes, u64::MAX, secs(600)), stop);
    assert!(started.elapsed() < secs(60) && !reader.ended, "it is not the end of the transcript");
    assert_eq!(reader.seqs, [1]);
}

// ---- What they share ----

#[tokio::test(start_paused = true)]
async fn every_route_answers_404_for_a_run_or_a_type_that_is_not_there() {
    let node = Node::start(Pulls::new()).await;
    for (method, path) in every_route("nope") {
        refused(&node.routes, method.clone(), &path, StatusCode::NOT_FOUND, "no-such-instance").await;
        for other in ["test.agent-container", "other.agent-run"] {
            let path = path.replace("test.agent-run", other);
            refused(&node.routes, method.clone(), &path, StatusCode::NOT_FOUND, "no-such-type").await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_node_without_the_output_store_says_so_and_still_stops_a_run() {
    let node = Node::start(Pulls::new()).await;
    node.run("r1", json!({})).await;
    node.running("r1").await;
    let bare = node.elsewhere(false);
    for (method, path) in every_route("r1") {
        if method == Method::GET {
            let status = StatusCode::SERVICE_UNAVAILABLE;
            let why = refused(&bare, method, &path, status, "output-store-unavailable").await;
            assert!(why.contains("give it the one that their runner writes to"), "{why}");
        } else {
            assert_eq!(ask(&bare, method, &path).await.0, StatusCode::NO_CONTENT);
        }
    }
    assert_eq!(node.end("r1").await.outcome, RunOutcome::Stopped);
}

struct NoTools;

#[async_trait]
impl ToolProvider for NoTools {
    fn tools(&self) -> Vec<ToolDef> {
        Vec::new()
    }

    async fn call(&self, _: ToolCall) -> Result<Value, ToolError> {
        Ok(Value::Null)
    }
}

/// One node serves two run types, and the tools of one of them on its own path.
#[tokio::test(start_paused = true)]
async fn two_run_types_and_the_tools_of_one_share_a_node() {
    let store = MemoryOutputStore::new();
    let system = ActorSystem::builder(cicada::Store::memory()).build();
    let fake: Arc<dyn ContainerRuntime> = Arc::new(FakeRuntime::new());
    let secrets = tempfile::tempdir().unwrap();
    let test = runs::<TestRuns>(Arc::clone(&fake), &store).with_secrets(Arc::new(FolderSecrets::new(secrets.path())));
    let other = runs::<OtherRuns>(fake, &store);
    let tools = test.tools_router(Arc::new(NoTools), "app-tools");
    let routes = Router::from(AgentRunRoutes::new().runs(&test).runs(&other).build(system)).merge(tools);
    for (method, path) in every_route("r1") {
        refused(&routes, method.clone(), &path, StatusCode::NOT_FOUND, "no-such-instance").await;
        let path = path.replace("test.agent-run", "other.agent-run");
        refused(&routes, method, &path, StatusCode::NOT_FOUND, "no-such-instance").await;
    }
    assert_eq!(ask(&routes, Method::POST, &path("r1", "mcp")).await.0, StatusCode::SERVICE_UNAVAILABLE, "no secret");
}
