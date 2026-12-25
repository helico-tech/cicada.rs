//! The container actor when a call of its runtime or its store never returns, on virtual time: each poll is cut off at
//! the job's turn limit until its attempts are used up, and no phase leaves the job without a next step.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use cicada::prelude::*;
use cicada_containers::{
    Container, ContainerActor, ContainerEnd, ContainerEnded, ContainerError, ContainerJob, ContainerMsg,
    ContainerRuntime, ContainerSettings, ContainerSpec, ContainerState, ContainerStatus, ContainerSummary, CopyFile,
    CopyLimits, CopyOut, ErrorKind, FailureKind, FakeRuntime, Goal, Label, LogCursor, LogEnd, LogPage,
    MemoryOutputStore, Method, NetworkRemoval, NetworkSpec, Outcome, OutputError, OutputStore, Outputs, Phase,
    StoredFile, StoredLine, Swept, VolumeSpec,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};

const NAME: &str = "app-j1";
const SECOND: Duration = Duration::from_secs(1);
/// Longer than the seven attempts of a poll whose every turn is cut off after 60 s.
const ALL_ATTEMPTS: Duration = Duration::from_secs(10 * 60);

/// The call that hangs, how many of its calls do, and how often it was made.
#[derive(Clone, Default)]
struct Hang(Arc<Mutex<Option<&'static str>>>, Arc<AtomicUsize>, Arc<AtomicUsize>);

impl Hang {
    /// Makes the next `times` calls of `call` hang for ever; `store` stands for every call of the store.
    fn set(&self, call: &'static str, times: usize) {
        *self.0.lock().unwrap() = Some(call);
        self.1.store(times, Ordering::SeqCst);
        self.2.store(0, Ordering::SeqCst);
    }

    /// How often the call was made since it was set.
    fn calls(&self) -> usize {
        self.2.load(Ordering::SeqCst)
    }

    /// Never returns when `call` hangs now.
    async fn at(&self, call: &str) {
        if *self.0.lock().unwrap() != Some(call) {
            return;
        }
        if self.2.fetch_add(1, Ordering::SeqCst) < self.1.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    }
}

/// The fake, whose calls can hang.
struct Runtime {
    fake: FakeRuntime,
    hang: Hang,
}

#[async_trait]
impl ContainerRuntime for Runtime {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.hang.at("create").await;
        self.fake.create(spec).await
    }
    async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        self.fake.copy_in(name, files).await
    }
    async fn start(&self, name: &str) -> Result<(), ContainerError> {
        self.hang.at("start").await;
        self.fake.start(name).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.hang.at("inspect").await;
        self.fake.inspect(name).await
    }
    async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError> {
        self.hang.at("logs").await;
        self.fake.logs(name, tail_lines).await
    }
    async fn logs_since(
        &self,
        name: &str,
        cursor: Option<LogCursor>,
        max_lines: u32,
    ) -> Result<LogPage, ContainerError> {
        self.fake.logs_since(name, cursor, max_lines).await
    }
    async fn copy_out(&self, name: &str, path: &str, limits: CopyLimits) -> Result<CopyOut, ContainerError> {
        self.hang.at("copy_out").await;
        self.fake.copy_out(name, path, limits).await
    }
    async fn stop(&self, name: &str, grace: Duration) -> Result<(), ContainerError> {
        self.hang.at("stop").await;
        self.fake.stop(name, grace).await
    }
    async fn remove(&self, name: &str) -> Result<(), ContainerError> {
        self.hang.at("remove").await;
        self.fake.remove(name).await
    }
    async fn list(&self, label: &Label) -> Result<Vec<ContainerSummary>, ContainerError> {
        self.hang.at("list").await;
        self.fake.list(label).await
    }
    async fn ensure_network(&self, spec: &NetworkSpec) -> Result<(), ContainerError> {
        self.hang.at("ensure_network").await;
        self.fake.ensure_network(spec).await
    }
    async fn remove_network(&self, name: &str) -> Result<NetworkRemoval, ContainerError> {
        self.hang.at("remove_network").await;
        self.fake.remove_network(name).await
    }
    async fn ensure_volume(&self, spec: &VolumeSpec) -> Result<(), ContainerError> {
        self.fake.ensure_volume(spec).await
    }
    async fn sweep(&self, label: &Label) -> Result<Swept, ContainerError> {
        self.fake.sweep(label).await
    }
}

/// The memory store, whose calls can all hang.
struct Store {
    memory: MemoryOutputStore,
    hang: Hang,
}

#[async_trait]
impl OutputStore for Store {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        self.hang.at("store").await;
        tokio::time::sleep(Duration::from_millis(100)).await; // as a store over the network
        self.memory.log_end(container).await
    }
    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        self.hang.at("store").await;
        self.memory.append_logs(container, after, page).await
    }
    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.hang.at("store").await;
        self.memory.read_logs(container, from, limit).await
    }
    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        self.hang.at("store").await;
        self.memory.put_file(container, file).await
    }
    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.hang.at("store").await;
        self.memory.files(container).await
    }
    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.hang.at("store").await;
        self.memory.read_file(container, path).await
    }
    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.hang.at("store").await;
        self.memory.remove(container).await
    }
}

/// The request of a test container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Run {}

/// The test job: turns of 60 s, outputs at `/work/out` and the network `net-j1`.
struct Job;

impl ContainerJob for Job {
    const TYPE: &'static str = "test.cut-off";
    const MAX_TURN: Option<Duration> = Some(Duration::from_secs(60));
    type Request = Run;

    fn spec(&self, name: &str, _: &Run) -> Result<ContainerSpec, String> {
        Ok(ContainerSpec::new(name, "alpine:3"))
    }

    fn outputs(&self, _: &Run) -> Option<Outputs> {
        Some(Outputs::new("/work/out"))
    }

    fn networks(&self, _: &Run) -> Vec<NetworkSpec> {
        vec![NetworkSpec::new("net-j1")]
    }
}

/// The target of the ends.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Watcher;

impl ActorRef for Watcher {
    const TYPE: &'static str = "test.watcher";
    type Message = WatcherMsg;
}

/// The messages of the target.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum WatcherMsg {
    /// A container's end.
    Ended(ContainerEnded),
}

/// The ends the target got.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct Ends {
    /// The ends.
    ends: Vec<ContainerEnded>,
}

struct WatcherActor;

impl Actor for WatcherActor {
    type Ref = Watcher;
    type State = Ends;

    async fn handle(&self, turn: &mut Turn<Self>, message: WatcherMsg) -> HandlerResult {
        let WatcherMsg::Ended(ended) = message;
        turn.state_mut().ends.push(ended);
        Ok(())
    }
}

type State = ContainerState<Run>;

/// A node with the test job, the target and the container `j1`.
struct Bench {
    test: TestActors,
    fake: FakeRuntime,
    memory: MemoryOutputStore,
    hang: Hang,
    job: Container<Job>,
}

impl Bench {
    /// The container `j1`, not started, on a node with the default settings, which remove a container at its end; with
    /// a store that keeps outputs for an hour when `stored`.
    async fn new(stored: bool, state: State) -> Self {
        let (fake, memory, hang) = (FakeRuntime::new(), MemoryOutputStore::new(), Hang::default());
        let runtime = Arc::new(Runtime { fake: fake.clone(), hang: hang.clone() });
        let store = Arc::new(Store { memory: memory.clone(), hang: hang.clone() });
        let mut settings = ContainerSettings::new("app-").unwrap();
        settings.output_retention = Some(3600 * SECOND);
        let test = TestActors::builder()
            .with(move |node| {
                let actor = ContainerActor::new(Job, runtime, settings);
                node.host(if stored { actor.with_store(store) } else { actor }).host(WatcherActor)
            })
            .build()
            .await
            .unwrap();
        test.create(&Watcher, &Ends::default()).await;
        let job = Container::<Job>::named("j1");
        test.create(&job, &state).await;
        Self { test, fake, memory, hang, job }
    }

    /// The container `j1`, exited and about to be collected, with a store in which an archiver cut its log.
    async fn collecting_a_cut_log() -> Self {
        let bench = Self::running(true).await;
        bench.fake.set_logs(NAME, "one\ntwo");
        let mut page = bench.fake.logs_since(NAME, None, 1).await.unwrap();
        page.cut = true;
        bench.memory.append_logs(NAME, None, &page).await.unwrap();
        bench.fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
        tokio::time::sleep(2 * SECOND).await;
        assert_eq!(bench.test.system().run_due_turns(1).await.unwrap(), 1, "the poll that sees the exit");
        assert_eq!(bench.state().await.phase, Phase::Collecting);
        bench
    }

    /// The container `j1`, running.
    async fn running(stored: bool) -> Self {
        let bench = Self::new(stored, ContainerState::new(Run {})).await;
        bench.send(start()).await;
        bench.test.run_until_idle().await;
        assert_eq!(bench.state().await.phase, Phase::Started);
        bench
    }

    async fn send(&self, message: ContainerMsg) {
        self.test.send(&self.job, message).await;
    }

    async fn state(&self) -> State {
        self.test.state(&self.job).await
    }

    async fn ends(&self) -> Vec<ContainerEnded> {
        self.test.state::<_, Ends>(&Watcher).await.ends
    }

    /// The end, after checking that it was sent once and that no message failed for good.
    async fn end(&self) -> ContainerEnd {
        let mut ends = self.ends().await;
        assert_eq!(ends.len(), 1, "one end: {ends:?}");
        assert!(self.test.failures().await.is_empty(), "no message fails for good");
        ends.remove(0).end
    }

    /// Checks that the end is `failed` as `runtimeErrors`, with a reason that names `step` and the limit.
    async fn assert_cut_off(&self, step: &str) {
        let end = self.end().await;
        assert_eq!((end.outcome, end.kind, end.code), (Outcome::Failed, Some(FailureKind::RuntimeErrors), None));
        assert_eq!(end.reason, format!("{step} failed 6 times; last: timeout, past the job's MAX_TURN of PT1M"));
    }

    /// Checks that the container is not removed until a `Remove`, which removes it and its network.
    async fn assert_stays_until_remove(&self, status: ContainerStatus) {
        let state = self.state().await;
        assert_eq!((state.phase, state.armed), (Phase::Ended, None), "nothing left to do");
        assert_eq!(self.fake.inspect(NAME).await.unwrap(), status, "it stays");
        self.send(ContainerMsg::Remove).await;
        self.test.run_until_idle().await;
        assert_eq!(self.state().await.phase, Phase::Removed);
        assert_eq!(self.fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing);
        assert_eq!(self.fake.remove_network("net-j1").await.unwrap(), NetworkRemoval::Absent);
        assert_eq!(self.ends().await.len(), 1, "no second end");
    }
}

fn start() -> ContainerMsg {
    ContainerMsg::start(&Watcher, "Ended").unwrap()
}

/// Scenario: A pull that never ends. Six tries are cut off at the turn limit, the seventh makes no call and ends the
/// job, once. So does every other call of the create step; a container it made stays until `Remove`.
#[tokio::test(start_paused = true)]
async fn a_create_step_that_never_returns_ends_the_job_after_its_last_attempt() {
    for (call, made) in [
        ("create", ContainerStatus::Missing),
        ("inspect", ContainerStatus::Missing),
        ("ensure_network", ContainerStatus::Missing),
        ("start", ContainerStatus::Created),
    ] {
        let bench = Bench::new(false, ContainerState::new(Run {})).await;
        bench.hang.set(call, usize::MAX);
        bench.send(start()).await;
        bench.test.advance_time_by(6 * 60 * SECOND).await;
        assert!(bench.ends().await.is_empty(), "{call}: not before the last attempt");
        bench.test.advance_time_by(ALL_ATTEMPTS).await;
        assert_eq!(bench.hang.calls(), 6, "{call}");
        bench.assert_cut_off("the create step, which pulls the image and starts the container,").await;
        bench.hang.set(call, 0);
        bench.assert_stays_until_remove(made).await;
    }
}

/// Scenario: A pull that is cut off, once or five times, and then succeeds: the job goes on.
#[tokio::test(start_paused = true)]
async fn a_pull_that_is_cut_off_and_then_succeeds_goes_on() {
    for times in [1, 5] {
        let bench = Bench::new(false, ContainerState::new(Run {})).await;
        bench.hang.set("create", times);
        bench.send(start()).await;
        bench.test.advance_time_by(ALL_ATTEMPTS).await;
        assert_eq!(bench.hang.calls(), times + 1);
        assert_eq!(bench.fake.inspect(NAME).await.unwrap(), ContainerStatus::Running);
        bench.fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
        bench.test.advance_time_by(2 * SECOND).await;
        let end = bench.end().await;
        assert_eq!((end.outcome, end.code), (Outcome::Exited, Some(0)));
        assert_eq!(bench.state().await.phase, Phase::Removed);
    }
}

/// Scenario: The runtime hangs while the container runs, or while its log is read at its end.
#[tokio::test(start_paused = true)]
async fn a_look_at_a_running_container_that_never_returns_ends_the_job() {
    for (call, status) in [("inspect", ContainerStatus::Running), ("logs", ContainerStatus::Exited { code: 0 })] {
        let bench = Bench::running(false).await;
        if call == "logs" {
            bench.fake.exit_with(NAME, status.clone());
        }
        bench.hang.set(call, usize::MAX);
        bench.test.advance_time_by(ALL_ATTEMPTS).await;
        bench.assert_cut_off("the check of the running container").await;
        bench.hang.set(call, 0);
        bench.assert_stays_until_remove(status).await;
    }
}

/// Scenario: A stop that never returns. After a `Stop` the container stays; after a `Remove` the actor goes on to
/// remove it.
#[tokio::test(start_paused = true)]
async fn a_stop_that_never_returns_ends_the_job() {
    let bench = Bench::running(false).await;
    bench.hang.set("stop", usize::MAX);
    bench.send(ContainerMsg::Stop).await;
    bench.test.advance_time_by(ALL_ATTEMPTS).await;
    bench.assert_cut_off("the stop").await;
    bench.assert_stays_until_remove(ContainerStatus::Running).await;

    let bench = Bench::running(false).await;
    bench.hang.set("stop", usize::MAX);
    bench.send(ContainerMsg::Remove).await;
    bench.test.advance_time_by(ALL_ATTEMPTS).await;
    bench.assert_cut_off("the stop").await;
    assert_eq!(bench.state().await.phase, Phase::Removed);
    assert_eq!(bench.fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing);
}

/// Scenario: A store whose every call hangs, also the count of the files after three failed tries: the end goes out
/// with its outcome and the error, and the container, which has the only copy, stays.
#[tokio::test(start_paused = true)]
async fn a_store_that_never_answers_does_not_keep_the_end() {
    let bench = Bench::running(true).await;
    let exited = ContainerStatus::Exited { code: 3 };
    bench.fake.exit_with(NAME, exited.clone());
    bench.hang.set("store", usize::MAX);
    bench.test.advance_time_by(ALL_ATTEMPTS).await;
    let end = bench.end().await;
    assert_eq!((end.outcome, end.code, end.kind), (Outcome::Exited, Some(3), None), "the end keeps its outcome");
    let error = end.outputs.and_then(|outputs| outputs.error).unwrap();
    assert_eq!(error, "(no outputs: the collection failed 3 times; last: timeout)");
    bench.hang.set("store", 0);
    bench.assert_stays_until_remove(exited).await;
}

/// Scenario: Docker hangs in the first try of the collection, and answers the next one with an error that ends it. The
/// end asks the store, which takes a moment, whether the log that an archiver stored is cut.
#[tokio::test(start_paused = true)]
async fn a_cut_log_is_reported_as_cut_after_a_try_that_was_cut_off() {
    let bench = Bench::collecting_a_cut_log().await;
    bench.hang.set("list", 1);
    bench.fake.fail_always(Method::List, ErrorKind::Unsupported);
    bench.test.advance_time_by(ALL_ATTEMPTS).await;
    let outputs = bench.end().await.outputs.unwrap();
    assert!(outputs.error.is_some() && outputs.log_cut, "{outputs:?}");
}

/// Scenario: The copy of the outputs hangs in every try, so no try saves that the log is cut. The end that goes out
/// without the outputs asks the store for it.
#[tokio::test(start_paused = true)]
async fn a_cut_log_is_reported_as_cut_when_the_copy_never_returns() {
    let bench = Bench::collecting_a_cut_log().await;
    bench.hang.set("copy_out", usize::MAX);
    bench.test.advance_time_by(ALL_ATTEMPTS).await;
    let outputs = bench.end().await.outputs.unwrap();
    assert_eq!(outputs.error.as_deref(), Some("(no outputs: the collection failed 3 times; last: timeout)"));
    assert!(outputs.log_cut, "{outputs:?}");
    assert!(!bench.state().await.log_cut, "only the store knew it");
}

/// Scenario: An actor without a store takes over a pending end, and the read of the last progress hangs. The end still
/// says that the log was cut, as an earlier poll saved.
#[tokio::test(start_paused = true)]
async fn a_pending_end_goes_out_without_a_store_when_its_last_progress_hangs() {
    let mut state = ContainerState::new(Run {});
    state.goal = Some(Goal::Run);
    state.phase = Phase::Collecting;
    state.log_cut = true;
    state.target = Some(cicada_containers::EndTarget {
        to: Watcher.address().unwrap(),
        message_type: "Ended".into(),
        progress_type: Some("Progress".into()),
    });
    state.pending = Some(ContainerEnd {
        outcome: Outcome::Exited,
        code: Some(0),
        kind: None,
        reason: "exited with code 0".into(),
        logs: String::new(),
        outputs: None,
    });
    let bench = Bench::new(false, state).await;
    let mut spec = ContainerSpec::new(NAME, "alpine:3");
    spec.labels.insert(cicada_containers::PREFIX_LABEL.into(), "app-".into());
    bench.fake.create(&spec).await.unwrap();
    bench.hang.set("copy_out", usize::MAX);
    bench.send(ContainerMsg::Check).await;
    bench.test.advance_time_by(ALL_ATTEMPTS).await;
    let end = bench.end().await;
    assert_eq!(end.outcome, Outcome::Exited);
    let outputs = end.outputs.unwrap();
    assert!(outputs.log_cut);
    assert!(outputs.error.unwrap().contains("the collection failed 6 times"));
}

/// Scenario: A removal of the container or of its network that hangs for longer than a poll's attempts: the end was
/// sent before it, and the actor keeps trying until the runtime answers.
#[tokio::test(start_paused = true)]
async fn a_removal_that_is_cut_off_keeps_trying() {
    for call in ["remove", "remove_network"] {
        let bench = Bench::running(false).await;
        bench.hang.set(call, 20);
        bench.fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
        bench.test.advance_time_by(ALL_ATTEMPTS).await;
        let state = bench.state().await;
        assert_eq!((state.phase, state.errors), (Phase::Ended, 1), "{call}: a cut-off poll counts as one error");
        assert_eq!(bench.end().await.outcome, Outcome::Exited, "{call}: the end does not wait for the removal");
        bench.test.advance_time_by(5 * ALL_ATTEMPTS).await;
        assert_eq!(bench.hang.calls(), 21, "{call}");
        let state = bench.state().await;
        assert_eq!((state.phase, state.errors, state.armed), (Phase::Removed, 0, None), "{call}");
        assert_eq!(bench.fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing);
        assert_eq!(bench.end().await.outcome, Outcome::Exited, "{call}: sent once");
    }
}

/// Scenario: The deletion of the stored outputs hangs for longer than a poll's attempts, then the store answers.
#[tokio::test(start_paused = true)]
async fn a_deletion_of_stored_outputs_that_is_cut_off_keeps_trying() {
    let bench = Bench::running(true).await;
    bench.fake.put_file(NAME, CopyFile::new("/work/out/a", "x"));
    bench.fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    bench.test.advance_time_by(2 * SECOND).await;
    let state = bench.state().await;
    assert!(state.phase == Phase::Removed && state.outputs_until.is_some());
    assert_eq!(bench.memory.files(NAME).await.unwrap().len(), 1);
    bench.hang.set("store", 8);
    bench.test.advance_time_by(3600 * SECOND + 3 * ALL_ATTEMPTS).await;
    assert_eq!(bench.hang.calls(), 9);
    let state = bench.state().await;
    assert_eq!((state.outputs_until, state.errors, state.armed), (None, 0, None));
    assert!(bench.memory.files(NAME).await.unwrap().is_empty(), "deleted");
    assert!(bench.test.failures().await.is_empty());
}
