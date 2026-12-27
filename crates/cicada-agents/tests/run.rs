//! The run and its agent container (`specs/agent-run`), on virtual time with the fake runtime and the in-memory output
//! store: the container's spec and inputs, the main path, the pools and the cancel; and the contracts of a test host's
//! two types in `tests/contracts`.

use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use cicada::actor::contract_of;
use cicada::prelude::*;
use cicada::runtime::ActorSystem;
use cicada_actors::{
    FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus, Permits, PermitsActor, PermitsMsg, PermitsState, Placement,
    PlacementActor, PlacementMsg, PlacementState,
};
use cicada_agents::{
    AGENTS_VERSION, AgentContainer, AgentRun, AgentRuns, Author, Catalog, ContainerRequest, DoorContainer, DoorRequest,
    EndReason, PatchState, PolicyError, RUN_LABEL, Resolved, RunEnd, RunNetwork, RunOutcome, RunPolicy, RunRequest,
    RunSpec, Runs, Secret, SecretError, SecretStore,
};
use cicada_containers::{
    Call, Container, ContainerActor, ContainerJob, ContainerJobs, ContainerMsg, ContainerRoutes, ContainerRuntime,
    ContainerSettings, ContainerSpec, ContainerState, ContainerStatus, CopyFile, CopyLimits, ErrorKind, FakeRuntime,
    Label, LogCursor, LogEnd, LogPage, MemoryOutputStore, Method, MountKind, NetworkAttachment, Networking,
    OUT_OF_MEMORY, OrphanSettings, OrphanWatch, Outcome, OutputError, OutputErrorKind, OutputStore, PREFIX_LABEL,
    Phase, PullPolicy, SECRET_FILES_LOST, StoredCopy, StoredFile, StoredLine,
};
use cicada_sandbox::{DoorAccess, Effort, HarnessSpec, RunFile};
use cicada_test::TestActors;
use serde_json::{Value, json};
use tower::ServiceExt;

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
type Door = DoorContainer<TestRuns>;
type RunState = FlowState<RunRequest, RunEnd>;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// The catalog's door section.
fn door_section() -> Value {
    json!({
        "image": {"reference": "registry.example.com/agents/door:1", "pull": "never"},
        "egressNetwork": "agents-egress"
    })
}

/// The catalog's LLM section: two models, the default `claude-opus-5-5`, and `claude-sonnet-5-5` with a step.
/// These are test prices, not real ones: the step (200k tokens, twice the price) is made up.
fn llm_section() -> Value {
    let price = json!({"input": 3, "output": 15, "cacheWrite5m": 3.75, "cacheWrite1h": 6, "cacheRead": 0.3,
        "serverToolRequest": 0.01, "contextTokens": 1_000_000});
    let mut stepped = price.clone();
    stepped["above"] = json!({"tokens": 200_000, "input": 6, "output": 22.5, "cacheWrite5m": 7.5, "cacheWrite1h": 12,
        "cacheRead": 0.6});
    json!({
        "upstream": "https://api.anthropic.com",
        "keySecret": "anthropic-key",
        "models": {"claude-opus-5-5": price, "claude-sonnet-5-5": stepped},
        "defaultModel": "claude-opus-5-5",
        "betas": ["claude-code-20250219"],
        "budget": {"default": 20}
    })
}

/// The test catalog, with its door section, its LLM section and its server tool `web_search`.
fn catalog() -> Arc<Catalog> {
    let mut config = catalog_config();
    config["door"] = door_section();
    config["llm"] = llm_section();
    config["llm"]["serverTools"] = json!({"web_search": {}});
    Arc::new(Catalog::new(serde_json::from_value(config).unwrap()).unwrap())
}

/// The test catalog with its door section alone.
fn catalog_with_door_only() -> Arc<Catalog> {
    let mut config = catalog_config();
    config["door"] = door_section();
    Arc::new(Catalog::new(serde_json::from_value(config).unwrap()).unwrap())
}

/// The test catalog without its door and LLM sections.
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
        "egress": {
            "web": {"marks": ["exit"], "hosts": [
                {"host": "docs.rs"}, {"host": "src.example.com", "port": 8443, "private": true}
            ]},
            "open": {"hosts": [{"host": "docs.rs"}]}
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

/// The real key in the test's secret store.
const KEY: &str = "sk-ant-api03-the-real-key";

/// The test's secret store: it holds `anthropic-key`, holds nothing, or cannot be read.
#[derive(Clone, Copy)]
enum Keys {
    Holds,
    Empty,
    Sealed,
}

impl SecretStore for Keys {
    fn get(&self, name: &str) -> Result<Option<Secret>, SecretError> {
        match self {
            Keys::Holds if name == "anthropic-key" => Ok(Some(Secret::new(KEY))),
            Keys::Holds | Keys::Empty => Ok(None),
            Keys::Sealed => {
                Err(SecretError::Read { name: name.to_owned(), source: std::io::Error::other("the vault is sealed") })
            }
        }
    }
}

/// How a test node hosts the runs.
struct Host {
    policy: Arc<dyn RunPolicy>,
    store: Arc<dyn OutputStore>,
    pooled: bool,
    secrets: Option<Keys>,
    /// A store of its own, in place of `secrets`.
    vault: Option<Arc<Vault>>,
    stop_grace: Duration,
    /// The containers' output retention.
    retention: Option<Duration>,
}

impl Host {
    fn new(store: &MemoryOutputStore) -> Self {
        Host {
            policy: catalog(),
            store: Arc::new(store.clone()),
            pooled: false,
            secrets: Some(Keys::Holds),
            vault: None,
            stop_grace: secs(10),
            retention: None,
        }
    }

    fn runs(&self, fake: &FakeRuntime) -> AgentRuns<TestRuns> {
        let mut settings = ContainerSettings::new(PREFIX).unwrap();
        settings.stop_grace = self.stop_grace;
        settings.output_retention = self.retention;
        let mut runs =
            AgentRuns::new(Arc::clone(&self.policy), Arc::new(fake.clone()), settings, Arc::clone(&self.store));
        if let Some(vault) = &self.vault {
            runs = runs.with_secrets(Arc::clone(vault) as Arc<dyn SecretStore>);
        } else if let Some(keys) = self.secrets {
            runs = runs.with_secrets(Arc::new(keys));
        }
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
        let (flow, containers, door, pooled) = (runs.flow(), runs.containers(), runs.door(), self.pooled);
        let test = TestActors::builder()
            .with(move |node| {
                let node = node.host(flow).host(containers).host(door);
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

/// The spec the container `name` was created with.
fn created(fake: &FakeRuntime, name: &str) -> ContainerSpec {
    let calls = fake.calls();
    let created = calls.iter().find_map(|call| match call {
        Call::Create(spec) if spec.name == name => Some(spec.as_ref().clone()),
        _ => None,
    });
    created.unwrap_or_else(|| panic!("no create of {name}: {calls:?}"))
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
    let created = created(&fake, &name);
    assert_eq!(created.image, "registry.example.com/agents/node:1");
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
        HarnessSpec::ClaudeCode {
            model: Some("claude-sonnet-5-5".into()),
            max_turns: Some(40),
            effort: None,
            models: Vec::new(),
        },
        "Run the tests",
    )
    .checkout("/mnt/mirror", "4f2a9c1")
    .output_schema(schema())
    .door("http://door:8080", token(&test, "r1").await);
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

/// A bind mount whose source is not an absolute path ends the container `notStarted`, and the run with it. Scenario: A
/// container that is not made: the end names the key, which still holds the record, and the run removes nothing.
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
    let name = name(&test, "r1").await;
    assert_eq!(end.outputs.as_deref(), Some(name.as_str()));
    assert!(record(&store, &name).await.is_some(), "the record stays");
    assert!(!journal(&test, "r1").await.contains(&"forget".to_owned()));
}

/// Scenario: A container that is not made, by the runtime: its create fails.
#[tokio::test(start_paused = true)]
async fn a_container_the_runtime_does_not_create_names_its_outputs() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    fake.fail_always(Method::Create, ErrorKind::ImageNotFound);
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Container)), "{end:?}");
    let name = name(&test, "r1").await;
    assert_eq!(end.outputs.as_deref(), Some(name.as_str()));
    assert!(record(&store, &name).await.is_some(), "the record stays");
}

/// With an output retention, the record of a run whose container the runtime does not create is deleted when it passed.
#[tokio::test(start_paused = true)]
async fn the_retention_deletes_the_record_of_a_run_whose_container_was_not_made() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    fake.fail_always(Method::Create, ErrorKind::ImageNotFound);
    let test = Host { retention: Some(secs(3600)), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Container)), "{end:?}");
    let name = name(&test, "r1").await;
    test.advance_time_by(secs(3500)).await;
    assert!(record(&store, &name).await.is_some(), "not before its time");
    test.advance_time_by(secs(100)).await;
    assert!(record(&store, &name).await.is_none(), "deleted at its time");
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

/// Scenarios: A completed command run; and A run without a door, whose end names no door's outputs.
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
    assert_eq!(end.door_outputs, None, "A run without a door");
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
    assert_eq!(limits.max_read, 4 * limits.max_bytes + 10_000 * 512, "room for 10,000 folders");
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

/// The catalog's door and LLM sections in the shape of `Resolved`'s, running `model`, with the door's `cpu_millis`.
fn resolved_llm(model: &str, cpu_millis: u64) -> Value {
    let mut llm = llm_section();
    let section = llm.as_object_mut().unwrap();
    section.extend(door_section().as_object().unwrap().clone());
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
    assert_eq!(models, ["claude-opus-5-5"], "the model it runs, and no other of the catalog");
    let job: ContainerState<ContainerRequest> = test.state(&container(&test, "r1").await).await;
    assert_eq!(job.request.resolved.llm.unwrap().model, "claude-opus-5-5");
    let expected = HarnessSpec::ClaudeCode {
        model: Some("claude-opus-5-5".into()),
        max_turns: None,
        effort: None,
        models: Vec::new(),
    };
    assert_eq!(run_file(&fake).harness, expected);
}

/// Scenarios: An effort; no effort. The run file names the spec's effort, and has none without it.
#[tokio::test(start_paused = true)]
async fn the_run_file_names_the_specs_effort_and_none_without_it() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({"harness": {"kind": "claudeCode", "effort": "high"}}))).await;
    container(&test, "r1").await;
    let expected = HarnessSpec::ClaudeCode {
        model: Some("claude-opus-5-5".into()),
        max_turns: None,
        effort: Some(Effort::High),
        models: Vec::new(),
    };
    assert_eq!(run_file(&fake).harness, expected);
    start(&test, "r2", claude_code(json!({}))).await;
    container(&test, "r2").await;
    let written: Vec<Value> = fake
        .calls()
        .iter()
        .filter_map(|call| match call {
            Call::CopyIn { files, .. } => Some(serde_json::from_slice(&files[0].contents).unwrap()),
            _ => None,
        })
        .collect();
    let harnesses: Vec<&Value> = written.iter().map(|file| &file["harness"]).collect();
    assert_eq!(
        harnesses,
        [
            &json!({"kind": "claudeCode", "model": "claude-opus-5-5", "effort": "high"}),
            &json!({"kind": "claudeCode", "model": "claude-opus-5-5"})
        ]
    );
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

/// Scenario: A command spec with a profile and a bad section. A host policy's section whose model has no price is
/// checked as a Claude Code run's, and refused with `llm.invalid`; the catalog's good one is kept.
#[tokio::test(start_paused = true)]
async fn a_command_spec_with_a_profile_keeps_and_checks_its_section() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let policy = Arc::new(WithLlm(Some(resolved_llm("claude-haiku-5-5", 500))));
    let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({"egress": "open"}))).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Refused);
    let refusal = end.refusal.unwrap();
    assert_eq!(refusal.rule, "llm.invalid");
    assert!(refusal.message.contains(r#"model "claude-haiku-5-5": not one of the priced models"#), "{refusal:?}");
    assert_eq!(creates(&fake), 0);

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({"egress": "open"}))).await;
    let checked = checked(&test, "r1").await;
    assert_eq!(checked["kind"], "resolved");
    assert_eq!(checked["resolved"]["llm"]["model"], "claude-opus-5-5", "kept, with the default model");
}

/// Scenarios: A command run with a profile and no LLM section, refused with `egress.door` by the run's check, before
/// any container; and A host's policy gives a bad profile: for a command run too, the LLM upstream's host is refused
/// with `egress.invalid`, though its door has no upstream.
#[tokio::test(start_paused = true)]
async fn a_command_spec_with_a_profile_and_no_section_is_refused() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { policy: catalog_without_llm(), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({"egress": "open"}))).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Refused);
    let refusal = end.refusal.unwrap();
    assert_eq!(refusal.rule, "egress.door");
    assert!(refusal.message.starts_with(r#"egress profile "open": a command run reaches it through a door"#));
    assert_eq!((journal(&test, "r1").await, creates(&fake)), (vec!["setup".to_owned(), "check".to_owned()], 0));

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let bad = json!({"profile": "bad", "hosts": [{"host": "api.anthropic.com"}]});
    let test = Host { policy: Arc::new(WithEgress(bad)), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({"egress": "open"}))).await;
    let refusal = output(&test, "r1").await.refusal.unwrap();
    assert_eq!(refusal.rule, "egress.invalid");
    assert!(refusal.message.contains("the LLM upstream's host"), "{refusal:?}");
    assert_eq!(creates(&fake), 0);
}

/// Scenario: A catalog with a door section and no LLM section. A command run with a profile gets its door, without the
/// LLM part, and completes; a Claude Code spec is refused with `llm.missing`; and a host policy's bad door settings
/// are refused with `llm.invalid`.
#[tokio::test(start_paused = true)]
async fn a_catalog_with_a_door_and_no_llm_runs_command_specs_only() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { policy: catalog_with_door_only(), secrets: None, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({"egress": "open"}))).await;
    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    let door = created(&fake, &door_name);
    assert_eq!(door.image, "registry.example.com/agents/door:1");
    assert_eq!((door.cpu_millis, door.memory_bytes), (Some(500), Some(512 * MIB)), "the default limits");
    let token = token(&test, "r1").await;
    let expected = json!({"format": 1, "token": token, "egress": [{"host": "docs.rs", "port": 443}]});
    assert_eq!(door_json(&test, &fake, "r1").await, expected, "no LLM part");
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
    assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);

    start(&test, "r2", claude_code(json!({}))).await;
    let end = output(&test, "r2").await;
    assert_eq!((end.outcome, end.refusal.unwrap().rule.as_str()), (RunOutcome::Refused, "llm.missing"));
    assert_eq!(creates(&fake), 2, "the first run's agent and door");

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let mut settings = resolved_llm("", 99);
    settings["upstream"] = json!("");
    let test = Host { policy: Arc::new(WithLlm(Some(settings))), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({"egress": "open"}))).await;
    let refusal = output(&test, "r1").await.refusal.unwrap();
    assert_eq!(refusal.rule, "llm.invalid");
    assert!(refusal.message.contains("cpuMillis 99 under the least, 100"), "{refusal:?}");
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
    let expected = HarnessSpec::ClaudeCode {
        model: Some("claude-sonnet-5-5".into()),
        max_turns: None,
        effort: None,
        models: Vec::new(),
    };
    assert_eq!(run_file(&fake).harness, expected);
    let result = ("/out/result.json", json!({"summary": "done"}));
    finish(&test, &fake, &format!("{PREFIX}{container}"), 0, &[end_file("completed", 0), result]).await;
    assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);
}

/// A store that keeps the path of every file read, and whose reads of files fail when it is `down`; and whose next
/// `usage_failures` reads of `/out/usage.json` fail; whose listings fail when `listing_down`, and whose writes of a
/// run's record fail when `record_down`, and whose removes fail when `remove_down`.
#[derive(Clone, Default)]
struct Watched {
    store: MemoryOutputStore,
    down: bool,
    read: Arc<Mutex<Vec<String>>>,
    usage_failures: Arc<Mutex<u32>>,
    listing_down: bool,
    record_down: bool,
    remove_down: bool,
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
        if self.record_down && file.path == RECORD {
            return Err(OutputError::new(OutputErrorKind::Unavailable, "the store is down"));
        }
        self.store.put_file(container, file).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        if self.listing_down {
            return Err(OutputError::new(OutputErrorKind::Unavailable, "the store is down"));
        }
        self.store.files(container).await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.read.lock().unwrap().push(path.to_owned());
        let usage_fails = path == "/out/usage.json" && {
            let mut failures = self.usage_failures.lock().unwrap();
            let fails = *failures > 0;
            *failures = failures.saturating_sub(1);
            fails
        };
        if self.down || usage_fails {
            return Err(OutputError::new(OutputErrorKind::Unavailable, "the store is down"));
        }
        self.store.read_file(container, path).await
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        if self.remove_down {
            return Err(OutputError::new(OutputErrorKind::Unavailable, "the store cannot remove"));
        }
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

/// Scenario: A refused pool; and A pool that does not grant: the run removes its record as its last step, and its end
/// names no outputs.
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
    assert_eq!(end.outputs, None);
    assert_eq!(record(&store, &name(&test, "r1").await).await, None, "the record is removed");
    assert_eq!(journal(&test, "r1").await, ["setup", "check", "permit", "permit:wait", "forget"]);
}

/// Makes the permit pool a paused one without a queue, which refuses every request.
async fn pause_permits(test: &TestActors) {
    test.system().delete_actor(&permits().address().unwrap()).await.unwrap();
    test.create(&permits(), &PermitsState::new(0, 0).unwrap()).await;
}

/// Makes the placement pool one without a node, which refuses every request.
async fn empty_placement(test: &TestActors) {
    test.system().delete_actor(&placement().address().unwrap()).await.unwrap();
    test.create(&placement(), &PlacementState::new(secs(3600), 10, 10, 10).unwrap()).await;
}

/// Scenario: A pool that does not grant, the placement pool: the run gives its permit back, then removes its record.
#[tokio::test(start_paused = true)]
async fn a_placement_pool_that_does_not_grant_gives_the_permit_back_and_removes_the_record() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    empty_placement(&test).await;
    start(&test, "r1", spec(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason, end.outputs), (RunOutcome::NotStarted, Some(EndReason::Pool), None));
    assert!(end.message.unwrap().contains("the placement pool dockers answered refused"));
    assert_eq!(record(&store, &name(&test, "r1").await).await, None, "the record is removed");
    let ids = journal(&test, "r1").await;
    assert_eq!(ids[ids.len() - 2..], ["permit:release", "forget"], "last, after the permit's release");
    assert_eq!((creates(&fake), held(&test).await), (0, (0, 0)));
}

/// Scenario: The store cannot remove it. The placement pool does not grant and the store fails the remove: the end
/// names the key, which keeps the record, and the node logs the store's error with the run's address.
#[tokio::test(start_paused = true)]
async fn a_store_that_cannot_remove_the_record_has_the_end_name_it() {
    let (log, _guard) = logging();
    let (fake, watched) = (FakeRuntime::new(), Watched { remove_down: true, ..Watched::default() });
    let host = Host { pooled: true, store: Arc::new(watched.clone()), ..Host::new(&MemoryOutputStore::new()) };
    let test = host.build(&fake).await;
    empty_placement(&test).await;
    start(&test, "r1", spec(json!({}))).await;
    let (end, name) = (output(&test, "r1").await, name(&test, "r1").await);
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Pool)), "its own reason");
    assert_eq!(end.outputs.as_deref(), Some(name.as_str()));
    assert!(record(&watched.store, &name).await.is_some(), "the record stays");
    assert_eq!(state(&test, "r1").await.result::<Value>("forget").unwrap().unwrap(), json!({"removed": false}));
    let line = log.forget_line();
    assert!(line.contains("WARN") && line.contains("test.agent-run/r1"), "{line}");
    assert!(line.contains("the store cannot remove") && line.contains(&name), "{line}");
}

/// What a log subscriber wrote.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// The one log line of a failed `forget`, found by its message.
    fn forget_line(&self) -> String {
        let text = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        let lines: Vec<&str> = text.lines().filter(|line| line.contains("failed to remove the run's record")).collect();
        assert_eq!(lines.len(), 1, "{text}");
        lines[0].to_owned()
    }
}

/// The log of this thread, which the turns run on in a current-thread test.
fn logging() -> (Log, tracing::subscriber::DefaultGuard) {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    (log, tracing::subscriber::set_default(subscriber))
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
    // Scenario: A run that started. The record goes with the container's outputs.
    assert!(record(&store, &name).await.is_some(), "the record stays");
    assert!(!cleanup_journal(&test, "r1").await.contains(&"forget".to_owned()));
}

/// The ids of the cleanup journal of the run `key`.
async fn cleanup_journal(test: &TestActors, key: &str) -> Vec<String> {
    state(test, key).await.cleanup.iter().map(|entry| entry.id().to_owned()).collect()
}

/// Makes the permit pool a paused one with a queue, in which every request waits.
async fn hold_permits(test: &TestActors) {
    test.system().delete_actor(&permits().address().unwrap()).await.unwrap();
    test.create(&permits(), &PermitsState::new(0, 10).unwrap()).await;
}

/// Scenario: Cancelled while it waits for a permit. The cleanup gives the pools back, then removes the record.
#[tokio::test(start_paused = true)]
async fn a_run_cancelled_while_it_waits_for_its_permit_removes_its_record() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    hold_permits(&test).await;
    start(&test, "r1", spec(json!({}))).await;
    let name = name(&test, "r1").await;
    assert!(record(&store, &name).await.is_some(), "written by the check");
    test.send(&run("r1"), FlowMsg::Cancel).await;
    test.run_until_idle().await;

    let cancelled = state(&test, "r1").await;
    assert_eq!((cancelled.status, cancelled.output), (FlowStatus::Cancelled, None));
    assert_eq!(cleanup_journal(&test, "r1").await, ["permit:cancel", "permit:wait", "forget"]);
    assert_eq!(record(&store, &name).await, None, "the record is removed");
    let waiting: PermitsState = test.state(&permits()).await;
    assert!(waiting.waiting.is_empty() && waiting.holders.is_empty());
    assert_eq!(creates(&fake), 0);
}

/// Scenario: The store cannot remove it on a cancel. The run still ends cancelled, and the node logs the store's
/// error with the run's address.
#[tokio::test(start_paused = true)]
async fn a_cancel_whose_store_cannot_remove_the_record_still_ends_cancelled() {
    let (log, _guard) = logging();
    let (fake, watched) = (FakeRuntime::new(), Watched { remove_down: true, ..Watched::default() });
    let host = Host { pooled: true, store: Arc::new(watched.clone()), ..Host::new(&MemoryOutputStore::new()) };
    let test = host.build(&fake).await;
    hold_permits(&test).await;
    start(&test, "r1", spec(json!({}))).await;
    test.send(&run("r1"), FlowMsg::Cancel).await;
    test.run_until_idle().await;

    assert_eq!(state(&test, "r1").await.status, FlowStatus::Cancelled);
    assert_eq!(cleanup_journal(&test, "r1").await.last().map(String::as_str), Some("forget"));
    let name = name(&test, "r1").await;
    assert!(record(&watched.store, &name).await.is_some(), "the record stays");
    let line = log.forget_line();
    assert!(line.contains("WARN") && line.contains("test.agent-run/r1") && line.contains(&name), "{line}");
    assert!(line.contains("the store cannot remove"), "{line}");
}

/// Scenario: Failed for good before its container. A saved setup whose placement need is empty fails the main code for
/// good at the take of its place; its cleanup removes the record.
#[tokio::test(start_paused = true)]
async fn a_run_failed_for_good_before_its_container_removes_its_record() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let spec = spec(json!({}));
    let resolved = catalog().resolve(&spec, &author()).unwrap();
    let container = "0123456789abcdef0123456789abcdef";
    let name = format!("{PREFIX}{container}");
    store.put_file(&name, &CopyFile::new(RECORD, r#"{"format": 1, "marks": {}}"#)).await.unwrap();
    let journal = [
        ("setup", json!({"container": container, "placement": {"pool": "dockers"}, "needs": [""]})),
        ("check", json!({"kind": "resolved", "resolved": resolved})),
    ];
    create_with(&test, "r1", spec, &journal).await;

    let failed = state(&test, "r1").await;
    assert_eq!(failed.status, FlowStatus::Failed, "{failed:?}");
    assert_eq!(cleanup_journal(&test, "r1").await, ["forget"]);
    assert_eq!(record(&store, &name).await, None, "the record is removed");
    assert_eq!(creates(&fake), 0);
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

/// The door's container name of the run `key`.
async fn door_name(test: &TestActors, key: &str) -> String {
    format!("{PREFIX}door-{}", container_id(test, key).await)
}

/// The door of the run `key`.
async fn door(test: &TestActors, key: &str) -> Container<Door> {
    Container::named(container_id(test, key).await)
}

/// The run token the run `key` saved in its `secret` step.
async fn token(test: &TestActors, key: &str) -> String {
    let secret: Value = state(test, key).await.result("secret").unwrap().unwrap();
    secret["token"].as_str().unwrap().to_owned()
}

/// The JSON of the actor states of the run `key`, its container and its door.
async fn states_json(test: &TestActors, key: &str) -> String {
    let run = test.state_json(&run(key)).await.unwrap();
    let agent = test.state_json(&container(test, key).await).await.unwrap();
    let door = test.state_json(&door(test, key).await).await.unwrap();
    format!("{run} {agent} {door}")
}

/// Whether `fake` was asked to stop the container `name`, with its grace.
fn stopped(fake: &FakeRuntime, name: &str) -> Option<Duration> {
    fake.calls().iter().find_map(|call| match call {
        Call::Stop { name: stopped, grace } if stopped == name => Some(*grace),
        _ => None,
    })
}

/// The result of a completed run of `spec()`'s schema.
fn summary() -> (&'static str, Value) {
    ("/out/result.json", json!({"summary": "done"}))
}

/// Scenarios: The door before the agent, No key in the store, and the door's own prefix. A pooled `claudeCode` run
/// reads its secret before the pools, then starts its door before its agent: a hardened child pinned to the place's
/// node, on the run's network as `door` and on the egress network, with `door.json` and the key as secret files.
#[tokio::test(start_paused = true)]
async fn a_claude_code_run_starts_its_door_before_its_agent() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    let harness = json!({"kind": "claudeCode", "models": ["claude-sonnet-5-5"]});
    start(&test, "r1", claude_code(json!({"harness": harness, "limits": {"time": "PT1H"}}))).await;
    let ids = journal(&test, "r1").await;
    let at = |id: &str| ids.iter().position(|entry| entry == id).unwrap_or_else(|| panic!("{id} in {ids:?}"));
    assert!(at("check") < at("secret") && at("secret") < at("permit"), "the secret before the pools: {ids:?}");
    assert!(at("place:wait") < at("door") && at("door") < at("start"), "the door before the agent: {ids:?}");

    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    assert_eq!(door_name, name.replacen(PREFIX, "agent-door-", 1));
    let spec = created(&fake, &door_name);
    assert_eq!((spec.image.as_str(), spec.pull), ("registry.example.com/agents/door:1", PullPolicy::Never));
    let mut on_run = NetworkAttachment::new(format!("{name}-net"));
    on_run.aliases.push("door".into());
    assert_eq!(spec.network, Networking::Attach(vec![on_run, NetworkAttachment::new("agents-egress")]));
    assert_eq!(spec.user.as_deref(), Some("10001"), "whatever the image says");
    let tmpfs: Vec<_> = spec.tmpfs.iter().map(|t| (t.target.as_str(), t.uid, t.gid, t.mode)).collect();
    assert_eq!(tmpfs, [("/in", Some(10001), Some(10001), Some(0o700))]);
    assert_eq!((spec.cpu_millis, spec.memory_bytes), (Some(500), Some(512 * MIB)), "the default door limits");
    assert!(spec.drop_all_capabilities && spec.no_new_privileges && !spec.init && spec.secret_files);
    assert_eq!((spec.pids_limit, spec.command.as_ref(), spec.entrypoint.as_ref()), (Some(512), None, None));
    assert_eq!(spec.labels.get(PREFIX_LABEL).map(String::as_str), Some("agent-door-"), "the door's own prefix");

    let files = fake.secret_files(&door_name);
    let paths: Vec<(&str, u32)> = files.iter().map(|file| (file.path.as_str(), file.mode)).collect();
    assert_eq!(paths, [("/in/door.json", 0o400), ("/in/key", 0o400)]);
    let door_json: Value = serde_json::from_slice(&files[0].contents).unwrap();
    let token = token(&test, "r1").await;
    assert_eq!((door_json["token"].as_str(), door_json["keyFile"].as_str()), (Some(token.as_str()), Some("key")));
    assert_eq!(
        (door_json["upstream"].clone(), door_json["budget"].clone()),
        (json!("https://api.anthropic.com"), json!(20.0))
    );
    let models: Vec<&String> = door_json["prices"].as_object().unwrap().keys().collect();
    assert_eq!(models, ["claude-opus-5-5", "claude-sonnet-5-5"]);
    // A model's step reaches the door's file, and none is written without one.
    assert_eq!(
        door_json["prices"]["claude-sonnet-5-5"]["above"],
        json!({"tokens": 200_000, "input": 6.0, "output": 22.5, "cacheWrite5m": 7.5, "cacheWrite1h": 12.0,
            "cacheRead": 0.6})
    );
    assert_eq!(door_json["prices"]["claude-opus-5-5"].get("above"), None);
    assert_eq!(door_json["betas"], json!(["claude-code-20250219"]));
    assert_eq!(files[1].contents, KEY.as_bytes());
    assert!(!states_json(&test, "r1").await.contains(KEY), "the key is in no state or journal");
    assert!(!format!("{:?}", fake.calls()).contains(KEY), "nor in a call but the start's files");

    let state: ContainerState<DoorRequest> = test.state(&door(&test, "r1").await).await;
    let run_address = run("r1").address().unwrap();
    assert_eq!(state.request.network, RunNetwork::new(format!("{name}-net"), run_address.as_str()));
    assert_eq!((state.request.token.as_str(), state.request.time), (token.as_str(), secs(3600)));
    assert_eq!(state.deadline, Some(cicada::time::add(test.now(), secs(3600 + 90 * 60)).unwrap()), "as the agent");
    let agent: ContainerState<ContainerRequest> = test.state(&container(&test, "r1").await).await;
    assert_eq!(Door::new(None).networks(&state.request), Job::new().networks(&agent.request), "the run's network");
    let record = test.system().get_actor(&door(&test, "r1").await.address().unwrap()).await.unwrap().unwrap();
    assert_eq!((record.parent, record.pinned_to.as_ref()), (Some(run_address), Some(test.system().node_id())));
}

/// `Runs::DOOR_TYPE` defaults to the run's type with `.door`, and a host may set its own.
#[test]
fn the_door_type_defaults_to_the_runs_type_with_door() {
    struct Named;
    impl Runs for Named {
        const TYPE: &'static str = "factory.agent-run";
        const CONTAINER_TYPE: &'static str = "factory.agent-container";
        const DOOR_TYPE: &'static str = "factory.door";
    }
    assert_eq!(TestRuns::DOOR_TYPE, "test.agent-run.door");
    assert_eq!(<Door as ContainerJob>::TYPE, "test.agent-run.door");
    assert_eq!(<DoorContainer<Named> as ContainerJob>::TYPE, "factory.door");
}

/// Scenario: The door after the agent. The door gets its `Stop` with a grace of 10 s, also when the settings' is
/// shorter, and both containers and the run's network are removed.
#[tokio::test(start_paused = true)]
async fn the_door_is_stopped_after_the_agent_and_both_are_removed() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { stop_grace: secs(1), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
    assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);
    let expected = [
        "setup",
        "check",
        "secret",
        "door",
        "start",
        "end",
        "doorStop",
        "doorEnd",
        "doorRead",
        "read",
        "remove",
        "doorRemove",
    ];
    assert_eq!(journal(&test, "r1").await, expected);
    assert_eq!(stopped(&fake, &door_name), Some(secs(10)), "at least 10 s");
    assert_eq!(fake.inspect(&door_name).await.unwrap(), ContainerStatus::Missing);
    assert_eq!(fake.inspect(&name).await.unwrap(), ContainerStatus::Missing);
    assert_eq!(fake.inspect_network(&format!("{name}-net")).await.unwrap(), None, "the last container removed it");
    let door: ContainerState<DoorRequest> = test.state(&door(&test, "r1").await).await;
    assert_eq!((door.phase, door.end.unwrap().outcome), (Phase::Removed, Outcome::Stopped));
    assert!(test.failures().await.is_empty());
}

/// `AgentRuns::add_containers` gives the agent's container and the door each their own prefix and store: both are live,
/// and once removed their logs are in the store. No answer has the prompt, the run token of the door or the real key.
#[tokio::test(start_paused = true)]
async fn the_containers_of_a_run_are_served_over_http() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let host = Host::new(&store);
    let runs = host.runs(&fake);
    let routes = runs.add_containers(ContainerRoutes::new(FakeRuntime::new()));
    let (flow, containers, door) = (runs.flow(), runs.containers(), runs.door());
    let test = TestActors::builder()
        .with(|node| node.host(flow).host(containers).host(door).project(ContainerJobs))
        .build()
        .await
        .unwrap();
    let routes: Router = routes.build(test.system().clone()).into();
    start(&test, "r1", claude_code(json!({"prompt": "the-secret-prompt"}))).await;
    let token = token(&test, "r1").await;
    let states = states_json(&test, "r1").await;
    assert!(states.contains(&token) && states.contains("the-secret-prompt"), "both are in the states");
    let get = async |path: &str| {
        let view = get(&routes, path).await;
        let text = view.to_string();
        for secret in ["the-secret-prompt", &token, KEY] {
            assert!(!text.contains(secret), "{path}: {view}");
        }
        view
    };
    let id = container_id(&test, "r1").await;
    let (agent, door) =
        (format!("/containers/test.agent-container/{id}"), format!("/containers/test.agent-run.door/{id}"));
    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    for (path, name) in [(&agent, &name), (&door, &door_name)] {
        let view = get(path).await;
        assert_eq!((&view["name"], &view["log"]["source"]), (&json!(name), &json!("container")), "{view}");
        assert!(view.get("request").is_none(), "{view}");
    }
    assert_eq!(get("/containers").await["items"].as_array().unwrap().len(), 2);
    fake.set_logs(&door_name, "the door's last line");
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
    for path in [&agent, &door] {
        let view = get(path).await;
        assert_eq!((&view["removed"], &view["log"]["source"]), (&json!(true), &json!("store")), "{view}");
    }
    assert_eq!(get("/containers").await["items"].as_array().unwrap().len(), 2);
}

/// The JSON of `GET path`.
async fn get(routes: &Router, path: &str) -> Value {
    let request = Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = routes.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap()
}

/// Scenario: A missing secret. No secret, no store and a store's error each end the run `notStarted` (`door`), naming
/// the secret and the error, before any pool is asked and with no container; the run removes its record, and its end
/// names no outputs.
#[tokio::test(start_paused = true)]
async fn a_missing_secret_ends_the_run_before_its_pools() {
    let cases = [
        (Some(Keys::Empty), r#"the secret store has no secret "anthropic-key""#),
        (None, r#"the secret "anthropic-key" cannot be read: this node has no secret store"#),
        (Some(Keys::Sealed), r#"cannot read the secret "anthropic-key": the vault is sealed"#),
    ];
    for (secrets, message) in cases {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host { pooled: true, secrets, ..Host::new(&store) }.build(&fake).await;
        run_until(&test, "r1", claude_code(json!({})), "secret").await;
        let name = name(&test, "r1").await;
        assert!(record(&store, &name).await.is_some(), "written by the check");
        test.run_until_idle().await;
        let end = output(&test, "r1").await;
        assert_eq!((end.outcome, end.reason, end.outputs), (RunOutcome::NotStarted, Some(EndReason::Door), None));
        assert_eq!(state(&test, "r1").await.result::<Value>("forget").unwrap().unwrap(), json!({"removed": true}));
        assert_eq!(end.message.as_deref(), Some(message));
        assert_eq!(journal(&test, "r1").await, ["setup", "check", "secret", "forget"], "no pool asked");
        assert_eq!((creates(&fake), held(&test).await), (0, (0, 0)));
        assert_eq!(record(&store, &name).await, None, "the record is removed");
    }
}

/// Creates the run `key` of `spec` and runs its turns until the last entry of its main journal is `step`.
async fn run_until(test: &TestActors, key: &str, spec: RunSpec, step: &str) {
    test.create(&run(key), &FlowRun::<Run>::initial(RunRequest::new(spec, author()))).await;
    test.send(&run(key), FlowMsg::Continue).await;
    while journal(test, key).await.last().map(String::as_str) != Some(step) {
        assert!(test.system().run_due_turns(1).await.unwrap() > 0, "{:?}", journal(test, key).await);
    }
}

/// The saved result of the step `id` of the cleanup journal of the run `key`.
async fn cleanup_result(test: &TestActors, key: &str, id: &str) -> Value {
    let cleanup = state(test, key).await.cleanup;
    let entry = cleanup.iter().find(|entry| entry.id() == id).unwrap_or_else(|| panic!("no {id}: {cleanup:?}"));
    serde_json::to_value(entry).unwrap()["result"].clone()
}

/// Scenario: The same token on every turn. A run whose journal holds its `secret` step goes on with that token.
#[tokio::test(start_paused = true)]
async fn a_run_replayed_after_its_secret_step_keeps_its_token() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let spec = claude_code(json!({}));
    let resolved = catalog().resolve(&spec, &author()).unwrap();
    let container = "0123456789abcdef0123456789abcdef";
    let journal = [
        ("setup", json!({"container": container, "door": true})),
        ("check", json!({"kind": "resolved", "resolved": resolved})),
        ("secret", json!({"token": "the-saved-token"})),
    ];
    create_with(&test, "r1", spec, &journal).await;
    let door: ContainerState<DoorRequest> = test.state(&Container::<Door>::named(container)).await;
    assert_eq!(door.request.token, "the-saved-token");
    let files = fake.secret_files(&format!("{PREFIX}door-{container}"));
    let door_json: Value = serde_json::from_slice(&files[0].contents).unwrap();
    assert_eq!(door_json["token"], "the-saved-token");
    let agent: ContainerState<ContainerRequest> = test.state(&Container::<Job>::named(container)).await;
    assert_eq!(agent.request.door_token.as_deref(), Some("the-saved-token"));
    assert_eq!(run_file(&fake).door, Some(DoorAccess::new("http://door:8080", "the-saved-token")));
}

/// The hosts of the test catalog's profile `web`, as `door.json` and the door's request list them.
fn web_hosts() -> Value {
    json!([{"host": "docs.rs", "port": 443}, {"host": "src.example.com", "port": 8443, "private": true}])
}

/// The `door.json` the door of the run `key` was given.
async fn door_json(test: &TestActors, fake: &FakeRuntime, key: &str) -> Value {
    let files = fake.secret_files(&door_name(test, key).await);
    serde_json::from_slice(&files[0].contents).unwrap()
}

/// Scenario: The door gets the hosts. A Claude Code run's door gets its profile's hosts in its request and in
/// `door.json`; without a profile, none, and `door.json` has no `egress`.
#[tokio::test(start_paused = true)]
async fn the_door_gets_the_profiles_hosts() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({"egress": "web"}))).await;
    assert_eq!(door_json(&test, &fake, "r1").await["egress"], web_hosts());
    let state: ContainerState<DoorRequest> = test.state(&door(&test, "r1").await).await;
    assert_eq!(serde_json::to_value(&state.request.egress).unwrap(), web_hosts());

    start(&test, "r2", claude_code(json!({}))).await;
    assert_eq!(door_json(&test, &fake, "r2").await.get("egress"), None);
    let state: ContainerState<DoorRequest> = test.state(&door(&test, "r2").await).await;
    assert!(state.request.egress.is_empty());
}

/// A run replayed after its check gives its door the hosts the check saved, whatever the catalog says now.
#[tokio::test(start_paused = true)]
async fn a_run_replayed_after_its_check_gives_the_door_the_saved_hosts() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let spec = claude_code(json!({"egress": "web"}));
    let mut resolved = serde_json::to_value(catalog().resolve(&spec, &author()).unwrap()).unwrap();
    resolved["egress"] = json!({"profile": "web", "hosts": [{"host": "saved.example.com"}]});
    let container = "0123456789abcdef0123456789abcdef";
    let journal = [
        ("setup", json!({"container": container, "door": true})),
        ("check", json!({"kind": "resolved", "resolved": resolved})),
        ("secret", json!({"token": "the-saved-token"})),
    ];
    create_with(&test, "r1", spec, &journal).await;
    let saved = json!([{"host": "saved.example.com", "port": 443}]);
    let door: ContainerState<DoorRequest> = test.state(&Container::<Door>::named(container)).await;
    assert_eq!(serde_json::to_value(&door.request.egress).unwrap(), saved);
    let files = fake.secret_files(&format!("{PREFIX}door-{container}"));
    let door_json: Value = serde_json::from_slice(&files[0].contents).unwrap();
    assert_eq!(door_json["egress"], saved);
}

/// A host's own policy that answers the catalog's resolution with `egress` in place of its profile.
struct WithEgress(Value);

#[async_trait]
impl RunPolicy for WithEgress {
    async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, PolicyError> {
        let mut resolved = serde_json::to_value(catalog().resolve(spec, author)?).unwrap();
        resolved["egress"] = self.0.clone();
        Ok(serde_json::from_value(resolved).expect("a host deserializes its answer"))
    }
}

/// Scenario: A host's policy gives a bad profile. An entry the door refuses, or the LLM upstream's host on another
/// port, is refused by the run's check (`egress.invalid`) with the cause, before its door starts.
#[tokio::test(start_paused = true)]
async fn a_host_policys_bad_profile_is_refused_with_the_cause() {
    let cases = [
        (json!({"host": "*.example.com", "private": true}), r#"egress profile "bad": the door would refuse a host: "#),
        (
            json!({"host": "API.anthropic.com", "port": 8443}),
            r#"egress profile "bad": host "API.anthropic.com": matches the LLM upstream's host "api.anthropic.com""#,
        ),
    ];
    for (entry, message) in cases {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let policy = Arc::new(WithEgress(json!({"profile": "bad", "hosts": [{"host": "docs.rs"}, entry]})));
        let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        let end = output(&test, "r1").await;
        assert_eq!(end.outcome, RunOutcome::Refused);
        let refusal = end.refusal.unwrap();
        assert_eq!(refusal.rule, "egress.invalid");
        assert!(refusal.message.starts_with(message), "{refusal:?}");
        assert_eq!(journal(&test, "r1").await, ["setup", "check"], "before the door");
        assert_eq!(creates(&fake), 0);
    }
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let policy = Arc::new(WithEgress(json!({"profile": "good", "hosts": [{"host": "docs.rs"}]})));
    let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    assert_eq!(door_json(&test, &fake, "r1").await["egress"], json!([{"host": "docs.rs", "port": 443}]));
}

/// Scenario: A server tool the catalog names. A Claude Code run that asks for `web_search` gives its door the type
/// prefix in `door.json`'s `serverTools`; a run that asks none gives no `serverTools`.
#[tokio::test(start_paused = true)]
async fn the_door_gets_the_runs_server_tools() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let harness = json!({"kind": "claudeCode", "serverTools": ["web_search", "web_search"]});
    start(&test, "r1", claude_code(json!({"harness": harness}))).await;
    assert_eq!(door_json(&test, &fake, "r1").await["serverTools"], json!(["web_search"]));
    let state: ContainerState<DoorRequest> = test.state(&door(&test, "r1").await).await;
    assert_eq!(state.request.llm.server_tools, ["web_search"]);

    start(&test, "r2", claude_code(json!({}))).await;
    assert_eq!(door_json(&test, &fake, "r2").await.get("serverTools"), None);
}

/// Scenario: The models of the spec. The door gets the prices of the run's model and of those the spec names, and the
/// run file names the latter; a run that names none has its own model at the door, though the catalog prices more.
#[tokio::test(start_paused = true)]
async fn the_door_and_the_run_file_get_the_models_the_spec_names() {
    let prices = |door_json: Value| door_json["prices"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    for (named, priced) in
        [(vec![], vec!["claude-opus-5-5"]), (vec!["claude-sonnet-5-5"], vec!["claude-opus-5-5", "claude-sonnet-5-5"])]
    {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host::new(&store).build(&fake).await;
        start(&test, "r1", claude_code(json!({"harness": {"kind": "claudeCode", "models": named}}))).await;
        container(&test, "r1").await;
        assert_eq!(prices(door_json(&test, &fake, "r1").await), priced);
        let HarnessSpec::ClaudeCode { model, models, .. } = run_file(&fake).harness else { panic!() };
        assert_eq!(
            (model.as_deref(), models),
            (Some("claude-opus-5-5"), named.into_iter().map(String::from).collect())
        );
    }
}

/// Scenario: A host's policy that gives the run fewer models than its spec names. The run file has only those that the
/// door lets through, so no name of Claude Code points at another.
#[tokio::test(start_paused = true)]
async fn the_run_file_has_only_the_models_that_the_policy_gave() {
    let mut llm = resolved_llm("claude-opus-5-5", 500);
    llm["models"].as_object_mut().unwrap().retain(|name, _| name == "claude-opus-5-5");
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { policy: Arc::new(WithLlm(Some(llm))), ..Host::new(&store) }.build(&fake).await;
    let harness = json!({"kind": "claudeCode", "models": ["claude-sonnet-5-5"]});
    start(&test, "r1", claude_code(json!({"harness": harness}))).await;
    container(&test, "r1").await;
    let HarnessSpec::ClaudeCode { models, .. } = run_file(&fake).harness else { panic!() };
    assert_eq!(models, [""; 0]);
}

/// Scenario: A catalog that keeps no thoughts. The run file of its Claude Code run says so; that of its command run,
/// which has no thoughts, does not, and neither does one under another catalog.
#[tokio::test(start_paused = true)]
async fn the_run_file_says_when_no_thoughts_are_kept() {
    let mut config = catalog_config();
    config["door"] = door_section();
    config["llm"] = llm_section();
    config["llm"]["keepThoughts"] = json!(false);
    let policy = Arc::new(Catalog::new(serde_json::from_value(config).unwrap()).unwrap());
    let command = spec(json!({"egress": "web"}));
    for (policy, spec, kept) in [
        (policy.clone(), claude_code(json!({})), false),
        (policy, command, true),
        (catalog(), claude_code(json!({})), true),
    ] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", spec).await;
        container(&test, "r1").await;
        assert_eq!(run_file(&fake).keep_thoughts, kept);
    }
}

/// Scenarios: A subscription's token, and No kind. A Claude Code run of a section with `keyKind` `oauthToken` gives its
/// door a `door.json` that names it, beside the secret as its key file; a `command` run's door has no LLM part and no
/// `keyKind`; a run of a section without one gives none.
#[tokio::test(start_paused = true)]
async fn the_door_gets_the_kind_of_key() {
    let mut config = catalog_config();
    config["door"] = door_section();
    config["llm"] = llm_section();
    config["llm"]["keyKind"] = json!("oauthToken");
    let policy = Arc::new(Catalog::new(serde_json::from_value(config).unwrap()).unwrap());
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    assert_eq!(door_json(&test, &fake, "r1").await["keyKind"], "oauthToken");
    let files = fake.secret_files(&door_name(&test, "r1").await);
    assert_eq!((files[1].path.as_str(), files[1].contents.as_slice()), ("/in/key", KEY.as_bytes()));
    start(&test, "r2", spec(json!({"egress": "web"}))).await;
    let door_json = door_json(&test, &fake, "r2").await;
    assert_eq!((door_json.get("keyKind"), door_json.get("upstream")), (None, None), "no LLM part");

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    assert_eq!(self::door_json(&test, &fake, "r1").await.get("keyKind"), None);
}

/// A host's own policy that answers the catalog's resolution with `tools` as its LLM section's server tools.
struct WithServerTools(Value);

#[async_trait]
impl RunPolicy for WithServerTools {
    async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, PolicyError> {
        let mut resolved = serde_json::to_value(catalog().resolve(spec, author)?).unwrap();
        resolved["llm"]["serverTools"] = self.0.clone();
        Ok(serde_json::from_value(resolved).expect("a host deserializes its answer"))
    }
}

/// Scenario: A host's policy gives a bad server tool. A name the key rule refuses is refused by the run's check
/// (`llm.invalid`) with the cause, before its door starts.
#[tokio::test(start_paused = true)]
async fn a_host_policys_bad_server_tool_is_refused_with_the_cause() {
    for name in ["Web_search", "", "web-search"] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let policy = Arc::new(WithServerTools(json!(["web_search", name])));
        let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        let end = output(&test, "r1").await;
        assert_eq!(end.outcome, RunOutcome::Refused);
        let refusal = end.refusal.unwrap();
        assert_eq!(refusal.rule, "llm.invalid");
        let message = format!("serverTools: {name:?}: not a server tool's type prefix");
        assert!(refusal.message.starts_with(&message), "{refusal:?}");
        assert_eq!(journal(&test, "r1").await, ["setup", "check"], "before the door");
        assert_eq!(creates(&fake), 0);
    }
}

/// A host's own policy that answers the catalog's resolution with `tools` as its MCP servers.
struct WithTools(Value);

#[async_trait]
impl RunPolicy for WithTools {
    async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, PolicyError> {
        let mut resolved = serde_json::to_value(catalog().resolve(spec, author)?).unwrap();
        resolved["tools"] = self.0.clone();
        Ok(serde_json::from_value(resolved).expect("a host deserializes its answer"))
    }
}

/// Scenarios: A host's policy gives a bad server, and A command run's bad server. A server named `app`, or one whose
/// URL the door would refuse, is refused by the run's check of a `claudeCode` spec (`tool.invalid`) with the cause,
/// before its door starts; so are a bad secret's name, a server without tools, a bad tool, a tool given twice and a
/// server given twice, which the door would refuse. A good one passes. A `command` spec's check drops them, unchecked,
/// and passes with no server saved.
#[tokio::test(start_paused = true)]
async fn a_host_policys_bad_server_is_refused_with_the_cause() {
    let good = json!({"name": "github", "url": "https://api.githubcopilot.com/mcp/", "tools": ["get_issue"]});
    let with = |field: &str, value: Value| {
        let mut server = good.clone();
        server[field] = value;
        server
    };
    let cases = [
        (with("name", json!("app")), r#"server "app": "app" is kept for the app's own tools"#),
        (with("url", json!("http://mcp.example.com/")), r#"server "github": url "http://mcp.example.com/": the door"#),
        (with("secret", json!("..")), r#"server "github": secret "..": not a secret's name"#),
        (with("tools", json!([])), r#"server "github": it has no tool"#),
        (with("tools", json!(["get issue"])), r#"server "github": tool "get issue": not a tool's name"#),
        (with("tools", json!(["a", "b", "a"])), r#"server "github": tool "a": given twice"#),
        (with("url", json!("https://other.example.com/mcp")), r#"server "github": given twice"#),
    ];
    for (server, message) in &cases {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let policy = Arc::new(WithTools(json!([good, server])));
        let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        let end = output(&test, "r1").await;
        assert_eq!(end.outcome, RunOutcome::Refused);
        let refusal = end.refusal.unwrap();
        assert_eq!(refusal.rule, "tool.invalid");
        assert!(refusal.message.starts_with(message), "{refusal:?}");
        assert_eq!(journal(&test, "r1").await, ["setup", "check"], "before the door");
        assert_eq!(creates(&fake), 0);

        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let policy = Arc::new(WithTools(json!([good, server])));
        let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", spec(json!({}))).await;
        let checked = checked(&test, "r1").await;
        assert_eq!(checked["kind"], "resolved", "{message}");
        assert_eq!(checked["resolved"].get("tools"), None, "dropped before it is saved");
        assert_eq!(journal(&test, "r1").await[..3], ["setup", "check", "start"], "past the check, without a door");
    }
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let policy = Arc::new(WithTools(json!([good])));
    let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    assert_eq!(journal(&test, "r1").await[..3], ["setup", "check", "secret"], "past the check");
}

/// A host's own policy that answers the catalog's resolution with `app` as its app tools.
struct WithApp(Value);

#[async_trait]
impl RunPolicy for WithApp {
    async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, PolicyError> {
        let mut resolved = serde_json::to_value(catalog().resolve(spec, author)?).unwrap();
        resolved["app"] = self.0.clone();
        Ok(serde_json::from_value(resolved).expect("a host deserializes its answer"))
    }
}

/// The app's tools as a host policy gives them: `lookup` at a node over plain HTTP, behind the secret `app-tools`.
fn app_server() -> Value {
    json!({"name": "app", "url": "http://node:8080/", "secret": "app-tools", "tools": ["lookup"]})
}

/// Scenario: A host policy's bad app section. App tools without a secret, with a URL that has a query, or that the app
/// section's other rules refuse, are refused by the run's check of a `claudeCode` spec (`tool.invalid`) with the
/// cause, before any container. Plain HTTP to any host passes. A `command` spec's check drops them, unchecked, and
/// passes with no app section saved.
#[tokio::test(start_paused = true)]
async fn a_host_policys_bad_app_section_is_refused_with_the_cause() {
    let with = |field: &str, value: Value| {
        let mut app = app_server();
        app[field] = value;
        app
    };
    let mut no_secret = app_server();
    no_secret.as_object_mut().unwrap().remove("secret");
    let cases = [
        (no_secret, "app: it has no secret"),
        (with("url", json!("http://node:8080/?run=1")), r#"app: url "http://node:8080/?run=1": a query or a fragment"#),
        (with("url", json!("ftp://node/")), r#"app: url "ftp://node/": not http or https"#),
        (with("url", json!("http://user@node:8080")), r#"app: url "http://user@node:8080": no host, or a user"#),
        (with("secret", json!("..")), r#"app: secret "..": not a secret's name"#),
        (with("name", json!("tools")), r#"app: named "tools", not "app""#),
        (with("tools", json!([])), "app: it has no tool"),
        (with("tools", json!(["look up"])), r#"app: tool "look up": not a tool's name"#),
        (with("tools", json!(["a", "a"])), r#"app: tool "a": given twice"#),
    ];
    for (app, message) in &cases {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let policy = Arc::new(WithApp(app.clone()));
        let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        let end = output(&test, "r1").await;
        assert_eq!(end.outcome, RunOutcome::Refused);
        let refusal = end.refusal.unwrap();
        assert_eq!(refusal.rule, "tool.invalid");
        assert!(refusal.message.starts_with(message), "{refusal:?}");
        assert_eq!(journal(&test, "r1").await, ["setup", "check"], "before the door");
        assert_eq!(creates(&fake), 0);

        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let policy = Arc::new(WithApp(app.clone()));
        let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", spec(json!({}))).await;
        let checked = checked(&test, "r1").await;
        assert_eq!(checked["kind"], "resolved", "{message}");
        assert_eq!(checked["resolved"].get("app"), None, "dropped before it is saved");
        assert_eq!(journal(&test, "r1").await[..3], ["setup", "check", "start"], "past the check, without a door");
    }
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let policy = Arc::new(WithApp(with("url", json!("http://10.1.2.3:8080/base"))));
    let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    assert_eq!(journal(&test, "r1").await[..3], ["setup", "check", "secret"], "past the check");
}

/// A secret store that holds the given secrets and records each name it is asked for.
#[derive(Default)]
struct Vault {
    held: Vec<(&'static str, Vec<u8>)>,
    asked: Mutex<Vec<String>>,
}

impl Vault {
    /// A store of the LLM key and `more`.
    fn holding(more: &[(&'static str, &[u8])]) -> Arc<Vault> {
        let mut held = vec![("anthropic-key", KEY.as_bytes().to_vec())];
        held.extend(more.iter().map(|(name, value)| (*name, value.to_vec())));
        Arc::new(Vault { held, asked: Mutex::default() })
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl SecretStore for Vault {
    fn get(&self, name: &str) -> Result<Option<Secret>, SecretError> {
        self.asked.lock().unwrap().push(name.to_owned());
        Ok(self.held.iter().find(|(held, _)| *held == name).map(|(_, value)| Secret::new(value.clone())))
    }
}

/// The GitHub token in the test's vault, with whitespace at both ends, which the door's file leaves out.
const GITHUB_TOKEN: &[u8] = b" \tghp-the-github-token\n";

/// A host policy's MCP servers: `github` with the secret `github-token` and `docs` without one.
fn servers() -> Value {
    json!([
        {"name": "github", "url": "https://api.githubcopilot.com/mcp/", "secret": "github-token",
            "tools": ["create_issue"]},
        {"name": "docs", "url": "https://docs.example.com/mcp", "tools": ["search"]}
    ])
}

/// `door.json`'s `mcp` for [`servers`].
fn door_servers() -> Value {
    json!([
        {"name": "github", "url": "https://api.githubcopilot.com/mcp/", "credentialFile": "mcp-github.key",
            "tools": ["create_issue"]},
        {"name": "docs", "url": "https://docs.example.com/mcp", "tools": ["search"]}
    ])
}

/// Scenarios: The door gets the servers, and A server without a secret. The run's `secret` step reads the LLM key and
/// GitHub's secret and no other; the door's request holds the servers, and its files `door.json` with the servers,
/// GitHub's with its credential file, the key and GitHub's token trimmed at both ends; `docs` gets no file. No secret
/// is in a state or a journal.
#[tokio::test(start_paused = true)]
async fn the_door_gets_the_servers_and_their_credentials() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let vault = Vault::holding(&[("github-token", GITHUB_TOKEN)]);
    let policy = Arc::new(WithTools(servers()));
    let test = Host { policy, vault: Some(Arc::clone(&vault)), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    assert_eq!(&vault.asked()[..2], ["anthropic-key", "github-token"], "at the secret step");
    assert!(vault.asked().iter().all(|name| name == "anthropic-key" || name == "github-token"), "none for docs");

    let state: ContainerState<DoorRequest> = test.state(&door(&test, "r1").await).await;
    assert_eq!(serde_json::to_value(&state.request.mcp).unwrap(), servers());
    let files = fake.secret_files(&door_name(&test, "r1").await);
    let paths: Vec<(&str, u32)> = files.iter().map(|file| (file.path.as_str(), file.mode)).collect();
    assert_eq!(paths, [("/in/door.json", 0o400), ("/in/key", 0o400), ("/in/mcp-github.key", 0o400)]);
    assert_eq!(door_json(&test, &fake, "r1").await["mcp"], door_servers());
    assert_eq!(files[2].contents, b"ghp-the-github-token");
    let states = states_json(&test, "r1").await;
    assert!(!states.contains("ghp-the-github-token") && !states.contains(KEY), "no secret in a state or journal");
}

/// The route's secret in the test's vault, with a newline, as `FolderSecrets` files have.
const APP_SECRET: &[u8] = b"4f1c2a9b8d7e6f50a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718\n";

/// Scenario: The app's server. A run of `test.agent-run/<key>` that may call `app/lookup` gives its door the server
/// `app` at the run's own route, last, from the app's URL with and without a trailing `/`, the key percent-encoded,
/// with the app's secret trimmed as `mcp-app.key`; the door's request keeps the app's tools apart from the servers.
#[tokio::test(start_paused = true)]
async fn the_door_gets_the_apps_server_at_the_runs_route() {
    for (url, key, expected) in [
        ("http://node:8080/", "r1", "http://node:8080/agent-runs/test.agent-run/r1/mcp"),
        ("http://node:8080", "r1", "http://node:8080/agent-runs/test.agent-run/r1/mcp"),
        (
            "https://node.example.com/base/",
            "team/r 2",
            "https://node.example.com/base/agent-runs/test.agent-run/team%2Fr%202/mcp",
        ),
    ] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let vault = Vault::holding(&[("github-token", GITHUB_TOKEN), ("app-tools", APP_SECRET)]);
        let mut app = app_server();
        app["url"] = json!(url);
        let policy = Arc::new(WithApp(app.clone()));
        let test = Host { policy, vault: Some(Arc::clone(&vault)), ..Host::new(&store) }.build(&fake).await;
        start(&test, key, claude_code(json!({}))).await;
        assert!(vault.asked().contains(&"app-tools".to_owned()), "at the secret step");

        let state: ContainerState<DoorRequest> = test.state(&door(&test, key).await).await;
        let mut routed = app.clone();
        routed["url"] = json!(expected);
        assert_eq!(serde_json::to_value(&state.request.mcp).unwrap(), json!([routed]));
        let door = json!([{"name": "app", "url": expected, "credentialFile": "mcp-app.key", "tools": ["lookup"]}]);
        assert_eq!(door_json(&test, &fake, key).await["mcp"], door, "{url}");
        let files = fake.secret_files(&door_name(&test, key).await);
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["/in/door.json", "/in/key", "/in/mcp-app.key"]);
        assert_eq!(files[2].contents, APP_SECRET.trim_ascii());
    }
}

/// A host's own policy that answers every spec with the catalog's resolution, [`servers`], [`app_server`] and the mark
/// `untrusted` of the part `tool github/create_issue`.
struct WithEverything;

#[async_trait]
impl RunPolicy for WithEverything {
    async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, PolicyError> {
        let mut resolved = serde_json::to_value(catalog().resolve(spec, author)?).unwrap();
        resolved["tools"] = servers();
        resolved["app"] = app_server();
        resolved["marks"]["untrusted"] = json!(["tool github/create_issue"]);
        Ok(serde_json::from_value(resolved).expect("a host deserializes its answer"))
    }
}

/// Scenario: A host's policy gives a command run tools. A `command` spec with a profile, which a host's policy answers
/// with MCP servers and an app section: the saved check has neither but keeps the policy's marks, the door's request
/// has no `mcp`, and the secret step reads no secret, of a server or of the app (here the store holds none).
#[tokio::test(start_paused = true)]
async fn a_command_runs_door_gets_no_tools() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let vault = Arc::new(Vault::default());
    let policy = Arc::new(WithEverything);
    let test = Host { policy, vault: Some(Arc::clone(&vault)), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({"egress": "web"}))).await;
    assert_eq!(journal(&test, "r1").await, ["setup", "check", "secret", "door", "start", "end"]);
    let checked = checked(&test, "r1").await;
    assert_eq!((checked["resolved"].get("tools"), checked["resolved"].get("app")), (None, None), "{checked}");
    let marks = json!({"untrusted": ["tool github/create_issue"], "exit": ["egress web"]});
    assert_eq!(checked["resolved"]["marks"], marks, "the marks kept");
    assert!(vault.asked().is_empty(), "no secret read: {:?}", vault.asked());
    let secret: Value = state(&test, "r1").await.result("secret").unwrap().unwrap();
    assert_eq!(secret, json!({"token": token(&test, "r1").await}), "the token only");

    let state: ContainerState<DoorRequest> = test.state(&door(&test, "r1").await).await;
    assert!(state.request.mcp.is_empty() && state.request.without_llm, "{:?}", state.request.mcp);
    let files = fake.secret_files(&door_name(&test, "r1").await);
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["/in/door.json"], "no key, no tool's credential");
    assert_eq!(door_json(&test, &fake, "r1").await.get("mcp"), None);
}

/// Scenario: A missing credential. A store without GitHub's secret ends the run `notStarted` (`door`), naming it,
/// before its pools and with no container.
#[tokio::test(start_paused = true)]
async fn a_missing_credential_ends_the_run_before_its_pools() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let policy = Arc::new(WithTools(servers()));
    let vault = Some(Vault::holding(&[]));
    let test = Host { policy, vault, pooled: true, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Door)));
    assert_eq!(end.message.as_deref(), Some(r#"the secret store has no secret "github-token""#));
    assert_eq!(journal(&test, "r1").await, ["setup", "check", "secret", "forget"], "no pool asked");
    assert_eq!((creates(&fake), held(&test).await), (0, (0, 0)));
}

/// Scenario: Inputs over 1 MiB. A credential that makes the door's files larger than its input folder ends the run
/// `notStarted` (`door`), naming their size, before its pools.
#[tokio::test(start_paused = true)]
async fn door_inputs_over_their_bound_end_the_run_before_its_pools() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let large = vec![b'x'; 1024 * 1024];
    let policy = Arc::new(WithTools(servers()));
    let vault = Some(Vault::holding(&[("github-token", &large)]));
    let test = Host { policy, vault, pooled: true, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Door)));
    let message = end.message.unwrap();
    assert!(message.starts_with("the door's inputs, door.json and its keys, take "), "{message}");
    assert!(message.ends_with(" bytes in pages of 4096, over 1048576"), "{message}");
    assert_eq!(journal(&test, "r1").await, ["setup", "check", "secret", "forget"], "no pool asked");
    assert_eq!((creates(&fake), held(&test).await), (0, (0, 0)));
}

/// Scenario: Inputs over 1 MiB by their pages. 260 servers with small secrets are well under 1 MiB in bytes, but each
/// file takes a 4 KiB page of the door's input folder: the run ends `notStarted` (`door`) before its pools, as the
/// door's create would fail after them. 200 such servers fit.
#[tokio::test(start_paused = true)]
async fn door_inputs_over_their_bound_by_their_pages_end_the_run_before_its_pools() {
    let servers = |count: usize| {
        let list: Vec<Value> = (0..count)
            .map(|n| {
                json!({"name": format!("s{n}"), "url": "https://mcp.example.com/", "secret": "small",
                "tools": ["t"]})
            })
            .collect();
        Value::Array(list)
    };
    for (count, refused) in [(260, true), (200, false)] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let policy = Arc::new(WithTools(servers(count)));
        let vault = Some(Vault::holding(&[("small", b"s3cret")]));
        let test = Host { policy, vault, pooled: true, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        if refused {
            let end = output(&test, "r1").await;
            assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Door)));
            let message = end.message.unwrap();
            assert!(message.ends_with(" bytes in pages of 4096, over 1048576"), "{message}");
            assert_eq!(journal(&test, "r1").await, ["setup", "check", "secret", "forget"], "no pool asked");
            assert_eq!((creates(&fake), held(&test).await), (0, (0, 0)));
        } else {
            assert_eq!(journal(&test, "r1").await[..4], ["setup", "check", "secret", "permit"], "{count} fit");
        }
    }
}

/// Scenario: An empty secret. The LLM key or a server's secret that is empty once trimmed ends the run `notStarted`
/// (`door`) at its `secret` step, naming it, before its pools, as the door would refuse it at its start.
#[tokio::test(start_paused = true)]
async fn an_empty_secret_ends_the_run_before_its_pools() {
    let cases = [
        ("anthropic-key", [("anthropic-key", b"\n".to_vec()), ("github-token", GITHUB_TOKEN.to_vec())]),
        ("github-token", [("anthropic-key", KEY.as_bytes().to_vec()), ("github-token", b" \n\t".to_vec())]),
    ];
    for (name, stored) in cases {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let policy = Arc::new(WithTools(servers()));
        let vault = Arc::new(Vault { held: stored.to_vec(), asked: Mutex::default() });
        let test = Host { policy, vault: Some(vault), pooled: true, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        let end = output(&test, "r1").await;
        assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Door)), "{name}");
        assert_eq!(end.message.unwrap(), format!("the secret {name:?} is empty once trimmed of whitespace"));
        assert_eq!(journal(&test, "r1").await, ["setup", "check", "secret", "forget"], "no pool asked");
        assert_eq!((creates(&fake), held(&test).await), (0, (0, 0)));
    }
}

/// Scenario: A replay. A run whose journal holds its check with servers and its `secret` step gives its door the same
/// servers, the saved token and GitHub's credential.
#[tokio::test(start_paused = true)]
async fn a_replayed_run_gives_its_door_the_saved_servers() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let vault = Some(Vault::holding(&[("github-token", GITHUB_TOKEN)]));
    let test = Host { vault, ..Host::new(&store) }.build(&fake).await;
    let spec = claude_code(json!({}));
    let mut resolved = serde_json::to_value(catalog().resolve(&spec, &author()).unwrap()).unwrap();
    resolved["tools"] = servers();
    let container = "0123456789abcdef0123456789abcdef";
    let journal = [
        ("setup", json!({"container": container, "door": true})),
        ("check", json!({"kind": "resolved", "resolved": resolved})),
        ("secret", json!({"token": "the-saved-token"})),
    ];
    create_with(&test, "r1", spec, &journal).await;
    let files = fake.secret_files(&format!("{PREFIX}door-{container}"));
    let door_json: Value = serde_json::from_slice(&files[0].contents).unwrap();
    assert_eq!((door_json["token"].clone(), door_json["mcp"].clone()), (json!("the-saved-token"), door_servers()));
    assert_eq!(files[2].contents, b"ghp-the-github-token");
}

/// Scenario: The run file names the door. A `claudeCode` run's agent gets the door's URL and the token its `secret`
/// step saved in `/in/run.json`, and no part of the real key in its request, its environment or any of its files.
#[tokio::test(start_paused = true)]
async fn the_agents_run_file_names_the_door_and_the_token_not_the_key() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({"inputs": {"notes.md": "Notes."}}))).await;
    let token = token(&test, "r1").await;
    assert_eq!(run_file(&fake).door, Some(DoorAccess::new("http://door:8080", token.as_str())));
    let agent: ContainerState<ContainerRequest> = test.state(&container(&test, "r1").await).await;
    assert_eq!(agent.request.door_token, Some(token));
    let agent_json = test.state_json(&container(&test, "r1").await).await.unwrap();
    assert!(!agent_json.to_string().contains(KEY), "no key in the agent's request");
    let spec = created(&fake, &name(&test, "r1").await);
    assert!(spec.env.values().all(|value| !value.contains(KEY)), "nor in its environment: {:?}", spec.env);
    let copied: Vec<CopyFile> = fake
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::CopyIn { files, .. } => Some(files),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(copied.len() >= 2, "{copied:?}");
    assert!(copied.iter().all(|file| !String::from_utf8_lossy(&file.contents).contains(KEY)), "nor in its files");
}

/// Scenario: A request saved before the upgrade. An agent's request saved without a door token, of a `claudeCode`
/// run, writes a run file that names no door.
#[tokio::test(start_paused = true)]
async fn a_request_saved_without_a_door_token_writes_no_door() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let saved = claude_code(json!({}));
    let resolved = catalog().resolve(&saved, &author()).unwrap();
    let mut request = ContainerRequest::new(saved, resolved);
    request.door_token = Some("dropped".into());
    let mut request = serde_json::to_value(request).unwrap();
    assert_eq!(request.as_object_mut().unwrap().remove("doorToken"), Some(json!("dropped")));
    let request: ContainerRequest = serde_json::from_value(request).unwrap();
    assert_eq!(request.door_token, None);

    let job = Container::<Job>::named("old");
    test.create(&job, &ContainerState::new(request)).await;
    let to = ActorAddress::parse("nobody.home/x").unwrap();
    test.send(&job, ContainerMsg::Start { to, message_type: "Ended".into(), progress_type: None }).await;
    test.run_until_idle().await;
    let file = run_file(&fake);
    assert!(matches!(file.harness, HarnessSpec::ClaudeCode { .. }), "{file:?}");
    assert_eq!(file.door, None);
}

/// Creates the run `key` of `spec` whose journal holds the steps `journal`, and runs it until it waits.
async fn create_with(test: &TestActors, key: &str, spec: RunSpec, journal: &[(&str, Value)]) {
    let mut initial = FlowRun::<Run>::initial(RunRequest::new(spec, author()));
    for (id, result) in journal {
        initial.journal.push(serde_json::from_value(json!({"kind": "step", "id": id, "result": result})).unwrap());
    }
    test.create(&run(key), &initial).await;
    test.send(&run(key), FlowMsg::Continue).await;
    test.run_until_idle().await;
}

/// Scenario: A run set up before the upgrade, which has no door whatever its check holds; and a run whose saved check
/// has no LLM section, which has none either.
#[tokio::test(start_paused = true)]
async fn a_run_set_up_before_the_upgrade_or_checked_without_a_section_has_no_door() {
    let spec = claude_code(json!({}));
    let with_llm = catalog().resolve(&spec, &author()).unwrap();
    let without_llm = catalog_without_llm().resolve(&spec, &author()).unwrap();
    let container = "0123456789abcdef0123456789abcdef";
    let cases =
        [(json!({"container": container}), with_llm), (json!({"container": container, "door": true}), without_llm)];
    for (setup, resolved) in cases {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host::new(&store).build(&fake).await;
        let check = json!({"kind": "resolved", "resolved": resolved});
        create_with(&test, "r1", spec.clone(), &[("setup", setup), ("check", check)]).await;
        assert_eq!(creates(&fake), 1, "the agent alone");
        finish(&test, &fake, &format!("{PREFIX}{container}"), 0, &[end_file("completed", 0), summary()]).await;
        assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);
        assert_eq!(journal(&test, "r1").await, ["setup", "check", "start", "end", "read", "remove"]);
    }
}

/// Scenario: A command run. Under the catalog, and under a host's policy that answers a section for it, a command run
/// has no door.
#[tokio::test(start_paused = true)]
async fn a_command_run_has_no_door() {
    let policies: [Arc<dyn RunPolicy>; 2] = [catalog(), Arc::new(WithLlm(Some(resolved_llm("claude-opus-5-5", 500))))];
    for policy in policies {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host { policy, ..Host::new(&store) }.build(&fake).await;
        start(&test, "r1", spec(json!({}))).await;
        let name = name(&test, "r1").await;
        assert_eq!(creates(&fake), 1, "the agent alone");
        assert_eq!(run_file(&fake).door, None);
        finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
        assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);
        assert_eq!(journal(&test, "r1").await, ["setup", "check", "start", "end", "read", "remove"]);
    }
}

/// Scenario: A cancel before the agent. The run is cancelled once its journal holds the door and before its start:
/// the cleanup stops the door, waits for its end, removes it and gives the pools back.
#[tokio::test(start_paused = true)]
async fn a_cancel_before_the_agent_stops_and_removes_the_door() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    run_until(&test, "r1", claude_code(json!({})), "door").await;
    assert!(record(&store, &name(&test, "r1").await).await.is_some(), "written by the check");
    // The armed continuation would start the agent: cancel it, so the run's Cancel comes first.
    let armed = state(&test, "r1").await.armed.unwrap();
    test.system().cancel(&armed).await.unwrap();
    test.send(&run("r1"), FlowMsg::Cancel).await;
    test.advance_time_by(secs(30)).await;

    let cancelled = state(&test, "r1").await;
    assert_eq!((cancelled.status, cancelled.output), (FlowStatus::Cancelled, None));
    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    assert!(stopped(&fake, &door_name).is_some(), "the door is stopped");
    assert_eq!(fake.inspect(&door_name).await.unwrap(), ContainerStatus::Missing, "and removed");
    assert!(!fake.calls().iter().any(|call| matches!(call, Call::Create(spec) if spec.name == name)), "no agent");
    assert!(!test.exists(&container(&test, "r1").await).await);
    assert_eq!(held(&test).await, (0, 0));
    // Scenario: Cancelled between its door and its container.
    assert_eq!(record(&store, &name).await, None, "the record is removed");
    assert_eq!(cleanup_journal(&test, "r1").await.last().map(String::as_str), Some("forget"), "last");
    assert_eq!(cleanup_result(&test, "r1", "forget").await, json!({"removed": true}));
}

/// A main journal as 0.37.0 left it, waiting for its permit, replays through to `forget` once the pool answers
/// otherwise than `granted`: the step comes after every entry such a journal holds (ADR 0100).
#[tokio::test(start_paused = true)]
async fn a_main_journal_of_0_37_waiting_for_its_permit_replays_to_forget() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    hold_permits(&test).await;
    start(&test, "r1", spec(json!({}))).await;
    assert_eq!(journal(&test, "r1").await, ["setup", "check", "permit", "permit:wait"], "what 0.37.0 saved too");
    let waiting: PermitsState = test.state(&permits()).await;
    test.send(&permits(), PermitsMsg::Cancel { request: waiting.waiting[0].request.clone() }).await;
    test.run_until_idle().await;

    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason, end.outputs), (RunOutcome::NotStarted, Some(EndReason::Pool), None));
    assert!(end.message.unwrap().contains("answered cancelled"));
    assert_eq!(journal(&test, "r1").await, ["setup", "check", "permit", "permit:wait", "forget"]);
    assert_eq!(record(&store, &name(&test, "r1").await).await, None);
}

/// A cleanup journal as 0.37.0 left it, parked at `permit:wait` with the pool's mailbox paused, or at `doorEnd` with
/// the door's, replays through to `forget` once the answer comes.
#[tokio::test(start_paused = true)]
async fn a_cleanup_journal_of_0_37_parked_at_a_wait_replays_to_forget() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    hold_permits(&test).await;
    start(&test, "r1", spec(json!({}))).await;
    let pool = permits().address().unwrap();
    test.system().pause_mailbox(&pool).await.unwrap();
    test.send(&run("r1"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(cleanup_journal(&test, "r1").await, ["permit:cancel", "permit:wait"], "parked");
    test.system().resume_mailbox(&pool).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Cancelled);
    assert_eq!(cleanup_journal(&test, "r1").await, ["permit:cancel", "permit:wait", "forget"]);
    assert_eq!(record(&store, &name(&test, "r1").await).await, None);

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    test.create(&run("r1"), &FlowRun::<Run>::initial(RunRequest::new(claude_code(json!({})), author()))).await;
    test.send(&run("r1"), FlowMsg::Continue).await;
    while journal(&test, "r1").await.last().map(String::as_str) != Some("door") {
        assert!(test.system().run_due_turns(1).await.unwrap() > 0, "{:?}", journal(&test, "r1").await);
    }
    let armed = state(&test, "r1").await.armed.unwrap();
    test.system().cancel(&armed).await.unwrap();
    let door = door(&test, "r1").await.address().unwrap();
    test.run_until_idle().await;
    test.system().pause_mailbox(&door).await.unwrap();
    test.send(&run("r1"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(cleanup_journal(&test, "r1").await, ["doorStop", "doorEnd"], "parked");
    test.system().resume_mailbox(&door).await.unwrap();
    test.advance_time_by(secs(30)).await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Cancelled);
    assert_eq!(cleanup_journal(&test, "r1").await.last().map(String::as_str), Some("forget"));
    assert_eq!(record(&store, &name(&test, "r1").await).await, None);
}

/// Scenario: The door after the agent, on cancel. A run cancelled while both run stops both, waits for both ends,
/// and removes both.
#[tokio::test(start_paused = true)]
async fn a_cancelled_run_stops_and_removes_its_door_too() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    test.send(&run("r1"), FlowMsg::Cancel).await;
    test.advance_time_by(secs(30)).await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Cancelled);
    for name in [name(&test, "r1").await, door_name(&test, "r1").await] {
        assert!(stopped(&fake, &name).is_some(), "{name} stopped");
        assert_eq!(fake.inspect(&name).await.unwrap(), ContainerStatus::Missing, "{name} removed");
    }
    assert_eq!(held(&test).await, (0, 0));
}

/// Scenarios: The door after the agent, on `noEnd`; and No end in time. The agent's end never comes: the run stops the
/// door, waits for its end, removes both and answers `noEnd`, also when the door ended by itself, naming the door's key.
#[tokio::test(start_paused = true)]
async fn a_run_without_its_agents_end_stops_and_removes_its_door() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({"limits": {"time": "PT10M"}}))).await;
    let door_name = door_name(&test, "r1").await;
    test.system().pause_mailbox(&container(&test, "r1").await.address().unwrap()).await.unwrap();
    fake.exit_with(&door_name, ContainerStatus::Exited { code: 2 });
    test.advance_time_by(secs(101 * 60)).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::Failed, Some(EndReason::NoEnd)), "its own reason");
    assert_eq!(end.door_outputs.as_deref(), Some(door_name.as_str()), "No end in time: the door's key");
    assert!(end.counts_incomplete, "the door left no counts");
    let ids = journal(&test, "r1").await;
    assert_eq!(&ids[ids.len() - 6..], ["end", "doorStop", "doorEnd", "doorRead", "remove", "doorRemove"]);
    assert!(pending_types(&test, "r1").await.contains(&"Remove".to_owned()));
    assert_eq!(fake.inspect(&door_name).await.unwrap(), ContainerStatus::Missing, "the door is removed");
}

/// Scenario: A door that does not end. Its end does not come within 2 minutes of its `Stop`: the run removes both
/// containers and answers.
#[tokio::test(start_paused = true)]
async fn a_door_that_does_not_end_is_removed_and_the_run_answers() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let (name, door) = (name(&test, "r1").await, door(&test, "r1").await);
    test.system().pause_mailbox(&door.address().unwrap()).await.unwrap();
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Running, "waiting for the door's end");
    test.advance_time_by(secs(80)).await;
    assert_eq!(state(&test, "r1").await.status, FlowStatus::Running, "for 2 minutes");
    test.advance_time_by(secs(30)).await;
    assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);
    let pending: Vec<String> = test.pending(&door).await.into_iter().map(|m| m.message_type).collect();
    assert!(pending.contains(&"Stop".to_owned()) && pending.contains(&"Remove".to_owned()), "{pending:?}");
    assert_eq!(fake.inspect(&name).await.unwrap(), ContainerStatus::Missing);
}

/// Scenario: A door that lost its node before it got its files. It is made again with them, the agent goes on, and the
/// run completes.
#[tokio::test(start_paused = true)]
async fn a_door_without_its_files_is_made_again_and_the_run_completes() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    let files = fake.secret_files(&door_name);
    fake.exit_with(&door_name, ContainerStatus::Failed { code: Some(1), reason: SECRET_FILES_LOST.into() });
    test.advance_time_by(secs(10)).await;
    assert_eq!(fake.inspect(&door_name).await.unwrap(), ContainerStatus::Running);
    assert_eq!(fake.secret_files(&door_name), files, "the same config, token and key");
    assert_eq!(fake.inspect(&name).await.unwrap(), ContainerStatus::Running, "the agent waits for its door");
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
    assert_eq!(output(&test, "r1").await.outcome, RunOutcome::Completed);
    assert_eq!(creates(&fake), 3, "the agent once, the door twice");
}

/// Scenario: A door that ends by itself. The door exits 2 before the agent, which then fails: the run fails with the
/// door's end and the agent's results; an agent that completes keeps its `completed`.
#[tokio::test(start_paused = true)]
async fn a_door_that_ends_by_itself_fails_a_run_that_did_not_complete() {
    for (code, end_json, outcome) in
        [(3, end_file("programFailed", 3), RunOutcome::Failed), (0, end_file("completed", 0), RunOutcome::Completed)]
    {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host::new(&store).build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
        fake.set_logs(&door_name, "cicada-sandbox door: bad door.json");
        fake.exit_with(&door_name, ContainerStatus::Exited { code: 2 });
        test.advance_time_by(secs(10)).await;
        finish(&test, &fake, &name, code, &[end_json, summary()]).await;
        let end = output(&test, "r1").await;
        assert_eq!(end.outcome, outcome);
        if outcome == RunOutcome::Completed {
            assert_eq!((end.reason, end.code), (None, None), "{end:?}");
            continue;
        }
        assert_eq!((end.reason, end.code, end.kind), (Some(EndReason::Door), Some(2), None));
        assert_eq!(end.message.as_deref(), Some("the run's door ended by itself: exited with code 2"));
        assert_eq!(end.log_tail.as_deref(), Some("cicada-sandbox door: bad door.json\n"));
        assert_eq!(
            (end.outputs.as_deref(), end.session.as_deref(), end.last_seq),
            (Some(name.as_str()), Some("s-1"), Some(12))
        );
        assert_eq!(end.usage.unwrap().output_tokens, 20, "the agent's");
    }
}

/// Scenario: A door that ends by itself, on a run that asks for changes. The run fails with the door's end and keeps
/// the agent's changes, its patch written.
#[tokio::test(start_paused = true)]
async fn a_run_failed_by_its_door_keeps_the_agents_changes() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let changes = json!({"mounts": ["mirror"], "checkout": {"mount": "mirror", "commit": "4f2a9c1"}, "changes": true});
    start(&test, "r1", claude_code(changes)).await;
    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    fake.exit_with(&door_name, ContainerStatus::Exited { code: 2 });
    test.advance_time_by(secs(10)).await;
    let (path, mut end_json) = end_file("programFailed", 3);
    end_json["changes"] = json!({"base": "4f2a9c1e00", "patch": "written"});
    let patch = ("/out/changes/changes.patch", Value::String("diff --git a/a.txt b/a.txt\n".into()));
    finish(&test, &fake, &name, 3, &[(path, end_json), summary(), patch]).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::Failed, Some(EndReason::Door)), "{end:?}");
    let changes = end.changes.expect("the agent's changes");
    assert_eq!((changes.base.as_str(), changes.patch), ("4f2a9c1e00", PatchState::Written));
    assert!(store.read_file(&name, "/out/changes/changes.patch").await.unwrap().is_some());
}

/// Scenario: The door's own prefix. An `OrphanWatch` of the agent type does not report a living run's door, which it
/// would as `door-<id>` under the agent's prefix.
#[tokio::test(start_paused = true)]
async fn an_orphan_watch_of_the_agents_does_not_report_a_door() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({"limits": {"time": "PT1H"}}))).await;
    assert_eq!(fake.inspect(&door_name(&test, "r1").await).await.unwrap(), ContainerStatus::Running);
    let orphans = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&orphans);
    let report = move |name: &str| seen.lock().unwrap().push(name.to_owned());
    let watch = OrphanWatch::<Job>::new(Arc::new(fake.clone()), PREFIX, OrphanSettings::new(), report).unwrap();
    watch.run(test.system().clone(), tokio::time::sleep(secs(11 * 60))).await;
    assert!(orphans.lock().unwrap().is_empty(), "{:?}", orphans.lock().unwrap());
    let listed = fake.list(&Label::new(PREFIX_LABEL, PREFIX)).await.unwrap();
    assert_eq!(listed.len(), 1, "the agent alone: {listed:?}");
}

/// The door's last `usage.json`: two requests sent, a refused path and a wrong token, one model; past its budget or
/// not.
fn usage_file(budget_exceeded: bool) -> Value {
    json!({"format": 1, "requests": {"/v1/messages": 2}, "refusals": {"path": 1, "token": 1},
        "models": {"claude-opus-5-5": {"inputTokens": 10, "outputTokens": 20, "cacheWrite5mTokens": 1,
            "cacheWrite1hTokens": 2, "cacheReadTokens": 3, "serverToolRequests": 0, "costNanoUsd": 360_000}},
        "costNanoUsd": 360_000, "budgetExceeded": budget_exceeded, "complete": true})
}

/// The end's `llm` of `usage_file(budget_exceeded)`: the file without its format and its `complete`.
fn llm_of(budget_exceeded: bool) -> Value {
    let mut llm = usage_file(budget_exceeded);
    llm.as_object_mut().unwrap().remove("format");
    llm.as_object_mut().unwrap().remove("complete");
    llm
}

/// Gives the door of the run `key` the file `/out/usage.json` with `contents`.
async fn door_writes(test: &TestActors, fake: &FakeRuntime, key: &str, contents: impl Into<Vec<u8>>) {
    fake.put_file(&door_name(test, key).await, CopyFile::new("/out/usage.json", contents.into()));
}

/// The saved result of the run `key`'s `doorRead` step.
async fn door_read(test: &TestActors, key: &str) -> Value {
    state(test, key).await.result("doorRead").unwrap().unwrap()
}

/// Scenarios: The door's usage in the end; and A run with a door. The door's `/out` is kept in the output store under
/// its name, which the run's end names beside its own outputs, and the end holds what its `usage.json` says.
#[tokio::test(start_paused = true)]
async fn the_ends_llm_is_what_the_door_counted() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    door_writes(&test, &fake, "r1", usage_file(false).to_string()).await;
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Completed);
    assert_eq!(serde_json::to_value(end.llm.as_ref().unwrap()).unwrap(), llm_of(false));
    let llm = end.llm.unwrap();
    assert_eq!((llm.models["claude-opus-5-5"].output_tokens, llm.refusals["path"]), (20, 1));
    assert_eq!(door_read(&test, "r1").await["kind"], "read");
    assert!(store.read_file(&door_name, "/out/usage.json").await.unwrap().is_some(), "kept under the door's name");
    assert_eq!(serde_json::to_value(end.usage.unwrap()).unwrap()["outputTokens"], 20, "Claude Code's own stays");
    assert_eq!((end.outputs, end.door_outputs), (Some(name), Some(door_name)), "A run with a door: both keys");
}

/// Whether the saved end of the run `key` has `countsIncomplete`, and with what.
async fn counts_incomplete(test: &TestActors, key: &str) -> Option<Value> {
    serde_json::to_value(output(test, key).await).unwrap().get("countsIncomplete").cloned()
}

/// Scenarios: An ordinary end, and A run without a door. The door wrote its last counts, or there was none to count:
/// the end does not have the field.
#[tokio::test(start_paused = true)]
async fn an_ordinary_end_does_not_say_that_its_counts_are_incomplete() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    door_writes(&test, &fake, "r1", usage_file(false).to_string()).await;
    let claude = name(&test, "r1").await;
    finish(&test, &fake, &claude, 0, &[end_file("completed", 0), summary()]).await;
    assert_eq!(counts_incomplete(&test, "r1").await, None);

    start(&test, "r2", spec(json!({}))).await;
    let command = name(&test, "r2").await;
    finish(&test, &fake, &command, 0, &[end_file("completed", 0), summary()]).await;
    assert_eq!(counts_incomplete(&test, "r2").await, None);
}

/// Scenario: A door that is killed. It left what it had counted before, which is not its last: the end has these counts
/// and says that they are incomplete, for an agent that completed and for one that failed without its door.
#[tokio::test(start_paused = true)]
async fn a_killed_doors_counts_are_marked_incomplete() {
    let mut before = usage_file(false);
    before.as_object_mut().unwrap().remove("complete");
    for code in [0, 3] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host::new(&store).build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        door_writes(&test, &fake, "r1", before.to_string()).await;
        fake.exit_with(&door_name(&test, "r1").await, ContainerStatus::Exited { code: 137 });
        let name = name(&test, "r1").await;
        let files =
            if code == 0 { vec![end_file("completed", 0), summary()] } else { vec![end_file("programFailed", 3)] };
        finish(&test, &fake, &name, code, &files).await;
        let end = output(&test, "r1").await;
        let expected =
            if code == 0 { (RunOutcome::Completed, None) } else { (RunOutcome::Failed, Some(EndReason::Door)) };
        assert_eq!((end.outcome, end.reason), expected);
        assert_eq!(serde_json::to_value(end.llm.unwrap()).unwrap(), llm_of(false), "what it had counted");
        assert_eq!(counts_incomplete(&test, "r1").await, Some(json!(true)));
    }
}

/// Scenario: Not started before the door. A Claude Code run whose permit pool refuses ends before it asks for its
/// door, so its end names no door's outputs.
#[tokio::test(start_paused = true)]
async fn a_run_refused_by_its_pool_names_no_doors_outputs() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { pooled: true, ..Host::new(&store) }.build(&fake).await;
    pause_permits(&test).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Pool)), "{end:?}");
    assert_eq!((end.outputs, end.door_outputs), (None, None));
    assert_eq!(creates(&fake), 0);
}

/// Scenario: A container that was not made. A Claude Code run whose containers the runtime does not create ends
/// `notStarted` (`container`) after it asked for its door, naming both keys.
#[tokio::test(start_paused = true)]
async fn a_run_whose_container_was_not_made_names_its_doors_outputs() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    fake.fail_always(Method::Create, ErrorKind::ImageNotFound);
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::Container)), "{end:?}");
    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    assert_eq!((end.outputs, end.door_outputs), (Some(name), Some(door_name)));
    assert!(!end.counts_incomplete, "the agent never ran, so there is nothing to count");
    assert!(journal(&test, "r1").await.contains(&"door".to_owned()));
}

/// Scenario: The end reports egress. A door that opened a tunnel and refused two names gives the end its `egress`, and
/// its refusals by rule stay in `llm`; a usage without `egress` gives none.
#[tokio::test(start_paused = true)]
async fn the_ends_egress_is_what_the_doors_proxy_did() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({"egress": "web"}))).await;
    let mut usage = usage_file(false);
    usage["refusals"] = json!({"egressHost": 1, "egressPrivate": 2});
    usage["egress"] = json!({"tunnels": 1, "refusedHosts": {"elsewhere.example.com": 1, "src.example.com": 2}});
    door_writes(&test, &fake, "r1", usage.to_string()).await;
    finish(&test, &fake, &name(&test, "r1").await, 0, &[end_file("completed", 0), summary()]).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Completed);
    let egress = serde_json::to_value(end.egress.unwrap()).unwrap();
    assert_eq!(egress, json!({"tunnels": 1, "refusedHosts": {"elsewhere.example.com": 1, "src.example.com": 2}}));
    let llm = end.llm.unwrap();
    assert_eq!((llm.refusals["egressHost"], llm.refusals["egressPrivate"]), (1, 2));
    assert_eq!(door_read(&test, "r1").await["egress"]["tunnels"], 1, "saved with the step");

    start(&test, "r2", claude_code(json!({}))).await;
    door_writes(&test, &fake, "r2", usage_file(false).to_string()).await;
    finish(&test, &fake, &name(&test, "r2").await, 0, &[end_file("completed", 0), summary()]).await;
    let end = output(&test, "r2").await;
    assert!(end.llm.is_some() && end.egress.is_none(), "{end:?}");
    assert!(!serde_json::to_value(&end).unwrap().as_object().unwrap().contains_key("egress"), "left out when none");
}

/// Scenarios: A command run's door, A command run with a profile, and A command run's file names the door. A `command`
/// run with a profile starts its door before its agent with the profile's hosts and no LLM part, reading no key
/// secret (here the store holds none); its agent's run file names the door and the token; its end has `egress`, the
/// door's outputs and an `llm` without requests.
#[tokio::test(start_paused = true)]
async fn a_command_run_with_a_profile_gets_a_door_without_the_llm() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host { secrets: Some(Keys::Empty), ..Host::new(&store) }.build(&fake).await;
    start(&test, "r1", spec(json!({"egress": "web"}))).await;
    assert_eq!(journal(&test, "r1").await, ["setup", "check", "secret", "door", "start", "end"]);
    let (name, door_name) = (name(&test, "r1").await, door_name(&test, "r1").await);
    let token = token(&test, "r1").await;
    let secret: Value = state(&test, "r1").await.result("secret").unwrap().unwrap();
    assert_eq!(secret, json!({"token": token}), "the token only");

    let spec = created(&fake, &door_name);
    assert_eq!(spec.image, "registry.example.com/agents/door:1", "the section's image");
    let mut on_run = NetworkAttachment::new(format!("{name}-net"));
    on_run.aliases.push("door".into());
    assert_eq!(spec.network, Networking::Attach(vec![on_run, NetworkAttachment::new("agents-egress")]));
    let files = fake.secret_files(&door_name);
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["/in/door.json"], "no key");
    let door_json: Value = serde_json::from_slice(&files[0].contents).unwrap();
    assert_eq!(door_json, json!({"format": 1, "token": token, "egress": web_hosts()}), "no LLM part");
    let state: ContainerState<DoorRequest> = test.state(&door(&test, "r1").await).await;
    assert!(state.request.without_llm);
    assert_eq!(run_file(&fake).door, Some(DoorAccess::new("http://door:8080", &token)));
    assert!(!states_json(&test, "r1").await.contains(KEY));

    let usage = json!({"format": 1, "requests": {}, "refusals": {"egressHost": 1}, "models": {}, "costNanoUsd": 0,
        "budgetExceeded": false, "egress": {"tunnels": 2, "refusedHosts": {"elsewhere.example.com": 1}}});
    door_writes(&test, &fake, "r1", usage.to_string()).await;
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Completed);
    let egress = serde_json::to_value(end.egress.unwrap()).unwrap();
    assert_eq!(egress, json!({"tunnels": 2, "refusedHosts": {"elsewhere.example.com": 1}}));
    let llm = end.llm.unwrap();
    assert!(llm.requests.is_empty() && llm.models.is_empty(), "{llm:?}");
    assert_eq!((llm.refusals["egressHost"], llm.cost_nano_usd, llm.budget_exceeded), (1, 0, false));
    assert_eq!((end.outputs, end.door_outputs), (Some(name), Some(door_name)));
    assert!(test.failures().await.is_empty());
}

/// Scenario: A door's request saved by an older node, without `withoutLlm`, reads as a door with the LLM part; a request
/// with the LLM part writes no such field.
#[test]
fn a_door_request_without_the_field_has_the_llm_part() {
    let llm = catalog().resolve(&claude_code(json!({})), &author()).unwrap().llm.unwrap();
    let request = DoorRequest::new(RunNetwork::new("agent-1-net", "test.agent-run/r1"), "token", llm, secs(60));
    let written = serde_json::to_value(&request).unwrap();
    assert_eq!(written.get("withoutLlm"), None, "{written}");
    let read: DoorRequest = serde_json::from_value(written).unwrap();
    assert!(!read.without_llm);
    assert_eq!(read, request);
}

/// Scenario: The end reports the calls. A door that counted two calls of `github/create_issue`, one an error, gives
/// the end its `mcp`, and its refusal by rule stays in `llm`; a usage without `mcp` gives none.
#[tokio::test(start_paused = true)]
async fn the_ends_mcp_is_what_the_door_called() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let mut usage = usage_file(false);
    usage["refusals"] = json!({"mcpTool": 1});
    usage["mcp"] = json!({"github/create_issue": {"calls": 2, "errors": 1}});
    door_writes(&test, &fake, "r1", usage.to_string()).await;
    finish(&test, &fake, &name(&test, "r1").await, 0, &[end_file("completed", 0), summary()]).await;
    let end = output(&test, "r1").await;
    assert_eq!(end.outcome, RunOutcome::Completed);
    let mcp = serde_json::to_value(end.mcp.unwrap()).unwrap();
    assert_eq!(mcp, json!({"tools": {"github/create_issue": {"calls": 2, "errors": 1}}}));
    assert_eq!(end.llm.unwrap().refusals["mcpTool"], 1);
    assert_eq!(door_read(&test, "r1").await["mcp"]["tools"]["github/create_issue"]["calls"], 2, "saved with the step");

    start(&test, "r2", claude_code(json!({}))).await;
    door_writes(&test, &fake, "r2", usage_file(false).to_string()).await;
    finish(&test, &fake, &name(&test, "r2").await, 0, &[end_file("completed", 0), summary()]).await;
    let end = output(&test, "r2").await;
    assert!(end.llm.is_some() && end.mcp.is_none(), "{end:?}");
    assert!(!serde_json::to_value(&end).unwrap().as_object().unwrap().contains_key("mcp"), "left out when none");
}

/// Scenario: No usage file. A missing, too large, bad or other-format `usage.json` leaves the end as it would be,
/// without `llm`, and the step saves why.
#[tokio::test(start_paused = true)]
async fn no_readable_usage_file_leaves_the_end_without_llm() {
    let mut other = usage_file(true);
    other["format"] = json!(2);
    let cases: [(Option<Vec<u8>>, &str); 4] = [
        (None, "/out/usage.json is missing from the door's outputs"),
        (Some(vec![b' '; 1024 * 1024 + 1]), "/out/usage.json is 1048577 bytes, over 1048576"),
        (Some(b"{".to_vec()), "/out/usage.json is not a door's usage"),
        (Some(other.to_string().into_bytes()), "/out/usage.json has the format 2, not 1"),
    ];
    for (contents, why) in cases {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host::new(&store).build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        if let Some(contents) = contents {
            door_writes(&test, &fake, "r1", contents).await;
        }
        let name = name(&test, "r1").await;
        finish(&test, &fake, &name, 3, &[end_file("programFailed", 3)]).await;
        let end = output(&test, "r1").await;
        assert_eq!((end.outcome, end.reason, end.llm), (RunOutcome::Failed, Some(EndReason::ProgramFailed), None));
        assert!(end.counts_incomplete, "{why}");
        let read = door_read(&test, "r1").await;
        assert_eq!(read["kind"], "unread");
        assert!(read["why"].as_str().unwrap().starts_with(why), "{read} has {why}");
    }
}

/// A store error in `doorRead` is tried three times, a second apart: two failures still read the usage; three leave
/// the end without it.
#[tokio::test(start_paused = true)]
async fn a_store_error_in_the_usage_read_is_retried() {
    for (failures, read) in [(2, true), (3, false)] {
        let (fake, watched) = (FakeRuntime::new(), Watched::default());
        *watched.usage_failures.lock().unwrap() = failures;
        let host = Host { store: Arc::new(watched.clone()), ..Host::new(&MemoryOutputStore::new()) };
        let test = host.build(&fake).await;
        start(&test, "r1", claude_code(json!({}))).await;
        door_writes(&test, &fake, "r1", usage_file(false).to_string()).await;
        let name = name(&test, "r1").await;
        finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
        let end = output(&test, "r1").await;
        assert_eq!((end.outcome, end.llm.is_some()), (RunOutcome::Completed, read), "{failures} failures");
        assert_eq!(end.counts_incomplete, !read, "{failures} failures");
        let reads = watched.read().iter().filter(|path| *path == "/out/usage.json").count();
        assert_eq!(reads, 3, "{failures} failures");
        if !read {
            assert!(door_read(&test, "r1").await["why"].as_str().unwrap().contains("the store is down"));
        }
    }
}

/// Scenario: A run set up before the usage. Its `setup` has a door and no `usage`: it reads no usage, as it started.
#[tokio::test(start_paused = true)]
async fn a_run_set_up_before_the_usage_does_not_read_it() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let spec = claude_code(json!({}));
    let resolved = catalog().resolve(&spec, &author()).unwrap();
    let container = "0123456789abcdef0123456789abcdef";
    let journal_entries = [
        ("setup", json!({"container": container, "door": true})),
        ("check", json!({"kind": "resolved", "resolved": resolved})),
        ("secret", json!({"token": "the-saved-token"})),
    ];
    create_with(&test, "r1", spec, &journal_entries).await;
    door_writes(&test, &fake, "r1", usage_file(true).to_string()).await;
    finish(&test, &fake, &format!("{PREFIX}{container}"), 3, &[end_file("programFailed", 3)]).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason, end.llm), (RunOutcome::Failed, Some(EndReason::ProgramFailed), None));
    assert!(end.counts_incomplete);
    assert!(!journal(&test, "r1").await.contains(&"doorRead".to_owned()));
}

/// Scenario: A spent budget. The agent fails after its door refused for the budget: the run ends `budgetExceeded` with
/// no reason, the agent's code, log tail, outputs and changes, and the door's usage; and so does an agent that gives
/// no valid result.
#[tokio::test(start_paused = true)]
async fn a_spent_budget_ends_budget_exceeded() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    let changes = json!({"mounts": ["mirror"], "checkout": {"mount": "mirror", "commit": "4f2a9c1"}, "changes": true});
    start(&test, "r1", claude_code(changes)).await;
    let agent = name(&test, "r1").await;
    door_writes(&test, &fake, "r1", usage_file(true).to_string()).await;
    let (path, mut end_json) = end_file("programFailed", 3);
    end_json["changes"] = json!({"base": "4f2a9c1e00", "patch": "written"});
    let patch = ("/out/changes/changes.patch", Value::String("diff --git a/a.txt b/a.txt\n".into()));
    finish(&test, &fake, &agent, 3, &[(path, end_json), patch]).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason, end.code), (RunOutcome::BudgetExceeded, None, Some(3)), "{end:?}");
    assert_eq!((end.log_tail.as_deref(), end.outputs.as_deref()), (Some("the last line\n"), Some(agent.as_str())));
    assert_eq!((end.session.as_deref(), end.last_seq), (Some("s-1"), Some(12)));
    assert_eq!(end.changes.unwrap().patch, PatchState::Written);
    assert_eq!(serde_json::to_value(end.llm.unwrap()).unwrap(), llm_of(true));

    start(&test, "r2", claude_code(json!({}))).await;
    let agent = name(&test, "r2").await;
    door_writes(&test, &fake, "r2", usage_file(true).to_string()).await;
    finish(&test, &fake, &agent, 0, &[end_file("completed", 0)]).await;
    let end = output(&test, "r2").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::BudgetExceeded, None), "no result.json: {end:?}");
    assert_eq!(end.message.as_deref(), Some("/out/result.json is missing from the outputs"));
}

/// Scenario: A completed run past its budget. It stays `completed` with its result, and its usage says so.
#[tokio::test(start_paused = true)]
async fn a_completed_run_past_its_budget_stays_completed() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let name = name(&test, "r1").await;
    door_writes(&test, &fake, "r1", usage_file(true).to_string()).await;
    finish(&test, &fake, &name, 0, &[end_file("completed", 0), summary()]).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.result), (RunOutcome::Completed, Some(json!({"summary": "done"}))));
    assert!(end.llm.unwrap().budget_exceeded);
}

/// Scenario: Another failure past the budget. An agent out of memory, a door that ended by itself and an agent whose
/// end never comes keep their outcome and reason, with the usage that says `budgetExceeded`.
#[tokio::test(start_paused = true)]
async fn another_failure_past_the_budget_keeps_its_reason() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", claude_code(json!({}))).await;
    let agent = name(&test, "r1").await;
    door_writes(&test, &fake, "r1", usage_file(true).to_string()).await;
    let (path, end_json) = end_file("programFailed", 3);
    fake.put_file(&agent, CopyFile::new(path, end_json.to_string().into_bytes()));
    fake.exit_with(&agent, ContainerStatus::Failed { code: Some(137), reason: OUT_OF_MEMORY.into() });
    test.advance_time_by(secs(30)).await;
    let end = output(&test, "r1").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::Failed, Some(EndReason::Container)), "{end:?}");
    assert!(end.llm.unwrap().budget_exceeded);

    start(&test, "r2", claude_code(json!({}))).await;
    let (agent, door_name) = (name(&test, "r2").await, door_name(&test, "r2").await);
    door_writes(&test, &fake, "r2", usage_file(true).to_string()).await;
    fake.exit_with(&door_name, ContainerStatus::Exited { code: 2 });
    test.advance_time_by(secs(10)).await;
    finish(&test, &fake, &agent, 3, &[end_file("programFailed", 3)]).await;
    let end = output(&test, "r2").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::Failed, Some(EndReason::Door)), "{end:?}");
    assert!(end.llm.unwrap().budget_exceeded);

    start(&test, "r3", claude_code(json!({"limits": {"time": "PT10M"}}))).await;
    door_writes(&test, &fake, "r3", usage_file(true).to_string()).await;
    test.system().pause_mailbox(&container(&test, "r3").await.address().unwrap()).await.unwrap();
    test.advance_time_by(secs(101 * 60)).await;
    let end = output(&test, "r3").await;
    assert_eq!((end.outcome, end.reason), (RunOutcome::Failed, Some(EndReason::NoEnd)), "{end:?}");
    assert_eq!(serde_json::to_value(end.llm.unwrap()).unwrap(), llm_of(true));
}

/// A raised host version.
struct RaisedRuns;

impl Runs for RaisedRuns {
    const TYPE: &'static str = "test.agent-run";
    const CONTAINER_TYPE: &'static str = "test.agent-container";
    const VERSION: u32 = 2;
}

/// The contracts of the test host's run, container and door, with their versions: the host's plus `AGENTS_VERSION`.
#[test]
fn the_run_and_its_container_have_their_contracts() {
    let flow = contract_of::<FlowActor<Run>>().unwrap();
    let job = contract_of::<ContainerActor<Job>>().unwrap();
    let door = contract_of::<ContainerActor<Door>>().unwrap();
    assert_eq!(AGENTS_VERSION, 8);
    assert_eq!((flow.version(), job.version(), door.version()), (9, 9, 9));
    let raised = contract_of::<FlowActor<AgentRun<RaisedRuns>>>().unwrap();
    let raised_job = contract_of::<ContainerActor<AgentContainer<RaisedRuns>>>().unwrap();
    let raised_door = contract_of::<ContainerActor<DoorContainer<RaisedRuns>>>().unwrap();
    assert_eq!((raised.version(), raised_job.version(), raised_door.version()), (10, 10, 10));
    let contracts = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contracts");
    cicada_test::assert_contracts_match(contracts, &[flow, job, door]);
}

/// The path of a run's record in its outputs.
const RECORD: &str = "/cicada/run.json";

/// The fields of a spec with the stored input `name`, the file `path` of the outputs `outputs`.
fn stored_input(name: &str, outputs: &str, path: &str) -> Value {
    json!({"storedInputs": {name: {"outputs": outputs, "path": path}}})
}

/// `fields` with `more` added.
fn and(mut fields: Value, more: Value) -> Value {
    fields.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    fields
}

/// The record of the run whose outputs key is `outputs`, as stored.
async fn record(store: &dyn OutputStore, outputs: &str) -> Option<Value> {
    let file = store.read_file(outputs, RECORD).await.unwrap()?;
    Some(serde_json::from_slice(&file.contents).unwrap())
}

/// Puts the outputs `outputs` with the record `record` and the files `files` of `/out` into `store`.
async fn produce(store: &dyn OutputStore, outputs: &str, record: &[u8], files: &[(&str, &str)]) {
    store.put_file(outputs, &CopyFile::new(RECORD, record)).await.unwrap();
    for (path, contents) in files {
        store.put_file(outputs, &CopyFile::new(format!("/out/{path}"), *contents)).await.unwrap();
    }
}

/// The rule and message of the refusal of the run `key`, which made no container.
async fn refused_with(test: &TestActors, fake: &FakeRuntime, key: &str) -> (String, String) {
    let end = output(test, key).await;
    assert_eq!(end.outcome, RunOutcome::Refused, "{end:?}");
    assert_eq!(creates(fake), 0, "no container");
    let refusal = end.refusal.unwrap();
    (refusal.rule, refusal.message)
}

/// The files copied into the container `name`.
fn copied_in(fake: &FakeRuntime, name: &str) -> Vec<CopyFile> {
    let calls = fake.calls();
    let files = calls.iter().find_map(|call| match call {
        Call::CopyIn { name: into, files } if into == name => Some(files.clone()),
        _ => None,
    });
    files.unwrap_or_else(|| panic!("no copy into {name}: {calls:?}"))
}

/// Scenario: One run feeds the next. A run records itself once its check resolves; a second run that names its
/// `/out/result.json` gets it at `/in/prev.json`, with mode 0o644, copied by its container's actor.
#[tokio::test(start_paused = true)]
async fn one_run_feeds_the_next() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "r1", spec(json!({}))).await;
    let first = name(&test, "r1").await;
    assert_eq!(record(&store, &first).await, Some(json!({"format": 1, "marks": {}})));
    let result = ("/out/result.json", json!({"summary": "done"}));
    finish(&test, &fake, &first, 0, &[end_file("completed", 0), result]).await;
    assert_eq!(output(&test, "r1").await.outputs.as_deref(), Some(first.as_str()));
    let bytes = store.read_file(&first, "/out/result.json").await.unwrap().unwrap().contents;

    start(&test, "r2", spec(stored_input("prev.json", &first, "result.json"))).await;
    let second = name(&test, "r2").await;
    let files = copied_in(&fake, &second);
    let prev = files.iter().find(|file| file.path == "/in/prev.json").expect("the stored input");
    assert_eq!((&prev.contents, prev.mode), (&bytes, 0o644));
    let state: ContainerState<ContainerRequest> = test.state(&container(&test, "r2").await).await;
    let copy = StoredCopy::new(&first, "/out/result.json", "/in/prev.json", bytes.len() as u64);
    assert_eq!(state.request.stored, [copy]);
    assert_eq!(checked(&test, "r2").await["stored"][0]["to"], "/in/prev.json", "saved with the check");
}

/// Scenario: Not an agent run's outputs: a key without the runs' prefix, or one without the run's record.
#[tokio::test(start_paused = true)]
async fn a_key_without_the_prefix_or_a_record_is_refused() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    store.put_file("other-1", &CopyFile::new("/out/a", "x")).await.unwrap();
    store.put_file("agent-x", &CopyFile::new("/out/a", "x")).await.unwrap();
    let cases = [("other-1", r#"not an agent run's: no runs' prefix "agent-""#), ("agent-x", "no /cicada/run.json")];
    for (n, (outputs, why)) in cases.into_iter().enumerate() {
        let key = format!("r{n}");
        start(&test, &key, spec(stored_input("a", outputs, "a"))).await;
        let (rule, message) = refused_with(&test, &fake, &key).await;
        assert_eq!(rule, "input.outputs");
        assert!(message.starts_with(&format!(r#"stored input "a": outputs "{outputs}": {why}"#)), "{message}");
    }
    assert_eq!(record(&store, &name(&test, "r0").await).await, None, "a refused run keeps no record");
}

/// Scenario: A record it cannot read: over 64 KiB, which is never read, not JSON, or of another format.
#[tokio::test(start_paused = true)]
async fn a_record_it_cannot_read_is_refused() {
    let (fake, watched) = (FakeRuntime::new(), Watched::default());
    let test = Host { store: Arc::new(watched.clone()), ..Host::new(&MemoryOutputStore::new()) }.build(&fake).await;
    let big = format!(r#"{{"format": 1, "padding": "{}"}}"#, "x".repeat(64 * 1024));
    produce(&watched.store, "agent-big", big.as_bytes(), &[("a", "x")]).await;
    produce(&watched.store, "agent-bad", b"not json", &[("a", "x")]).await;
    produce(&watched.store, "agent-two", br#"{"format": 2}"#, &[("a", "x")]).await;
    let cases = [
        ("agent-big", format!("/cicada/run.json is {} bytes, over 65536", big.len())),
        ("agent-bad", "/cicada/run.json does not parse: expected ident".to_owned()),
        ("agent-two", "/cicada/run.json has format 2, not 1".to_owned()),
    ];
    for (n, (outputs, why)) in cases.into_iter().enumerate() {
        let key = format!("r{n}");
        start(&test, &key, spec(stored_input("a", outputs, "a"))).await;
        let (rule, message) = refused_with(&test, &fake, &key).await;
        assert_eq!(rule, "input.outputs");
        assert!(message.contains(&why), "{message}");
        assert!(message.ends_with("not the outputs of an agent run of 0.37.0 or later"), "{message}");
    }
    assert_eq!(watched.read(), [RECORD, RECORD], "the large record is not read");
}

/// Scenario: A file that is not there.
#[tokio::test(start_paused = true)]
async fn a_file_that_is_not_there_is_refused() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    produce(&store, "agent-p", br#"{"format": 1}"#, &[("a", "x")]).await;
    start(&test, "r1", spec(stored_input("b", "agent-p", "data/b.csv"))).await;
    let (rule, message) = refused_with(&test, &fake, "r1").await;
    assert_eq!(rule, "input.missing");
    assert_eq!(message, r#"stored input "b": outputs "agent-p": no file "/out/data/b.csv""#);
}

/// Scenario: Too large: the stored inputs' sizes from the listings add up to more than `inputBytes`; 0 refuses any.
#[tokio::test(start_paused = true)]
async fn stored_inputs_over_input_bytes_are_refused() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    produce(&store, "agent-p", br#"{"format": 1}"#, &[("a", "0123456789"), ("b", "0123456789")]).await;
    let both =
        json!({"storedInputs": {"a": {"outputs": "agent-p", "path": "a"}, "b": {"outputs": "agent-p", "path": "b"}}});
    start(&test, "r1", spec(and(both.clone(), json!({"limits": {"inputBytes": 19}})))).await;
    let (rule, message) = refused_with(&test, &fake, "r1").await;
    assert_eq!(
        (rule.as_str(), message.as_str()),
        ("input.size", "the stored inputs are 20 bytes, over the run's inputBytes, 19")
    );
    start(&test, "r2", spec(and(stored_input("a", "agent-p", "a"), json!({"limits": {"inputBytes": 0}})))).await;
    assert_eq!(refused_with(&test, &fake, "r2").await.0, "input.size");
    start(&test, "r3", spec(and(both, json!({"limits": {"inputBytes": 20}})))).await;
    assert_eq!(creates(&fake), 1, "20 bytes fit");
}

/// Scenario: The store cannot answer: its listing fails while the run checks its stored inputs, or the write of its
/// record fails; either ends the run `notStarted` (`outputsUnavailable`) without a container, its end naming the key,
/// as a write that answered an error may have landed.
#[tokio::test(start_paused = true)]
async fn a_store_that_cannot_answer_ends_the_run_not_started() {
    for (watched, fields) in [
        (Watched { listing_down: true, ..Watched::default() }, stored_input("a", "agent-p", "a")),
        (Watched { record_down: true, ..Watched::default() }, json!({})),
    ] {
        let fake = FakeRuntime::new();
        let test = Host { store: Arc::new(watched.clone()), ..Host::new(&MemoryOutputStore::new()) }.build(&fake).await;
        start(&test, "r1", spec(fields)).await;
        let end = output(&test, "r1").await;
        assert_eq!((end.outcome, end.reason), (RunOutcome::NotStarted, Some(EndReason::OutputsUnavailable)));
        assert!(end.message.unwrap().contains("the store is down"));
        assert_eq!(creates(&fake), 0);
        assert_eq!(end.outputs, Some(name(&test, "r1").await));
    }
}

/// A running run replays unchanged: a check saved before 0.37.0 writes no record and copies nothing, and the copies
/// a check saved come from it, whatever the store holds now.
#[tokio::test(start_paused = true)]
async fn a_saved_check_replays_without_a_record_and_with_its_copies() {
    let spec = spec(json!({}));
    let resolved = catalog().resolve(&spec, &author()).unwrap();
    let container = "0123456789abcdef0123456789abcdef";
    let name = format!("{PREFIX}{container}");
    let copy = json!({"outputs": "agent-p", "path": "/out/a", "to": "/in/a", "bytes": 1});
    let before = json!({"kind": "resolved", "resolved": resolved});
    let after = json!({"kind": "resolved", "resolved": resolved, "stored": [copy]});
    for (check, stored) in [(before, vec![]), (after, vec![StoredCopy::new("agent-p", "/out/a", "/in/a", 1)])] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let test = Host::new(&store).build(&fake).await;
        create_with(&test, "r1", spec.clone(), &[("setup", json!({"container": container})), ("check", check)]).await;
        assert_eq!(record(&store, &name).await, None, "the check does not run again");
        let state: ContainerState<ContainerRequest> = test.state(&Container::<Job>::named(container)).await;
        assert_eq!(state.request.stored, stored);
    }
}

/// Scenario: The producer's marks. A run with a private mount writes a file; a run whose profile is untrusted and a
/// way out that names it is refused by the trifecta rule, the part `input prev.json` naming it.
#[tokio::test(start_paused = true)]
async fn a_stored_input_brings_its_producers_marks() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "p1", spec(json!({"mounts": ["mirror"]}))).await;
    let producer = name(&test, "p1").await;
    assert_eq!(record(&store, &producer).await, Some(json!({"format": 1, "marks": {"private": ["mount mirror"]}})));
    store.put_file(&producer, &CopyFile::new("/out/result.json", "{}")).await.unwrap();

    let fields = and(stored_input("prev.json", &producer, "result.json"), json!({"egress": "open"}));
    start(&test, "r2", claude_code(fields)).await;
    let end = output(&test, "r2").await;
    assert_eq!(end.outcome, RunOutcome::Refused);
    let refusal = end.refusal.unwrap();
    assert_eq!(refusal.rule, "trifecta");
    let expected = "hold private data (input prev.json), read untrusted content (egress open) and have a way out \
                    (egress open)";
    assert!(refusal.message.contains(expected), "{}", refusal.message);
    assert_eq!(creates(&fake), 1, "the producer's alone");
}

/// Scenario: Marks along a chain. Each run's record holds its own parts and one per stored input.
#[tokio::test(start_paused = true)]
async fn marks_pass_along_a_chain_of_runs() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "p1", spec(json!({"mounts": ["mirror"]}))).await;
    let first = name(&test, "p1").await;
    store.put_file(&first, &CopyFile::new("/out/a", "a")).await.unwrap();
    start(&test, "p2", spec(and(stored_input("a", &first, "a"), json!({"mounts": ["mirror"]})))).await;
    let second = name(&test, "p2").await;
    let own_and_a = json!({"format": 1, "marks": {"private": ["mount mirror", "input a"]}});
    assert_eq!(record(&store, &second).await, Some(own_and_a));
    store.put_file(&second, &CopyFile::new("/out/b", "b")).await.unwrap();
    start(&test, "p3", spec(stored_input("b", &second, "b"))).await;
    assert_eq!(checked(&test, "p3").await["resolved"]["marks"], json!({"private": ["input b"]}));
    let third = name(&test, "p3").await;
    assert_eq!(record(&store, &third).await, Some(json!({"format": 1, "marks": {"private": ["input b"]}})));
}

/// Scenario: No way out passes along: a producer's `exit` mark brings nothing.
#[tokio::test(start_paused = true)]
async fn no_way_out_passes_along() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = Host::new(&store).build(&fake).await;
    start(&test, "p1", claude_code(json!({"egress": "web"}))).await;
    let producer = name(&test, "p1").await;
    assert_eq!(record(&store, &producer).await, Some(json!({"format": 1, "marks": {"exit": ["egress web"]}})));
    store.put_file(&producer, &CopyFile::new("/out/a", "a")).await.unwrap();
    start(&test, "r2", spec(stored_input("a", &producer, "a"))).await;
    assert_eq!(checked(&test, "r2").await["resolved"].get("marks"), None, "no part");
    assert_eq!(record(&store, &name(&test, "r2").await).await, Some(json!({"format": 1, "marks": {}})));
}
