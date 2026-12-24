//! The warnings of the container actor when its output store or a network removal keeps failing, and when a job's
//! outputs have no store, in a test binary of their own: tracing caches whether a log line is wanted per call site, so
//! another test that logs the same line without a subscriber at the same time could hide it here.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use cicada::prelude::*;
use cicada_containers::{
    Container, ContainerActor, ContainerJob, ContainerMsg, ContainerSettings, ContainerSpec, ContainerState,
    ContainerStatus, CopyFile, ErrorKind, FailureKind, FakeRuntime, LogCursor, LogEnd, LogPage, MemoryOutputStore,
    Method, NetworkSpec, OutputError, OutputErrorKind, OutputStore, Outputs, Phase, StoredFile, StoredLine,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};

const NAME: &str = "app-j1";

/// The request of a test container.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct Run {}

/// The test job, with outputs at `/work/out`.
struct Job;

impl ContainerJob for Job {
    const TYPE: &'static str = "test.warnings";
    type Request = Run;

    fn spec(&self, name: &str, _: &Run) -> Result<ContainerSpec, String> {
        Ok(ContainerSpec::new(name, "alpine:3"))
    }

    fn outputs(&self, _: &Run) -> Option<Outputs> {
        Some(Outputs::new("/work/out"))
    }
}

/// The target of the ends, which keeps nothing.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Watcher;

impl ActorRef for Watcher {
    const TYPE: &'static str = "test.watcher";
    type Message = Ignored;
}

/// Any message of the target.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum Ignored {
    /// A container's end.
    Ended(serde_json::Value),
}

struct WatcherActor;

impl Actor for WatcherActor {
    type Ref = Watcher;
    type State = NoState;

    async fn handle(&self, _: &mut Turn<Self>, _: Ignored) -> HandlerResult {
        Ok(())
    }
}

/// The memory store, whose `put_file` and `remove` always fail with `Unavailable`.
#[derive(Default)]
struct Failing(MemoryOutputStore);

fn unavailable() -> OutputError {
    OutputError::new(OutputErrorKind::Unavailable, "the store is down")
}

#[async_trait]
impl OutputStore for Failing {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        self.0.log_end(container).await
    }
    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        self.0.append_logs(container, after, page).await
    }
    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.0.read_logs(container, from, limit).await
    }
    async fn put_file(&self, _: &str, _: &CopyFile) -> Result<(), OutputError> {
        Err(unavailable())
    }
    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.0.files(container).await
    }
    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.0.read_file(container, path).await
    }
    async fn remove(&self, _: &str) -> Result<(), OutputError> {
        Err(unavailable())
    }
}

/// What the subscriber wrote.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// The warning lines that hold `text`.
    fn warnings(&self, text: &str) -> usize {
        let log = String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned();
        log.lines().filter(|line| line.contains("WARN") && line.contains(text)).count()
    }
}

/// Scenario: a store that keeps failing. While collecting, the errors in a row reach `max_errors` and the end goes out
/// with one warning; while deleting, the deletion keeps trying past `max_errors` with one warning.
#[tokio::test(start_paused = true)]
async fn a_store_that_keeps_failing_logs_one_warning() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let fake = FakeRuntime::new();
    let mut settings = ContainerSettings::new("app-").unwrap();
    settings.max_errors = 3;
    settings.output_retention = Some(Duration::ZERO);
    let (runtime, store) = (Arc::new(fake.clone()), Arc::new(Failing::default()));
    let test = TestActors::builder()
        .with(move |node| node.host(ContainerActor::new(Job, runtime, settings).with_store(store)).host(WatcherActor))
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &NoState::default()).await;
    let job = Container::<Job>::named("j1");
    test.create(&job, &ContainerState::new(Run {})).await;
    test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;
    fake.put_file(NAME, CopyFile::new("/work/out/a", "x"));
    fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    test.advance_time_by(Duration::from_secs(3)).await;
    let first = "the collection of the outputs failed; the container's actor tries again";
    let given_up = "the outputs were not collected; the end goes out without them";
    assert_eq!((log.warnings(first), log.warnings(given_up)), (1, 0), "at the first error");
    test.advance_time_by(Duration::from_secs(600)).await;
    assert_eq!(log.warnings(first), 1, "none for the next errors");
    let state: ContainerState<Run> = test.state(&job).await;
    let error = state.end.and_then(|end| end.outputs).and_then(|outputs| outputs.error);
    assert!(error.as_deref().is_some_and(|e| e.starts_with("(no outputs: failed 3 times in a row: ")), "{error:?}");
    assert_eq!(log.warnings("the outputs were not collected; the end goes out without them"), 1, "after 3 errors");

    test.send(&job, ContainerMsg::Remove).await;
    test.advance_time_by(Duration::from_secs(3600)).await;
    let state: ContainerState<Run> = test.state(&job).await;
    assert_eq!(state.phase, Phase::Removed);
    assert!(state.errors > 3 && state.outputs_until.is_some(), "it keeps trying: {} errors", state.errors);
    assert_eq!(log.warnings("the stored outputs were not deleted; the deletion keeps trying"), 1, "once, at 3");
}

/// A runtime that cannot be reached logs a line at the first error in a row, with the container's actor and the reason,
/// none while it stays away, and one when the actor gives up.
#[tokio::test(start_paused = true)]
async fn a_runtime_that_cannot_be_reached_logs_a_line_at_once_and_one_when_the_job_ends() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let fake = FakeRuntime::new();
    for method in [Method::Inspect, Method::List, Method::Create] {
        fake.fail_always(method, ErrorKind::DaemonUnavailable);
    }
    let mut settings = ContainerSettings::new("app-").unwrap();
    settings.max_errors = 3;
    let runtime = Arc::new(fake);
    let test = TestActors::builder()
        .with(move |node| node.host(ContainerActor::new(Job, runtime, settings)).host(WatcherActor))
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &NoState::default()).await;
    let job = Container::<Job>::named("j1");
    test.create(&job, &ContainerState::new(Run {})).await;
    test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;
    let (failing, given_up) = ("the runtime failed; the container's actor tries again", "the container ends failed");
    assert_eq!((log.warnings(failing), log.warnings(given_up)), (1, 0), "at once");
    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    let line = text.lines().find(|line| line.contains(failing)).unwrap();
    assert!(line.contains("test.warnings/j1") && line.contains("daemon"), "the actor and the reason: {line}");

    test.advance_time_by(Duration::from_secs(600)).await;
    let state: ContainerState<Run> = test.state(&job).await;
    assert_eq!(state.end.and_then(|end| end.kind), Some(FailureKind::RuntimeErrors));
    assert_eq!((log.warnings(failing), log.warnings(given_up)), (1, 1), "after 3 errors");
}

/// A log that cannot be read warns at the first error, and when the end goes out without it.
#[tokio::test(start_paused = true)]
async fn a_log_that_cannot_be_read_logs_a_line_at_once_and_one_when_the_end_goes_out() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let fake = FakeRuntime::new();
    let mut settings = ContainerSettings::new("app-").unwrap();
    settings.max_errors = 3;
    let runtime = Arc::new(fake.clone());
    let test = TestActors::builder()
        .with(move |node| node.host(ContainerActor::new(Job, runtime, settings)).host(WatcherActor))
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &NoState::default()).await;
    let job = Container::<Job>::named("j1");
    test.create(&job, &ContainerState::new(Run {})).await;
    test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;
    fake.fail_always(Method::Logs, ErrorKind::DaemonUnavailable);
    fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    test.advance_time_by(Duration::from_secs(3)).await;
    let first = "the read of the log failed; the container's actor tries again";
    let given_up = "the log was not read; the end goes out without it";
    assert_eq!((log.warnings(first), log.warnings(given_up)), (1, 0), "at the first error");
    test.advance_time_by(Duration::from_secs(600)).await;
    let state: ContainerState<Run> = test.state(&job).await;
    assert!(state.end.is_some());
    assert_eq!((log.warnings(first), log.warnings(given_up)), (1, 1), "after 3 errors");
}

/// A test job whose containers join the network `net-j1`.
struct Networked;

impl ContainerJob for Networked {
    const TYPE: &'static str = "test.warnings-network";
    type Request = Run;

    fn spec(&self, name: &str, _: &Run) -> Result<ContainerSpec, String> {
        Ok(ContainerSpec::new(name, "alpine:3"))
    }

    fn networks(&self, _: &Run) -> Vec<NetworkSpec> {
        vec![NetworkSpec::new("net-j1")]
    }
}

/// Scenario: A network removal that keeps failing. The third failure logs one warning naming the network, and the
/// actor ends `Removed`.
#[tokio::test(start_paused = true)]
async fn a_network_removal_that_keeps_failing_logs_one_warning_naming_it() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let fake = FakeRuntime::new();
    let mut settings = ContainerSettings::new("app-").unwrap();
    settings.max_errors = 3;
    settings.remove_on_end = false; // the removal starts once the network's calls fail
    let runtime = Arc::new(fake.clone());
    let test = TestActors::builder()
        .with(move |node| node.host(ContainerActor::new(Networked, runtime, settings)).host(WatcherActor))
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &NoState::default()).await;
    let job = Container::<Networked>::named("j1");
    test.create(&job, &ContainerState::new(Run {})).await;
    test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;
    fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    test.advance_time_by(Duration::from_secs(2)).await;
    fake.fail_always(Method::RemoveNetwork, ErrorKind::DaemonUnavailable);
    test.send(&job, ContainerMsg::Remove).await;
    test.advance_time_by(Duration::from_secs(600)).await;
    let state: ContainerState<Run> = test.state(&job).await;
    assert_eq!(state.phase, Phase::Removed);
    let first = "the removal of the network net-j1 failed; the container's actor tries again";
    assert_eq!(log.warnings(first), 1, "at the first error");
    let warned = "the network was not removed; it is left to the operator";
    assert_eq!(log.warnings(warned), 1, "once, at 3");
    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(text.lines().any(|line| line.contains(warned) && line.contains("net-j1")), "{text}");
}

/// Scenario: A job declares outputs and its actor has no store. The first start of a container warns that they go with
/// it, and later ones do not; with `remove_on_end` off nothing is lost at the end, so nothing is said.
#[tokio::test(start_paused = true)]
async fn outputs_without_a_store_log_one_warning() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    for (remove_on_end, warnings) in [(false, 0), (true, 1)] {
        let mut settings = ContainerSettings::new("app-").unwrap();
        settings.remove_on_end = remove_on_end;
        let test = TestActors::builder()
            .with(move |node| node.host(ContainerActor::new(Job, Arc::new(FakeRuntime::new()), settings)))
            .build()
            .await
            .unwrap();
        for key in ["j1", "j2"] {
            let job = Container::<Job>::named(key);
            test.create(&job, &ContainerState::new(Run {})).await;
            test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
        }
        test.run_until_idle().await;
        assert_eq!(log.warnings("the job declares outputs, but its actor has no output store"), warnings);
    }
}
