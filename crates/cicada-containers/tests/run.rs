//! A container in one call (ADR 0116) on virtual time: `step.container` in a flow and `Containers` in host code, on the
//! ready-made job `cicada.container`. And that job's contract, pinned in `docs/reference/contracts`.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use cicada::actor::contract_of;
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::runtime::{ActorApiError, ActorCalls, SendReceipt};
use cicada_actors::{Flow, FlowActor, FlowHandle, FlowOutcome, FlowRun, FlowState, FlowStatus, Step};
use cicada_axum::assert_state_sample;
use cicada_containers::{
    Call, Container, ContainerActor, ContainerEnd, ContainerError, ContainerRuntime, ContainerSettings, ContainerSpec,
    ContainerState, ContainerStatus, ContainerSteps, ContainerSummary, Containers, CopyFile, ErrorKind, FailureKind,
    FakeRuntime, GenericJob, Label, MemoryOutputStore, Method, NetworkRemoval, NetworkSpec, Outcome, OutputStore,
    PREFIX_LABEL, Phase, Run, Swept, VolumeSpec,
};
use cicada_test::{TestActors, UPDATE_CONTRACTS_ENV, claim_and_abandon, describe_changes, version_problem};
use serde_json::{Map, Value, json};

const SECOND: Duration = Duration::from_secs(1);

/// The flow of the guide: runs the container it is given and returns its end.
struct Scan;

impl Flow for Scan {
    const TYPE: &'static str = "test.scan";
    type Input = Run;
    type Output = ContainerEnd;

    async fn run(&self, step: &mut Step, run: Run) -> Result<ContainerEnd, HandlerError> {
        step.container("scan", run).await
    }
}

/// A flow that needs its container to succeed, with a step id of its input's length.
struct Strict;

impl Flow for Strict {
    const TYPE: &'static str = "test.strict";
    type Input = usize;
    type Output = String;

    async fn run(&self, step: &mut Step, length: usize) -> Result<String, HandlerError> {
        let end = step.container(&"s".repeat(length), echo()).await?;
        Ok(end.into_success()?.logs)
    }
}

fn echo() -> Run {
    Run::image("alpine:3").cmd(["echo", "hello"])
}

fn actor(fake: &FakeRuntime) -> ContainerActor<GenericJob> {
    ContainerActor::generic(fake.clone(), ContainerSettings::new("job-").unwrap())
}

/// The fake with a registry, whose every create pulls for this long first.
struct Pulling(FakeRuntime, Duration);

impl From<Pulling> for Arc<dyn ContainerRuntime> {
    fn from(runtime: Pulling) -> Self {
        Arc::new(runtime)
    }
}

#[async_trait]
impl ContainerRuntime for Pulling {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        tokio::time::sleep(self.1).await;
        self.0.create(spec).await
    }
    async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        self.0.copy_in(name, files).await
    }
    async fn start(&self, name: &str) -> Result<(), ContainerError> {
        self.0.start(name).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.0.inspect(name).await
    }
    async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError> {
        self.0.logs(name, tail_lines).await
    }
    async fn stop(&self, name: &str, grace: Duration) -> Result<(), ContainerError> {
        self.0.stop(name, grace).await
    }
    async fn remove(&self, name: &str) -> Result<(), ContainerError> {
        self.0.remove(name).await
    }
    async fn list(&self, label: &Label) -> Result<Vec<ContainerSummary>, ContainerError> {
        self.0.list(label).await
    }
    async fn ensure_network(&self, spec: &NetworkSpec) -> Result<(), ContainerError> {
        self.0.ensure_network(spec).await
    }
    async fn remove_network(&self, name: &str) -> Result<NetworkRemoval, ContainerError> {
        self.0.remove_network(name).await
    }
    async fn ensure_volume(&self, spec: &VolumeSpec) -> Result<(), ContainerError> {
        self.0.ensure_volume(spec).await
    }
    async fn sweep(&self, label: &Label) -> Result<Swept, ContainerError> {
        self.0.sweep(label).await
    }
}

/// A node with `actor` and the test flows.
async fn node(actor: ContainerActor<GenericJob>) -> TestActors {
    TestActors::builder()
        .with(|node| node.host(actor).host(FlowActor::new(Scan)).host(FlowActor::new(Strict)))
        .build()
        .await
        .unwrap()
}

/// Starts the run `key` of `Scan`, and runs it until it waits for its container.
async fn scan<'a>(test: &'a TestActors, key: &str, run: Run) -> FlowHandle<'a, Scan> {
    let handle = FlowRun::<Scan>::named(key).start(test.system(), run).await.unwrap();
    test.run_until_idle().await;
    handle
}

/// The end that the ended run returned.
async fn output(run: &FlowHandle<'_, Scan>) -> ContainerEnd {
    match run.result(SECOND).await.unwrap() {
        FlowOutcome::FlowDone { output, .. } => output,
        other => panic!("{other:?}"),
    }
}

/// The names of the containers that `fake` holds.
async fn names(fake: &FakeRuntime) -> Vec<String> {
    let mine = Label::new(PREFIX_LABEL, "job-");
    fake.list(&mine).await.unwrap().into_iter().map(|c| c.name).collect()
}

/// The one container that `fake` holds.
async fn only(fake: &FakeRuntime) -> String {
    let names = names(fake).await;
    assert_eq!(names.len(), 1, "{names:?}");
    names[0].clone()
}

/// How often a container was created and started.
fn made(fake: &FakeRuntime) -> (usize, usize) {
    let calls = fake.calls();
    let count = |wanted: fn(&Call) -> bool| calls.iter().filter(|call| wanted(call)).count();
    (count(|call| matches!(call, Call::Create(_))), count(|call| matches!(call, Call::Start(_))))
}

#[tokio::test(start_paused = true)]
async fn a_flow_runs_a_container_in_one_call_and_none_is_left() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let run = scan(&test, "r/1", echo()).await;
    let name = only(&fake).await;
    assert!(name.starts_with("job-r-1-scan-"), "{name}");
    let Some(Call::Create(spec)) = fake.calls().into_iter().find(|call| matches!(call, Call::Create(_))) else {
        panic!("{:?}", fake.calls())
    };
    assert_eq!((spec.image.as_str(), spec.command), ("alpine:3", Some(vec!["echo".into(), "hello".into()])));
    assert_eq!(run.status().await.unwrap(), FlowStatus::Running);

    fake.set_logs(&name, "hello\n");
    fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    let end = output(&run).await;
    assert!(end.success());
    assert_eq!((end.code, end.logs.as_str()), (Some(0), "hello\n"));
    assert!(names(&fake).await.is_empty(), "the container is removed");
    let jobs = test.list("cicada.container/").await;
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert_eq!(test.system().get_actor(&jobs[0]).await.unwrap().unwrap().parent, Some(run.run().address().unwrap()));
    assert!(test.failures().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn every_field_of_a_run_reaches_the_container_and_its_timeout_wins() {
    let fake = FakeRuntime::new();
    let mut settings = ContainerSettings::new("job-").unwrap();
    settings.timeout = Some(3600 * SECOND);
    let test = node(ContainerActor::generic(fake.clone(), settings)).await;
    let run = echo()
        .entrypoint(["/bin/sh"])
        .env("A", "1")
        .workdir("/work")
        .user("1000:1000")
        .cpus(1.5)
        .memory_mib(512)
        .timeout(10 * SECOND);
    let handle = scan(&test, "r1", run).await;
    let Some(Call::Create(spec)) = fake.calls().into_iter().find(|call| matches!(call, Call::Create(_))) else {
        panic!("{:?}", fake.calls())
    };
    assert_eq!(spec.entrypoint, Some(vec!["/bin/sh".to_owned()]));
    assert_eq!(spec.env.get("A").map(String::as_str), Some("1"));
    assert_eq!((spec.workdir.as_deref(), spec.user.as_deref()), (Some("/work"), Some("1000:1000")));
    assert_eq!((spec.cpu_millis, spec.memory_bytes), (Some(1500), Some(512 << 20)));

    test.advance_time_by(20 * SECOND).await;
    let end = output(&handle).await;
    assert_eq!(end.outcome, Outcome::TimedOut);
    assert!(!end.success());
    assert!(names(&fake).await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn into_success_ends_the_run_at_once_with_the_reason_and_the_end_of_the_log() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let run = FlowRun::<Strict>::named("r1").start(test.system(), 4).await.unwrap();
    test.run_until_idle().await;
    let name = only(&fake).await;
    fake.set_logs(&name, "one\ntwo\n");
    fake.exit_with(&name, ContainerStatus::Exited { code: 3 });
    test.advance_time_by(2 * SECOND).await;
    let FlowOutcome::FlowFailed { reason, .. } = run.result(SECOND).await.unwrap() else { panic!("it failed") };
    assert_eq!(reason, "the container failed: exited with code 3; its log ends with: one\ntwo");
}

/// With a store, the end of a one-call container says that its stored log was cut, also when an archiver cut it and
/// Docker stops answering before the actor reads it. The container of a cut log is removed at its end.
#[tokio::test(start_paused = true)]
async fn the_end_of_a_run_says_that_its_stored_log_was_cut() {
    for down in [false, true] {
        let fake = FakeRuntime::new();
        let mut settings = ContainerSettings::new("job-").unwrap();
        (settings.stored_log_lines, settings.max_errors) = (2, 2);
        let store = MemoryOutputStore::new();
        let test = node(ContainerActor::generic(fake.clone(), settings).with_store(Arc::new(store.clone()))).await;
        let run = scan(&test, "r1", echo()).await;
        let name = only(&fake).await;
        fake.set_logs(&name, "one\ntwo\nthree\n");
        if down {
            let mut page = fake.logs_since(&name, None, 2).await.unwrap();
            page.cut = true;
            store.append_logs(&name, None, &page).await.unwrap();
        }
        fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
        tokio::time::sleep(2 * SECOND).await;
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the poll that sees the exit");
        if down {
            fake.fail_always(Method::List, ErrorKind::DaemonUnavailable);
        }
        test.advance_time_by(60 * SECOND).await;
        let end = output(&run).await;
        assert!(end.success());
        let outputs = end.outputs.unwrap();
        assert!(outputs.log_cut, "{outputs:?}");
        assert_eq!(outputs.error.is_some(), down, "{outputs:?}");
        assert_eq!(fake.inspect(&name).await.unwrap() == ContainerStatus::Missing, !down, "removed when collected");
    }
}

/// The files of the folder that the request names are in the store when the container is gone, also of a program that
/// failed; without a store the end is the same and keeps none. A path that cannot be one starts nothing.
#[tokio::test(start_paused = true)]
async fn the_outputs_of_a_run_are_kept_at_its_end() {
    for stores in [true, false] {
        let fake = FakeRuntime::new();
        let store = MemoryOutputStore::new();
        let mut actor = actor(&fake);
        if stores {
            actor = actor.with_store(Arc::new(store.clone()));
        }
        let test = node(actor).await;
        let run = scan(&test, "r1", echo().outputs("/work/out")).await;
        let name = only(&fake).await;
        fake.put_file(&name, CopyFile::new("/work/out/report.txt", "all well"));
        fake.put_file(&name, CopyFile::new("/work/other.txt", "not asked for"));
        fake.exit_with(&name, ContainerStatus::Exited { code: 1 });
        test.advance_time_by(10 * SECOND).await;
        let end = output(&run).await;
        assert_eq!(end.code, Some(1));
        assert_eq!(end.outputs.map(|outputs| (outputs.stored, outputs.bytes)), stores.then_some((1, 8)));
        assert!(names(&fake).await.is_empty(), "the container is removed");
        let kept: Vec<String> = store.files(&name).await.unwrap().into_iter().map(|file| file.path).collect();
        assert_eq!(kept, if stores { vec!["/work/out/report.txt"] } else { vec![] });
    }

    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let end = output(&scan(&test, "bad", echo().outputs("out")).await).await;
    assert_eq!((end.kind, made(&fake)), (Some(FailureKind::NotStarted), (0, 0)));
    assert_eq!(end.reason, "outputs: \"out\" is a relative path");
}

#[tokio::test(start_paused = true)]
async fn an_id_that_is_too_long_starts_nothing() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let long = FlowRun::<Strict>::named("long").start(test.system(), 94).await.unwrap();
    let fits = FlowRun::<Strict>::named("fits").start(test.system(), 93).await.unwrap();
    test.run_until_idle().await;
    let FlowOutcome::FlowFailed { reason, .. } = long.result(SECOND).await.unwrap() else { panic!("it failed") };
    assert_eq!(reason, "the id of a container step is at most 93 characters, was 94");
    assert_eq!(fits.status().await.unwrap(), FlowStatus::Running);
    assert!(only(&fake).await.starts_with("job-fits-"));
}

/// A run that is deleted and started again under its key gets a container of its own, not that of its former life.
#[tokio::test(start_paused = true)]
async fn a_run_started_again_under_its_key_does_not_adopt_the_old_container() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let run = scan(&test, "r1", echo()).await;
    let old = only(&fake).await;
    test.system().delete_actor(&run.run().address().unwrap()).await.unwrap();
    fake.exit_with(&old, ContainerStatus::Exited { code: 9 });

    let run = scan(&test, "r1", echo()).await;
    let new = names(&fake).await.into_iter().find(|name| *name != old).expect("a second container");
    fake.exit_with(&new, ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    assert_eq!(output(&run).await.code, Some(0));
}

/// The node dies in a poll of the running container; another one takes over when the lease ran out.
#[tokio::test(start_paused = true)]
async fn after_a_restart_the_flow_gets_the_end_of_the_container_that_was_started_once() {
    let fake = FakeRuntime::new();
    let first = node(actor(&fake)).await;
    let run = FlowRun::<Scan>::named("r1").start(first.system(), echo()).await.unwrap();
    first.run_until_idle().await;
    let name = only(&fake).await;
    tokio::time::sleep(2 * SECOND).await;
    let lost = claim_and_abandon(first.store(), &first.system().hosted_types(), 30 * SECOND, 1).await.unwrap();
    assert_eq!(lost[0].address.type_name().as_str(), "cicada.container", "the poll was claimed: {lost:?}");

    let second = ActorSystem::builder(first.store().clone()).host(actor(&fake)).host(FlowActor::new(Scan)).build();
    second.start().await.unwrap();
    fake.set_logs(&name, "hello\n");
    fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
    let FlowOutcome::FlowDone { output, .. } = run.result(120 * SECOND).await.unwrap() else { panic!("it is done") };
    assert_eq!((output.code, output.logs.as_str()), (Some(0), "hello\n"));
    tokio::time::sleep(5 * SECOND).await;
    assert_eq!(made(&fake), (1, 1), "created and started once");
    assert!(names(&fake).await.is_empty());
    second.stop().await;
}

/// `Scan` has no `on_cancel` of its own, and Docker is away when the cancel comes: the run waits for the stop.
#[tokio::test(start_paused = true)]
async fn a_cancelled_run_ends_once_its_container_is_stopped_and_leaves_none() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let run = scan(&test, "r1", echo()).await;
    let name = only(&fake).await;
    fake.fail_always(Method::Stop, ErrorKind::DaemonUnavailable);
    run.cancel().await.unwrap();
    test.run_until_idle().await;
    assert_eq!(run.status().await.unwrap(), FlowStatus::Cancelling);
    assert_eq!(only(&fake).await, name, "it still works");

    fake.clear_failures();
    test.advance_time_by(60 * SECOND).await;
    assert_eq!(run.status().await.unwrap(), FlowStatus::Cancelled);
    assert!(fake.calls().iter().any(|call| matches!(call, Call::Stop { name: stopped, .. } if *stopped == name)));
    assert!(names(&fake).await.is_empty(), "it is stopped and removed");
    assert_eq!(made(&fake), (1, 1));
}

/// Scenario: A run that is cancelled while the image of its container is pulled: the command never starts, and the run
/// ends once the container is gone.
#[tokio::test(start_paused = true)]
async fn a_run_cancelled_in_the_pull_starts_no_command_and_leaves_no_container() {
    let fake = FakeRuntime::new();
    let runtime = Pulling(fake.clone(), 60 * SECOND);
    let test = node(ContainerActor::generic(runtime, ContainerSettings::new("job-").unwrap())).await;
    test.system().start().await.unwrap(); // as a node, which runs the turns of the flow during the pull
    let run = FlowRun::<Scan>::named("r1").start(test.system(), echo()).await.unwrap();
    tokio::time::sleep(30 * SECOND).await;
    run.cancel().await.unwrap();
    tokio::time::sleep(60 * SECOND).await;
    assert_eq!(run.status().await.unwrap(), FlowStatus::Cancelled);
    assert_eq!(made(&fake), (1, 0), "created, never started");
    assert!(names(&fake).await.is_empty(), "no container is left");
    assert!(test.failures().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_image_that_is_not_allowed_is_refused_with_a_reason() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake).images(["alpine:3", "ghcr.io/acme/*"]).unwrap()).await;
    let refused = scan(&test, "bad", Run::image("evil:1")).await;
    let end = output(&refused).await;
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    assert_eq!(end.reason, "the image `evil:1` is not one this node runs; it allows alpine:3, ghcr.io/acme/*");
    assert_eq!(made(&fake), (0, 0), "nothing is created");
    scan(&test, "good", Run::image("ghcr.io/acme/scan:1")).await;
    assert_eq!(made(&fake), (1, 1));
}

#[test]
fn a_list_of_images_takes_a_star_only_after_a_name_or_a_path() {
    let images = |list: &[&str]| actor(&FakeRuntime::new()).images(list.iter().copied());
    assert!(images(&["alpine:3", "alpine:*", "ghcr.io/acme/*", "alpine@sha256:*"]).is_ok());
    assert!(images(&[]).is_ok(), "nothing may run");
    for bad in ["", "*", ":*", "/*", "alpine*", "ghcr.io/*/scan:1", "a/*/*", "alpine:**"] {
        let refused = images(&["alpine:3", bad]).err().map(|e| e.to_string());
        assert!(refused.as_ref().is_some_and(|e| e.contains(&format!("{bad:?}"))), "{bad}: {refused:?}");
    }
}

/// Runs the host's `call` while the container it starts exits with `code`.
async fn ending<T>(test: &TestActors, fake: &FakeRuntime, code: i64, call: impl Future<Output = T>) -> T {
    let node = async {
        tokio::task::yield_now().await;
        test.run_until_idle().await;
        fake.exit_with(&only(fake).await, ContainerStatus::Exited { code });
        test.advance_time_by(2 * SECOND).await;
    };
    tokio::join!(call, node).0
}

#[tokio::test(start_paused = true)]
async fn host_code_runs_a_container_and_gets_its_end() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let containers = Containers::new(test.system());
    let end = ending(&test, &fake, 0, containers.run(echo())).await.unwrap();
    assert!(end.success());
    let end = ending(&test, &fake, 2, containers.run(echo())).await.unwrap();
    assert_eq!((end.outcome, end.code), (Outcome::Exited, Some(2)), "a second container");
    assert_eq!(made(&fake), (2, 2));
    assert!(names(&fake).await.is_empty(), "both are removed");
    assert!(test.list("cicada.container/").await.is_empty(), "and their actors are deleted");
    assert!(test.failures().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_run_whose_container_is_gone_leaves_no_actor() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let node = async {
        tokio::task::yield_now().await;
        test.run_until_idle().await;
        fake.remove(&only(&fake).await).await.unwrap();
        test.advance_time_by(2 * SECOND).await;
    };
    let (end, ()) = tokio::join!(Containers::new(test.system()).run(echo()), node);
    assert_eq!(end.unwrap().kind, Some(FailureKind::Missing));
    assert!(test.list("cicada.container/").await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn run_as_runs_a_key_once_and_returns_its_end_again() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let containers = Containers::new(test.system());
    let cut_off = tokio::time::timeout(Duration::from_millis(10), containers.run_as("nightly", echo())).await;
    assert!(cut_off.is_err());
    let end = ending(&test, &fake, 0, containers.run_as("nightly", echo())).await.unwrap();
    assert!(end.success());
    assert_eq!(containers.run_as("nightly", Run::image("other:1")).await.unwrap(), end);
    assert_eq!(made(&fake), (1, 1));
    let state: ContainerState<Run> = test.state(&Container::<GenericJob>::named("nightly")).await;
    assert_eq!((state.phase, state.request), (Phase::Removed, echo()));
}

/// A node whose reads fail while `down` is set.
struct Flaky {
    node: ActorSystem,
    down: AtomicBool,
}

#[async_trait]
impl ActorCalls for Flaky {
    async fn create_actor_with(
        &self,
        address: &ActorAddress,
        state: Value,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        ActorCalls::create_actor_with(&self.node, address, state, options).await
    }

    async fn send_message(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        ActorCalls::send_message(&self.node, to, message_type, payload, options).await
    }

    async fn watch(&self, target: &cicada::WatchTarget, watcher: &ActorAddress) -> Result<bool, ActorApiError> {
        ActorCalls::watch(&self.node, target, watcher).await
    }

    async fn read_state(&self, address: &ActorAddress) -> Result<Option<Value>, ActorApiError> {
        if self.down.load(Ordering::SeqCst) {
            return Err(ActorApiError::Unavailable("the node restarts".to_owned()));
        }
        self.node.read_state(address).await
    }

    async fn delete_actor(&self, address: &ActorAddress) -> Result<bool, ActorApiError> {
        ActorCalls::delete_actor(&self.node, address).await
    }
}

#[tokio::test(start_paused = true)]
async fn a_wait_survives_a_minute_without_its_node_and_no_longer() {
    let fake = FakeRuntime::new();
    let test = node(actor(&fake)).await;
    let flaky = Arc::new(Flaky { node: test.system().clone(), down: AtomicBool::new(true) });
    let started = tokio::time::Instant::now();
    let gone = Containers::new(&*flaky).run_as("a", echo()).await;
    assert!(matches!(gone, Err(ActorApiError::Unavailable(_))), "{gone:?}");
    assert!((60..63).contains(&started.elapsed().as_secs()), "{:?}", started.elapsed());

    let waiting = Arc::clone(&flaky);
    let wait = tokio::spawn(async move { Containers::new(&*waiting).run_as("a", echo()).await });
    tokio::time::sleep(50 * SECOND).await;
    flaky.down.store(false, Ordering::SeqCst);
    test.run_until_idle().await;
    fake.exit_with(&only(&fake).await, ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
    assert!(wait.await.unwrap().unwrap().success());

    test.system().delete_actor(&Container::<GenericJob>::named("a").address().unwrap()).await.unwrap();
    fake.fail_always(Method::Inspect, ErrorKind::Other);
    let deleted = async {
        tokio::time::sleep(SECOND).await;
        test.system().delete_actor(&Container::<GenericJob>::named("a").address().unwrap()).await.unwrap();
    };
    let (ended, ()) = tokio::join!(Containers::new(&*flaky).run_as("a", echo()), deleted);
    assert!(matches!(ended, Err(ActorApiError::NoSuchInstance(_))), "{ended:?}");
}

/// `value` with the keys of every object sorted, as the references are written.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|key| (key.clone(), sorted(&object[key]))).collect::<Map<_, _>>())
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// The job's contract against `docs/reference/contracts/cicada.container.json`, as text with its descriptions, as
/// `cicada-actors`' `wire_formats.rs` checks the other ready-made types; rewritten by `CICADA_UPDATE_CONTRACTS=true`
/// unless the contract changed and its version did not.
#[test]
fn the_contract_of_the_ready_made_job_matches_its_reference() {
    let contract = contract_of::<ContainerActor<GenericJob>>().unwrap();
    assert_eq!(contract.type_name().as_str(), "cicada.container");
    assert_eq!((contract.version(), contract.base_version()), (2, cicada_containers::CONTAINER_VERSION));
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reference/contracts/cicada.container.json");
    let current = serde_json::to_string_pretty(&sorted(&contract.to_json())).unwrap() + "\n";
    let recorded = std::fs::read_to_string(&file).ok();
    if recorded.as_deref() == Some(current.as_str()) {
        return;
    }
    let old = recorded
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|json| Contract::from_json(&json).ok());
    if let Some(problem) = old.as_ref().and_then(|old| version_problem(old, &contract)) {
        panic!("{problem} ({})", file.display());
    }
    if std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|value| value == "true") {
        std::fs::write(&file, current).unwrap();
        return;
    }
    let changes = match old {
        None => vec!["the reference is missing or is not a contract".to_owned()],
        Some(old) if old.hash() == contract.hash() => vec!["a description (doc comment) changed".to_owned()],
        Some(old) => describe_changes(&old, &contract),
    };
    panic!(
        "cicada.container differs from {}:\n  - {}\nIf the change is meant, rewrite it with \
         {UPDATE_CONTRACTS_ENV}=true and commit it.",
        file.display(),
        changes.join("\n  - ")
    );
}

/// What a client writes to create one over HTTP, and what a run of the builder is saved as.
#[test]
fn a_run_passes_its_samples() {
    type State = ContainerState<Run>;
    assert_state_sample::<State>(&json!({"request": {"image": "alpine:3"}}));
    let full = echo().entrypoint(["sh"]).env("A", "1").workdir("/w").user("1").cpus(0.5).memory_mib(1).timeout(SECOND);
    let full = full.outputs("/out");
    assert_state_sample::<State>(&serde_json::to_value(ContainerState::new(full)).unwrap());
    assert_eq!(FlowState::<Run, ContainerEnd>::new(echo()).input, echo());
}
