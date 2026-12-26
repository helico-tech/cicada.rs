//! The warnings of the container actor when its output store or a network removal keeps failing, when a job's tries run
//! out, and when a job's outputs have no store, and those of `Containers::run` when its actor stays, in a test binary
//! of their own: tracing caches whether a log line is wanted per call site, so another test that logs the same line
//! without a subscriber at the same time could hide it here.

use std::io::{self, Write};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use cicada::prelude::*;
use cicada::runtime::{ActorApiError, ActorCalls, SendReceipt};
use cicada_containers::{
    Container, ContainerActor, ContainerEnd, ContainerJob, ContainerMsg, ContainerRuntime, ContainerSettings,
    ContainerSpec, ContainerState, ContainerStatus, Containers, CopyFile, ErrorKind, FailureKind, FakeRuntime,
    GenericJob, Label, LogCursor, LogEnd, LogPage, MemoryOutputStore, Method, NetworkSpec, OutputError,
    OutputErrorKind, OutputStore, Outputs, PREFIX_LABEL, Phase, StoredFile, StoredLine,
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

/// What is wrong with a [`Faulty`] store; every text has two lines.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    /// `put_file` and `remove` always fail with `Unavailable`, but for the first `remove`.
    Down,
    /// `put_file` always panics, `files` fails with `Unavailable`, and `remove` after the first panics 6 times, so that
    /// a poll's tries run out, and then refuses the name.
    Panics,
    /// `put_file` never returns.
    PutHangs,
    /// Neither `put_file` nor `files` ever returns.
    FilesHangToo,
}

/// The memory store with a fault, and how often `remove` was called. The first `remove`, before the container is made,
/// works.
struct Faulty(MemoryOutputStore, Fault, AtomicU32);

impl Faulty {
    fn new(fault: Fault) -> Self {
        Self(MemoryOutputStore::default(), fault, AtomicU32::new(0))
    }
}

fn unavailable() -> OutputError {
    OutputError::new(OutputErrorKind::Unavailable, "the store\n  is down")
}

#[async_trait]
impl OutputStore for Faulty {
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
        match self.1 {
            Fault::Down => Err(unavailable()),
            Fault::Panics => panic!("no file\n  today"),
            Fault::PutHangs | Fault::FilesHangToo => std::future::pending().await,
        }
    }
    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        match self.1 {
            Fault::Down | Fault::PutHangs => self.0.files(container).await,
            Fault::Panics => Err(unavailable()),
            Fault::FilesHangToo => std::future::pending().await,
        }
    }
    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.0.read_file(container, path).await
    }
    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        let removes = self.2.fetch_add(1, Ordering::SeqCst);
        if removes == 0 {
            return self.0.remove(container).await;
        }
        if self.1 != Fault::Panics {
            return Err(unavailable());
        }
        if removes <= 6 {
            panic!("no removal\n  today");
        }
        Err(OutputError::new(OutputErrorKind::Invalid, "a bad\n  name"))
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
/// with one warning; while deleting, the first error is the one warning and the deletion keeps trying past
/// `max_errors`. The store's error has a line break, which the warnings fold.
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
    let (runtime, store) = (Arc::new(fake.clone()), Arc::new(Faulty::new(Fault::Down)));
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
    assert_eq!(log.warnings("the store is down"), 1, "on one line");
    test.advance_time_by(Duration::from_secs(600)).await;
    assert_eq!(log.warnings(first), 1, "none for the next errors");
    let state: ContainerState<Run> = test.state(&job).await;
    let error = state.end.and_then(|end| end.outputs).and_then(|outputs| outputs.error);
    assert!(error.as_deref().is_some_and(|e| e.starts_with("(no outputs: failed 3 times in a row: ")), "{error:?}");
    assert_eq!(log.warnings(given_up), 1, "after 3 errors");
    assert_eq!(log.warnings("the store is down"), 2, "that one is on one line too");

    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    let state: ContainerState<Run> = test.state(&job).await;
    assert_eq!((state.phase, state.errors), (Phase::Removed, 1));
    let deletion = "the deletion of the stored outputs failed; the container's actor tries again";
    assert_eq!(log.warnings(deletion), 1, "at the first error");
    test.advance_time_by(Duration::from_secs(3600)).await;
    let state: ContainerState<Run> = test.state(&job).await;
    assert!(state.errors > 3 && state.outputs_until.is_some(), "it keeps trying: {} errors", state.errors);
    assert_eq!(log.warnings(deletion), 1, "none for the next errors");
}

/// A collection that is cut off at the turn limit until its tries run out warns once as the end goes out, also when the
/// store cannot even list its files.
#[tokio::test(start_paused = true)]
async fn a_collection_that_is_cut_off_logs_one_warning_when_the_end_goes_out() {
    for fault in [Fault::PutHangs, Fault::FilesHangToo] {
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
        let _logging = tracing::subscriber::set_default(subscriber);

        let fake = FakeRuntime::new();
        let settings = ContainerSettings::new("app-").unwrap();
        let (runtime, store) = (Arc::new(fake.clone()), Arc::new(Faulty::new(fault)));
        let test = TestActors::builder()
            .with(move |node| {
                node.host(ContainerActor::new(Job, runtime, settings).with_store(store)).host(WatcherActor)
            })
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
        test.advance_time_by(Duration::from_secs(10 * 3600)).await;
        let state: ContainerState<Run> = test.state(&job).await;
        let error = state.end.and_then(|end| end.outputs).and_then(|outputs| outputs.error);
        assert_eq!(error.as_deref(), Some("(no outputs: the collection failed 3 times; last: timeout)"));
        let given_up = "the outputs were not collected; the end goes out without them";
        assert_eq!(log.warnings(given_up), 1, "once");
        let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
        let line = text.lines().find(|line| line.contains(given_up)).unwrap();
        assert!(line.contains("test.warnings/j1") && line.contains("timeout"), "the actor and the reason: {line}");
    }
}

/// The warnings of a collection and of a deletion whose tries run out, and of a name the store refuses, are one line
/// each, though every error has two.
#[tokio::test(start_paused = true)]
async fn an_error_of_several_lines_of_the_store_is_folded_in_the_warnings() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let fake = FakeRuntime::new();
    let mut settings = ContainerSettings::new("app-").unwrap();
    settings.output_retention = Some(Duration::ZERO);
    let (runtime, store) = (Arc::new(fake.clone()), Arc::new(Faulty::new(Fault::Panics)));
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
    test.advance_time_by(Duration::from_secs(600)).await;
    let state: ContainerState<Run> = test.state(&job).await;
    assert!(state.end.is_some());
    test.send(&job, ContainerMsg::Remove).await;
    test.advance_time_by(Duration::from_secs(600)).await;
    let state: ContainerState<Run> = test.state(&job).await;
    assert_eq!((state.phase, state.outputs_until), (Phase::Removed, None));

    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    for (message, error) in [
        ("the stored outputs could not be counted", "the store is down"),
        ("the outputs were not collected; the end goes out without them", "no file today"),
        ("a removal failed in every attempt of its poll; it keeps trying", "no removal today"),
        ("the stored outputs cannot be deleted; they stay in the store", "a bad name"),
    ] {
        let line = text.lines().find(|line| line.contains(message)).unwrap_or_else(|| panic!("{message}: {text}"));
        assert!(line.contains("WARN") && line.contains(error), "on one line: {line}");
    }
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

/// A test job whose every create step fails before it calls the runtime, with a text of two lines.
struct Broken;

impl ContainerJob for Broken {
    const TYPE: &'static str = "test.warnings-broken";
    type Request = Run;

    fn spec(&self, _: &str, _: &Run) -> Result<ContainerSpec, String> {
        panic!("no spec\n  today")
    }
}

/// A job whose tries of a step run out, not its errors in a row, warns once as it ends, on one line.
#[tokio::test(start_paused = true)]
async fn a_job_whose_tries_run_out_logs_one_line_when_it_ends() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let settings = ContainerSettings::new("app-").unwrap();
    let runtime = Arc::new(FakeRuntime::new());
    let test = TestActors::builder()
        .with(move |node| node.host(ContainerActor::new(Broken, runtime, settings)).host(WatcherActor))
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &NoState::default()).await;
    let job = Container::<Broken>::named("j1");
    test.create(&job, &ContainerState::new(Run {})).await;
    test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;
    let ended = "the container ends failed";
    assert_eq!(log.warnings(ended), 0, "not while it tries");
    test.advance_time_by(Duration::from_secs(600)).await;
    let state: ContainerState<Run> = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!(end.kind, Some(FailureKind::RuntimeErrors));
    assert!(end.reason.contains("no spec\n  today"), "the end keeps the text as it is: {}", end.reason);
    assert_eq!(log.warnings(ended), 1, "once");
    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    let line = text.lines().find(|line| line.contains(ended)).unwrap();
    assert!(line.contains("test.warnings-broken/j1") && line.contains("failed 6 times"), "{line}");
    assert!(line.contains("no spec today"), "on one line: {line}");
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

/// A node whose deletes fail: the `n`th, from 1, with the error of the function, else it goes through.
struct FailingDeletes(ActorSystem, AtomicU32, fn(u32) -> Option<ActorApiError>);

impl FailingDeletes {
    fn new(test: &TestActors, error: fn(u32) -> Option<ActorApiError>) -> Self {
        Self(test.system().clone(), AtomicU32::new(0), error)
    }
}

/// A server's 503.
fn unanswered() -> ActorApiError {
    ActorApiError::Unavailable("HTTP 503 Service Unavailable".to_owned())
}

#[async_trait]
impl ActorCalls for FailingDeletes {
    async fn create_actor_with(
        &self,
        address: &ActorAddress,
        state: serde_json::Value,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        ActorCalls::create_actor_with(&self.0, address, state, options).await
    }

    async fn send_message(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: serde_json::Value,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        ActorCalls::send_message(&self.0, to, message_type, payload, options).await
    }

    async fn watch(&self, target: &cicada::WatchTarget, watcher: &ActorAddress) -> Result<bool, ActorApiError> {
        ActorCalls::watch(&self.0, target, watcher).await
    }

    async fn read_state(&self, address: &ActorAddress) -> Result<Option<serde_json::Value>, ActorApiError> {
        self.0.read_state(address).await
    }

    async fn delete_actor(&self, address: &ActorAddress) -> Result<bool, ActorApiError> {
        match (self.2)(self.1.fetch_add(1, Ordering::SeqCst) + 1) {
            Some(error) => Err(error),
            None => ActorCalls::delete_actor(&self.0, address).await,
        }
    }
}

/// `Containers::run` over `api` on the node of `test`, whose one container in `fake`, if it was made, exits with 0.
async fn run_once(test: &TestActors, fake: &FakeRuntime, api: &dyn ActorCalls) -> ContainerEnd {
    let node = async {
        tokio::task::yield_now().await;
        test.run_until_idle().await;
        let names = fake.list(&Label::new(PREFIX_LABEL, "job-")).await.unwrap();
        if let Some(made) = names.first() {
            fake.exit_with(&made.name, ContainerStatus::Exited { code: 0 });
        }
        test.advance_time_by(Duration::from_secs(60)).await;
    };
    tokio::join!(Containers::new(api).run(cicada_containers::Run::image("alpine:3")), node).0.unwrap()
}

/// What makes `Containers::run` leave its actor.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stays {
    /// Docker cannot remove the container.
    RemoveFails,
    /// `remove_on_end` is off.
    RemoveOff,
    /// `remove_on_end` is off, and the image was not found.
    NoImage,
    /// The actor still has stored outputs to delete.
    Retention,
    /// The delete is refused.
    DeleteRefused,
    /// No delete gets an answer.
    DeleteUnanswered,
}

/// `Containers::run` returns the end also when its actor has to stay, and one warning names the actor and the reason.
#[tokio::test(start_paused = true)]
async fn a_run_in_one_call_whose_actor_stays_logs_one_warning_that_names_it() {
    for (stays, reason, phase) in [
        (Stays::RemoveFails, "its container was not seen removed within 10s; the actor keeps trying", Phase::Ended),
        (Stays::RemoveOff, "its container was left as it is", Phase::Ended),
        (Stays::NoImage, "its container never started; if one was made, it was left as it is", Phase::Ended),
        (Stays::Retention, "it has yet to delete the stored outputs", Phase::Removed),
        (Stays::DeleteRefused, "HTTP 403 Forbidden: the token may not delete", Phase::Removed),
        (Stays::DeleteUnanswered, "HTTP 503 Service Unavailable", Phase::Removed),
    ] {
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
        let _logging = tracing::subscriber::set_default(subscriber);

        let fake = FakeRuntime::new();
        let mut settings = ContainerSettings::new("job-").unwrap();
        settings.remove_on_end = !matches!(stays, Stays::RemoveOff | Stays::NoImage);
        settings.output_retention = (stays == Stays::Retention).then_some(Duration::from_secs(3600));
        let mut actor = ContainerActor::generic(fake.clone(), settings);
        if stays == Stays::Retention {
            actor = actor.with_store(Arc::new(MemoryOutputStore::default()));
        }
        if stays == Stays::RemoveFails {
            fake.fail_always(Method::Remove, ErrorKind::DaemonUnavailable);
        }
        if stays == Stays::NoImage {
            fake.fail_always(Method::Create, ErrorKind::ImageNotFound);
        }
        let test = TestActors::builder().with(move |node| node.host(actor)).build().await.unwrap();
        let api = FailingDeletes::new(
            &test,
            match stays {
                Stays::DeleteRefused => {
                    |_| Some(ActorApiError::Fatal("HTTP 403 Forbidden:\n  the token may not delete".to_owned()))
                }
                Stays::DeleteUnanswered => |_| Some(unanswered()),
                _ => |_| None,
            },
        );

        assert_eq!(run_once(&test, &fake, &api).await.success(), stays != Stays::NoImage, "{stays:?}");
        let actors = test.list("cicada.container/").await;
        assert_eq!(actors.len(), 1, "{stays:?}");
        let warned = match stays {
            Stays::DeleteUnanswered => "the actor of a container run may stay in the store",
            _ => "the actor of a container run stays in the store",
        };
        assert_eq!(log.warnings(warned), 1, "{stays:?}");
        let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
        let line = text.lines().find(|line| line.contains(warned)).unwrap();
        assert!(line.contains(&actors[0].to_string()) && line.contains(reason), "{stays:?}: {line}");
        let job = Container::<GenericJob>::named(actors[0].key().to_string());
        let state: ContainerState<cicada_containers::Run> = test.state(&job).await;
        assert_eq!(state.phase, phase, "{stays:?}");
    }
}

/// The delete of `Containers::run` is tried again while the node does not answer, as its reads are.
#[tokio::test(start_paused = true)]
async fn a_run_in_one_call_deletes_its_actor_once_the_node_answers_again() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let fake = FakeRuntime::new();
    let actor = ContainerActor::generic(fake.clone(), ContainerSettings::new("job-").unwrap());
    let test = TestActors::builder().with(move |node| node.host(actor)).build().await.unwrap();
    let api = FailingDeletes::new(&test, |n| (n <= 20).then(unanswered));
    assert!(run_once(&test, &fake, &api).await.success());
    assert!(test.list("cicada.container/").await.is_empty());
    assert_eq!((api.1.load(Ordering::SeqCst), log.warnings("the actor of a container run")), (21, 0));
}
