//! The run and its agent container (`specs/agent-run`), on virtual time with the fake runtime and the in-memory output
//! store: the container's spec and inputs, the main path, the pools and the cancel; and the contracts of a test host's
//! two types in `tests/contracts`.

use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use cicada::actor::contract_of;
use cicada::prelude::*;
use cicada::runtime::ActorSystem;
use cicada_actors::{
    FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus, Permits, PermitsActor, PermitsState, Placement, PlacementActor,
    PlacementMsg, PlacementState,
};
use cicada_agents::{
    AGENTS_VERSION, AgentContainer, AgentRun, AgentRuns, Author, Catalog, ContainerRequest, EndReason, PatchState,
    PolicyError, RUN_LABEL, Resolved, RunEnd, RunNetwork, RunOutcome, RunPolicy, RunRequest, RunSpec, Runs,
};
use cicada_containers::{
    Call, Container, ContainerActor, ContainerJob, ContainerMsg, ContainerRuntime, ContainerSettings, ContainerState,
    ContainerStatus, CopyFile, CopyLimits, FakeRuntime, LogCursor, LogEnd, LogPage, MemoryOutputStore, MountKind,
    NetworkAttachment, Networking, OutputError, OutputErrorKind, OutputStore, Phase, PullPolicy, StoredFile,
    StoredLine,
};
use cicada_sandbox::{HarnessSpec, RunFile};
use cicada_test::TestActors;
use serde_json::{Value, json};

const MIB: u64 = 1024 * 1024;
const PREFIX: &str = "agent-";

/// The test host's runs.
struct TestRuns;

impl Runs for TestRuns {
    const TYPE: &'static str = "test.agent-run";
    const CONTAINER_TYPE: &'static str = "test.agent-container";
}

type Run = AgentRun<TestRuns>;
type Job = AgentContainer<TestRuns>;
type RunState = FlowState<RunRequest, RunEnd>;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// The catalog's LLM section: two models, the default `claude-opus-5-5`.
fn llm_section() -> Value {
    let price = json!({"input": 3, "output": 15, "cacheWrite5m": 3.75, "cacheWrite1h": 6, "cacheRead": 0.3,
        "serverToolRequest": 0.01, "contextTokens": 1_000_000});
    json!({
        "image": {"reference": "registry.example.com/agents/door:1", "pull": "never"},
        "upstream": "https://api.anthropic.com",
        "keySecret": "anthropic-key",
        "egressNetwork": "agents-egress",
        "models": {"claude-opus-5-5": price, "claude-sonnet-5-5": price},
        "defaultModel": "claude-opus-5-5",
        "betas": ["claude-code-20250219"],
        "budget": {"default": 20}
    })
}

/// The test catalog, with its LLM section.
fn catalog() -> Arc<Catalog> {
    let mut config = catalog_config();
    config["llm"] = llm_section();
    Arc::new(Catalog::new(serde_json::from_value(config).unwrap()).unwrap())
}

/// The test catalog without its LLM section.
fn catalog_without_llm() -> Arc<Catalog> {
    Arc::new(Catalog::new(serde_json::from_value(catalog_config()).unwrap()).unwrap())
}

fn catalog_config() -> Value {
    json!({
        "images": {
            "node-agent": {"reference": "registry.example.com/agents/node:1", "pull": "never"},
            "gvisor-agent": {"reference": "registry.example.com/agents/node:1", "pull": "never", "runtime": "runsc"}
        },
        "mounts": {
            "mirror": {"kind": "volume", "source": "factory-mirror", "target": "/mnt/mirror"},
            "host": {"kind": "bind", "source": "relative/dir", "target": "/mnt/host"}
        },
        "limits": {
            "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4096 * MIB, "outputBytes": 100 * MIB},
            "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8192 * MIB, "outputBytes": 1024 * MIB}
        }
    })
}

fn schema() -> Value {
    json!({"type": "object", "required": ["summary"], "properties": {"summary": {"type": "string"}}})
}

/// A command run with an output schema, and `extra` fields.
fn spec(extra: Value) -> RunSpec {
    let mut json = json!({"harness": {"kind": "command", "argv": ["sh", "-c", "make test"]}, "image": "node-agent",
        "prompt": "Run the tests", "outputSchema": schema()});
    json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    serde_json::from_value(json).unwrap()
}

fn author() -> Author {
    Author::new("ann", ["writers"])
}

/// A policy that cannot answer.
struct Down;

#[async_trait]
impl RunPolicy for Down {
    async fn check(&self, _spec: &RunSpec, _author: &Author) -> Result<Resolved, PolicyError> {
        Err(PolicyError::Unavailable("the policy store is down".into()))
    }
}

/// How a test node hosts the runs.
struct Host {
    policy: Arc<dyn RunPolicy>,
    store: Arc<dyn OutputStore>,
    pooled: bool,
}

impl Host {
    fn new(store: &MemoryOutputStore) -> Self {
        Host { policy: catalog(), store: Arc::new(store.clone()), pooled: false }
    }

    fn runs(&self, fake: &FakeRuntime) -> AgentRuns<TestRuns> {
        let settings = ContainerSettings::new(PREFIX).unwrap();
        let runs = AgentRuns::new(Arc::clone(&self.policy), Arc::new(fake.clone()), settings, Arc::clone(&self.store));
        if self.pooled {
            runs.with_permits(Permits::named("agents")).with_placement(Placement::named("dockers"), ["docker"])
        } else {
            runs
        }
    }

    /// A node hosting the runs on `fake`, and with pools the pool types and the pools: one permit, and one place on
    /// this node, labelled `docker`.
    async fn build(self, fake: &FakeRuntime) -> TestActors {
        let runs = self.runs(fake);
        let (flow, containers, pooled) = (runs.flow(), runs.containers(), self.pooled);
        let test = TestActors::builder()
            .with(move |node| {
                let node = node.host(flow).host(containers);
                if pooled { node.host(PermitsActor).host(PlacementActor) } else { node }
            })
            .build()
            .await
            .unwrap();
        if pooled {
            test.create(&permits(), &PermitsState::new(1, 10).unwrap()).await;
            test.create(&placement(), &PlacementState::new(secs(3600), 10, 10, 10).unwrap()).await;
            let here = test.system().node_id().as_str().to_owned();
            test.send(&placement(), PlacementMsg::offer(here, "i1", ["docker"], 1).unwrap()).await;
            test.run_until_idle().await;
        }
        test
    }
}

fn permits() -> Permits {
    Permits::named("agents")
}

fn placement() -> Placement {
    Placement::named("dockers")
}

fn run(key: &str) -> FlowRun<Run> {
    FlowRun::named(key)
}

/// Creates the run `key` of `spec` and runs it until it waits.
async fn start(test: &TestActors, key: &str, spec: RunSpec) {
    test.create(&run(key), &FlowRun::<Run>::initial(RunRequest::new(spec, author()))).await;
    test.send(&run(key), FlowMsg::Continue).await;
    test.run_until_idle().await;
}

async fn state(test: &TestActors, key: &str) -> RunState {
    test.state(&run(key)).await
}

async fn output(test: &TestActors, key: &str) -> RunEnd {
    let state = state(test, key).await;
    assert_eq!(state.status, FlowStatus::Done, "{state:?}");
    state.output.unwrap()
}

/// The container id the run `key` saved.
async fn container_id(test: &TestActors, key: &str) -> String {
    let setup: Value = state(test, key).await.result("setup").unwrap().unwrap();
    setup["container"].as_str().unwrap().to_owned()
}

/// The container's name, its output store's key, of the run `key`.
async fn name(test: &TestActors, key: &str) -> String {
    format!("{PREFIX}{}", container_id(test, key).await)
}

/// The ids of the main journal of the run `key`.
async fn journal(test: &TestActors, key: &str) -> Vec<String> {
    state(test, key).await.journal.iter().map(|entry| entry.id().to_owned()).collect()
}

async fn container(test: &TestActors, key: &str) -> Container<Job> {
    Container::named(container_id(test, key).await)
}

/// Gives the container `name` the files `files` of `/out`, ends it with `code` and lets the run finish.
async fn finish(test: &TestActors, fake: &FakeRuntime, name: &str, code: i64, files: &[(&str, Value)]) {
    for (path, contents) in files {
        let bytes = match contents {
            Value::String(text) => text.clone().into_bytes(),
            json => json.to_string().into_bytes(),
        };
        fake.put_file(name, CopyFile::new(*path, bytes));
    }
    fake.set_logs(name, "the last line");
    fake.exit_with(name, ContainerStatus::Exited { code });
    test.advance_time_by(secs(30)).await;
}

fn end_file(outcome: &str, code: i64) -> (&'static str, Value) {
    (
        "/out/end.json",
        json!({"outcome": outcome, "exitCode": code, "session": "s-1", "lastSeq": 12,
        "usage": {"inputTokens": 10, "outputTokens": 20, "cacheReadTokens": 0, "cacheWriteTokens": 0}}),
    )
}

fn creates(fake: &FakeRuntime) -> usize {
    fake.calls().iter().filter(|call| matches!(call, Call::Create(_))).count()
}

async fn container_phase(test: &TestActors, key: &str) -> Phase {
    let state: ContainerState<ContainerRequest> = test.state(&container(test, key).await).await;
    state.phase
}

/// The holders of the permit pool and of the placement pool.
async fn held(test: &TestActors) -> (usize, usize) {
    let permits: PermitsState = test.state(&permits()).await;
    let places: PlacementState = test.state(&placement()).await;
    (permits.holders.len(), places.holders.len())
}

/// The message types pending for the container of the run `key`.
async fn pending_types(test: &TestActors, key: &str) -> Vec<String> {
    test.pending(&container(test, key).await).await.into_iter().map(|m| m.message_type).collect()
}

/// Scenario: The container's spec.
#[tokio::test(start_paused = true)]
async fn the_container_is_a_hardened_child_with_the_runs_inputs() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let extra = json!({
        "harness": {"kind": "claudeCode", "model": "claude-sonnet-5-5", "maxTurns": 40},
        "instructions": {"AGENTS.md": "Be brief."},
        "skills": {"review": {"SKILL.md": "Review.", "refs/api.md": "The API."}},
        "inputs": {"task.json": "{\"id\": 7}"},
        "mounts": ["mirror"],
        "checkout": {"mount": "mirror", "commit": "4f2a9c1"},
        "limits": {"time": "PT1H", "outputBytes": 50 * MIB}
    });
    start(&test, "r1", spec(extra)).await;
    let name = name(&test, "r1").await;
    assert_eq!(name.len(), PREFIX.len() + 32, "a random id of 32 hex digits");

    let calls = fake.calls();
    let Some(Call::Create(created)) = calls.iter().find(|call| matches!(call, Call::Create(_))) else {
        panic!("{calls:?}")
    };
    assert_eq!((created.name.as_str(), created.image.as_str()), (name.as_str(), "registry.example.com/agents/node:1"));
    assert_eq!(created.pull, PullPolicy::Never);
    let mut attachment = NetworkAttachment::new(format!("{name}-net"));
    attachment.aliases.push("agent".into());
    assert_eq!(created.network, Networking::Attach(vec![attachment]), "its run's network and no other");
    let mounts: Vec<_> =
        created.mounts.iter().map(|m| (m.kind, m.source.as_str(), m.target.as_str(), m.read_only)).collect();
    assert_eq!(mounts, [(MountKind::Volume, "factory-mirror", "/mnt/mirror", true)]);
    assert_eq!((created.cpu_millis, created.memory_bytes), (Some(2000), Some(4096 * MIB)));
    assert!(created.drop_all_capabilities && created.no_new_privileges && !created.init);
    assert_eq!((created.pids_limit, created.command.as_ref(), created.entrypoint.as_ref()), (Some(512), None, None));
    assert!(created.labels.keys().all(|key| key == "cicada.container.prefix"), "no labels of its own");
    assert_eq!((created.runtime.as_ref(), created.read_only_root), (None, false), "the daemon's default runtime");

    let files: Vec<CopyFile> = calls
        .iter()
        .filter_map(|call| match call {
            Call::CopyIn { files, .. } => Some(files.clone()),
            _ => None,
        })
        .next()
        .unwrap();
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "/in/run.json",
            "/in/instructions/AGENTS.md",
            "/in/skills/review/SKILL.md",
            "/in/skills/review/refs/api.md",
            "/in/task.json"
        ]
    );
    let run_file = RunFile::parse(std::str::from_utf8(&files[0].contents).unwrap()).unwrap();
    let expected = RunFile::new(
        HarnessSpec::ClaudeCode { model: Some("claude-sonnet-5-5".into()), max_turns: Some(40) },
        "Run the tests",
    )
    .checkout("/mnt/mirror", "4f2a9c1")
    .output_schema(schema());
    assert_eq!(run_file, expected);
    assert_eq!(files[4].contents, br#"{"id": 7}"#);

    let job: ContainerState<ContainerRequest> = test.state(&container(&test, "r1").await).await;
    let run_address = run("r1").address().unwrap();
    assert_eq!(job.request.network, Some(RunNetwork::new(format!("{name}-net"), run_address.as_str())));
    let parent = test.system().get_actor(&container(&test, "r1").await.address().unwrap()).await.unwrap().unwrap();
    assert_eq!(parent.parent, Some(run("r1").address().unwrap()), "a child of the run");
    assert_eq!(job.deadline, Some(cicada::time::add(test.now(), secs(3600)).unwrap()), "the time limit");
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Running);
}

/// Scenario: The container's spec: its job's network is internal and isolated, labelled with the run's address, and
/// ensured before the create.
#[tokio::test(start_paused = true)]
async fn the_runs_network_is_internal_isolated_labelled_and_ensured_before_the_create() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let name = name(&test, "r1").await;
    let job: ContainerState<ContainerRequest> = test.state(&container(&test, "r1").await).await;
    let networks = Job::new().networks(&job.request);
    assert_eq!(networks.len(), 1);
    let network = &networks[0];
    assert_eq!((network.name.clone(), network.internal, network.isolated), (format!("{name}-net"), true, true));
    let run_address = run("r1").address().unwrap();
    assert_eq!(network.labels, [(RUN_LABEL.to_owned(), run_address.as_str().to_owned())].into());
    assert_eq!(RUN_LABEL, "cicada.agent-run");

    let calls = fake.calls();
    let ensured = calls.iter().position(|call| matches!(call, Call::EnsureNetwork(n) if n == network));
    let created = calls.iter().position(|call| matches!(call, Call::Create(_)));
    assert!(ensured.unwrap() < created.unwrap(), "{calls:?}");
    assert!(fake.inspect_network(&network.name).await.unwrap().is_some());

    finish(&test, &fake, &name, 0, &[end_file("completed", 0)]).await;
    assert_eq!(container_phase(&test, "r1").await, Phase::Removed);
    assert_eq!(fake.inspect_network(&network.name).await.unwrap(), None, "removed with the container");
}

/// Scenario: A run saved before the upgrade: a container request without a network keeps no network, and no network
/// is ensured or removed.
#[tokio::test(start_paused = true)]
async fn a_request_saved_without_a_network_keeps_none() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let saved = spec(json!({}));
    let resolved = catalog().resolve(&saved, &author()).unwrap();
    let mut request = serde_json::to_value(ContainerRequest::new(saved, resolved)).unwrap();
    assert_eq!(request.as_object_mut().unwrap().remove("network"), None, "as 0.36 saved it");
    let request: ContainerRequest = serde_json::from_value(request).unwrap();
    assert_eq!(request.network, None);
    assert!(Job::new().networks(&request).is_empty());

    let job = Container::<Job>::named("old");
    test.create(&job, &ContainerState::new(request)).await;
    let to = ActorAddress::parse("nobody.home/x").unwrap();
    test.send(&job, ContainerMsg::Start { to, message_type: "Ended".into(), progress_type: None }).await;
    test.run_until_idle().await;
    fake.exit_with("agent-old", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(secs(30)).await;
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;

    let calls = fake.calls();
    let Some(Call::Create(created)) = calls.iter().find(|call| matches!(call, Call::Create(_))) else {
        panic!("{calls:?}")
    };
    assert_eq!(created.network, Networking::None);
    assert!(!calls.iter().any(|call| matches!(call, Call::EnsureNetwork(_) | Call::RemoveNetwork(_))), "{calls:?}");
    let state: ContainerState<ContainerRequest> = test.state(&job).await;
    assert_eq!(state.phase, Phase::Removed);
}

/// A bind mount whose source is not an absolute path ends the container `notStarted`, and the run with it.
#[tokio::test(start_paused = true)]
async fn a_bind_mount_whose_source_is_not_absolute_does_not_start() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({"mounts": ["host"]}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Container)));
    assert!(end.message.unwrap().contains("not an absolute path"));
    assert_eq!(creates(&fake), 0);
    assert_eq!(container_phase(&test, "r1").await, Phase::Removed);
}

/// Scenario: An image under runsc. A missing `end.json` then says that the runtime may keep the container's writes.
#[tokio::test(start_paused = true)]
async fn an_image_under_runsc_runs_its_container_under_runsc() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({"image": "gvisor-agent"}))).await;
    let name = name(&test, "r1").await;
    let calls = fake.calls();
    let Some(Call::Create(created)) = calls.iter().find(|call| matches!(call, Call::Create(_))) else {
        panic!("{calls:?}")
    };
    assert_eq!(created.runtime.as_deref(), Some("runsc"));
    finish(&test, &fake, &name, 0, &[]).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::Failed, Some(EndReason::NoEndFile)));
    let message = end.message.unwrap();
    assert!(message.contains(r#"the runtime "runsc", which may keep the container's writes"#), "{message}");
    assert!(message.contains("--overlay2=none"), "{message}");
}

/// Scenario: A completed command run.
#[tokio::test(start_paused = true)]
async fn a_completed_command_run_answers_its_result_and_removes_its_container() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let name = name(&test, "r1").await;
    let result = ("/out/result.json", json!({"summary": "all green"}));
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), result]).await;

    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Completed);
    assert_eq!(end.result, Some(json!({"summary": "all green"})));
    assert_eq!((end.session.as_deref(), end.last_seq), (Some("s-1"), Some(12)));
    assert_eq!(end.usage.unwrap().output_tokens, 20);
    assert_eq!(end.outputs.as_deref(), Some(name.as_str()), "the output store's key");
    assert_eq!(fake.inspect(&name).await.unwrap(), ContainerStatus::Missing);
    assert_eq!(container_phase(&test, "r1").await, Phase::Removed);
    assert_eq!(journal(&test, "r1").await, ["setup", "check", "start", "end", "read", "remove"]);
    assert!(store.read_file(&name, "/out/end.json").await.unwrap().is_some(), "the outputs stay");
    assert!(test.failures().await.is_empty());
}

/// A run on a checkout of the mirror that asks for changes, with `limits`.
fn asks_for_changes(limits: Value) -> RunSpec {
    spec(json!({"mounts": ["mirror"], "checkout": {"mount": "mirror", "commit": "4f2a9c1"}, "changes": true,
        "limits": limits}))
}

/// `end.json` of a completed run with the step's record.
fn end_with_changes(patch: &str) -> (&'static str, Value) {
    let (path, mut end) = end_file("completed", 0);
    end["changes"] = json!({"base": "4f2a9c1e00", "patch": patch});
    (path, end)
}

/// The limits of the copy of `/out` the container actor asked for.
fn copy_limits(fake: &FakeRuntime) -> CopyLimits {
    fake.calls()
        .iter()
        .find_map(|call| match call {
            Call::CopyOut { limits, .. } => Some(*limits),
            _ => None,
        })
        .unwrap()
}

/// Scenario: The changes in the answer.
#[tokio::test(start_paused = true)]
async fn a_run_that_asks_answers_its_changes() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", asks_for_changes(json!({"outputBytes": 4000}))).await;
    let key = name(&test, "r1").await;
    let run_json = fake
        .calls()
        .iter()
        .find_map(|call| match call {
            Call::CopyIn { files, .. } => Some(files[0].contents.clone()),
            _ => None,
        })
        .unwrap();
    let run_file = RunFile::parse(std::str::from_utf8(&run_json).unwrap()).unwrap();
    assert_eq!(run_file.changes.map(|changes| changes.max_bytes), Some(1000), "a quarter of outputBytes");
    let result = ("/out/result.json", json!({"summary": "done"}));
    let patch = ("/out/changes/changes.patch", Value::String("diff --git a/a.txt b/a.txt\n".into()));
    finish(&test, &fake, &key, 0, &[end_with_changes("written"), result.clone(), patch]).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Completed);
    let changes = end.changes.unwrap();
    assert_eq!((changes.base.as_str(), changes.patch), ("4f2a9c1e00", PatchState::Written));
    assert!(store.read_file(&key, "/out/changes/changes.patch").await.unwrap().is_some());

    start(&test, "r2", asks_for_changes(json!({}))).await;
    let key = name(&test, "r2").await;
    finish(&test, &fake, &key, 0, &[end_with_changes("written"), result]).await;
    assert_eq!(output(&test, "r2").await.changes.unwrap().patch, PatchState::Lost, "the store lacks the patch");
}

/// Scenario: Room for the patch.
#[tokio::test(start_paused = true)]
async fn the_copy_has_room_for_the_patch_and_the_end() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", asks_for_changes(json!({"outputBytes": 4000}))).await;
    let key = name(&test, "r1").await;
    // The agent's own files fill the entry limit and outputBytes, and come first in the archive.
    for n in 0..1000 {
        fake.put_file(&key, CopyFile::new(format!("/out/agent/{n:04}"), "abcd"));
    }
    let patch = ("/out/changes/changes.patch", Value::String("p".repeat(1000)));
    let result = ("/out/result.json", json!({"summary": "done"}));
    finish(&test, &fake, &key, 0, &[end_with_changes("written"), patch, result]).await;
    let limits = copy_limits(&fake);
    assert_eq!((limits.max_files, limits.max_bytes), (1002, 4000 + 1000 + 64 * 1024));
    assert!(store.read_file(&key, "/out/changes/changes.patch").await.unwrap().is_some());
    assert!(store.read_file(&key, "/out/end.json").await.unwrap().is_some());
    assert_eq!(output(&test, "r1").await.changes.unwrap().patch, PatchState::Written);

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({"limits": {"outputBytes": 4000}}))).await;
    let key = name(&test, "r1").await;
    finish(&test, &fake, &key, 0, &[end_file("completed", 0)]).await;
    let limits = copy_limits(&fake);
    assert_eq!((limits.max_files, limits.max_bytes), (1000, 4000), "a run that does not ask keeps the limits");
}

/// Scenario: A refused spec. The policy's refusal, and the spec's own check before it.
#[tokio::test(start_paused = true)]
async fn a_refused_spec_creates_no_container() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({"image": "unknown"}))).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Refused);
    assert_eq!(end.refusal.unwrap().rule, "image.unknown");
    start(&test, "r2", spec(json!({"inputs": {"run.json": "{}"}}))).await;
    assert_eq!(output(&test, "r2").await.refusal.unwrap().rule, "input.reserved");
    assert_eq!(creates(&fake), 0);
    assert_eq!(journal(&test, "r1").await, ["setup", "check"]);
}

/// A host's own policy that answers the catalog's resolution with `llm` in place of its LLM section.
struct WithLlm(Option<Value>);

#[async_trait]
impl RunPolicy for WithLlm {
    async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, PolicyError> {
        let mut resolved = serde_json::to_value(catalog_without_llm().resolve(spec, author)?).unwrap();
        if let Some(llm) = &self.0 {
            resolved["llm"] = llm.clone();
        }
        Ok(serde_json::from_value(resolved).expect("a host deserializes its answer"))
    }
}

/// The catalog's LLM section in the shape of `Resolved`'s, running `model`, with the door's `cpu_millis`.
fn resolved_llm(model: &str, cpu_millis: u64) -> Value {
    let mut llm = llm_section();
    let section = llm.as_object_mut().unwrap();
    section.remove("defaultModel");
    section.insert("model".into(), json!(model));
    section.insert("budget".into(), json!(20));
    section.insert("doorLimits".into(), json!({"cpuMillis": cpu_millis, "memoryBytes": 256 * MIB}));
    llm
}

/// A Claude Code run with `extra` fields.
fn claude_code(extra: Value) -> RunSpec {
    let mut fields = json!({"harness": {"kind": "claudeCode"}});
    fields.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    spec(fields)
}

/// The run file of the first container created on `fake`.
fn run_file(fake: &FakeRuntime) -> RunFile {
    let calls = fake.calls();
    let files = calls
        .iter()
        .find_map(|call| match call {
            Call::CopyIn { files, .. } => Some(files.clone()),
            _ => None,
        })
        .expect("a copy into the container");
    RunFile::parse(std::str::from_utf8(&files[0].contents).unwrap()).unwrap()
}

/// The saved answer of the check of the run `key`.
async fn checked(test: &TestActors, key: &str) -> Value {
    state(test, key).await.result("check").unwrap().unwrap()
}

/// Scenario: No LLM section. A Claude Code spec under a catalog without one is refused by the run's check.
#[tokio::test(start_paused = true)]
async fn a_claude_code_spec_without_an_llm_section_is_refused() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { policy: catalog_without_llm(), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({"harness": {"kind": "claudeCode", "model": "claude-sonnet-5-5"}}))).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Refused);
    assert_eq!(end.refusal.unwrap().rule, "llm.missing");
    assert_eq!(creates(&fake), 0);
    assert_eq!(journal(&test, "r1").await, ["setup", "check"]);
}

/// Scenario: A host policy's bad section. Its model has no price: the run's check refuses it, with the cause.
#[tokio::test(start_paused = true)]
async fn a_host_policys_bad_llm_section_is_refused_with_the_cause() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let bad = resolved_llm("claude-haiku-5-5", 500);
    let test = Host { policy: Arc::new(WithLlm(Some(bad))), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Refused);
    let refusal = end.refusal.unwrap();
    assert_eq!(refusal.rule, "llm.invalid");
    assert!(refusal.message.contains(r#"model "claude-haiku-5-5": not one of the priced models"#), "{refusal:?}");
    assert_eq!(creates(&fake), 0);
}

/// Scenario: An unlisted model. The catalog refuses it, and the run answers `refused`.
#[tokio::test(start_paused = true)]
async fn an_unlisted_model_is_refused() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({"harness": {"kind": "claudeCode", "model": "opus"}}))).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.refusal.unwrap().rule, "llm.model");
    assert_eq!(creates(&fake), 0);
}

/// Scenario: No model in the spec. The saved answer and the run file name the catalog's default model.
#[tokio::test(start_paused = true)]
async fn a_spec_without_a_model_runs_the_default_model() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let checked = checked(&test, "r1").await;
    assert_eq!(checked["resolved"]["llm"]["model"], "claude-opus-5-5");
    let models: Vec<&String> = checked["resolved"]["llm"]["models"].as_object().unwrap().keys().collect();
    assert_eq!(models, ["claude-opus-5-5", "claude-sonnet-5-5"], "every model's prices");
    let job: ContainerState<ContainerRequest> = test.state(&container(&test, "r1").await).await;
    assert_eq!(job.request.resolved.llm.unwrap().model, "claude-opus-5-5");
    let expected = HarnessSpec::ClaudeCode { model: Some("claude-opus-5-5".into()), max_turns: None };
    assert_eq!(run_file(&fake).harness, expected);
}

/// Scenario: A command spec with a section. Good or bad, a host policy's section is dropped unchecked, and the
/// catalog gives none to a command spec.
#[tokio::test(start_paused = true)]
async fn a_command_spec_gets_no_llm_section() {
    for section in [resolved_llm("claude-haiku-5-5", 1), resolved_llm("claude-opus-5-5", 500)] {
        let policy = Arc::new(WithLlm(Some(section)));
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", spec(json!({}))).await;
        assert_eq!(checked(&test, "r1").await["kind"], "resolved");
        assert_eq!(checked(&test, "r1").await["resolved"].get("llm"), None, "dropped before it is saved");
        assert_eq!(creates(&fake), 1, "not refused");
    }
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    assert_eq!(checked(&test, "r1").await["resolved"].get("llm"), None, "the catalog gives none");
    assert_eq!(creates(&fake), 1);
}

/// Scenario: A run checked before the upgrade. Its saved check has no LLM section: it is not refused, and its run file
/// names the spec's model.
#[tokio::test(start_paused = true)]
async fn a_run_checked_before_the_upgrade_keeps_its_check() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let spec = claude_code(json!({"harness": {"kind": "claudeCode", "model": "claude-sonnet-5-5"}}));
    let resolved = catalog_without_llm().resolve(&spec, &author()).unwrap();
    let mut initial = FlowRun::<Run>::initial(RunRequest::new(spec, author()));
    let container = "0123456789abcdef0123456789abcdef";
    for (id, result) in [
        ("setup", json!({"container": container})),
        ("check", json!({"kind": "resolved", "resolved": serde_json::to_value(&resolved).unwrap()})),
    ] {
        initial.journal.push(serde_json::from_value(json!({"kind": "step", "id": id, "result": result})).unwrap());
    }
    test.create(&run("r1"), &initial).await;
    test.send(&run("r1"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Running, "not refused");
    let expected = HarnessSpec::ClaudeCode { model: Some("claude-sonnet-5-5".into()), max_turns: None };
    assert_eq!(run_file(&fake).harness, expected);
    let result = ("/out/result.json", json!({"summary": "done"}));
    finish(&test, &fake, &format!("{PREFIX}{container}"), 0, &[end_file("completed", 0), result]).await;
    assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);
}

/// A store that keeps the path of every file read, and whose reads of files fail when it is `down`.
#[derive(Clone, Default)]
struct Watched {
    store: MemoryOutputStore,
    down: bool,
    read: Arc<Mutex<Vec<String>>>,
}

impl Watched {
    fn read(&self) -> Vec<String> {
        self.read.lock().unwrap().clone()
    }
}

#[async_trait]
impl OutputStore for Watched {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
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
        self.store.read_logs(container, from, limit).await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        self.store.put_file(container, file).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.store.files(container).await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.read.lock().unwrap().push(path.to_owned());
        if self.down {
            return Err(OutputError::new(OutputErrorKind::Unavailable, "the store is down"));
        }
        self.store.read_file(container, path).await
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.store.remove(container).await
    }
}

/// Scenario: No answer from the policy or the store.
#[tokio::test(start_paused = true)]
async fn no_answer_from_the_policy_or_the_store() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { policy: Arc::new(Down), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::PolicyUnavailable)));
    assert_eq!(end.message.as_deref(), Some("the policy store is down"));
    assert_eq!(creates(&fake), 0);

    let (fake, unreadable) = (FakeRuntime::new(), Watched { down: true, ..Watched::default() });
    let host = Host { store: Arc::new(unreadable.clone()), ..Host::new(&store) };
    let test = host.build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let name = name(&test, "r1").await;
    finish(&test, &fake, &name, 0, &[end_file("completed", 0)]).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::Failed, Some(EndReason::Outputs)));
    assert!(end.message.unwrap().contains("the store is down"));
    assert_eq!(unreadable.read().len(), 3, "three reads");
    assert!(unreadable.store.read_file(&name, "/out/end.json").await.unwrap().is_some(), "the files stay");
    assert_eq!(container_phase(&test, "r1").await, Phase::Removed);
}

/// An `end.json` or `result.json` over 64 KiB is never read whole: the store's listing gives its size first. An
/// `end.json` that large is no runner's end, and a `result.json` that large is an invalid output.
#[tokio::test(start_paused = true)]
async fn files_over_their_cap_are_not_read() {
    let padded = |mut json: Value| {
        json["padding"] = json!("x".repeat(70 * 1024));
        json
    };
    let (fake, watched) = (FakeRuntime::new(), Watched::default());
    let test = Host { store: Arc::new(watched.clone()), ..Host::new(&MemoryOutputStore::new()) }.build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let first = name(&test, "r1").await;
    let (path, end) = end_file("completed", 0);
    finish(&test, &fake, &first, 0, &[(path, padded(end))]).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason, end.code), (RunOutcome::Failed, Some(EndReason::NoEndFile), Some(0)));
    assert!(end.message.unwrap().contains("over 65536"));
    assert!(watched.read().is_empty(), "{:?}", watched.read());

    start(&test, "r2", spec(json!({}))).await;
    let second = name(&test, "r2").await;
    let result = ("/out/result.json", padded(json!({"summary": "long"})));
    finish(&test, &fake, &second, 0, &[end_file("completed", 0), result]).await;
    let end = output(&test, "r2").await;
    assert_eq!((end.outcome, end.result), (RunOutcome::InvalidOutput, None));
    assert!(end.message.unwrap().contains("/out/result.json is"), "its size");
    assert_eq!(watched.read(), ["/out/end.json"], "end.json only");
}

/// Scenario: A reused run key.
#[tokio::test(start_paused = true)]
async fn a_reused_run_key_reads_nothing_of_the_old_runs_outputs() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let old = name(&test, "r1").await;
    let result = ("/out/result.json", json!({"summary": "old"}));
    finish(&test, &fake, &old, 0, &[end_file("completed", 0), result]).await;
    assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);
    test.system().delete_actor(&run("r1").address().unwrap()).await.unwrap();

    start(&test, "r1", spec(json!({}))).await;
    let new = name(&test, "r1").await;
    assert_ne!(new, old, "a new container id");
    finish(&test, &fake, &new, 6, &[]).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason, end.code), (RunOutcome::Failed, Some(EndReason::NoEndFile), Some(6)));
    assert_eq!(end.log_tail.as_deref(), Some("the last line\n"));
    assert_eq!((end.result, end.session, end.outputs), (None, None, Some(new)));
}

/// Scenario: No end in time. The container's actor never runs: its pinned node died.
#[tokio::test(start_paused = true)]
async fn no_end_in_time_answers_failed_removes_and_gives_the_pools_back() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({"limits": {"time": "PT10M"}}))).await;
    assert_eq!(held(&test).await, (1, 1));
    let job = container(&test, "r1").await;
    test.system().pause_mailbox(&job.address().unwrap()).await.unwrap();

    test.advance_time_by(secs(99 * 60)).await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Running, "not before the limit plus 90 minutes");
    test.advance_time_by(secs(2 * 60)).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::Failed, Some(EndReason::NoEnd)));
    assert!(pending_types(&test, "r1").await.contains(&"Remove".to_owned()));
    assert_eq!(held(&test).await, (0, 0));
}

/// Scenario: A placed run.
#[tokio::test(start_paused = true)]
async fn a_placed_run_pins_its_container_and_gives_the_pools_back_after_its_removal() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let job = container(&test, "r1").await;
    let record = test.system().get_actor(&job.address().unwrap()).await.unwrap().unwrap();
    assert_eq!(record.pinned_to.as_ref(), Some(test.system().node_id()));
    assert_eq!(held(&test).await, (1, 1));

    let name = name(&test, "r1").await;
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), ("/out/result.json", json!({"summary": "ok"}))]).await;
    assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);
    assert_eq!(held(&test).await, (0, 0));
    assert_eq!(
        journal(&test, "r1").await,
        [
            "setup",
            "check",
            "permit",
            "permit:wait",
            "place",
            "place:wait",
            "start",
            "end",
            "read",
            "remove",
            "place:release",
            "permit:release"
        ]
    );
}

/// Scenario: A refused pool.
#[tokio::test(start_paused = true)]
async fn a_refused_pool_answers_not_started_and_creates_nothing() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    pause_permits(&test).await;
    start(&test, "r1", spec(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Pool)));
    assert!(end.message.unwrap().contains("refused"));
    assert_eq!(creates(&fake), 0);
}

/// Makes the permit pool a paused one without a queue, which refuses every request.
async fn pause_permits(test: &TestActors) {
    test.system().delete_actor(&permits().address().unwrap()).await.unwrap();
    test.create(&permits(), &PermitsState::new(0, 0).unwrap()).await;
}

/// Runs every due turn of `system`.
async fn drive(system: &ActorSystem) {
    while system.run_due_turns(1).await.unwrap() > 0 {}
}

/// Scenario: Pools added while a run waits. A node of the host restarted with pools takes the run over.
#[tokio::test(start_paused = true)]
async fn a_run_without_pools_goes_on_without_them_after_pools_are_added() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let name = name(&test, "r1").await;

    let runs = Host { pooled: true, ..Host::new(&store) }.runs(&fake);
    let restarted = ActorSystem::builder(test.store().clone())
        .host(runs.flow())
        .host(runs.containers())
        .host(PermitsActor)
        .host(PlacementActor)
        .build();
    restarted.initialize().await.unwrap();
    fake.put_file(&name, CopyFile::new("/out/end.json", end_file("completed", 0).1.to_string()));
    fake.put_file(&name, CopyFile::new("/out/result.json", r#"{"summary": "ok"}"#));
    fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
    for _ in 0..15 {
        tokio::time::sleep(secs(2)).await;
        drive(&restarted).await;
    }
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Completed, "as before");
    assert_eq!(journal(&test, "r1").await, ["setup", "check", "start", "end", "read", "remove"], "no pool step");
    assert!(!test.exists(&permits()).await && !test.exists(&placement()).await, "no pool was asked");
}

/// Scenario: A cancelled run.
#[tokio::test(start_paused = true)]
async fn a_cancelled_run_stops_its_container_and_gives_the_pools_back_after_its_end() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let (job, name) = (container(&test, "r1").await, name(&test, "r1").await);
    test.system().pause_mailbox(&job.address().unwrap()).await.unwrap();
    test.send(&run("r1"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Cancelling);
    assert!(pending_types(&test, "r1").await.contains(&"Stop".to_owned()));
    assert_eq!(held(&test).await, (1, 1), "held while the container runs");

    test.system().resume_mailbox(&job.address().unwrap()).await.unwrap();
    test.advance_time_by(secs(30)).await;
    let cancelled = state(&test, "r1").await;
    assert_eq!((cancelled.status, cancelled.output), (FlowStatus::Cancelled, None));
    assert!(fake.calls().iter().any(|call| matches!(call, Call::Stop { name: stopped, .. } if *stopped == name)));
    assert_eq!(fake.inspect(&name).await.unwrap(), ContainerStatus::Missing, "removed");
    assert_eq!(held(&test).await, (0, 0));
}

/// Scenario: A cancel whose container never ends.
#[tokio::test(start_paused = true)]
async fn a_cancel_whose_container_never_ends_removes_and_gives_back_after_the_deadline() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({"limits": {"time": "PT10M"}}))).await;
    let job = container(&test, "r1").await;
    test.system().pause_mailbox(&job.address().unwrap()).await.unwrap();
    test.send(&run("r1"), FlowMsg::Cancel).await;
    test.advance_time_by(secs(99 * 60)).await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Cancelling);
    assert_eq!(held(&test).await, (1, 1));

    test.advance_time_by(secs(2 * 60)).await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Cancelled);
    let pending = pending_types(&test, "r1").await;
    assert!(pending.contains(&"Stop".to_owned()) && pending.contains(&"Remove".to_owned()), "{pending:?}");
    assert_eq!(held(&test).await, (0, 0));
}

/// A raised host version.
struct RaisedRuns;

impl Runs for RaisedRuns {
    const TYPE: &'static str = "test.agent-run";
    const CONTAINER_TYPE: &'static str = "test.agent-container";
    const VERSION: u32 = 2;
}

/// The contracts of the test host's run and container, with their versions: the host's plus `AGENTS_VERSION`.
#[test]
fn the_run_and_its_container_have_their_contracts() {
    let flow = contract_of::<FlowActor<Run>>().unwrap();
    let job = contract_of::<ContainerActor<Job>>().unwrap();
    assert_eq!(AGENTS_VERSION, 3);
    assert_eq!((flow.version(), job.version()), (4, 4));
    let raised = contract_of::<FlowActor<AgentRun<RaisedRuns>>>().unwrap();
    let raised_job = contract_of::<ContainerActor<AgentContainer<RaisedRuns>>>().unwrap();
    assert_eq!((raised.version(), raised_job.version()), (5, 5));
    cicada_test::assert_contracts_match(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contracts"), &[flow, job]);
}
