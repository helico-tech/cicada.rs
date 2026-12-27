//! The container actor on virtual time (ADR 0057): `TestActors` and the fake runtime, one scenario of the spec per
//! test, with a target actor that keeps every end it is sent. And its wire format: a test job's contract, whose type
//! name its host chooses, pinned in `tests/contracts`, with samples of every message, the state in each phase and an
//! end payload, taken by the schemas and the decoders (ADR 0026).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;

use cicada::OutcomesQuery;
use cicada::actor::contract_of;
use cicada::address::TypeName;
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::runtime::NodeConfig;
use cicada::time::{self, MAX_INSTANT, Timestamp};
use cicada_actors::{Flow, FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus, ReplyTo, Step, Target};
use cicada_axum::{assert_message_sample, assert_state_sample};
use cicada_containers::{
    Call, Container, ContainerActor, ContainerEnd, ContainerEnded, ContainerError, ContainerJob, ContainerMsg,
    ContainerProgress, ContainerRuntime, ContainerSettings, ContainerSpec, ContainerState, ContainerStatus,
    ContainerSummary, CopyDir, CopyFile, ErrorKind, FailureKind, FakeRuntime, Goal, Inputs, Label, MemoryOutputStore,
    Method, NetworkAttachment, NetworkRemoval, NetworkSpec, Networking, OUT_OF_MEMORY, Outcome, OutputStore,
    OutputsReport, PREFIX_LABEL, Phase, SECRET_FILES_LOST, Swept, Tmpfs, VolumeSpec,
};
use cicada_test::{TestActors, UPDATE_CONTRACTS_ENV, claim_and_abandon, describe_changes, version_problem};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

const SECOND: Duration = Duration::from_secs(1);
/// The environment variable of the progress file.
const PROGRESS_ENV: &str = "CICADA_PROGRESS_FILE";
/// The default progress file.
const PROGRESS_FILE: &str = "/tmp/cicada-progress";
/// The secret the job puts in every spec; it must never reach the store.
const SECRET: &str = "s3cret-token";
/// The image whose spec has a tmpfs at `/run/secrets`, for secret files.
const SECRETS_IMAGE: &str = "secrets:1";

/// The request of a test container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Run {
    /// The image to run.
    image: String,
}

/// The test job: builds a spec with a secret and a label from the request, and gives its inputs and timeouts.
struct TestJob {
    /// What `inputs` returns.
    inputs: Result<Inputs, String>,
    /// The timeout of a request by its image; the settings' for an image not here.
    timeouts: HashMap<String, Option<Duration>>,
    /// The networks of every request, which its spec attaches.
    networks: Vec<NetworkSpec>,
}

impl TestJob {
    /// The job without inputs or networks, with the settings' timeout.
    fn plain() -> Self {
        Self { inputs: Ok(Inputs::default()), timeouts: HashMap::new(), networks: Vec::new() }
    }
}

impl ContainerJob for TestJob {
    const TYPE: &'static str = "test.container";
    type Request = Run;

    fn spec(&self, name: &str, run: &Run) -> Result<ContainerSpec, String> {
        if run.image.is_empty() {
            return Err("no image".to_owned());
        }
        let mut spec = ContainerSpec::new(name, run.image.clone());
        spec.secret_env.insert("TOKEN".into(), SECRET.into());
        spec.labels.insert("made".into(), "actor".into());
        if run.image == SECRETS_IMAGE {
            spec.tmpfs.push(Tmpfs::new("/run/secrets"));
        }
        if !self.networks.is_empty() {
            spec.network = Networking::Attach(self.networks.iter().map(|n| NetworkAttachment::new(&n.name)).collect());
        }
        if run.image == "thief" {
            spec.labels.insert(PREFIX_LABEL.into(), "other-".into()); // the actor's own label wins
            spec.env.insert(PROGRESS_ENV.into(), "/elsewhere".into()); // and so does its progress file
            spec.secret_env.insert(PROGRESS_ENV.into(), "/hidden".into());
        }
        Ok(spec)
    }

    fn inputs(&self, _: &str, _: &Run) -> Result<Inputs, String> {
        self.inputs.clone()
    }

    fn timeout(&self, run: &Run, settings: Option<Duration>) -> Option<Duration> {
        self.timeouts.get(&run.image).copied().unwrap_or(settings)
    }

    fn networks(&self, _: &Run) -> Vec<NetworkSpec> {
        self.networks.clone()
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
    /// A container's progress.
    Progress(ContainerProgress),
}

/// The ends and progress the target got, in order.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct Ends {
    /// The ends.
    ends: Vec<ContainerEnded>,
    /// The progress messages.
    #[serde(default)]
    progress: Vec<ContainerProgress>,
    /// What came, in order: `progress <seq>` or `end`.
    #[serde(default)]
    order: Vec<String>,
}

struct WatcherActor;

impl Actor for WatcherActor {
    type Ref = Watcher;
    type State = Ends;

    async fn handle(&self, turn: &mut Turn<Self>, message: WatcherMsg) -> HandlerResult {
        let state = turn.state_mut();
        match message {
            WatcherMsg::Ended(ended) => {
                state.ends.push(ended);
                state.order.push("end".to_owned());
            }
            WatcherMsg::Progress(progress) => {
                state.order.push(format!("progress {}", progress.seq));
                state.progress.push(progress);
            }
        }
        Ok(())
    }
}

type State = ContainerState<Run>;

/// The settings of most tests: ended containers stay until `Remove`, so a test can look at them.
fn settings() -> ContainerSettings {
    let mut settings = defaults();
    settings.remove_on_end = false;
    settings
}

/// The default settings, which remove a container at its end.
fn defaults() -> ContainerSettings {
    ContainerSettings::new("app-").unwrap()
}

/// A node that hosts the test job on `fake` with `settings`, and the target, which exists.
async fn harness(fake: &FakeRuntime, settings: ContainerSettings) -> TestActors {
    harness_on(Arc::new(fake.clone()), settings, TestJob::plain()).await
}

/// A node that hosts `job` on `runtime` with `settings`, and the target, which exists.
async fn harness_on(runtime: Arc<dyn ContainerRuntime>, settings: ContainerSettings, job: TestJob) -> TestActors {
    let test = TestActors::builder()
        .with(move |node| node.host(ContainerActor::new(job, runtime, settings)).host(WatcherActor))
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &Ends::default()).await;
    test
}

/// The container keyed `key` of `image`, created.
async fn container(test: &TestActors, key: &str, image: &str) -> Container<TestJob> {
    let container = Container::<TestJob>::named(key);
    test.create(&container, &ContainerState::new(Run { image: image.into() })).await;
    container
}

fn start() -> ContainerMsg {
    ContainerMsg::start(&Watcher, "Ended").unwrap()
}

async fn ends(test: &TestActors) -> Vec<ContainerEnded> {
    test.state::<_, Ends>(&Watcher).await.ends
}

/// The calls of the fake, by method.
fn methods(fake: &FakeRuntime) -> Vec<&'static str> {
    fake.calls()
        .iter()
        .map(|call| match call {
            Call::Create(_) => "create",
            Call::MakeDirs { .. } => "make_dirs",
            Call::CopyIn { .. } => "copy_in",
            Call::Start(_) => "start",
            Call::StartWithFiles { .. } => "start_with_files",
            Call::Inspect(_) => "inspect",
            Call::Logs { .. } => "logs",
            Call::Stop { .. } => "stop",
            Call::Remove(_) => "remove",
            Call::EnsureNetwork(_) => "ensure_network",
            Call::RemoveNetwork(_) => "remove_network",
            Call::List(_) => "list",
            _ => "other",
        })
        .collect()
}

/// The spec of a container the actor made before a crash: with its prefix label.
fn own(name: &str, image: &str) -> ContainerSpec {
    labelled(name, image, "app-")
}

/// A spec with the prefix label `prefix`.
fn labelled(name: &str, image: &str, prefix: &str) -> ContainerSpec {
    let mut spec = ContainerSpec::new(name, image);
    spec.labels.insert(PREFIX_LABEL.into(), prefix.into());
    spec
}

/// Scenario: A job with its own labels.
#[tokio::test(start_paused = true)]
async fn the_actor_labels_its_containers_with_its_prefix_after_the_job_spec() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    for (key, image) in [("j1", "alpine:3"), ("j2", "thief")] {
        let job = container(&test, key, image).await;
        test.send(&job, start()).await;
    }
    test.run_until_idle().await;

    let specs: Vec<Box<ContainerSpec>> = fake
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::Create(spec) => Some(spec),
            _ => None,
        })
        .collect();
    assert_eq!(specs.len(), 2);
    for spec in &specs {
        assert_eq!(spec.labels.get("made").map(String::as_str), Some("actor"), "{}", spec.name);
        assert_eq!(spec.labels.get(PREFIX_LABEL).map(String::as_str), Some("app-"), "{}", spec.name);
    }
    let listed = fake.list(&Label::new(PREFIX_LABEL, "app-")).await.unwrap();
    assert_eq!(listed.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["app-j1", "app-j2"]);
}

/// Scenario: The spec is built, not stored. Scenario: An exit is reported with its logs.
#[tokio::test(start_paused = true)]
async fn the_spec_is_built_at_the_create_and_an_exit_is_reported_with_its_logs() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;

    assert_eq!(methods(&fake), ["inspect", "create", "start"]);
    let Call::Create(spec) = &fake.calls()[1] else { panic!("{:?}", fake.calls()) };
    assert_eq!((spec.name.as_str(), spec.image.as_str()), ("app-j1", "alpine:3"));
    assert_eq!(spec.secret_env.get("TOKEN").map(String::as_str), Some(SECRET));
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    let stored = test.state_json(&job).await.unwrap().to_string();
    assert!(!stored.contains(SECRET) && !stored.contains("secretEnv") && !stored.contains("made"), "{stored}");
    let state: State = test.state(&job).await;
    assert_eq!((state.goal, state.phase, state.errors), (Some(Goal::Run), Phase::Started, 0));

    fake.set_logs("app-j1", "done");
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 3 });
    test.advance_time_by(2 * SECOND).await;
    let state: State = test.state(&job).await;
    let end = state.end.clone().unwrap();
    assert_eq!((end.outcome, end.code, end.kind, end.logs.as_str()), (Outcome::Exited, Some(3), None, "done\n"));
    assert_eq!(state.phase, Phase::Ended);
    assert_eq!(ends(&test).await, [ContainerEnded { key: "j1".into(), end }]);
    assert_eq!(state.armed, None, "no work left");
    assert!(test.pending(&job).await.is_empty());
    assert!(test.failures().await.is_empty());
}

/// The name comes with the first step, the start with the container's and the end with the record of it; a job that
/// never ran has no start, and one whose key names no container has no name.
#[tokio::test(start_paused = true)]
async fn the_state_has_the_name_and_the_times_of_the_container() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let times = async |job: &Container<TestJob>| {
        let state: State = test.state(job).await;
        (state.name, state.started_at, state.ended_at)
    };
    let job = container(&test, "j1", "alpine:3").await;
    assert_eq!(times(&job).await, (None, None, None));
    fake.fail_next(Method::Create, ErrorKind::DaemonUnavailable);
    test.send(&job, start()).await;
    test.run_until_idle().await;
    assert_eq!(times(&job).await, (Some("app-j1".into()), None, None), "a first try that failed");
    test.advance_time_by(4 * SECOND).await;
    let (_, started, ended) = times(&job).await;
    let started = started.expect("it was started");
    assert_eq!((started, ended), (test.now(), None));
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let (name, still, ended) = times(&job).await;
    assert_eq!((name, still), (Some("app-j1".into()), Some(started)));
    assert!(ended.is_some_and(|ended| ended > started), "{ended:?}");

    let refused = container(&test, "j2", "").await;
    let nameless = container(&test, "no name", "alpine:3").await;
    for job in [&refused, &nameless] {
        test.send(job, start()).await;
    }
    test.run_until_idle().await;
    assert_eq!(times(&refused).await, (Some("app-j2".into()), None, Some(test.now())));
    assert_eq!(times(&nameless).await, (None, None, Some(test.now())));
}

/// Scenario: A container is removed at its end: the end is sent first, and a later `Remove` changes nothing.
#[tokio::test(start_paused = true)]
async fn an_ended_container_is_removed_and_a_later_remove_changes_nothing() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, defaults()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.set_logs("app-j1", "done");
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;

    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing, "removed without a `Remove`");
    let sent = ends(&test).await;
    assert_eq!((sent.len(), sent[0].end.code, sent[0].end.logs.as_str()), (1, Some(0), "done\n"));
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.end.as_ref()), (Phase::Removed, Some(&sent[0].end)));
    assert!(test.pending(&job).await.is_empty(), "no poll left");

    let calls = methods(&fake).len();
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await, state);
    assert_eq!(methods(&fake).len(), calls, "the runtime is not asked");
    assert_eq!(ends(&test).await.len(), 1, "no second end");
    assert!(test.failures().await.is_empty());
}

/// Scenario: `remove_on_end` off: the container stays until `Remove`.
#[tokio::test(start_paused = true)]
async fn with_remove_on_end_off_an_ended_container_stays_until_remove() {
    let fake = FakeRuntime::new();
    let mut settings = defaults();
    settings.remove_on_end = false;
    let test = networked(&fake, settings).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(3600 * SECOND).await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Exited { code: 0 });
    assert!(has_network(&fake).await);
    let state: State = test.state(&job).await;
    assert_eq!((state.goal, state.phase, state.armed), (Some(Goal::Run), Phase::Ended, None));

    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing);
    assert!(!has_network(&fake).await);
}

/// Scenario: A container that never started is removed at its end too, with the network its job got.
#[tokio::test(start_paused = true)]
async fn a_container_that_never_started_is_removed_with_its_network() {
    let fake = FakeRuntime::new();
    let test = networked(&fake, defaults()).await;
    let job = container(&test, "j1", "alpine:3").await;
    fake.fail_next(Method::Start, ErrorKind::InvalidSpec);
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.end.unwrap().kind), (Phase::Removed, Some(FailureKind::NotStarted)));
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing);
    assert!(!has_network(&fake).await);
}

/// Checks that `app-j1` is there with `status` after an hour, its job ended with `kind`, and that `Remove` removes it.
async fn assert_stays_until_remove(
    test: &TestActors,
    fake: &FakeRuntime,
    job: &Container<TestJob>,
    kind: Option<FailureKind>,
    status: ContainerStatus,
) {
    test.advance_time_by(3600 * SECOND).await;
    let state: State = test.state(job).await;
    assert_eq!((state.phase, state.armed, state.end.unwrap().kind), (Phase::Ended, None, kind));
    assert_eq!(fake.inspect("app-j1").await.unwrap(), status);
    test.send(job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing);
    assert_eq!(ends(test).await.len(), 1, "one end");
}

/// Scenario: Docker is gone for some minutes and the job ends `runtimeErrors`, with or without a store. The container
/// goes on and exits: it has the only copy of its log and files, so it stays until `Remove`.
#[tokio::test(start_paused = true)]
async fn a_container_that_ended_with_runtime_errors_stays_until_remove() {
    for store in [None, Some(MemoryOutputStore::new())] {
        let fake = FakeRuntime::new();
        let runtime = Arc::new(fake.clone());
        let test = TestActors::builder()
            .with(move |node| {
                let actor = ContainerActor::new(TestJob::plain(), runtime, defaults());
                let actor = match store {
                    Some(store) => actor.with_store(Arc::new(store)),
                    None => actor,
                };
                node.host(actor).host(WatcherActor)
            })
            .build()
            .await
            .unwrap();
        test.create(&Watcher, &Ends::default()).await;
        let job = container(&test, "j1", "alpine:3").await;
        test.send(&job, start()).await;
        test.run_until_idle().await;
        for method in [Method::Inspect, Method::List, Method::Logs] {
            fake.fail_always(method, ErrorKind::DaemonUnavailable);
        }
        test.advance_time_by(600 * SECOND).await;
        assert_eq!(ends(&test).await.len(), 1);
        fake.clear_failures();
        let exited = ContainerStatus::Exited { code: 0 };
        fake.exit_with("app-j1", exited.clone());
        assert_stays_until_remove(&test, &fake, &job, Some(FailureKind::RuntimeErrors), exited).await;
    }
}

/// Scenario: The log cannot be read, however often it is tried: the container, which has it, stays until `Remove`. A
/// log the runtime can never read is no reason to keep it.
#[tokio::test(start_paused = true)]
async fn a_container_whose_log_was_not_read_stays_until_remove() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, defaults()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.fail_always(Method::Logs, ErrorKind::Other);
    let exited = ContainerStatus::Exited { code: 0 };
    fake.exit_with("app-j1", exited.clone());
    test.advance_time_by(600 * SECOND).await;
    let logs = ends(&test).await[0].end.logs.clone();
    assert!(logs.starts_with("(no logs: "), "{logs}");
    assert_stays_until_remove(&test, &fake, &job, None, exited).await;

    fake.clear_failures();
    fake.fail_always(Method::Logs, ErrorKind::Unsupported);
    let never = container(&test, "j2", "alpine:3").await;
    test.send(&never, start()).await;
    test.run_until_idle().await;
    fake.exit_with("app-j2", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(fake.inspect("app-j2").await.unwrap(), ContainerStatus::Missing);
}

/// Scenario: The network of that name is another owner's. A job that did not get it leaves it at its end: the network
/// has other flags, the job's spec was refused, the container's name was taken, or the job was stopped first.
#[tokio::test(start_paused = true)]
async fn an_end_leaves_a_network_the_job_did_not_get() {
    for case in ["flags", "spec", "taken", "stopped"] {
        let fake = FakeRuntime::new();
        let there = if case == "flags" { NetworkSpec::new("app-net") } else { run_network() };
        fake.ensure_network(&there).await.unwrap();
        if case == "taken" {
            fake.create(&labelled("app-j1", "alpine:3", "other-")).await.unwrap();
        }
        let test = networked(&fake, defaults()).await;
        let job = container(&test, "j1", if case == "spec" { "" } else { "alpine:3" }).await;
        test.send(&job, if case == "stopped" { ContainerMsg::Stop } else { start() }).await;
        test.advance_time_by(3600 * SECOND).await;
        let end = test.state::<_, State>(&job).await.end.expect(case);
        assert_eq!(end.outcome, if case == "stopped" { Outcome::Stopped } else { Outcome::Failed }, "{case}");
        assert!(has_network(&fake).await, "{case}");
        assert!(!methods(&fake).contains(&"remove_network"), "{case}: {:?}", methods(&fake));
    }
}

/// The message types of the outcomes listed under `prefix`, in the order they finished.
async fn listed(test: &TestActors, prefix: &str) -> Vec<String> {
    let page = test.system().outcomes(&OutcomesQuery::new().prefix(prefix).limit(500)).await.unwrap();
    page.items.into_iter().map(|o| o.envelope.message_type).collect()
}

/// Scenario: A poll. The armed poll carries `Retention::REMOVE_ON_DONE`: the polls that end `done` are not listed
/// among the container's outcomes, and its end is listed when the container ends.
#[tokio::test(start_paused = true)]
async fn the_polls_that_end_done_are_not_listed_and_the_end_is() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let first = test.pending(&job).await;
    let armed: Vec<_> = first.iter().map(|m| (m.message_type.as_str(), m.retention.clone())).collect();
    assert_eq!(armed, [("Poll", Some(Retention::REMOVE_ON_DONE))]);
    test.advance_time_by(5 * SECOND).await;
    let inspected = methods(&fake).into_iter().filter(|m| *m == "inspect").count();
    assert!(inspected > 2, "polls ran: {inspected}");
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(ends(&test).await.len(), 1);
    assert!(test.system().status(&first[0].id).await.unwrap().is_none(), "the first poll ended done, not listed");
    assert_eq!(listed(&test, "test.container/").await, ["Start"], "the polls are not listed");
    assert_eq!(listed(&test, "test.watcher/").await, ["Ended"], "the end is");
}

/// Scenario: A key that cannot name a container.
#[tokio::test(start_paused = true)]
async fn a_key_that_cannot_name_a_container_ends_failed_without_a_runtime_call() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "a/b", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let end = test.state::<_, State>(&job).await.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert!(end.reason.contains("\"a/b\""), "{}", end.reason);
    assert!(fake.calls().is_empty());
    assert_eq!(ends(&test).await[0].key, "a/b", "the key as given");

    // Nothing can have this name, so a removal removes nothing.
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
    assert!(fake.calls().is_empty());
}

/// Scenario: A repeated step starts one container: the runtime holds the running container a step made before its
/// commit was lost.
#[tokio::test(start_paused = true)]
async fn a_repeated_step_finds_the_container_its_lost_commit_made() {
    let fake = FakeRuntime::new();
    let mut before = own("app-j1", "alpine:3");
    before.labels.insert("made".into(), "before".into());
    fake.create(&before).await.unwrap();
    fake.start("app-j1").await.unwrap();
    fake.set_logs("app-j1", "first run");
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;

    let kept = fake.list(&Label::new("made", "before")).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!((kept[0].name.as_str(), &kept[0].status), ("app-j1", &ContainerStatus::Running));
    assert!(fake.list(&Label::new("made", "actor")).await.unwrap().is_empty(), "no second container");
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);

    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let end = test.state::<_, State>(&job).await.end.unwrap();
    assert_eq!((end.outcome, end.code, end.logs.as_str()), (Outcome::Exited, Some(0), "first run\n"));
}

/// The containers that are not the actor's: another job's with a longer prefix, and one without the label, each
/// running, exited and created.
fn others() -> Vec<(ContainerSpec, ContainerStatus)> {
    let exited = ContainerStatus::Exited { code: 0 };
    [labelled("app-build-7", "alpine:3", "app-build-"), ContainerSpec::new("app-build-7", "alpine:3")]
        .into_iter()
        .flat_map(|spec| {
            [ContainerStatus::Running, exited.clone(), ContainerStatus::Created].map(|status| (spec.clone(), status))
        })
        .collect()
}

/// Makes the container of `spec` with `status`.
async fn make(fake: &FakeRuntime, spec: &ContainerSpec, status: &ContainerStatus) {
    fake.create(spec).await.unwrap();
    if *status != ContainerStatus::Created {
        fake.start(&spec.name).await.unwrap();
    }
    if matches!(status, ContainerStatus::Exited { .. }) {
        fake.exit_with(&spec.name, status.clone());
    }
}

/// Checks that `job` ended `notStarted` with a reason that names the container.
async fn assert_name_taken(test: &TestActors, job: &Container<TestJob>) {
    let end = test.state::<_, State>(job).await.end.unwrap();
    assert_eq!((end.outcome, end.kind, end.logs.as_str()), (Outcome::Failed, Some(FailureKind::NotStarted), ""));
    // Word for word: the removal knows a taken name by this text, also in an end saved by an earlier version.
    let reason = "the container name app-build-7 is taken: the container that has it does not carry the label \
                  cicada.container.prefix=app-";
    assert_eq!(end.reason, reason);
}

/// A container of the actor's name that is not its own: the start fails, and a later removal leaves it as it is.
#[tokio::test(start_paused = true)]
async fn a_container_of_another_job_is_not_adopted_and_a_remove_leaves_it() {
    for (spec, status) in others() {
        let fake = FakeRuntime::new();
        make(&fake, &spec, &status).await;
        let made = methods(&fake).len();
        let test = harness(&fake, settings()).await;
        let job = container(&test, "build-7", "alpine:3").await;
        test.send(&job, start()).await;
        test.run_until_idle().await;
        assert_name_taken(&test, &job).await;
        assert_eq!(ends(&test).await.len(), 1);
        test.send(&job, ContainerMsg::Remove).await;
        test.run_until_idle().await;
        assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
        assert_eq!(
            methods(&fake)[made..],
            ["inspect", "list", "inspect", "list", "inspect"],
            "{status:?}: only looked at"
        );
        assert_eq!(fake.inspect("app-build-7").await.unwrap(), status, "still there");
        assert!(test.failures().await.is_empty());
    }
}

/// A `Stop` and a `Remove` before any `Start` leave another job's container of that name alone.
#[tokio::test(start_paused = true)]
async fn a_stop_or_remove_before_the_start_leaves_another_jobs_container() {
    for (spec, status) in others() {
        for message in [ContainerMsg::Stop, ContainerMsg::Remove] {
            let fake = FakeRuntime::new();
            make(&fake, &spec, &status).await;
            let test = harness(&fake, settings()).await;
            let job = container(&test, "build-7", "alpine:3").await;
            test.send(&job, message).await;
            test.run_until_idle().await;
            assert_name_taken(&test, &job).await;
            assert_eq!(fake.inspect("app-build-7").await.unwrap(), status, "still there");
        }
    }
}

/// The actor's own container is removed by a sweep between the look at it and the look at its label: the name is free,
/// not taken, and the job starts.
#[tokio::test(start_paused = true)]
async fn an_own_container_swept_during_the_create_step_is_made_again() {
    for status in [ContainerStatus::Created, ContainerStatus::Running] {
        let fake = FakeRuntime::new();
        make(&fake, &own("app-j1", "alpine:3"), &status).await;
        let runtime = SweptAfterInspect { fake: fake.clone(), removed: AtomicBool::new(false) };
        let test = harness_on(Arc::new(runtime), settings(), TestJob::plain()).await;
        let job = container(&test, "j1", "alpine:3").await;
        test.send(&job, start()).await;
        test.run_until_idle().await;
        let state: State = test.state(&job).await;
        assert_eq!((state.phase, state.end), (Phase::Started, None), "{status:?}");
        assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    }
}

/// Another job makes a container of that name while this one's create runs, such as during its pull: the create
/// conflicts, and the name is taken.
#[tokio::test(start_paused = true)]
async fn a_container_another_job_makes_during_the_create_is_not_adopted() {
    let fake = FakeRuntime::new();
    let test = harness_on(Arc::new(Overtaken { fake: fake.clone() }), settings(), TestJob::plain()).await;
    let job = container(&test, "build-7", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    assert_name_taken(&test, &job).await;
    assert_eq!(fake.inspect("app-build-7").await.unwrap(), ContainerStatus::Created, "not started");
}

/// A conflict of the create without another job's container, such as one removed since, is counted and tried again.
#[tokio::test(start_paused = true)]
async fn another_conflict_of_the_create_is_tried_again() {
    let fake = FakeRuntime::new();
    fake.fail_next(Method::Create, ErrorKind::Conflict);
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.errors, 1);
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
}

/// Scenario: Stop before start.
#[tokio::test(start_paused = true)]
async fn a_stop_before_the_start_makes_nothing_and_the_start_gets_the_end() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, ContainerMsg::Stop).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    let end = state.end.clone().unwrap();
    assert_eq!((end.outcome, end.code, end.kind, end.logs.as_str()), (Outcome::Stopped, None, None, ""));
    assert_eq!((state.goal, state.errors), (Some(Goal::Stop), 0));
    assert_eq!(methods(&fake), ["list", "inspect"]);
    assert!(ends(&test).await.is_empty(), "no target yet");

    test.send(&job, start()).await;
    test.run_until_idle().await;
    assert_eq!(methods(&fake), ["list", "inspect"], "nothing is created");
    assert_eq!(ends(&test).await, [ContainerEnded { key: "j1".into(), end }]);
    let state: State = test.state(&job).await;
    assert_eq!((state.goal, state.target.unwrap().message_type.as_str()), (Some(Goal::Stop), "Ended"));
    assert!(test.pending(&job).await.is_empty());
}

/// Scenario: Remove with no start.
#[tokio::test(start_paused = true)]
async fn a_remove_with_no_start_ends_stopped_and_removes_nothing() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!(state.end.unwrap().outcome, Outcome::Stopped);
    assert_eq!((state.phase, state.errors, state.armed), (Phase::Removed, 0, None));
    assert_eq!(methods(&fake), ["list", "inspect", "list", "inspect"], "only looked at");
    assert!(test.failures().await.is_empty());
}

/// Scenario: A missing image, and a spec the runtime refuses: `notStarted`.
#[tokio::test(start_paused = true)]
async fn a_missing_image_ends_failed_at_the_first_poll() {
    for (kind, reason) in [(ErrorKind::ImageNotFound, "image not found"), (ErrorKind::InvalidSpec, "invalid spec")] {
        let fake = FakeRuntime::new();
        fake.fail_next(Method::Create, kind);
        let test = harness(&fake, settings()).await;
        let job = container(&test, "j1", "nope:1").await;
        test.send(&job, start()).await;
        test.run_until_idle().await;
        let state: State = test.state(&job).await;
        let end = state.end.unwrap();
        assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
        assert!(end.reason.starts_with(reason), "{}", end.reason);
        assert_eq!((state.errors, state.armed), (0, None), "no backoff");
        test.advance_time_by(120 * SECOND).await;
        assert_eq!(methods(&fake), ["inspect", "create"], "no further create");
    }
}

/// A spec the job refuses ends the container `failed` with its text, and nothing is made.
#[tokio::test(start_paused = true)]
async fn a_spec_the_job_refuses_ends_failed_with_its_text() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let end = test.state::<_, State>(&job).await.end.unwrap();
    assert_eq!(
        (end.outcome, end.kind, end.reason.as_str()),
        (Outcome::Failed, Some(FailureKind::NotStarted), "no image")
    );
    assert_eq!(methods(&fake), ["inspect"], "nothing is made");
}

/// Scenario: Remove after the exit: the end with its logs is recorded before the removal, and sent once.
#[tokio::test(start_paused = true)]
async fn a_remove_after_the_exit_removes_without_a_second_end() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.set_logs("app-j1", "bye");
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;

    assert_eq!(methods(&fake), ["inspect", "create", "start", "inspect", "list", "logs", "list", "remove"]);
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing);
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.end.unwrap().logs.as_str()), (Phase::Removed, "bye\n"));
    assert_eq!(ends(&test).await.len(), 1);

    let calls = fake.calls().len();
    test.send(&job, ContainerMsg::Remove).await;
    test.send(&job, ContainerMsg::Check).await;
    test.run_until_idle().await;
    assert_eq!(fake.calls().len(), calls, "no work left");
    assert!(test.pending(&job).await.is_empty());
}

/// Remove while it runs: it is stopped, its end recorded with the stop's code and its logs, then it is removed.
#[tokio::test(start_paused = true)]
async fn a_remove_while_it_runs_stops_records_and_removes() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.set_logs("app-j1", "working");
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(methods(&fake), ["inspect", "create", "start", "list", "stop", "inspect", "logs", "list", "remove"]);
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.code, end.kind, end.logs.as_str()), (Outcome::Stopped, Some(143), None, "working\n"));
    assert_eq!(state.phase, Phase::Removed);
    assert_eq!(ends(&test).await.len(), 1);
}

/// Scenario: An unknown target type.
#[tokio::test(start_paused = true)]
async fn an_end_refused_by_an_unknown_target_type_is_saved_as_undelivered() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    let to = ActorAddress::parse("nobody.home/x").unwrap();
    test.send(&job, ContainerMsg::Start { to, message_type: "Ended".into(), progress_type: None }).await;
    test.run_until_idle().await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 1 });
    test.advance_time_by(2 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!(state.end.unwrap().outcome, Outcome::Exited);
    assert!(state.undelivered.is_some_and(|why| !why.is_empty()));

    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing);
    assert!(test.failures().await.is_empty(), "no poll fails");
}

/// Scenario: The deadline passes.
#[tokio::test(start_paused = true)]
async fn a_container_past_its_deadline_is_stopped_and_ends_timed_out() {
    let fake = FakeRuntime::new();
    let mut settings = settings();
    settings.timeout = Some(60 * SECOND);
    let test = harness(&fake, settings).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let deadline = test.state::<_, State>(&job).await.deadline.unwrap();
    assert_eq!(deadline, time::add(test.now(), 60 * SECOND).unwrap());

    test.advance_time_by(58 * SECOND).await;
    assert!(test.state::<_, State>(&job).await.end.is_none(), "it still runs before the deadline");
    test.advance_time_by(2 * SECOND).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.code, end.kind), (Outcome::TimedOut, Some(143), None));
    assert_eq!(state.goal, Some(Goal::Stop));
    assert!(fake.calls().iter().any(|call| matches!(call, Call::Stop { grace, .. } if *grace == 10 * SECOND)));
}

/// Scenario: Too many errors in a row: the polls wait longer after each error, and the third ends it `failed`.
#[tokio::test(start_paused = true)]
async fn errors_in_a_row_back_off_and_end_failed_at_the_maximum() {
    let fake = FakeRuntime::new();
    let mut settings = settings();
    settings.max_errors = 3;
    let test = harness(&fake, settings).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.fail_always(Method::Inspect, ErrorKind::DaemonUnavailable);

    let wait = |state: &State, now: Timestamp| time::between(now, state.due.unwrap());
    test.advance_time_by(2 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, wait(&state, test.now())), (1, 4 * SECOND));
    test.advance_time_by(4 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, wait(&state, test.now())), (2, 8 * SECOND));
    test.advance_time_by(7 * SECOND).await;
    assert!(test.state::<_, State>(&job).await.end.is_none(), "still waiting");
    test.advance_time_by(SECOND).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::RuntimeErrors)));
    assert!(end.reason.contains("3 times in a row") && end.reason.contains("daemon unavailable"), "{}", end.reason);
    assert_eq!((state.errors, state.armed), (0, None));
    assert!(test.failures().await.is_empty(), "no turn fails");
    assert_eq!(ends(&test).await.len(), 1);
}

/// A removal keeps trying past the maximum errors in a row, at the longest backoff, and an error resets on success.
#[tokio::test(start_paused = true)]
async fn a_removal_keeps_trying_past_the_maximum() {
    let fake = FakeRuntime::new();
    let mut settings = settings();
    settings.max_errors = 2;
    let test = harness(&fake, settings).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    fake.fail_always(Method::Remove, ErrorKind::DaemonUnavailable);
    test.send(&job, ContainerMsg::Remove).await;
    test.advance_time_by(300 * SECOND).await;
    let state: State = test.state(&job).await;
    assert!(state.errors > 2, "{}", state.errors);
    assert_eq!((state.phase, time::between(test.now(), state.due.unwrap()) <= 60 * SECOND), (Phase::Ended, true));
    fake.clear_failures();
    test.advance_time_by(60 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors), (Phase::Removed, 0));
}

/// The network `app-net`, internal and isolated, as a run's own.
fn run_network() -> NetworkSpec {
    let mut network = NetworkSpec::new("app-net");
    network.internal = true;
    network.isolated = true;
    network
}

/// A node that hosts the test job with the network [`run_network`] on `fake` with `settings`.
async fn networked(fake: &FakeRuntime, settings: ContainerSettings) -> TestActors {
    let job = TestJob { networks: vec![run_network()], ..TestJob::plain() };
    harness_on(Arc::new(fake.clone()), settings, job).await
}

async fn has_network(fake: &FakeRuntime) -> bool {
    fake.inspect_network("app-net").await.unwrap().is_some()
}

/// Scenario: The network before the container. A create that fails and runs again ensures it again.
#[tokio::test(start_paused = true)]
async fn a_jobs_network_is_ensured_before_each_create() {
    let fake = FakeRuntime::new();
    let test = networked(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    fake.fail_next(Method::Create, ErrorKind::DaemonUnavailable);
    test.send(&job, start()).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.errors, 1);
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(methods(&fake), ["inspect", "ensure_network", "create", "inspect", "ensure_network", "create", "start"]);
    assert_eq!(fake.calls()[1], Call::EnsureNetwork(run_network()));
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
    assert!(has_network(&fake).await);
}

/// Scenario: Remove after the exit, with a network: the container is removed, then the network.
#[tokio::test(start_paused = true)]
async fn remove_removes_the_network_after_the_container() {
    let fake = FakeRuntime::new();
    let test = networked(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(methods(&fake)[7..], ["list", "remove", "remove_network"]);
    assert!(!has_network(&fake).await);
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors, state.end.unwrap().outcome), (Phase::Removed, 0, Outcome::Exited));
    assert_eq!(ends(&test).await.len(), 1);
}

/// Scenario: The last container removes the network. `InUse` and `Absent` are no errors.
#[tokio::test(start_paused = true)]
async fn the_last_container_of_a_shared_network_removes_it() {
    let fake = FakeRuntime::new();
    let test = networked(&fake, settings()).await;
    let (first, second) = (container(&test, "j1", "alpine:3").await, container(&test, "j2", "alpine:3").await);
    test.send(&first, start()).await;
    test.send(&second, start()).await;
    test.run_until_idle().await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    test.send(&first, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert!(has_network(&fake).await, "j2 still runs on it");
    let state: State = test.state(&first).await;
    assert_eq!((state.phase, state.errors), (Phase::Removed, 0));

    test.send(&second, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert!(!has_network(&fake).await, "the last one removed it");
    let state: State = test.state(&second).await;
    assert_eq!((state.phase, state.errors, state.end.unwrap().outcome), (Phase::Removed, 0, Outcome::Stopped));

    let third = container(&test, "j3", "alpine:3").await;
    test.send(&third, start()).await;
    test.run_until_idle().await;
    fake.exit_with("app-j3", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(fake.remove_network("app-net").await.unwrap(), NetworkRemoval::Removed, "an exited one keeps none");
    test.send(&third, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    let state: State = test.state(&third).await;
    assert_eq!((state.phase, state.errors), (Phase::Removed, 0), "Absent is no error");
    assert!(test.failures().await.is_empty());
}

/// Scenarios: A runtime without isolated networks, and Used-up address pools (Docker's answer is a `Conflict`).
#[tokio::test(start_paused = true)]
async fn a_network_the_runtime_refuses_ends_not_started_and_creates_nothing() {
    for kind in [ErrorKind::Unsupported, ErrorKind::InvalidSpec, ErrorKind::Conflict] {
        let fake = FakeRuntime::new();
        let test = networked(&fake, settings()).await;
        let job = container(&test, "j1", "alpine:3").await;
        fake.fail_next(Method::EnsureNetwork, kind);
        test.send(&job, start()).await;
        test.run_until_idle().await;
        let end = test.state::<_, State>(&job).await.end.unwrap();
        assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)), "{kind:?}");
        assert!(end.reason.contains("scripted failure of EnsureNetwork"), "{}", end.reason);
        assert_eq!(methods(&fake), ["inspect", "ensure_network"], "{kind:?}: no container");
        assert_eq!(ends(&test).await.len(), 1);
    }
}

/// Another error of `ensure_network` counts and backs off, and the next poll goes on.
#[tokio::test(start_paused = true)]
async fn another_error_of_a_network_backs_off_and_the_next_poll_starts_it() {
    let fake = FakeRuntime::new();
    let test = networked(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    fake.fail_next(Method::EnsureNetwork, ErrorKind::DaemonUnavailable);
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors, state.end.is_none()), (Phase::New, 1, true));
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
}

/// Scenario: A network removal that keeps failing. The container's own removal errors do not count against it: once
/// the container is gone, its errors count from 0, and at the maximum the actor ends `Removed`, the network left.
#[tokio::test(start_paused = true)]
async fn a_network_removal_that_keeps_failing_ends_removed_at_the_maximum() {
    let fake = FakeRuntime::new();
    let mut settings = settings();
    settings.max_errors = 3;
    let test = networked(&fake, settings).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    fake.fail_next(Method::Remove, ErrorKind::DaemonUnavailable);
    fake.fail_next(Method::Remove, ErrorKind::DaemonUnavailable);
    fake.fail_always(Method::RemoveNetwork, ErrorKind::DaemonUnavailable);
    test.send(&job, ContainerMsg::Remove).await;
    test.advance_time_by(600 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors, state.armed), (Phase::Removed, 0, None));
    let calls = methods(&fake);
    let count = |method: &str| calls.iter().filter(|m| **m == method).count();
    assert_eq!((count("remove"), count("remove_network")), (3, 3), "two failed removals, then three of the network");
    fake.clear_failures();
    assert!(has_network(&fake).await, "left to the operator");
    assert!(test.failures().await.is_empty());
}

/// A job without networks removes only its container: no network call.
#[tokio::test(start_paused = true)]
async fn a_job_without_networks_makes_and_removes_none() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(methods(&fake), ["inspect", "create", "start", "inspect", "list", "logs", "list", "remove"]);
}

/// A `Start` whose message type the state decoder would refuse, sent from code past the schema, is refused for good
/// with nothing saved, and the actor still takes messages.
#[tokio::test(start_paused = true)]
async fn a_start_with_a_message_type_out_of_bounds_is_refused_and_saves_nothing() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    let before = test.state_json(&job).await.unwrap();
    let to = Watcher.address().unwrap();
    // A NUL never gets this far: the core refuses it at the send.
    for message_type in [String::new(), "E".repeat(201)] {
        let sent = test.send(&job, ContainerMsg::Start { to: to.clone(), message_type, progress_type: None }).await;
        test.run_until_idle().await;
        let outcome = test.outcome(&sent).await.unwrap();
        assert_eq!(outcome.envelope.attempt, 1, "refused for good");
        assert!(outcome.error.unwrap_or_default().contains("messageType must be"));
        assert_eq!(test.state_json(&job).await.unwrap(), before, "nothing saved");
    }
    assert!(fake.calls().is_empty());

    test.send(&job, start()).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.target.unwrap().message_type.as_str()), (Phase::Started, "Ended"));
}

/// Errors reset only when a whole step completes: logs that never can be read count on every poll, and at the limit
/// the end is saved with `(no logs: …)`.
#[tokio::test(start_paused = true)]
async fn logs_that_always_fail_end_at_the_limit_without_logs() {
    let fake = FakeRuntime::new();
    let mut settings = settings();
    settings.max_errors = 3;
    let test = harness(&fake, settings).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.fail_always(Method::Logs, ErrorKind::DaemonUnavailable);
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 2 });
    test.advance_time_by(6 * SECOND).await;
    assert_eq!(test.state::<_, State>(&job).await.errors, 2, "the inspects do not reset the count");
    test.advance_time_by(8 * SECOND).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.code), (Outcome::Exited, Some(2)));
    assert!(end.logs.starts_with("(no logs: daemon unavailable"), "{}", end.logs);
    assert_eq!((state.errors, state.armed), (0, None));
    assert_eq!(ends(&test).await.len(), 1);
}

/// Scenario: An ended container without logs. A log the runtime can never read (`Unsupported`) ends the end at once
/// with `(no logs: …)`: not counted as an error, the read not retried.
#[tokio::test(start_paused = true)]
async fn logs_the_runtime_cannot_read_end_at_once_without_logs() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.fail_always(Method::Logs, ErrorKind::Unsupported);
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    let before = fake.calls().len();
    test.advance_time_by(2 * SECOND).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.code), (Outcome::Exited, Some(0)));
    assert!(end.logs.starts_with("(no logs: unsupported"), "{}", end.logs);
    assert_eq!((state.errors, state.armed), (0, None));
    assert_eq!(methods(&fake)[before..], ["inspect", "list", "logs"], "one read, no retry");
    assert_eq!(ends(&test).await.len(), 1);
}

/// `Other` from a log read, which a passing daemon error gives too, still counts and is retried.
#[tokio::test(start_paused = true)]
async fn other_from_a_log_read_is_still_counted_and_retried() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.fail_next(Method::Logs, ErrorKind::Other);
    fake.set_logs("app-j1", "bye\n");
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, state.end.is_none()), (1, true), "counted, no end yet");
    test.advance_time_by(10 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, state.end.unwrap().logs.as_str()), (0, "bye\n"), "the retry read the logs");
}

/// With the goal `Remove`, an unreadable log ends the container at once and the removal goes on as before.
#[tokio::test(start_paused = true)]
async fn an_unreadable_log_does_not_hold_up_a_removal() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.fail_always(Method::Logs, ErrorKind::Unsupported);
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 3 });
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!(state.phase, Phase::Removed);
    let end = state.end.unwrap();
    assert_eq!(end.code, Some(3));
    assert!(end.logs.starts_with("(no logs: unsupported"), "{}", end.logs);
    assert_eq!(ends(&test).await.len(), 1);
}

/// A started container the runtime reports as created, whose start always fails, ends `failed` at the limit.
#[tokio::test(start_paused = true)]
async fn a_created_container_whose_start_always_fails_ends_failed_at_the_limit() {
    let fake = FakeRuntime::new();
    fake.create(&own("app-j1", "alpine:3")).await.unwrap();
    fake.fail_always(Method::Start, ErrorKind::Other);
    let mut settings = settings();
    settings.max_errors = 3;
    let test = harness(&fake, settings).await;
    let job = Container::<TestJob>::named("j1");
    let mut state = ContainerState::new(Run { image: "alpine:3".into() });
    state.goal = Some(Goal::Run);
    state.phase = Phase::Started;
    test.create(&job, &state).await;
    test.send(&job, ContainerMsg::Check).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.errors, 1);
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(test.state::<_, State>(&job).await.errors, 2, "the inspects do not reset the count");
    test.advance_time_by(8 * SECOND).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::RuntimeErrors)));
    assert!(end.reason.contains("3 times in a row"), "{}", end.reason);
    assert_eq!(methods(&fake).iter().filter(|m| **m == "start").count(), 3);
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created);
}

/// Scenario: A purged poll comes back on `Check`, and the container is followed to its end.
#[tokio::test(start_paused = true)]
async fn a_purged_poll_comes_back_on_check() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let address = job.address().unwrap();
    assert_eq!(test.system().purge_mailbox(&address).await.unwrap(), Some(1));
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(60 * SECOND).await;
    assert!(test.state::<_, State>(&job).await.end.is_none(), "the poll is lost");

    test.send(&job, ContainerMsg::Check).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!(state.end.unwrap().outcome, Outcome::Exited);
    assert_eq!(ends(&test).await.len(), 1);
}

/// A goal asked again replaces the armed poll and keeps its due time; a stale poll is ignored.
#[tokio::test(start_paused = true)]
async fn a_goal_asked_again_keeps_the_backoff() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let before: State = test.state(&job).await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let after: State = test.state(&job).await;
    assert_ne!(after.armed, before.armed, "a fresh poll");
    assert_eq!(after.due, before.due, "due when the old one was");
    assert_eq!(test.pending(&job).await.len(), 1, "the old one is cancelled");
    test.send(&job, ContainerMsg::Poll).await;
    test.run_until_idle().await;
    assert_eq!(methods(&fake), ["inspect", "create", "start"], "a poll that is not armed does nothing");
}

/// Scenario: A NUL in the logs.
#[tokio::test(start_paused = true)]
async fn a_nul_in_the_logs_is_stored_as_the_replacement_character_within_the_caps() {
    let fake = FakeRuntime::new();
    let mut settings = settings();
    settings.log_bytes = 16;
    let test = harness(&fake, settings).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    fake.set_logs("app-j1", format!("{}\nend\0of it", "x".repeat(100)));
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let logs = test.state::<_, State>(&job).await.end.unwrap().logs;
    assert_eq!(logs, "xxx\nend\u{FFFD}of it\n", "the last line whole, then the last 16 bytes");
    assert!(logs.len() <= 16);
}

/// Scenario: A lost commit after start: the running container is adopted with a fresh deadline, and neither `spec`
/// nor `inputs`, which now fail, is called.
#[tokio::test(start_paused = true)]
async fn a_lost_commit_after_the_start_adopts_the_running_container() {
    let fake = FakeRuntime::new();
    fake.create(&own("app-j1", "alpine:3")).await.unwrap();
    fake.start("app-j1").await.unwrap();
    let mut settings = settings();
    settings.timeout = Some(60 * SECOND);
    let test = harness_on(Arc::new(fake.clone()), settings, with(Err("no inputs today".to_owned()))).await;
    // An empty image makes the job's `spec` fail.
    let job = container(&test, "j1", "").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.end, state.errors), (Phase::Started, None, 0), "adopted, no notStarted end");
    assert_eq!(state.deadline, Some(time::add(test.now(), 60 * SECOND).unwrap()), "a fresh deadline");
    assert_eq!(methods(&fake)[2..], ["inspect", "list"], "no create, copies or start");

    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let end = test.state::<_, State>(&job).await.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Exited, None));
}

/// Scenario: Kinds of failure: a start refused with `InvalidSpec` ends `notStarted` in the poll that tried it, without
/// reading logs or backing off.
#[tokio::test(start_paused = true)]
async fn a_refused_start_ends_not_started_at_once() {
    let fake = FakeRuntime::new();
    fake.fail_next(Method::Start, ErrorKind::InvalidSpec);
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.kind, end.logs.as_str()), (Outcome::Failed, Some(FailureKind::NotStarted), ""));
    assert!(end.reason.starts_with("invalid spec: scripted failure of Start"), "{}", end.reason);
    assert_eq!((state.errors, state.armed), (0, None), "no backoff");
    test.advance_time_by(120 * SECOND).await;
    assert_eq!(methods(&fake), ["inspect", "create", "start"], "no logs, no retry");
    assert_eq!(ends(&test).await.len(), 1);
}

/// A started container that the runtime reports `Created`, whose start it refuses with `InvalidSpec`, ends
/// `notStarted` too.
#[tokio::test(start_paused = true)]
async fn a_refused_start_of_a_created_container_being_followed_ends_not_started() {
    let fake = FakeRuntime::new();
    fake.create(&own("app-j1", "alpine:3")).await.unwrap();
    fake.fail_next(Method::Start, ErrorKind::InvalidSpec);
    let test = harness(&fake, settings()).await;
    let job = Container::<TestJob>::named("j1");
    let mut state = ContainerState::new(Run { image: "alpine:3".into() });
    state.goal = Some(Goal::Run);
    state.phase = Phase::Started;
    test.create(&job, &state).await;
    test.send(&job, ContainerMsg::Check).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert_eq!((state.errors, state.armed), (0, None));
    assert_eq!(methods(&fake)[1..], ["inspect", "list", "start"]);
}

/// Scenario: Kinds of failure, of a started container: `Failed` with `OUT_OF_MEMORY` is `outOfMemory`, with any other
/// reason `runtimeEnded`, and `Missing` is `missing`; each keeps the runtime's code and reason.
#[tokio::test(start_paused = true)]
async fn the_runtimes_failures_of_a_started_container_have_their_kinds() {
    let failed = |reason: &str| Some(ContainerStatus::Failed { code: Some(137), reason: reason.into() });
    let cases = [
        (failed(OUT_OF_MEMORY), FailureKind::OutOfMemory, Some(137), "out of memory"),
        (failed("dead"), FailureKind::RuntimeEnded, Some(137), "dead"),
        (failed("Out of memory"), FailureKind::RuntimeEnded, Some(137), "Out of memory"),
        (None, FailureKind::Missing, None, "the container went missing"),
    ];
    for (status, kind, code, reason) in cases {
        let fake = FakeRuntime::new();
        let test = harness(&fake, settings()).await;
        let job = container(&test, "j1", "alpine:3").await;
        test.send(&job, start()).await;
        test.run_until_idle().await;
        match status {
            Some(status) => fake.exit_with("app-j1", status),
            None => fake.remove("app-j1").await.unwrap(),
        }
        test.advance_time_by(2 * SECOND).await;
        let end = test.state::<_, State>(&job).await.end.unwrap();
        assert_eq!((end.outcome, end.kind, end.code, end.reason.as_str()), (Outcome::Failed, Some(kind), code, reason));
        assert_eq!(ends(&test).await[0].end, end);
    }
}

/// Scenario: A timeout per request: with 60 s in the settings, a request the job gives 10 s ends `timedOut` after
/// 10 s, one it gives 90 s after 90 s, one it gives none still runs after 120 s, and one it does not name gets 60 s.
#[tokio::test(start_paused = true)]
async fn each_request_gets_the_timeout_its_job_gives() {
    let fake = FakeRuntime::new();
    let mut settings = settings();
    settings.timeout = Some(60 * SECOND);
    let mut job = TestJob::plain();
    job.timeouts.insert("short:1".into(), Some(10 * SECOND));
    job.timeouts.insert("long:1".into(), Some(90 * SECOND));
    job.timeouts.insert("endless:1".into(), None);
    let test = harness_on(Arc::new(fake.clone()), settings, job).await;
    let mut containers = Vec::new();
    for (key, image) in [("short", "short:1"), ("long", "long:1"), ("endless", "endless:1"), ("plain", "alpine:3")] {
        let container = container(&test, key, image).await;
        test.send(&container, start()).await;
        containers.push(container);
    }
    test.run_until_idle().await;
    let started = test.now();
    let deadlines = async || {
        let mut deadlines = Vec::new();
        for container in &containers {
            let state: State = test.state(container).await;
            deadlines.push(state.deadline.map(|deadline| time::between(started, deadline)));
        }
        deadlines
    };
    assert_eq!(deadlines().await, [Some(10 * SECOND), Some(90 * SECOND), None, Some(60 * SECOND)]);

    let outcome = async |container: &Container<TestJob>| test.state::<_, State>(container).await.end.map(|e| e.outcome);
    test.advance_time_by(10 * SECOND).await;
    assert_eq!(outcome(&containers[0]).await, Some(Outcome::TimedOut));
    assert_eq!(outcome(&containers[1]).await, None);
    test.advance_time_by(50 * SECOND).await;
    assert_eq!(outcome(&containers[3]).await, Some(Outcome::TimedOut), "the settings' 60 s");
    assert_eq!(outcome(&containers[1]).await, None);
    test.advance_time_by(30 * SECOND).await;
    assert_eq!(outcome(&containers[1]).await, Some(Outcome::TimedOut));
    test.advance_time_by(30 * SECOND).await;
    assert_eq!(outcome(&containers[2]).await, None, "no limit");
    assert_eq!(fake.inspect("app-endless").await.unwrap(), ContainerStatus::Running);
}

/// A timeout past the largest instant gives the deadline `MAX_INSTANT`, not no limit.
#[tokio::test(start_paused = true)]
async fn a_deadline_past_the_largest_instant_is_capped() {
    let fake = FakeRuntime::new();
    let mut job = TestJob::plain();
    job.timeouts.insert("alpine:3".into(), Some(Duration::MAX));
    job.timeouts.insert("busybox:1".into(), Some(Duration::from_secs(9000 * 365 * 24 * 3600)));
    let test = harness_on(Arc::new(fake.clone()), settings(), job).await;
    for (key, image) in [("j1", "alpine:3"), ("j2", "busybox:1")] {
        let container = container(&test, key, image).await;
        test.send(&container, start()).await;
        test.run_until_idle().await;
        let state: State = test.state(&container).await;
        assert_eq!((state.phase, state.deadline), (Phase::Started, Some(MAX_INSTANT)), "{image}");
    }
}

/// Writes the runtime of `$ty`, a wrapper of the fake in its field `fake`, with every method but `create`, `inspect`
/// and `make_dirs` passed to the fake, and the methods given in braces.
macro_rules! wrapper {
    ($ty:ty { $($methods:tt)* }) => {
        #[async_trait]
        impl ContainerRuntime for $ty {
            async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
                self.fake.copy_in(name, files).await
            }
            async fn start(&self, name: &str) -> Result<(), ContainerError> {
                self.fake.start(name).await
            }
            async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError> {
                self.fake.logs(name, tail_lines).await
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
            $($methods)*
        }
    };
}

/// A host's runtime written before `make_dirs`: the fake, with the trait's default `make_dirs`, which fails with
/// `Unsupported`.
struct Older {
    fake: FakeRuntime,
}

wrapper!(Older {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.fake.create(spec).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
});

/// The fake, where someone else removes the container once, just before the `at`-th inspect (from 1).
struct Removing {
    fake: FakeRuntime,
    at: usize,
    inspects: AtomicUsize,
}

impl Removing {
    /// The runtime of `fake`, which removes the container before the `at`-th inspect.
    fn runtime(fake: &FakeRuntime, at: usize) -> Arc<dyn ContainerRuntime> {
        Arc::new(Self { fake: fake.clone(), at, inspects: Default::default() })
    }
}

wrapper!(Removing {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.fake.create(spec).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        if self.inspects.fetch_add(1, Ordering::SeqCst) + 1 == self.at {
            self.fake.remove(name).await?;
        }
        self.fake.inspect(name).await
    }
    async fn make_dirs(&self, name: &str, dirs: &[CopyDir]) -> Result<(), ContainerError> {
        self.fake.make_dirs(name, dirs).await
    }
});

/// The fake, where someone else removes the container right after its first create.
struct Vanishing {
    fake: FakeRuntime,
    removed: AtomicBool,
}

wrapper!(Vanishing {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.fake.create(spec).await?;
        if !self.removed.swap(true, Ordering::SeqCst) {
            self.fake.remove(&spec.name).await?;
        }
        Ok(())
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
    async fn make_dirs(&self, name: &str, dirs: &[CopyDir]) -> Result<(), ContainerError> {
        self.fake.make_dirs(name, dirs).await
    }
});

/// The fake, where someone else removes the container once, right after the first inspect read it.
struct SweptAfterInspect {
    fake: FakeRuntime,
    removed: AtomicBool,
}

wrapper!(SweptAfterInspect {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.fake.create(spec).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        let status = self.fake.inspect(name).await?;
        if !self.removed.swap(true, Ordering::SeqCst) {
            self.fake.remove(name).await?;
        }
        Ok(status)
    }
});

/// The fake, where another job makes the container just before each create.
struct Overtaken {
    fake: FakeRuntime,
}

wrapper!(Overtaken {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.fake.create(&labelled(&spec.name, "alpine:3", "app-build-")).await?;
        self.fake.create(spec).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
});

/// The folder `/out` at `0o777` and the file `/in/config.json`, which holds the secret.
fn out_and_config() -> Inputs {
    let mut inputs = Inputs::default();
    let mut out = CopyDir::new("/out");
    out.mode = 0o777;
    inputs.dirs.push(out);
    inputs.files.push(CopyFile::new("/in/config.json", SECRET));
    inputs
}

/// The test job with `inputs`.
fn with(inputs: Result<Inputs, String>) -> TestJob {
    TestJob { inputs, ..TestJob::plain() }
}

/// A started container of the job `j1` with `inputs` on `runtime`, after its first poll.
async fn started_with(runtime: Arc<dyn ContainerRuntime>, inputs: Inputs) -> (TestActors, Container<TestJob>) {
    let test = harness_on(runtime, settings(), with(Ok(inputs))).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    (test, job)
}

/// Scenario: Inputs before start: the folders, then the files, then the start; the state holds none of them.
#[tokio::test(start_paused = true)]
async fn inputs_are_made_and_written_between_create_and_start_and_never_stored() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with(Arc::new(fake.clone()), out_and_config()).await;
    assert_eq!(methods(&fake), ["inspect", "create", "make_dirs", "copy_in", "start"]);
    let calls = fake.calls();
    assert_eq!(calls[2], Call::MakeDirs { name: "app-j1".into(), dirs: out_and_config().dirs });
    assert_eq!(calls[3], Call::CopyIn { name: "app-j1".into(), files: out_and_config().files });
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors), (Phase::Started, 0));
    let stored = test.state_json(&job).await.unwrap().to_string();
    assert!(!stored.contains(SECRET) && !stored.contains("/out") && !stored.contains("config.json"), "{stored}");
}

/// Inputs with the secret file `path`, which holds the secret.
fn secret_at(path: &str) -> Inputs {
    let mut inputs = Inputs::default();
    let mut key = CopyFile::new(path, SECRET);
    key.mode = 0o400;
    inputs.secret_files.push(key);
    inputs
}

/// A container of the job `j1` of [`SECRETS_IMAGE`] with `inputs` on `runtime`, after its first poll.
async fn started_with_secrets(runtime: Arc<dyn ContainerRuntime>, inputs: Inputs) -> (TestActors, Container<TestJob>) {
    let test = harness_on(runtime, settings(), with(Ok(inputs))).await;
    let job = container(&test, "j1", SECRETS_IMAGE).await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    (test, job)
}

/// Scenario: Secret files at start.
#[tokio::test(start_paused = true)]
async fn secret_files_are_given_at_the_start_and_never_stored() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with_secrets(Arc::new(fake.clone()), secret_at("/run/secrets/key")).await;
    assert_eq!(methods(&fake), ["inspect", "create", "start_with_files"]);
    let calls = fake.calls();
    let Call::Create(spec) = &calls[1] else { panic!("{calls:?}") };
    assert!(spec.secret_files, "set after the job's spec");
    assert_eq!(calls[2], Call::StartWithFiles { name: "app-j1".into(), files: vec![("/run/secrets/key".into(), 12)] });
    assert_eq!(fake.secret_files("app-j1"), secret_at("/run/secrets/key").secret_files);
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors), (Phase::Started, 0));
    let stored = test.state_json(&job).await.unwrap().to_string();
    assert!(!stored.contains(SECRET) && !stored.contains("/run/secrets"), "{stored}");
}

/// A job without secret files leaves the flag as its spec has it and calls `start`.
#[tokio::test(start_paused = true)]
async fn a_job_without_secret_files_keeps_the_flag_off() {
    let fake = FakeRuntime::new();
    let (_test, _job) = started_with_secrets(Arc::new(fake.clone()), Inputs::default()).await;
    assert_eq!(methods(&fake), ["inspect", "create", "start"]);
    let Call::Create(spec) = &fake.calls()[1] else { panic!() };
    assert!(!spec.secret_files);
}

/// Scenario: A secret file the runtime refuses.
#[tokio::test(start_paused = true)]
async fn a_secret_file_the_runtime_refuses_ends_failed_without_retries() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with_secrets(Arc::new(fake.clone()), secret_at("/etc/key")).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert!(end.reason.starts_with("invalid spec: start app-j1: the secret file /etc/key "), "{}", end.reason);
    assert!(!end.reason.contains(SECRET), "{}", end.reason);
    assert_eq!((state.errors, state.armed), (0, None), "no backoff");
    test.advance_time_by(120 * SECOND).await;
    assert_eq!(methods(&fake), ["inspect", "create", "start_with_files"], "no retry");
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created, "kept until Remove");
}

/// A secret file with a relative path ends the container before the create.
#[tokio::test(start_paused = true)]
async fn a_relative_secret_file_ends_failed_before_the_create() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with_secrets(Arc::new(fake.clone()), secret_at("run/secrets/key")).await;
    let end = test.state::<_, State>(&job).await.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert!(end.reason.starts_with("invalid spec: start app-j1: relative path"), "{}", end.reason);
    assert_eq!(methods(&fake), ["inspect"]);
}

/// Scenario: A runtime without start_with_files.
#[tokio::test(start_paused = true)]
async fn a_runtime_without_start_with_files_ends_failed_at_once() {
    let fake = FakeRuntime::new();
    let runtime = Arc::new(Older { fake: fake.clone() });
    let (test, job) = started_with_secrets(runtime, secret_at("/run/secrets/key")).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert!(end.reason.starts_with("unsupported: start app-j1: start_with_files"), "{}", end.reason);
    assert_eq!((state.errors, state.armed), (0, None), "no retries");
    test.advance_time_by(120 * SECOND).await;
    assert_eq!(methods(&fake), ["inspect", "create"], "the default refuses before any call");
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created);
}

/// A replayed create step that finds the container `Created` keeps it and starts it with its secret files again.
#[tokio::test(start_paused = true)]
async fn a_replayed_create_step_starts_a_created_container_with_its_secret_files() {
    let fake = FakeRuntime::new();
    let mut made = own("app-j1", SECRETS_IMAGE);
    made.secret_files = true;
    made.tmpfs.push(Tmpfs::new("/run/secrets"));
    fake.create(&made).await.unwrap();
    let (_test, _job) = started_with_secrets(Arc::new(fake.clone()), secret_at("/run/secrets/key")).await;
    assert_eq!(methods(&fake)[1..], ["inspect", "list", "create", "start_with_files"]);
    assert_eq!(fake.secret_files("app-j1").len(), 1);
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
}

/// A poll that finds a started container still `Created` builds the inputs again and starts it with its secret
/// files, so it never runs without them; a refusal then ends it `notStarted`.
#[tokio::test(start_paused = true)]
async fn a_created_container_being_followed_is_started_with_its_secret_files() {
    for (inputs, refused) in [(secret_at("/run/secrets/key"), false), (secret_at("/etc/key"), true)] {
        let fake = FakeRuntime::new();
        let mut made = own("app-j1", SECRETS_IMAGE);
        made.secret_files = true;
        made.tmpfs.push(Tmpfs::new("/run/secrets"));
        fake.create(&made).await.unwrap();
        let test = harness_on(Arc::new(fake.clone()), settings(), with(Ok(inputs))).await;
        let job = Container::<TestJob>::named("j1");
        let mut state = ContainerState::new(Run { image: SECRETS_IMAGE.into() });
        state.goal = Some(Goal::Run);
        state.phase = Phase::Started;
        test.create(&job, &state).await;
        test.send(&job, ContainerMsg::Check).await;
        test.run_until_idle().await;
        assert_eq!(methods(&fake)[1..4], ["inspect", "list", "start_with_files"]);
        let state: State = test.state(&job).await;
        if refused {
            let end = state.end.unwrap();
            assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
            assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created);
        } else {
            assert_eq!((state.end, state.errors), (None, 0));
            assert_eq!(fake.secret_files("app-j1").len(), 1);
            assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
        }
    }
}

/// The status of a container whose secret files never arrived.
fn lost() -> ContainerStatus {
    ContainerStatus::Failed { code: Some(1), reason: SECRET_FILES_LOST.into() }
}

/// The fake on a node that dies in the first start with secret files: the container has started, the files are not
/// written, and the call never returns.
struct Dying {
    fake: FakeRuntime,
}

wrapper!(Dying {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.fake.create(spec).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
    async fn start_with_files(&self, name: &str, _: &[CopyFile]) -> Result<(), ContainerError> {
        self.fake.start(name).await?;
        std::future::pending().await
    }
});

/// The fake on a node that dies in the first start, before the container has started: Docker gives that start up, and
/// the container stays created.
struct CutOff {
    fake: FakeRuntime,
}

wrapper!(CutOff {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.fake.create(spec).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
    async fn start_with_files(&self, _: &str, _: &[CopyFile]) -> Result<(), ContainerError> {
        std::future::pending().await
    }
});

/// Scenario: A node lost while the runtime starts the container. The next node starts the same container, with its
/// secret files, and the job goes on.
#[tokio::test(start_paused = true)]
async fn a_node_lost_in_the_start_costs_no_container() {
    let fake = FakeRuntime::new();
    let test = TestActors::builder().register::<ContainerActor<TestJob>>().build().await.unwrap();
    let node = async |runtime: Arc<dyn ContainerRuntime>| {
        let actor = ContainerActor::new(with(Ok(secret_at("/run/secrets/key"))), runtime, settings());
        let node = cicada::runtime::ActorSystem::builder(test.store().clone()).host(actor).build();
        node.start().await.unwrap();
        node
    };
    let first = node(Arc::new(CutOff { fake: fake.clone() })).await;
    let job = container(&test, "j1", SECRETS_IMAGE).await;
    test.send(&job, start()).await;
    tokio::time::sleep(SECOND).await;
    first.stop_with_grace(Duration::ZERO).await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created);

    let second = node(Arc::new(fake.clone())).await;
    tokio::time::sleep(10 * SECOND).await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    assert_eq!(fake.secret_files("app-j1"), secret_at("/run/secrets/key").secret_files);
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors, state.end), (Phase::Started, 0, None));
    second.stop().await;
}

/// The methods of the calls that make, start and remove containers.
fn made(fake: &FakeRuntime) -> Vec<&'static str> {
    methods(fake)
        .into_iter()
        .filter(|method| ["create", "start", "start_with_files", "remove"].contains(method))
        .collect()
}

/// Scenario: A lost start, and then a version of the job that gives no secret files: the container is replaced all the
/// same, with its number, and the command runs once.
#[tokio::test(start_paused = true)]
async fn a_lost_start_is_made_again_by_a_job_without_secret_files() {
    let fake = FakeRuntime::new();
    let mut old = own("app-j1", SECRETS_IMAGE);
    old.secret_files = true;
    old.tmpfs.push(Tmpfs::new("/run/secrets"));
    fake.create(&old).await.unwrap();
    fake.start("app-j1").await.unwrap();
    fake.exit_with("app-j1", lost());
    let (test, job) = started_with_secrets(Arc::new(fake.clone()), Inputs::default()).await;
    test.advance_time_by(5 * 3600 * SECOND).await;
    assert_eq!(made(&fake), ["create", "start", "create", "start"]);
    let Some(Call::Create(spec)) = fake.calls().into_iter().rfind(|call| matches!(call, Call::Create(_))) else {
        panic!("made again")
    };
    assert_eq!((spec.secret_files, spec.labels["cicada.container.start"].as_str()), (false, "2"));
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(10 * SECOND).await;
    let end = test.state::<_, State>(&job).await.end.unwrap();
    assert_eq!((end.outcome, end.code), (Outcome::Exited, Some(0)));
    assert_eq!(made(&fake).iter().filter(|method| **method != "remove").count(), 4, "the command ran once");
}

/// Scenario: A node lost between the start and the write of the secret files. The next node makes the container
/// again, with its files, whether it first sees it still waiting for them or already ended, and the command runs once.
#[tokio::test(start_paused = true)]
async fn a_node_lost_before_the_secret_files_arrive_costs_a_start_and_no_run() {
    for seen_waiting in [false, true] {
        let fake = FakeRuntime::new();
        let test = TestActors::builder()
            .register::<ContainerActor<TestJob>>()
            .with(|node| node.host(WatcherActor))
            .build()
            .await
            .unwrap();
        test.create(&Watcher, &Ends::default()).await;
        let node = async |runtime: Arc<dyn ContainerRuntime>| {
            let actor = ContainerActor::new(with(Ok(secret_at("/run/secrets/key"))), runtime, settings());
            let node = cicada::runtime::ActorSystem::builder(test.store().clone()).host(actor).build();
            node.start().await.unwrap();
            node
        };
        let first = node(Arc::new(Dying { fake: fake.clone() })).await;
        let job = container(&test, "j1", SECRETS_IMAGE).await;
        test.send(&job, start()).await;
        tokio::time::sleep(SECOND).await;
        assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running, "waits for its files");
        assert_eq!(test.state::<_, State>(&job).await.phase, Phase::New, "the start did not commit");
        first.stop_with_grace(Duration::ZERO).await;
        if !seen_waiting {
            fake.exit_with("app-j1", lost());
        }

        let second = node(Arc::new(fake.clone())).await;
        tokio::time::sleep(SECOND).await;
        if seen_waiting {
            assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started, "adopted");
            fake.exit_with("app-j1", lost());
        }
        tokio::time::sleep(10 * SECOND).await;
        assert_eq!(made(&fake), ["create", "start", "create", "start_with_files"], "seen waiting: {seen_waiting}");
        assert_eq!(fake.secret_files("app-j1"), secret_at("/run/secrets/key").secret_files);
        let state: State = test.state(&job).await;
        assert_eq!((state.phase, state.errors, state.end), (Phase::Started, 0, None));

        fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
        tokio::time::sleep(10 * SECOND).await;
        assert_eq!(made(&fake).len(), 4, "a command that ran is not run again");
        test.run_until_idle().await; // the target, on the harness's own node
        let ends = ends(&test).await;
        assert_eq!(ends.len(), 1);
        assert_eq!((ends[0].end.outcome, ends[0].end.code), (Outcome::Exited, Some(0)));
        second.stop().await;
    }
}

/// Every other end of a container with secret files is its own, also one that looks like that of a container without
/// its files, and is never repeated.
#[tokio::test(start_paused = true)]
async fn a_container_with_secret_files_that_ran_is_never_run_again() {
    let other = ContainerStatus::Failed { code: Some(1), reason: format!("{SECRET_FILES_LOST}, or so") };
    for status in [ContainerStatus::Exited { code: 1 }, other] {
        let fake = FakeRuntime::new();
        let (test, job) = started_with_secrets(Arc::new(fake.clone()), secret_at("/run/secrets/key")).await;
        fake.set_logs("app-j1", "cicada: the secret files did not arrive");
        fake.exit_with("app-j1", status);
        test.advance_time_by(120 * SECOND).await;
        assert_eq!(made(&fake), ["create", "start_with_files"]);
        let end = test.state::<_, State>(&job).await.end.unwrap();
        assert_eq!((end.code, end.logs.as_str()), (Some(1), "cicada: the secret files did not arrive\n"));
    }
}

/// The starts of one job are bounded in every order of polls and errors, also when each container was seen running, and
/// only starts count: errors of the daemon in between, and the settings' `max_errors`, make them no fewer and no more.
#[tokio::test(start_paused = true)]
async fn a_container_that_never_gets_its_secret_files_ends_not_started() {
    for (max_errors, seen_running, daemon_errors) in [(10, false, 0), (10, true, 0), (3, true, 2), (1, false, 0)] {
        let case = format!("max_errors {max_errors}, seen running {seen_running}, {daemon_errors} daemon errors");
        let fake = FakeRuntime::new();
        let mut settings = defaults();
        settings.max_errors = max_errors;
        let test = harness_on(Arc::new(fake.clone()), settings, with(Ok(secret_at("/run/secrets/key")))).await;
        let job = container(&test, "j1", SECRETS_IMAGE).await;
        test.send(&job, start()).await;
        test.run_until_idle().await;
        for start in 1..=5 {
            assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running, "start {start}, {case}");
            if seen_running {
                test.advance_time_by(6 * SECOND).await;
                assert_eq!(test.state::<_, State>(&job).await.errors, 0, "{case}");
            }
            for _ in 0..daemon_errors {
                fake.fail_next(Method::Inspect, ErrorKind::DaemonUnavailable);
            }
            fake.exit_with("app-j1", lost());
            assert!(test.state::<_, State>(&job).await.end.is_none(), "start {start}, {case}");
            // The polls that fail, the one that sees it, and the longest backoff before the next start.
            test.advance_time_by(120 * SECOND).await;
        }
        let state: State = test.state(&job).await;
        let end = state.end.unwrap();
        assert_eq!((end.outcome, end.kind, end.code), (Outcome::Failed, Some(FailureKind::NotStarted), None), "{case}");
        assert_eq!(end.reason, "the secret files did not arrive in 5 starts");
        assert_eq!(state.phase, Phase::Removed, "nothing ran: nothing to look at");
        assert_eq!(made(&fake).iter().filter(|method| **method == "create").count(), 5, "{case}");
    }
}

/// A job made again keeps nothing of the start that lost its files in the store, whose log would hold up the new one.
#[tokio::test(start_paused = true)]
async fn a_start_without_its_secret_files_leaves_nothing_in_the_store() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let (runtime, kept) = (Arc::new(fake.clone()), store.clone());
    let test = TestActors::builder()
        .with(move |node| {
            let job = with(Ok(secret_at("/run/secrets/key")));
            node.host(ContainerActor::new(job, runtime, defaults()).with_store(Arc::new(kept))).host(WatcherActor)
        })
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &Ends::default()).await;
    let job = container(&test, "j1", SECRETS_IMAGE).await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    store.put_file("app-j1", &CopyFile::new("/old", "x")).await.unwrap();
    fake.exit_with("app-j1", lost());
    test.advance_time_by(10 * SECOND).await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    assert!(store.files("app-j1").await.unwrap().is_empty());
}

/// A `Stop` while a container waits to be made again ends the job, and nothing runs.
#[tokio::test(start_paused = true)]
async fn a_stop_after_a_lost_start_ends_the_job() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with_secrets(Arc::new(fake.clone()), secret_at("/run/secrets/key")).await;
    fake.exit_with("app-j1", lost());
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::New);
    test.send(&job, ContainerMsg::Stop).await;
    test.advance_time_by(60 * SECOND).await;
    assert_eq!(made(&fake), ["create", "start_with_files"]);
    assert_eq!(test.state::<_, State>(&job).await.end.unwrap().outcome, Outcome::Stopped);
}

/// Scenario: No inputs: only `inspect`, `create` and `start`.
#[tokio::test(start_paused = true)]
async fn a_job_without_inputs_only_creates_and_starts() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with(Arc::new(fake.clone()), Inputs::default()).await;
    assert_eq!(methods(&fake), ["inspect", "create", "start"]);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
}

/// Scenario: A replayed step after start: the running container keeps what it has, and runs once.
#[tokio::test(start_paused = true)]
async fn a_replayed_step_after_the_start_puts_no_inputs_in() {
    let fake = FakeRuntime::new();
    fake.create(&own("app-j1", "alpine:3")).await.unwrap();
    fake.start("app-j1").await.unwrap();
    let (test, job) = started_with(Arc::new(fake.clone()), out_and_config()).await;
    assert_eq!(methods(&fake)[2..], ["inspect", "list"], "adopted: no create, make_dirs, copy_in or start");
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
}

/// Scenario: Inputs that cannot be built: an `Err`, a file at a folder, at a folder's parent, at `/out/.`, and a path
/// the shared rule refuses each end the container `failed` with no runtime call.
#[tokio::test(start_paused = true)]
async fn inputs_that_cannot_be_built_end_failed_before_the_create() {
    let both = |dir: &str, file: &str| {
        let mut inputs = Inputs::default();
        inputs.dirs.push(CopyDir::new(dir));
        inputs.files.push(CopyFile::new(file, "x"));
        Ok(inputs)
    };
    let cases = [
        (Err("no config today".to_owned()), "no config today"),
        (both("/out", "/out"), "the file /out is at or above the folder /out:"),
        (both("/a/b", "/a"), "the file /a is at or above the folder /a/b:"),
        (both("/out/.", "/out"), "the file /out is at or above the folder /out/.:"),
        (both("/out", "in/x"), "invalid spec: copy into app-j1: relative path in/x"),
    ];
    for (inputs, reason) in cases {
        let fake = FakeRuntime::new();
        let test = harness_on(Arc::new(fake.clone()), settings(), with(inputs)).await;
        let job = container(&test, "j1", "alpine:3").await;
        test.send(&job, start()).await;
        test.run_until_idle().await;
        let state: State = test.state(&job).await;
        let end = state.end.unwrap();
        assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
        assert!(end.reason.starts_with(reason), "{reason}: {}", end.reason);
        assert_eq!((state.errors, state.armed), (0, None));
        assert_eq!(methods(&fake), ["inspect"], "{reason}: no create");
        assert_eq!(ends(&test).await.len(), 1);
    }
}

/// Scenario: A refused input: `InvalidSpec` from `copy_in` ends the container `failed`, and it is not started.
#[tokio::test(start_paused = true)]
async fn an_input_the_runtime_refuses_ends_failed_without_a_start() {
    let fake = FakeRuntime::new();
    fake.fail_next(Method::CopyIn, ErrorKind::InvalidSpec);
    let (test, job) = started_with(Arc::new(fake.clone()), out_and_config()).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert!(end.reason.starts_with("invalid spec: scripted failure of CopyIn"), "{}", end.reason);
    assert_eq!((state.errors, state.armed), (0, None), "no backoff");
    test.advance_time_by(120 * SECOND).await;
    assert_eq!(methods(&fake), ["inspect", "create", "make_dirs", "copy_in"], "no start, no retry");
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created, "kept until Remove");
}

/// Scenario: A conflict while copying, while the container is still `Created`: the job's mistake.
#[tokio::test(start_paused = true)]
async fn a_conflict_while_the_container_is_still_created_ends_failed() {
    let fake = FakeRuntime::new();
    fake.fail_next(Method::MakeDirs, ErrorKind::Conflict);
    let (test, job) = started_with(Arc::new(fake.clone()), out_and_config()).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert!(end.reason.starts_with("conflict: scripted failure of MakeDirs"), "{}", end.reason);
    assert_eq!((state.errors, state.armed), (0, None));
    assert_eq!(methods(&fake), ["inspect", "create", "make_dirs", "inspect"], "inspected again");
}

/// Scenario: A conflict while copying, with the container gone at the new inspect: an error that backs off, and the
/// next poll creates the container again, puts the inputs in and starts it.
#[tokio::test(start_paused = true)]
async fn a_conflict_with_the_container_gone_backs_off_and_the_next_poll_starts_it() {
    let fake = FakeRuntime::new();
    fake.fail_next(Method::MakeDirs, ErrorKind::Conflict);
    let (test, job) = started_with(Removing::runtime(&fake, 2), out_and_config()).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors, state.end), (Phase::New, 1, None));
    assert_eq!(methods(&fake), ["inspect", "create", "make_dirs", "remove", "inspect"]);
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(methods(&fake)[5..], ["inspect", "create", "make_dirs", "copy_in", "start"]);
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors), (Phase::Started, 0));
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
}

/// Scenario: A runtime without make_dirs: the trait's default `Unsupported` ends the container `failed` at once.
#[tokio::test(start_paused = true)]
async fn a_runtime_without_make_dirs_ends_failed_at_once() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with(Arc::new(Older { fake: fake.clone() }), out_and_config()).await;
    let state: State = test.state(&job).await;
    let end = state.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert!(end.reason.starts_with("unsupported: "), "{}", end.reason);
    assert!(end.reason.contains("make_dirs is not supported by this runtime"), "{}", end.reason);
    assert_eq!((state.errors, state.armed), (0, None), "no backoff");
    test.advance_time_by(120 * SECOND).await;
    assert_eq!(methods(&fake), ["inspect", "create"], "nothing more reaches the fake");
}

/// Scenario: Another error from make_dirs: `Other`, such as a passing error of the daemon, counts and backs off like
/// any runtime error, and the next poll puts the inputs in.
#[tokio::test(start_paused = true)]
async fn another_error_from_make_dirs_backs_off_and_the_next_poll_starts_it() {
    let fake = FakeRuntime::new();
    fake.fail_next(Method::MakeDirs, ErrorKind::Other);
    let (test, job) = started_with(Arc::new(fake.clone()), out_and_config()).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors, state.end), (Phase::New, 1, None));
    assert_eq!(methods(&fake), ["inspect", "create", "make_dirs"]);
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(methods(&fake)[3..], ["inspect", "list", "create", "make_dirs", "copy_in", "start"]);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
}

/// Scenario: A container gone after create: removed before the copies, `make_dirs` finds it missing (`Conflict`), the
/// new inspect does too, so the error backs off and the next poll creates it again.
#[tokio::test(start_paused = true)]
async fn a_container_gone_after_its_create_backs_off_and_the_next_poll_starts_it() {
    let fake = FakeRuntime::new();
    let runtime = Arc::new(Vanishing { fake: fake.clone(), removed: AtomicBool::new(false) });
    let (test, job) = started_with(runtime, out_and_config()).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors, state.end), (Phase::New, 1, None));
    assert_eq!(methods(&fake), ["inspect", "create", "remove", "make_dirs", "inspect"]);
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(methods(&fake)[5..], ["inspect", "create", "make_dirs", "copy_in", "start"]);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
}

/// Scenario: An unavailable daemon while copying: an error that backs off, and the next poll puts the inputs in.
#[tokio::test(start_paused = true)]
async fn an_unavailable_daemon_while_copying_backs_off_and_the_next_poll_starts_it() {
    let fake = FakeRuntime::new();
    fake.fail_next(Method::MakeDirs, ErrorKind::DaemonUnavailable);
    let (test, job) = started_with(Arc::new(fake.clone()), out_and_config()).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors, state.end), (Phase::New, 1, None));
    assert_eq!(methods(&fake), ["inspect", "create", "make_dirs"]);
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(methods(&fake)[3..], ["inspect", "list", "create", "make_dirs", "copy_in", "start"]);
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors), (Phase::Started, 0));
    assert!(test.failures().await.is_empty(), "no turn fails");
}

// Progress through a file (ADR 0065).

fn start_progress() -> ContainerMsg {
    ContainerMsg::start_with_progress(&Watcher, "Ended", "Progress").unwrap()
}

async fn progress(test: &TestActors) -> Vec<(u64, String)> {
    test.state::<_, Ends>(&Watcher).await.progress.into_iter().map(|p| (p.seq, p.text)).collect()
}

/// Writes `contents` to the progress file of `app-j1`, as its program would.
fn write_progress(fake: &FakeRuntime, contents: impl Into<Vec<u8>>) {
    fake.put_file("app-j1", CopyFile::new(PROGRESS_FILE, contents));
}

fn copy_outs(fake: &FakeRuntime) -> usize {
    fake.calls().iter().filter(|call| matches!(call, Call::CopyOut { .. })).count()
}

fn sha256(text: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A started `j1` of `alpine:3` that asked for progress.
async fn started_with_progress(fake: &FakeRuntime) -> (TestActors, Container<TestJob>) {
    let test = harness(fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start_progress()).await;
    test.run_until_idle().await;
    (test, job)
}

/// Scenario: Three updates.
#[tokio::test(start_paused = true)]
async fn three_changes_over_polls_are_sent_with_seq_one_two_three() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with_progress(&fake).await;
    test.advance_time_by(2 * SECOND).await;
    assert!(progress(&test).await.is_empty(), "no file yet");
    for text in ["1/3", "1/3", "2/3", "2/3", "3/3"] {
        write_progress(&fake, text);
        test.advance_time_by(2 * SECOND).await;
    }
    assert_eq!(progress(&test).await, [(1, "1/3".into()), (2, "2/3".into()), (3, "3/3".into())]);
    let state: State = test.state(&job).await;
    assert_eq!((state.progress_seq, state.progress_hash, state.errors), (3, Some(sha256("3/3")), 0));
    assert_eq!(copy_outs(&fake), 6, "one read per running poll");
    let Some(Call::CopyOut { path, limits, .. }) = fake.calls().into_iter().find(|c| matches!(c, Call::CopyOut { .. }))
    else {
        unreachable!()
    };
    assert_eq!((path.as_str(), limits.max_files, limits.max_bytes), (PROGRESS_FILE, 1, 64 * 1024));
    assert_state_sample::<State>(&test.state_json(&job).await.unwrap());
    assert!(test.failures().await.is_empty());
}

/// The container of a job that asked for progress is removed by hand and another job's running one takes its name: the
/// next poll ends the job `missing`, and the other's progress is neither read nor sent.
#[tokio::test(start_paused = true)]
async fn another_jobs_progress_is_not_read_after_it_took_the_name() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "build-7", "alpine:3").await;
    test.send(&job, start_progress()).await;
    test.run_until_idle().await;
    fake.put_file("app-build-7", CopyFile::new(PROGRESS_FILE, "ours"));
    test.advance_time_by(2 * SECOND).await;
    let reads = copy_outs(&fake);

    fake.remove("app-build-7").await.unwrap();
    make(&fake, &labelled("app-build-7", "alpine:3", "app-build-"), &ContainerStatus::Running).await;
    fake.put_file("app-build-7", CopyFile::new(PROGRESS_FILE, "theirs 50%"));
    test.advance_time_by(2 * SECOND).await;

    assert_eq!(progress(&test).await, [(1, "ours".into())]);
    assert_eq!(copy_outs(&fake), reads, "the other's file is not read");
    let ended = ends(&test).await.remove(0).end;
    assert_eq!((ended.outcome, ended.kind), (Outcome::Failed, Some(FailureKind::Missing)));
    assert!(
        ended.reason.starts_with("the container went missing: the container name app-build-7 is taken"),
        "{ended:?}"
    );
    assert_eq!(fake.inspect("app-build-7").await.unwrap(), ContainerStatus::Running, "left as it is");
}

/// Only a job that asked for progress pays for a label check at each poll of its running container.
#[tokio::test(start_paused = true)]
async fn a_running_container_is_checked_at_a_poll_only_for_its_progress() {
    for (message, expected) in [(start(), &["inspect"][..]), (start_progress(), &["inspect", "list", "other"])] {
        let fake = FakeRuntime::new();
        let test = harness(&fake, settings()).await;
        let job = container(&test, "j1", "alpine:3").await;
        test.send(&job, message).await;
        test.run_until_idle().await;
        let before = methods(&fake).len();
        test.advance_time_by(2 * SECOND).await;
        assert_eq!(methods(&fake)[before..], *expected);
    }
}

/// Scenario: The last progress before the end.
#[tokio::test(start_paused = true)]
async fn the_last_change_before_the_exit_is_sent_before_the_end() {
    let fake = FakeRuntime::new();
    let (test, _job) = started_with_progress(&fake).await;
    write_progress(&fake, "1/2");
    test.advance_time_by(2 * SECOND).await;
    write_progress(&fake, "2/2");
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let watcher = test.state::<_, Ends>(&Watcher).await;
    assert_eq!(watcher.order, ["progress 1", "progress 2", "end"]);
    assert_eq!(watcher.progress[1], ContainerProgress { key: "j1".into(), seq: 2, text: "2/2".into() });

    // The ended actor's saved end goes again to a later `Start`; the progress does not.
    test.send(&Container::<TestJob>::named("j1"), start_progress()).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, Ends>(&Watcher).await.order, ["progress 1", "progress 2", "end", "end"]);
}

/// The other ends for which the container ran read the file once more: a failure, a stop and a deadline.
#[tokio::test(start_paused = true)]
async fn the_ends_of_a_container_that_ran_read_the_file_once_more() {
    for end in ["failed", "stopped", "timedOut"] {
        let fake = FakeRuntime::new();
        let mut settings = settings();
        settings.timeout = Some(60 * SECOND);
        let test = harness(&fake, settings).await;
        let job = container(&test, "j1", "alpine:3").await;
        test.send(&job, start_progress()).await;
        test.run_until_idle().await;
        write_progress(&fake, "last");
        match end {
            "failed" => {
                fake.exit_with("app-j1", ContainerStatus::Failed { code: Some(137), reason: OUT_OF_MEMORY.into() });
                test.advance_time_by(2 * SECOND).await;
            }
            "stopped" => {
                test.send(&job, ContainerMsg::Stop).await;
                test.run_until_idle().await;
            }
            _ => {
                test.advance_time_by(60 * SECOND).await;
            }
        }
        let watcher = test.state::<_, Ends>(&Watcher).await;
        assert_eq!(watcher.order, ["progress 1", "end"], "{end}");
        assert_eq!(watcher.progress[0].text, "last", "{end}");
        // The end's turn reads the file after the logs, as its last runtime call.
        assert!(matches!(fake.calls().last(), Some(Call::CopyOut { .. })), "{end}: {:?}", fake.calls());
    }
}

// A container job keeps its correlation id.

/// The type and correlation id of each message waiting for the target, whose mailbox is paused.
async fn waiting(test: &TestActors) -> Vec<(String, Option<String>)> {
    test.pending(&Watcher).await.into_iter().map(|m| (m.message_type, m.correlation_id)).collect()
}

fn correlated(id: &str) -> SendOptions {
    SendOptions::new().correlation_id(id)
}

/// Scenario: Outcome with the starter's correlation id. Its progress carries it too.
#[tokio::test(start_paused = true)]
async fn the_progress_and_the_end_carry_the_correlation_id_of_the_start() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    test.system().pause_mailbox(&Watcher.address().unwrap()).await.unwrap();
    let job = container(&test, "j1", "alpine:3").await;
    test.send_with(&job, start_progress(), correlated("c1")).await;
    test.run_until_idle().await;
    write_progress(&fake, "1/2");
    test.advance_time_by(2 * SECOND).await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let c1 = Some("c1".to_owned());
    assert_eq!(waiting(&test).await, [("Progress".into(), c1.clone()), ("Ended".into(), c1)]);
}

/// Scenario: A stop re-arms with its own correlation id.
#[tokio::test(start_paused = true)]
async fn after_a_stop_the_end_carries_the_correlation_id_of_the_stop() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    test.system().pause_mailbox(&Watcher.address().unwrap()).await.unwrap();
    let job = container(&test, "j1", "alpine:3").await;
    test.send_with(&job, start(), correlated("c1")).await;
    test.run_until_idle().await;
    test.send_with(&job, ContainerMsg::Stop, correlated("c2")).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.end.unwrap().outcome, Outcome::Stopped);
    assert_eq!(waiting(&test).await, [("Ended".into(), Some("c2".to_owned()))]);
}

/// Scenario: No progress asked for.
#[tokio::test(start_paused = true)]
async fn without_a_progress_type_no_file_is_read_and_no_env_is_set() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    write_progress(&fake, "1/3");
    test.advance_time_by(2 * SECOND).await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(copy_outs(&fake), 0);
    let Call::Create(spec) = &fake.calls()[1] else { panic!("{:?}", fake.calls()) };
    assert!(!spec.env.contains_key(PROGRESS_ENV));
    assert!(progress(&test).await.is_empty());
    assert_eq!(test.state::<_, State>(&job).await.progress_seq, 0);
    assert_eq!(test.state::<_, Ends>(&Watcher).await.order, ["end"]);
}

/// The actor sets the progress file after the job's spec, which cannot change or hide it.
#[tokio::test(start_paused = true)]
async fn the_progress_env_is_set_after_the_jobs_spec() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    for (key, image) in [("j1", "alpine:3"), ("j2", "thief")] {
        let job = container(&test, key, image).await;
        test.send(&job, start_progress()).await;
    }
    test.run_until_idle().await;
    let specs: Vec<Box<ContainerSpec>> = fake
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::Create(spec) => Some(spec),
            _ => None,
        })
        .collect();
    assert_eq!(specs.len(), 2);
    for spec in &specs {
        assert_eq!(spec.env.get(PROGRESS_ENV).map(String::as_str), Some(PROGRESS_FILE), "{}", spec.name);
        assert!(!spec.secret_env.contains_key(PROGRESS_ENV), "{}", spec.name);
    }
}

/// A missing file, one over 64 KiB, one the runtime cannot read, a folder at the path and a failing `copy_out` send
/// nothing and are no runtime errors.
#[tokio::test(start_paused = true)]
async fn a_file_that_cannot_be_read_sends_nothing_and_is_no_error() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with_progress(&fake).await;
    test.advance_time_by(2 * SECOND).await; // missing
    fake.put_file("app-j1", CopyFile::new(format!("{PROGRESS_FILE}/inside"), "a folder"));
    test.advance_time_by(2 * SECOND).await;

    let fake = FakeRuntime::new();
    let (test2, job2) = started_with_progress(&fake).await;
    write_progress(&fake, vec![b'x'; 64 * 1024 + 1]);
    test2.advance_time_by(2 * SECOND).await;
    for kind in [ErrorKind::Other, ErrorKind::Unsupported, ErrorKind::Conflict] {
        fake.fail_next(Method::CopyOut, kind);
        write_progress(&fake, "fits");
        test2.advance_time_by(2 * SECOND).await;
        write_progress(&fake, vec![b'x'; 64 * 1024 + 1]);
    }
    assert_eq!(copy_outs(&fake), 4);
    for (test, job) in [(&test, &job), (&test2, &job2)] {
        let state: State = test.state(job).await;
        assert_eq!((state.phase, state.errors, state.progress_seq), (Phase::Started, 0, 0));
        assert!(progress(test).await.is_empty());
        assert!(test.failures().await.is_empty());
    }

    // A file of exactly 64 KiB fits.
    write_progress(&fake, vec![b'x'; 64 * 1024]);
    test2.advance_time_by(2 * SECOND).await;
    assert_eq!(progress(&test2).await.iter().map(|(seq, text)| (*seq, text.len())).collect::<Vec<_>>(), [(1, 65536)]);
}

/// Scenario: A NUL in the file. Invalid UTF-8 is replaced too.
#[tokio::test(start_paused = true)]
async fn a_nul_and_invalid_utf8_become_the_replacement_character() {
    let fake = FakeRuntime::new();
    let (test, _job) = started_with_progress(&fake).await;
    write_progress(&fake, b"a\0b\xffc".to_vec());
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(progress(&test).await, [(1, "a\u{FFFD}b\u{FFFD}c".into())]);
}

/// An empty file sends nothing until a progress was sent; after one it is a change like any other.
#[tokio::test(start_paused = true)]
async fn an_empty_text_is_sent_only_after_one_that_was_not() {
    let fake = FakeRuntime::new();
    let (test, job) = started_with_progress(&fake).await;
    write_progress(&fake, "");
    test.advance_time_by(2 * SECOND).await;
    assert!(progress(&test).await.is_empty());
    assert_eq!(test.state::<_, State>(&job).await.progress_hash, None);
    write_progress(&fake, "half");
    test.advance_time_by(2 * SECOND).await;
    write_progress(&fake, "");
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(progress(&test).await, [(1, "half".into()), (2, String::new())]);
}

/// A progress type the target does not take: the send is refused, not retried, and `seq` still moves on; the end is
/// delivered.
#[tokio::test(start_paused = true)]
async fn a_refused_progress_send_moves_seq_and_does_not_block_the_end() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, ContainerMsg::start_with_progress(&Watcher, "Ended", "Nope").unwrap()).await;
    test.run_until_idle().await;
    write_progress(&fake, "1");
    test.advance_time_by(2 * SECOND).await;
    write_progress(&fake, "2");
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.progress_seq, state.undelivered), (Phase::Ended, 2, None));
    assert_eq!(test.state::<_, Ends>(&Watcher).await.order, ["end"]);
    assert!(test.failures().await.is_empty());
}

/// A `Start` whose progress type the state decoder would refuse is refused for good with nothing saved.
#[tokio::test(start_paused = true)]
async fn a_start_with_a_progress_type_out_of_bounds_is_refused() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    let before = test.state_json(&job).await.unwrap();
    let to = Watcher.address().unwrap();
    for progress_type in [String::new(), "P".repeat(201)] {
        let message_type = "Ended".to_owned();
        let start = ContainerMsg::Start { to: to.clone(), message_type, progress_type: Some(progress_type.clone()) };
        let sent = test.send(&job, start).await;
        test.run_until_idle().await;
        let outcome = test.outcome(&sent).await.unwrap();
        assert_eq!(outcome.envelope.attempt, 1, "refused for good");
        assert!(outcome.error.unwrap_or_default().contains("progressType must be"));
        assert_eq!(test.state_json(&job).await.unwrap(), before, "nothing saved");
        assert!(ContainerMsg::start_with_progress(&Watcher, "Ended", progress_type).is_err());
    }
    assert!(fake.calls().is_empty());
}

/// A job whose progress file is a relative path.
struct Relative;

impl ContainerJob for Relative {
    const TYPE: &'static str = "test.relative";
    const PROGRESS_FILE: &'static str = "tmp/progress";
    type Request = Run;

    fn spec(&self, name: &str, run: &Run) -> Result<ContainerSpec, String> {
        TestJob::plain().spec(name, run)
    }
}

/// Scenario: A progress path the runtime refuses. Without a progress type the path is not checked.
#[tokio::test(start_paused = true)]
async fn a_progress_path_the_rule_refuses_ends_not_started_and_makes_nothing() {
    let fake = FakeRuntime::new();
    let runtime: Arc<dyn ContainerRuntime> = Arc::new(fake.clone());
    let test = TestActors::builder()
        .with(move |node| node.host(ContainerActor::new(Relative, runtime, settings())).host(WatcherActor))
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &Ends::default()).await;
    let job = Container::<Relative>::named("j1");
    test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&job, start_progress()).await;
    test.run_until_idle().await;
    let end = test.state::<_, State>(&job).await.end.unwrap();
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert_eq!(end.reason, "invalid spec: copy out of app-j1: relative path tmp/progress");
    assert_eq!(methods(&fake), ["inspect"], "nothing made");

    let plain = Container::<Relative>::named("j2");
    test.create(&plain, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&plain, start()).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&plain).await.phase, Phase::Started);
}

/// Ends for which the container never ran read no file: a stop before the start, a refused spec, a missing container
/// and too many runtime errors.
#[tokio::test(start_paused = true)]
async fn ends_without_a_run_read_nothing() {
    let fake = FakeRuntime::new();
    let mut settings = settings();
    settings.max_errors = 2;
    let test = harness(&fake, settings).await;
    let stopped = container(&test, "j1", "alpine:3").await;
    test.send(&stopped, ContainerMsg::Stop).await;
    test.send(&stopped, start_progress()).await;
    let refused = container(&test, "j2", "").await;
    test.send(&refused, start_progress()).await;
    let missing = container(&test, "j3", "alpine:3").await;
    test.send(&missing, start_progress()).await;
    test.run_until_idle().await;
    fake.remove("app-j3").await.unwrap();
    test.advance_time_by(2 * SECOND).await;
    let errors = container(&test, "j4", "alpine:3").await;
    fake.fail_always(Method::Inspect, ErrorKind::Other);
    test.send(&errors, start_progress()).await;
    test.advance_time_by(60 * SECOND).await;

    let kinds: Vec<(Outcome, Option<FailureKind>)> =
        ends(&test).await.into_iter().map(|ended| (ended.end.outcome, ended.end.kind)).collect();
    assert_eq!(kinds.len(), 4, "{kinds:?}");
    assert!(kinds.contains(&(Outcome::Stopped, None)));
    for kind in [FailureKind::NotStarted, FailureKind::Missing, FailureKind::RuntimeErrors] {
        assert!(kinds.contains(&(Outcome::Failed, Some(kind))), "{kind:?} in {kinds:?}");
    }
    assert_eq!(copy_outs(&fake), 0);
}

/// What the test flow asks: the container `key` of `image`, stopped first when `stop_first`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Ask {
    key: String,
    image: String,
    #[serde(default)]
    stop_first: bool,
}

/// `test.caller`: a flow that runs its child container with `StartWithReply`, waits for its end, removes it and returns
/// the end (ADR 0085).
struct Caller;

impl Flow for Caller {
    const TYPE: &'static str = "test.caller";
    type Input = Ask;
    type Output = ContainerEnd;

    async fn run(&self, step: &mut Step, ask: Ask) -> Result<ContainerEnd, HandlerError> {
        let job = Container::<TestJob>::named(ask.key);
        let initial = ContainerState::new(Run { image: ask.image });
        if ask.stop_first {
            step.send("stop", Target::child(&job, &initial), ContainerMsg::Stop).await?;
        }
        let run =
            step.request("run", Target::child(&job, &initial), |reply| ContainerMsg::StartWithReply { reply }).await?;
        let end: ContainerEnd = step.wait("ended", &run).await?;
        step.send("remove", &job, ContainerMsg::Remove).await?;
        Ok(end)
    }
}

fn caller(key: &str) -> FlowRun<Caller> {
    FlowRun::named(key)
}

/// A node that hosts the test job on `fake`, with `store` when given, the target, which exists, and the test flow.
async fn flow_harness(fake: &FakeRuntime, store: Option<MemoryOutputStore>) -> TestActors {
    let runtime = Arc::new(fake.clone());
    let test = TestActors::builder()
        .with(move |node| {
            let actor = ContainerActor::new(TestJob::plain(), runtime, settings());
            let actor = match store {
                Some(store) => actor.with_store(Arc::new(store)),
                None => actor,
            };
            node.host(actor).host(WatcherActor).host(FlowActor::new(Caller))
        })
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &Ends::default()).await;
    test
}

fn asking(key: &str, stop_first: bool) -> Ask {
    Ask { key: key.into(), image: "alpine:3".into(), stop_first }
}

/// Creates the run `run` of the test flow asking `ask`, and runs it until it waits.
async fn ask(test: &TestActors, run: &str, ask: Ask) {
    test.create(&caller(run), &FlowState::<_>::new(ask)).await;
    test.send(&caller(run), FlowMsg::Continue).await;
    test.run_until_idle().await;
}

async fn caller_state(test: &TestActors, run: &str) -> FlowState<Ask, ContainerEnd> {
    test.state(&caller(run)).await
}

/// A run of the test flow that never runs: created, its mailbox paused, so every reply it is sent stays pending.
async fn parked(test: &TestActors, run: &str) {
    test.create(&caller(run), &FlowState::<_>::new(asking("unused", false))).await;
    test.system().pause_mailbox(&caller(run).address().unwrap()).await.unwrap();
}

/// The route of request `request` of the run `run` of the test flow.
fn route(run: &str, request: &str) -> ReplyTo<ContainerEnd> {
    serde_json::from_value(json!({"run": format!("test.caller/{run}"), "request": request})).unwrap()
}

fn start_with_reply(run: &str, request: &str) -> ContainerMsg {
    ContainerMsg::StartWithReply { reply: route(run, request) }
}

/// The replies pending for the run `run`: the request, the value and the correlation id of each.
async fn replies(test: &TestActors, run: &str) -> Vec<(String, Value, Option<String>)> {
    test.pending(&caller(run))
        .await
        .into_iter()
        .filter(|m| m.message_type == "Reply")
        .map(|m| (m.payload["request"].as_str().unwrap().to_owned(), m.payload["value"].clone(), m.correlation_id))
        .collect()
}

/// The reasons of the failed messages.
async fn failed(test: &TestActors) -> Vec<String> {
    test.failures().await.into_iter().map(|f| f.error.unwrap_or_default()).collect()
}

/// Scenario: A flow waits for its container. Its route is saved instead of a target, and no progress is read.
#[tokio::test(start_paused = true)]
async fn a_flow_waits_for_its_child_container_and_gets_its_end() {
    let fake = FakeRuntime::new();
    let test = flow_harness(&fake, None).await;
    ask(&test, "f1", asking("j1", false)).await;
    let job = Container::<TestJob>::named("j1");
    let state: State = test.state(&job).await;
    assert_eq!((state.goal, state.phase, state.target), (Some(Goal::Run), Phase::Started, None));
    assert_eq!(state.reply.unwrap().run, caller("f1").address().unwrap());
    assert_eq!(caller_state(&test, "f1").await.status, FlowStatus::Running);
    let Call::Create(spec) = &fake.calls()[1] else { panic!("{:?}", fake.calls()) };
    assert!(!spec.env.contains_key(PROGRESS_ENV), "no progress for a route");

    fake.set_logs("app-j1", "done");
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    test.run_until_idle().await;
    let flow = caller_state(&test, "f1").await;
    assert_eq!(flow.status, FlowStatus::Done);
    let end = flow.output.unwrap();
    assert_eq!(
        (end.outcome, end.code, end.logs.as_str(), end.outputs.clone()),
        (Outcome::Exited, Some(0), "done\n", None)
    );
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.end, state.undelivered), (Phase::Removed, Some(end), None), "the flow removed it");
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing);
    assert!(ends(&test).await.is_empty() && progress(&test).await.is_empty(), "nothing to the watcher");
    assert!(test.failures().await.is_empty());
}

/// Scenario: The reply after the collection.
#[tokio::test(start_paused = true)]
async fn with_a_store_the_reply_comes_once_after_the_collection_with_outputs() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = flow_harness(&fake, Some(store.clone())).await;
    ask(&test, "f1", asking("j1", false)).await;
    let address = caller("f1").address().unwrap();
    test.system().pause_mailbox(&address).await.unwrap();
    fake.set_logs("app-j1", "one\ntwo");
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;

    let state: State = test.state(&Container::<TestJob>::named("j1")).await;
    assert_eq!((state.phase, state.pending), (Phase::Ended, None));
    let end = state.end.unwrap();
    assert_eq!(end.outputs, Some(OutputsReport::default()), "collected: no outputs folder");
    let logs: Vec<String> = store.read_logs("app-j1", 0, 100).await.unwrap().into_iter().map(|s| s.line.text).collect();
    assert_eq!(logs, ["one", "two"]);
    let replies = replies(&test, "f1").await;
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0].1, serde_json::to_value(&end).unwrap());

    test.system().resume_mailbox(&address).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(caller_state(&test, "f1").await.output, Some(end));
    assert!(test.failures().await.is_empty());
}

/// Scenario: Stop before the request. The run keeps its first reply when the same route sends the end again.
#[tokio::test(start_paused = true)]
async fn a_stop_before_the_request_makes_nothing_and_the_wait_returns_stopped() {
    let fake = FakeRuntime::new();
    let test = flow_harness(&fake, None).await;
    ask(&test, "f1", asking("j1", true)).await;
    let flow = caller_state(&test, "f1").await;
    assert_eq!(flow.status, FlowStatus::Done);
    let end = flow.output.unwrap();
    assert_eq!((end.outcome, end.code, end.logs.as_str()), (Outcome::Stopped, None, ""));
    assert!(!methods(&fake).contains(&"create"), "nothing is created: {:?}", methods(&fake));
    let job = Container::<TestJob>::named("j1");
    let state: State = test.state(&job).await;
    assert_eq!(state.phase, Phase::Removed);

    let route = state.reply.unwrap();
    test.send(&job, ContainerMsg::StartWithReply { reply: route }).await;
    test.run_until_idle().await;
    assert_eq!(caller_state(&test, "f1").await.output, Some(end), "the run keeps its first reply");
    assert!(test.failures().await.is_empty());
}

/// Scenario: A late request. The end goes at once, without a poll, and again for the same route.
#[tokio::test(start_paused = true)]
async fn a_late_request_replies_at_once_and_the_same_route_sends_again() {
    let fake = FakeRuntime::new();
    let test = flow_harness(&fake, None).await;
    parked(&test, "p1").await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, ContainerMsg::Stop).await;
    test.run_until_idle().await;
    let end = serde_json::to_value(test.state::<_, State>(&job).await.end.unwrap()).unwrap();

    for sent in 1..=2 {
        test.send(&job, start_with_reply("p1", "m1")).await;
        test.run_until_idle_max(1).await;
        let replies = replies(&test, "p1").await;
        assert_eq!(replies.len(), sent, "{replies:?}");
        assert!(replies.iter().all(|(request, value, _)| request == "m1" && *value == end));
    }
    let state: State = test.state(&job).await;
    assert_eq!((state.reply, state.target, state.armed), (Some(route("p1", "m1")), None, None));
    assert!(test.failures().await.is_empty());
}

/// Scenario: The same route on a running container. Scenario: A second caller.
#[tokio::test(start_paused = true)]
async fn a_container_with_a_route_has_one_caller() {
    let fake = FakeRuntime::new();
    let test = flow_harness(&fake, None).await;
    parked(&test, "p1").await;
    parked(&test, "p2").await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start_with_reply("p1", "m1")).await;
    test.run_until_idle().await;
    let armed = test.state::<_, State>(&job).await.armed;

    test.send(&job, start_with_reply("p1", "m1")).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.reply.clone()), (Phase::Started, Some(route("p1", "m1"))));
    assert_ne!(state.armed, armed, "re-armed");
    assert!(replies(&test, "p1").await.is_empty(), "nothing sent");
    assert!(test.failures().await.is_empty());

    let before = test.state_json(&job).await;
    test.send(&job, start_with_reply("p2", "m2")).await;
    test.send(&job, start_with_reply("p1", "m9")).await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    assert_eq!(test.state_json(&job).await, before, "nothing saved");
    let reasons = failed(&test).await;
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    assert!(reasons.iter().all(|reason| reason.contains("one caller")), "{reasons:?}");

    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(replies(&test, "p1").await.len(), 1);
    assert!(replies(&test, "p2").await.is_empty() && ends(&test).await.is_empty(), "the first route only");
}

/// Scenario: A route after a target.
#[tokio::test(start_paused = true)]
async fn a_route_after_a_target_fails_and_the_end_goes_to_the_target_only() {
    let fake = FakeRuntime::new();
    let test = flow_harness(&fake, None).await;
    parked(&test, "p1").await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    let before = test.state_json(&job).await;
    test.send(&job, start_with_reply("p1", "m1")).await;
    test.run_until_idle().await;
    assert_eq!(test.state_json(&job).await, before, "nothing saved");
    let reasons = failed(&test).await;
    assert!(reasons.len() == 1 && reasons[0].contains("one caller"), "{reasons:?}");

    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(ends(&test).await.len(), 1);
    assert!(replies(&test, "p1").await.is_empty());
}

/// Scenario: A route to an unregistered type.
#[tokio::test(start_paused = true)]
async fn a_route_to_an_unregistered_type_saves_undelivered_and_remove_still_removes() {
    let fake = FakeRuntime::new();
    let test = flow_harness(&fake, None).await;
    let job = container(&test, "j1", "alpine:3").await;
    let reply = serde_json::from_value(json!({"run": "nobody.flow/x", "request": "m1"})).unwrap();
    test.send(&job, ContainerMsg::StartWithReply { reply }).await;
    test.run_until_idle().await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 1 });
    test.advance_time_by(2 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!(state.end.unwrap().outcome, Outcome::Exited);
    assert!(state.undelivered.is_some_and(|why| why.contains("nobody.flow")), "with the reason");

    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing);
    assert!(test.failures().await.is_empty(), "no poll fails");
}

/// The reply carries the correlation id of the message that last armed the poll: the request's, or a later stop's.
#[tokio::test(start_paused = true)]
async fn the_reply_carries_the_correlation_id_of_the_last_arming_message() {
    let fake = FakeRuntime::new();
    let test = flow_harness(&fake, None).await;
    parked(&test, "p1").await;
    let j1 = container(&test, "j1", "alpine:3").await;
    test.send_with(&j1, start_with_reply("p1", "m1"), correlated("c1")).await;
    test.run_until_idle().await;
    fake.exit_with("app-j1", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let j2 = container(&test, "j2", "alpine:3").await;
    test.send_with(&j2, start_with_reply("p1", "m2"), correlated("c1")).await;
    test.run_until_idle().await;
    test.send_with(&j2, ContainerMsg::Stop, correlated("c2")).await;
    test.run_until_idle().await;

    let got: Vec<(String, Option<String>)> =
        replies(&test, "p1").await.into_iter().map(|(request, _, correlation)| (request, correlation)).collect();
    assert_eq!(got, [("m1".into(), Some("c1".into())), ("m2".into(), Some("c2".into()))]);
}

/// The progress payload passes as a host's message, as the target gets it.
#[test]
fn the_progress_payload_passes_its_sample() {
    let progress = ContainerProgress { key: "j1".into(), seq: 2, text: "{\"done\": 40}".into() };
    let mut sample = serde_json::to_value(&progress).unwrap();
    assert_eq!(sample, json!({"key": "j1", "seq": 2, "text": "{\"done\": 40}"}));
    sample.as_object_mut().unwrap().insert("type".into(), json!("Progress"));
    assert_message_sample::<WatcherMsg>(&sample);
}

/// `value` with the keys of every object sorted, so that the fixture's text does not follow the order of a map.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&o[k]))).collect::<Map<_, _>>())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// Compares `contract` with its fixture in `tests/contracts` as text, descriptions included; with `update`, a fixture
/// that differs or is missing is written instead, except a changed contract whose versions were not raised
/// (`cicada_test::version_problem`): that fails also with `update` and leaves the fixture as it was.
fn check_fixture(contract: &Contract, update: bool) -> Result<(), String> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/contracts/{}.json", contract.type_name()));
    check_fixture_file(&file, contract, update)
}

/// [`check_fixture`] against `file`.
fn check_fixture_file(file: &Path, contract: &Contract, update: bool) -> Result<(), String> {
    let current = serde_json::to_string_pretty(&sorted(&contract.to_json())).unwrap() + "\n";
    let recorded = std::fs::read_to_string(file).ok();
    if recorded.as_deref() == Some(current.as_str()) {
        return Ok(());
    }
    let parsed = recorded.as_deref().map(serde_json::from_str::<Value>);
    let old = match &parsed {
        Some(Ok(json)) => Contract::from_json(json).ok(),
        _ => None,
    };
    let refused = old.as_ref().and_then(|old| version_problem(old, contract));
    if update && refused.is_none() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        return std::fs::write(file, &current).map_err(|e| format!("Cannot write {}: {e}", file.display()));
    }
    let changes = match (parsed, old) {
        (None, _) => vec!["the fixture is missing".to_owned()],
        (Some(Err(e)), _) => vec![format!("the fixture is not JSON: {e}")],
        (Some(Ok(json)), None) => {
            vec![format!("the fixture is not a contract: {}", Contract::from_json(&json).unwrap_err())]
        }
        (Some(Ok(_)), Some(old)) if old.hash() == contract.hash() => {
            vec!["a description (doc comment) changed".to_owned()]
        }
        (Some(Ok(_)), Some(old)) => describe_changes(&old, contract),
    };
    let advice = match refused {
        Some(sentence) => sentence,
        None => format!("If the change is meant, rewrite it with {UPDATE_CONTRACTS_ENV}=true and commit it."),
    };
    Err(format!(
        "The contract of {} differs from {}:\n  - {}\n{advice}",
        contract.type_name(),
        file.display(),
        changes.join("\n  - ")
    ))
}

/// [`TestJob`] with its version raised.
struct RaisedJob;

impl ContainerJob for RaisedJob {
    const TYPE: &'static str = "test.container";
    const VERSION: u32 = 2;
    type Request = Run;

    fn spec(&self, name: &str, run: &Run) -> Result<ContainerSpec, String> {
        TestJob::plain().spec(name, run)
    }
}

/// Scenario: A host raises a job's version. A job without a `VERSION` has version 1, Cicada's base version and the
/// hash of its fixture; one with `VERSION = 2` has version 2 and the same base version. A changed fixture at
/// the same version fails, also with update, and stays.
#[test]
fn a_container_job_has_its_version_and_cicadas_base_version() {
    let plain = contract_of::<ContainerActor<TestJob>>().unwrap();
    assert_eq!((plain.version(), plain.base_version()), (1, 2));
    assert_eq!(cicada_containers::CONTAINER_VERSION, 2);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contracts/test.container.json");
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(&fixture).unwrap()).unwrap();
    assert_eq!(Contract::from_json(&recorded).unwrap().hash(), plain.hash(), "the hash of its fixture");
    let raised = contract_of::<ContainerActor<RaisedJob>>().unwrap();
    assert_eq!((raised.version(), raised.base_version()), (2, 2));
    assert_eq!(version_problem(&plain, &raised), None, "a raise");

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.container.json");
    check_fixture_file(&file, &plain, true).unwrap();
    let before = std::fs::read_to_string(&file).unwrap();
    let changed = {
        let mut json = plain.to_json();
        json["messages"].as_object_mut().unwrap().remove("Check");
        Contract::from_json(&json).unwrap()
    };
    for update in [false, true] {
        let error = check_fixture_file(&file, &changed, update).unwrap_err();
        assert!(error.contains("message type removed: Check") && error.contains("raise VERSION to 2"), "{error}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before, "update {update}");
    }
    let error = check_fixture_file(&file, &raised, false).unwrap_err();
    assert!(error.contains(UPDATE_CONTRACTS_ENV), "{error}");
    check_fixture_file(&file, &raised, true).unwrap();
    check_fixture_file(&file, &raised, false).unwrap();
}

/// A container job's contract is the host's: pinned with the actor tests, not in `docs/reference/contracts`.
#[test]
fn the_contract_of_a_test_job_matches_its_fixture() {
    let contract = contract_of::<ContainerActor<TestJob>>().unwrap();
    assert_eq!(contract.type_name().as_str(), "test.container");
    let update = std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|v| v == "true");
    if let Err(e) = check_fixture(&contract, update) {
        panic!("{e}");
    }
    let json = contract.to_json();
    let messages: Vec<&String> = json["messages"].as_object().unwrap().keys().collect();
    assert_eq!(messages, ["Check", "Poll", "Remove", "Start", "StartWithReply", "Stop"]);
    let with_reply = &json["messages"]["StartWithReply"];
    assert_eq!(with_reply["required"], json!(["reply"]));
    assert!(json["state"]["properties"]["reply"].is_object(), "the saved route, optional");
    let start = &json["messages"]["Start"];
    assert_eq!(start["required"], json!(["to", "messageType"]));
    assert_eq!(
        (
            start["properties"]["messageType"]["minLength"].clone(),
            start["properties"]["messageType"]["maxLength"].clone()
        ),
        (json!(1), json!(200))
    );
    let progress_type = &start["properties"]["progressType"];
    assert_eq!((progress_type["minLength"].clone(), progress_type["maxLength"].clone()), (json!(1), json!(200)));
    let state = &json["state"];
    assert_eq!(state["required"], json!(["request"]), "every other field has a default");
    assert_eq!(state["properties"]["request"]["$ref"], "#/$defs/Run", "the host's typed request");
    let names = |def: &str| -> Vec<Value> {
        state["$defs"][def]["oneOf"].as_array().unwrap().iter().map(|v| v["const"].clone()).collect()
    };
    assert_eq!(names("Goal"), [json!("run"), json!("stop"), json!("remove")]);
    assert_eq!(names("Phase"), [json!("new"), json!("started"), json!("collecting"), json!("ended"), json!("removed")]);
    assert_eq!(names("Outcome"), [json!("exited"), json!("failed"), json!("timedOut"), json!("stopped")]);
    let kinds =
        [json!("notStarted"), json!("outOfMemory"), json!("runtimeEnded"), json!("missing"), json!("runtimeErrors")];
    assert_eq!(names("FailureKind"), kinds);
    let end = &state["$defs"]["ContainerEnd"];
    assert_eq!(end["required"], json!(["outcome", "reason"]), "an end saved before kinds has none");
    assert!(end["properties"]["kind"].is_object());
    assert!(end["properties"]["outputs"].is_object(), "the outputs report, optional");
    let report = &state["$defs"]["OutputsReport"];
    assert_eq!(report["required"], json!(["stored", "bytes", "skipped", "firstSkipped"]));
    assert_eq!(report["properties"]["firstSkipped"]["maxItems"], json!(10));
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reference/contracts/test.container.json");
    assert!(!docs.exists(), "no fixed type name in the catalog");
}

/// The messages pass their samples: what the helpers write and what a client sends.
#[test]
fn the_messages_pass_their_samples() {
    let start = serde_json::to_value(start()).unwrap();
    assert_eq!(start, json!({"type": "Start", "to": "test.watcher/_", "messageType": "Ended"}));
    assert_message_sample::<ContainerMsg>(&start);
    let with_progress = serde_json::to_value(start_progress()).unwrap();
    assert_eq!(
        with_progress,
        json!({"type": "Start", "to": "test.watcher/_", "messageType": "Ended", "progressType": "Progress"})
    );
    assert_message_sample::<ContainerMsg>(&with_progress);
    for message in [ContainerMsg::Stop, ContainerMsg::Remove, ContainerMsg::Check, ContainerMsg::Poll] {
        assert_message_sample::<ContainerMsg>(&serde_json::to_value(message).unwrap());
    }
    let with_reply = serde_json::to_value(start_with_reply("f1", "m1")).unwrap();
    assert_eq!(with_reply, json!({"type": "StartWithReply", "reply": {"run": "test.caller/f1", "request": "m1"}}));
    assert_message_sample::<ContainerMsg>(&with_reply);
    let no_request = json!({"reply": {"run": "test.caller/f1"}});
    assert!(cicada::message::decode::<ContainerMsg>("StartWithReply", &no_request).is_err());
    assert!(cicada::message::decode::<ContainerMsg>("Start", &json!({"to": "test.watcher/_"})).is_err());
    assert!(cicada::message::decode::<ContainerMsg>("Start", &json!({"to": "nope", "messageType": "E"})).is_err());
}

/// The state in each phase, as the actor writes it, and a minimal one pass their samples; an end payload, as the target
/// gets it, passes as a host's message; inconsistent states are refused.
#[tokio::test(start_paused = true)]
async fn the_states_of_each_phase_and_the_end_payload_pass_their_samples() {
    let fake = FakeRuntime::new();
    let mut settings = settings();
    settings.timeout = Some(60 * SECOND);
    let test = harness(&fake, settings).await;
    let job = container(&test, "j1", "alpine:3").await;
    let mut phases = Vec::new();
    let new = test.state_json(&job).await.unwrap();
    assert_eq!(
        new,
        json!({"request": {"image": "alpine:3"}, "goal": null, "phase": "new", "target": null, "reply": null,
        "deadline": null, "end": null, "pending": null, "undelivered": null, "armed": null, "due": null, "errors": 0,
        "progressSeq": 0, "progressHash": null, "outputsUntil": null, "logLinesRead": 0, "logBytesRead": 0,
        "logCut": false, "name": null, "startedAt": null, "endedAt": null})
    );
    phases.push(new);
    test.send(&job, start()).await;
    test.run_until_idle().await;
    phases.push(test.state_json(&job).await.unwrap());
    fake.set_logs("app-j1", "done");
    fake.exit_with("app-j1", ContainerStatus::Failed { code: Some(137), reason: OUT_OF_MEMORY.into() });
    test.advance_time_by(2 * SECOND).await;
    phases.push(test.state_json(&job).await.unwrap());
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    phases.push(test.state_json(&job).await.unwrap());
    let written: Vec<&Value> = phases.iter().map(|state| &state["phase"]).collect();
    assert_eq!(written, ["new", "started", "ended", "removed"]);
    for state in &phases {
        assert_state_sample::<State>(state);
    }
    assert_state_sample::<State>(&json!({"request": {"image": "alpine:3"}}));
    let routed = json!({"request": {"image": "alpine:3"}, "goal": "run", "phase": "started",
        "reply": {"run": "test.caller/f1", "request": "m1"}});
    assert_state_sample::<State>(&routed);
    let saved_by_0_28 = json!({"request": {"image": "alpine:3"}, "goal": "run", "phase": "started",
        "target": {"to": "test.watcher/_", "messageType": "Ended"}});
    assert_state_sample::<State>(&saved_by_0_28);
    assert_eq!(serde_json::from_value::<State>(saved_by_0_28).unwrap().reply, None);
    let end = &phases[3]["end"];
    assert_eq!(
        end,
        &json!({"outcome": "failed", "code": 137, "kind": "outOfMemory", "reason": "out of memory", "logs": "done\n"})
    );
    // Ends without a kind: one that did not fail, and a failed one saved before kinds.
    for end in [
        json!({"outcome": "exited", "code": 0, "kind": null, "reason": "exited with code 0", "logs": ""}),
        json!({"outcome": "failed", "code": null, "reason": "the container went missing", "logs": ""}),
    ] {
        let state = json!({"request": {"image": "alpine:3"}, "goal": "run", "phase": "ended", "end": end});
        assert_state_sample::<State>(&state);
        assert_eq!(serde_json::from_value::<ContainerEnd>(end).unwrap().kind, None);
    }

    let ended = serde_json::to_value(&ends(&test).await[0]).unwrap();
    assert_eq!(ended, json!({"key": "j1", "end": end}));
    let mut sample = json!({"type": "Ended"});
    sample.as_object_mut().unwrap().extend(ended.as_object().unwrap().clone());
    assert_message_sample::<WatcherMsg>(&sample);
    let stopped = json!({"key": "j1", "end": {"outcome": "stopped", "kind": "missing", "reason": "stopped"}});
    assert!(cicada::message::decode::<WatcherMsg>("Ended", &stopped).is_err(), "a kind where none belongs");

    for invalid in [
        json!({}),
        json!({"request": {"image": 1}}),
        json!({"request": {"image": "a"}, "phase": "paused"}),
        json!({"request": {"image": "a"}, "goal": "pause"}),
        json!({"request": {"image": "a"}, "goal": "stop", "phase": "ended"}),
        json!({"request": {"image": "a"}, "phase": "started"}),
        json!({"request": {"image": "a"}, "armed": "m1"}),
        json!({"request": {"image": "a"}, "target": {"to": "test.watcher/_", "messageType": "Ended"},
            "reply": {"run": "test.caller/f1", "request": "m1"}}),
        json!({"request": {"image": "a"}, "goal": "stop", "phase": "ended", "end": {"outcome": "gone", "reason": ""}}),
        json!({"request": {"image": "a"}, "goal": "stop", "phase": "ended",
            "end": {"outcome": "stopped", "kind": "missing", "reason": "stopped"}}),
        json!({"request": {"image": "a"}, "goal": "stop", "phase": "ended",
            "end": {"outcome": "failed", "kind": "lost", "reason": "x"}}),
    ] {
        assert!(serde_json::from_value::<State>(invalid.clone()).is_err(), "{invalid}");
    }
}

/// The job of the turn-limit tests: the test job's spec, with a `MAX_TURN` of `SECS` seconds.
struct Limited<const SECS: u64>;

impl<const SECS: u64> ContainerJob for Limited<SECS> {
    const TYPE: &'static str = "test.limited";
    const MAX_TURN: Option<Duration> = Some(Duration::from_secs(SECS));
    type Request = Run;

    fn spec(&self, name: &str, run: &Run) -> Result<ContainerSpec, String> {
        TestJob::plain().spec(name, run)
    }
}

/// The fake, whose first create takes `pull` after the container is made: a slow pull a turn limit can cut off.
struct SlowPull {
    fake: FakeRuntime,
    pull: Duration,
    pulled: AtomicBool,
}

wrapper!(SlowPull {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.fake.create(spec).await?;
        if !self.pulled.swap(true, Ordering::SeqCst) {
            tokio::time::sleep(self.pull).await;
        }
        Ok(())
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
});

/// A node with the default turn limit (15 minutes) that hosts `Limited<SECS>` on `fake`, whose first create takes
/// `pull`, and the target; the container `j1` of `alpine:3` is created and sent its start.
async fn limited<const SECS: u64>(fake: &FakeRuntime, pull: Duration) -> (TestActors, Container<Limited<SECS>>) {
    let runtime = Arc::new(SlowPull { fake: fake.clone(), pull, pulled: AtomicBool::new(false) });
    let test = TestActors::builder()
        .with(move |node| node.host(ContainerActor::new(Limited::<SECS>, runtime, settings())).host(WatcherActor))
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &Ends::default()).await;
    let job = Container::<Limited<SECS>>::named("j1");
    test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&job, start()).await;
    (test, job)
}

/// Scenario: A slow pull fits: a create step of 20 minutes, past the node's default of 15, within the job's 35.
#[tokio::test(start_paused = true)]
async fn a_create_step_past_the_nodes_default_fits_the_jobs_turn_limit() {
    let fake = FakeRuntime::new();
    let (test, job) = limited::<{ 35 * 60 }>(&fake, 20 * 60 * SECOND).await;
    test.run_until_idle().await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
    assert!(test.failures().await.is_empty(), "no turn fails");
    let poll = test.pending(&job).await.into_iter().next().expect("the next poll");
    assert_eq!((poll.failures, poll.last_error), (0, None), "the step ended done");
}

/// Scenario: A limit below the create step: the step fails with `timeout`, its retry runs it again on the container
/// the cut-off step made.
#[tokio::test(start_paused = true)]
async fn a_create_step_past_the_jobs_turn_limit_times_out_and_its_retry_makes_no_second_container() {
    let fake = FakeRuntime::new();
    let (test, job) = limited::<60>(&fake, 120 * SECOND).await;
    test.run_until_idle().await;
    let poll = test.pending(&job).await.into_iter().next().expect("the poll, to retry");
    assert_eq!(poll.failures, 1);
    assert!(poll.last_error.as_deref().is_some_and(|e| e.contains("timeout")), "{:?}", poll.last_error);
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created, "made, never started");
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors), (Phase::New, 0), "not a runtime error");

    test.advance_time_by(2 * SECOND).await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
    assert_eq!(fake.list(&Label::new("made", "actor")).await.unwrap().len(), 1, "no second container");
    assert!(test.failures().await.is_empty(), "the retry ended done");
}

/// The fake with a registry: a create pulls for `pull` before the container is made, and a create that is cut off
/// loses its pull.
struct Registry {
    fake: FakeRuntime,
    pull: Duration,
    pulls: AtomicUsize,
}

wrapper!(Registry {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.pulls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.pull).await;
        self.fake.create(spec).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
    async fn make_dirs(&self, name: &str, dirs: &[CopyDir]) -> Result<(), ContainerError> {
        self.fake.make_dirs(name, dirs).await
    }
    async fn start_with_files(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        self.fake.start_with_files(name, files).await
    }
});

/// The fake whose create takes a minute and whose start with secret files never returns.
struct NoStart {
    fake: FakeRuntime,
}

wrapper!(NoStart {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        tokio::time::sleep(60 * SECOND).await;
        self.fake.create(spec).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
    async fn start_with_files(&self, _: &str, _: &[CopyFile]) -> Result<(), ContainerError> {
        std::future::pending().await
    }
});

/// Scenario: The first run of a large image: a job without a `MAX_TURN` pulls for 50 minutes on a node whose turns may
/// take one.
#[tokio::test(start_paused = true)]
async fn a_pull_longer_than_the_nodes_turn_limit_is_made_once_without_a_setting() {
    let fake = FakeRuntime::new();
    let runtime =
        Arc::new(Registry { fake: fake.clone(), pull: Duration::from_secs(50 * 60), pulls: AtomicUsize::new(0) });
    let registry = Arc::clone(&runtime);
    let test = TestActors::builder()
        .with(move |node| {
            node.config(NodeConfig { default_max_turn: Duration::from_secs(60), ..NodeConfig::default() })
                .host(ContainerActor::new(TestJob::plain(), runtime, settings()))
                .host(WatcherActor)
        })
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &Ends::default()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    test.run_until_idle().await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
    assert_eq!(registry.pulls.load(Ordering::SeqCst), 1, "one pull");
    assert!(test.failures().await.is_empty(), "no turn fails");
}

/// A node with the job `j1`, its network and, when `stored`, an output store, on a runtime that pulls for a minute; the
/// job is sent its start.
async fn pulling(fake: &FakeRuntime, stored: bool, inputs: Inputs) -> (TestActors, Container<TestJob>) {
    let runtime = Arc::new(Registry { fake: fake.clone(), pull: 60 * SECOND, pulls: AtomicUsize::new(0) });
    let job = TestJob { networks: vec![run_network()], ..with(Ok(inputs)) };
    let actor = ContainerActor::new(job, runtime, defaults());
    let actor = if stored { actor.with_store(Arc::new(MemoryOutputStore::new())) } else { actor };
    let config = NodeConfig { concurrency: 1, ..NodeConfig::default() };
    let test = TestActors::builder()
        .with(move |node| node.host(actor).host(WatcherActor).config(config))
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &Ends::default()).await;
    let job = container(&test, "j1", SECRETS_IMAGE).await;
    test.send(&job, start()).await;
    (test, job)
}

/// As [`pulling`], after the create step, whose container waits for the start step.
async fn pulled(fake: &FakeRuntime, inputs: Inputs) -> (TestActors, Container<TestJob>) {
    let (test, job) = pulling(fake, false, inputs).await;
    for what in ["the start message", "the create step"] {
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "{what}");
    }
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::New);
    (test, job)
}

/// How often the fake was asked to start a container.
fn starts(fake: &FakeRuntime) -> usize {
    methods(fake).into_iter().filter(|method| method.starts_with("start")).count()
}

/// Checks that `job` was stopped before its start, without a container left.
async fn assert_never_started(test: &TestActors, fake: &FakeRuntime, job: &Container<TestJob>, case: &str) {
    let state: State = test.state(job).await;
    let end = state.end.unwrap();
    assert_eq!((state.phase, end.outcome), (Phase::Removed, Outcome::Stopped), "{case}");
    assert_eq!(end.reason, "stopped before its start", "{case}");
    assert_eq!(fake.inspect(&format!("app-{}", job.key)).await.unwrap(), ContainerStatus::Missing, "{case}");
    assert!(test.failures().await.is_empty(), "{case}");
}

/// Scenario: A `Stop` or a `Remove` while the image is pulled. The command never starts, the job ends as one that was
/// stopped, and neither the container nor its network is left.
#[tokio::test(start_paused = true)]
async fn a_stop_in_the_pull_starts_no_command_and_leaves_no_container() {
    for (message, stored) in
        [ContainerMsg::Stop, ContainerMsg::Remove].into_iter().flat_map(|m| [(m.clone(), false), (m, true)])
    {
        let case = format!("{message:?}, stored: {stored}");
        let fake = FakeRuntime::new();
        let (test, job) = pulling(&fake, stored, secret_at("/run/secrets/key")).await;
        let stop = async {
            tokio::time::sleep(30 * SECOND).await;
            test.send(&job, message).await;
        };
        tokio::join!(test.advance_time_by(120 * SECOND), stop);

        assert_eq!(made(&fake), ["create", "remove"], "{case}");
        assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing, "{case}");
        assert!(!has_network(&fake).await, "{case}");
        let state: State = test.state(&job).await;
        assert_eq!((state.phase, state.started_at, state.armed), (Phase::Removed, None, None), "{case}");
        let ends = ends(&test).await;
        assert_eq!(ends.len(), 1, "{case}");
        let end = &ends[0].end;
        assert_eq!((end.outcome, end.code, end.kind), (Outcome::Stopped, None, None), "{case}");
        assert_eq!((end.reason.as_str(), end.logs.as_str()), ("stopped before its start", ""), "{case}");
        assert_eq!(end.outputs, None, "nothing ran: {case}");
        assert!(test.failures().await.is_empty(), "{case}");
    }
}

/// Scenario: A job that nobody stops, whose image is pulled: one turn makes the container, one starts it, at once and
/// without making anything a second time.
#[tokio::test(start_paused = true)]
async fn the_start_takes_one_turn_more_and_no_time() {
    let fake = FakeRuntime::new();
    let mut inputs = secret_at("/run/secrets/key");
    inputs.files.push(CopyFile::new("/in/config.json", "{}"));
    let (test, job) = pulling(&fake, false, inputs).await;
    let asked = test.now();
    assert_eq!(test.run_until_idle().await, 3, "the start message, the create step and the start step");
    assert_eq!(
        methods(&fake),
        ["inspect", "ensure_network", "create", "copy_in", "inspect", "list", "start_with_files"]
    );
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.errors), (Phase::Started, 0));
    assert_eq!(state.started_at, Some(time::add(asked, 60 * SECOND).unwrap()), "only the pull took time");
}

/// Scenario: A job whose container is made in less than a second, as with an image that is there: the turn that makes
/// it starts it too, also when it waited long for that turn.
#[tokio::test(start_paused = true)]
async fn a_container_made_within_a_second_starts_in_the_same_turn() {
    let fake = FakeRuntime::new();
    let test = harness(&fake, settings()).await;
    let job = container(&test, "j1", "alpine:3").await;
    test.send(&job, start()).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the start message");
    tokio::time::sleep(60 * SECOND).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the create step");
    assert_eq!(methods(&fake), ["inspect", "create", "start"]);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
}

/// Scenario: A node killed between the create and the start, before and after the create step was saved. The next node
/// starts the container that is there, once, with its secret files.
#[tokio::test(start_paused = true)]
async fn a_node_killed_between_the_create_and_the_start_costs_no_container() {
    for saved in [false, true] {
        let fake = FakeRuntime::new();
        let secret = secret_at("/run/secrets/key");
        let (test, job) = if saved { pulled(&fake, secret).await } else { killed_in_the_create(&fake, secret).await };
        if saved {
            let lost = claim_and_abandon(test.store(), &test.system().hosted_types(), 30 * SECOND, 1).await.unwrap();
            assert_eq!(lost.len(), 1, "the start step was claimed by the node that died");
        }
        test.advance_time_by(120 * SECOND).await;
        assert_eq!(starts(&fake), 1, "saved: {saved}");
        assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Running);
        assert_eq!(fake.secret_files("app-j1").len(), 1);
        assert_eq!(fake.list(&Label::new(PREFIX_LABEL, "app-")).await.unwrap().len(), 1);
        assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
    }
}

/// The job `j1`, whose node died in the create step after it made the container.
async fn killed_in_the_create(fake: &FakeRuntime, inputs: Inputs) -> (TestActors, Container<TestJob>) {
    let test = harness_on(Arc::new(fake.clone()), defaults(), with(Ok(inputs))).await;
    let job = container(&test, "j1", SECRETS_IMAGE).await;
    test.send(&job, start()).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the start message");
    let lost = claim_and_abandon(test.store(), &test.system().hosted_types(), 30 * SECOND, 1).await.unwrap();
    assert_eq!(lost.len(), 1, "the create step");
    let mut made = own("app-j1", SECRETS_IMAGE);
    made.secret_files = true;
    made.tmpfs.push(Tmpfs::new("/run/secrets"));
    fake.create(&made).await.unwrap();
    (test, job)
}

/// Scenario: A `Stop` while the start step waits in the mailbox, behind which it is: the type is paused for an hour, or
/// the node that claimed the start died. So does one that came before a node died in the create step, whose next try
/// finds the image there. The command never starts.
#[tokio::test(start_paused = true)]
async fn a_stop_while_the_start_waits_starts_no_command() {
    for case in ["a paused type", "a lost claim of the start", "a lost claim of the create"] {
        let fake = FakeRuntime::new();
        let secret = secret_at("/run/secrets/key");
        let (test, job) = match case {
            "a lost claim of the create" => killed_in_the_create(&fake, secret).await,
            _ => pulled(&fake, secret).await,
        };
        let system = test.system();
        let paused = TypeName::parse(TestJob::TYPE).unwrap();
        match case {
            "a paused type" => assert!(system.pause_type(&paused).await.unwrap()),
            "a lost claim of the start" => {
                let lost = claim_and_abandon(test.store(), &system.hosted_types(), 30 * SECOND, 1).await.unwrap();
                assert_eq!(lost.len(), 1);
            }
            _ => {}
        }
        test.send(&job, ContainerMsg::Stop).await;
        if case == "a paused type" {
            test.advance_time_by(3600 * SECOND).await;
            assert!(system.resume_type(&paused).await.unwrap());
        }
        test.advance_time_by(120 * SECOND).await;
        assert_eq!(starts(&fake), 0, "{case}");
        assert_never_started(&test, &fake, &job, case).await;
    }
}

/// Scenario: A node that runs one turn at a time, with two jobs that both pull for a minute. The start of the first
/// waits behind the pull of the second, and the first is stopped meanwhile: it never starts. The second starts once.
#[tokio::test(start_paused = true)]
async fn a_stop_while_the_start_waits_on_a_full_node_starts_no_command() {
    let fake = FakeRuntime::new();
    let (test, first) = pulling(&fake, false, secret_at("/run/secrets/key")).await;
    let second = container(&test, "j2", SECRETS_IMAGE).await;
    test.send(&second, start()).await;
    assert_eq!(test.system().run_due_turns(2).await.unwrap(), 2, "the start messages");
    test.system().start().await.unwrap();
    tokio::time::sleep(90 * SECOND).await;
    assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created, "it waits for the pull of the second");
    test.send(&first, ContainerMsg::Stop).await;
    tokio::time::sleep(60 * SECOND).await;
    assert_never_started(&test, &fake, &first, "a full node").await;
    assert_eq!(starts(&fake), 1);
    assert_eq!(fake.inspect("app-j2").await.unwrap(), ContainerStatus::Running);
}

/// Scenario: A start that waited an hour and that nobody stopped: it lets what is behind it go first, once, and then
/// starts the container, also when that takes an hour again.
#[tokio::test(start_paused = true)]
async fn a_start_that_waited_long_starts_after_one_turn_more() {
    let fake = FakeRuntime::new();
    let (test, job) = pulled(&fake, secret_at("/run/secrets/key")).await;
    for (started, what) in [(0, "the start step goes to the back"), (1, "the start")] {
        tokio::time::sleep(3600 * SECOND).await;
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "{what}");
        assert_eq!(starts(&fake), started, "{what}");
    }
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
}

/// Scenario: The stops that a start does not see, as no turn sees what is behind it in the mailbox: one that waits
/// behind the poll that makes the container in less than a second, and one that comes while a start waits for the
/// second time. The container starts, and the next turn stops it.
#[tokio::test(start_paused = true)]
async fn a_stop_behind_a_quick_create_or_a_second_wait_comes_after_the_start() {
    for quick in [true, false] {
        let fake = FakeRuntime::new();
        let (test, job) = if quick {
            let test = harness(&fake, defaults()).await;
            let job = container(&test, "j1", "alpine:3").await;
            test.send(&job, start()).await;
            (test, job)
        } else {
            let (test, job) = pulled(&fake, Inputs::default()).await;
            tokio::time::sleep(60 * SECOND).await;
            (test, job)
        };
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the turn that arms the poll");
        test.send(&job, ContainerMsg::Stop).await;
        tokio::time::sleep(60 * SECOND).await;
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the start");
        assert_eq!(starts(&fake), 1, "quick: {quick}");
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the stop message");
        test.run_until_idle().await;
        let end = test.state::<_, State>(&job).await.end.unwrap();
        assert_eq!(end.outcome, Outcome::Stopped, "quick: {quick}");
        assert_ne!(end.reason, "stopped before its start", "quick: {quick}");
    }
}

/// Scenario: The start step never returns. It is cut off six times, and the reason names it.
#[tokio::test(start_paused = true)]
async fn a_start_step_that_never_returns_is_named_in_the_reason() {
    let fake = FakeRuntime::new();
    let runtime = Arc::new(NoStart { fake: fake.clone() });
    let test = harness_on(runtime, defaults(), with(Ok(secret_at("/run/secrets/key")))).await;
    let job = container(&test, "j1", SECRETS_IMAGE).await;
    test.send(&job, start()).await;
    test.advance_time_by(8 * 3600 * SECOND).await;
    let end = test.state::<_, State>(&job).await.end.unwrap();
    let reason = "the start of the container failed 6 times; last: timeout, past the job's MAX_TURN of PT1H";
    assert_eq!((end.kind, end.reason.as_str()), (Some(FailureKind::RuntimeErrors), reason));
}

/// Scenario: A job that a node of 0.42 left in some phase, with a poll of that version, which says nothing about the
/// start step. It goes on from there: it runs at most once, sends one end and leaves no container.
#[tokio::test(start_paused = true)]
async fn a_job_that_an_older_node_left_goes_on() {
    let target = json!({"to": "test.watcher/_", "messageType": "Ended"});
    let end = json!({"outcome": "exited", "code": 0, "kind": null, "reason": "exited with code 0", "logs": ""});
    let exited = ContainerStatus::Exited { code: 0 };
    let state =
        |phase: &str| json!({"request": {"image": "alpine:3"}, "goal": "run", "phase": phase, "target": target});
    let with_end = |phase: &str, field: &str, goal: &str| {
        let mut state = state(phase);
        (state[field], state["goal"]) = (end.clone(), json!(goal));
        state
    };
    // The state, the container that is there, and how often the new node starts one and sends an end.
    for (state, there, starts, sent) in [
        (state("new"), ContainerStatus::Missing, 1, 1),
        (state("new"), ContainerStatus::Created, 1, 1),
        (state("new"), ContainerStatus::Running, 0, 1),
        (state("started"), ContainerStatus::Running, 0, 1),
        (state("started"), exited.clone(), 0, 1),
        (with_end("collecting", "pending", "run"), exited.clone(), 0, 1),
        (with_end("ended", "end", "remove"), exited.clone(), 0, 0),
        (with_end("removed", "end", "remove"), ContainerStatus::Missing, 0, 0),
    ] {
        let case = format!("{} with a container that is {there:?}", state["phase"]);
        let fake = FakeRuntime::new();
        if there != ContainerStatus::Missing {
            make(&fake, &own("app-j1", "alpine:3"), &there).await;
        }
        let before = methods(&fake).len();
        let runtime = Arc::new(fake.clone());
        let test = TestActors::builder()
            .with(move |node| {
                let actor = ContainerActor::new(TestJob::plain(), runtime, defaults());
                node.host(actor.with_store(Arc::new(MemoryOutputStore::new()))).host(WatcherActor)
            })
            .build()
            .await
            .unwrap();
        test.create(&Watcher, &Ends::default()).await;
        let job = Container::<TestJob>::named("j1");
        test.create(&job, &state).await;
        test.send(&job, ContainerMsg::Check).await;
        test.advance_time_by(10 * SECOND).await;
        let started = methods(&fake)[before..].iter().filter(|method| **method == "start").count();
        assert_eq!(started, starts, "{case}");
        if fake.inspect("app-j1").await.unwrap() == ContainerStatus::Running {
            fake.exit_with("app-j1", exited.clone());
        }
        test.advance_time_by(10 * SECOND).await;
        assert_eq!(ends(&test).await.len(), sent, "{case}");
        let state: State = test.state(&job).await;
        assert_eq!((state.phase, state.end.unwrap().outcome), (Phase::Removed, Outcome::Exited), "{case}");
        assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Missing, "{case}");
        assert!(test.failures().await.is_empty(), "{case}");
    }
}

/// Scenario: Between the create and the start the container is removed from outside, or another job's container takes
/// its name. A container that is gone is made again with its inputs; another's is never started.
#[tokio::test(start_paused = true)]
async fn a_container_that_is_not_there_at_the_start_step_is_not_started() {
    for taken in [false, true] {
        let fake = FakeRuntime::new();
        let (test, job) = pulled(&fake, out_and_config()).await;
        fake.remove("app-j1").await.unwrap();
        if taken {
            fake.create(&labelled("app-j1", "alpine:3", "app-build-")).await.unwrap();
        }
        test.advance_time_by(120 * SECOND).await;
        let state: State = test.state(&job).await;
        if taken {
            let end = state.end.unwrap();
            assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
            assert!(end.reason.starts_with("the container name app-j1 is taken"), "{}", end.reason);
            assert_eq!(fake.inspect("app-j1").await.unwrap(), ContainerStatus::Created, "left alone");
        } else {
            assert_eq!((state.phase, state.errors), (Phase::Started, 0));
            let copies = methods(&fake).into_iter().filter(|method| *method == "copy_in").count();
            assert_eq!(copies, 2, "the new container has its inputs too");
        }
    }
}

/// Scenario: A zero limit is refused at registration.
#[tokio::test(start_paused = true)]
async fn a_zero_turn_limit_is_refused_at_registration() {
    let runtime = Arc::new(FakeRuntime::new());
    let refused = TestActors::builder()
        .with(move |node| node.host(ContainerActor::new(Limited::<0>, runtime, settings())))
        .build()
        .await
        .err()
        .expect("refused");
    let problems: Vec<String> = refused.problems.iter().map(ToString::to_string).collect();
    assert!(problems.iter().any(|p| p.contains("MAX_TURN must be positive")), "{problems:?}");
}
