//! The agent run of `cicada-agents` on real Docker, with the images of `images/agent/Dockerfile` that the suite builds
//! at its start (`AGENT_IMAGES`): in the test process, a node on a SQLite file hosts `AgentRuns` with `DockerRuntime`
//! and a `FolderOutputStore`, on real time, and each test starts one command run. An agent container carries no label
//! of its own, so everything is named `cicada-rs-e2e-agent-*`: the hooks remove that, and the suite's teardown too.

use std::sync::Arc;
use std::time::Duration;

use cicada::ActorRef;
use cicada::runtime::ActorSystem;
use cicada::store::{SqliteOptions, Store};
use cicada_actors::{FlowMsg, FlowRun, FlowState, FlowStatus};
use cicada_agents::{
    AgentRun, AgentRuns, Author, Catalog, CatalogConfig, RunEnd, RunOutcome, RunRequest, RunSpec, Runs,
};
use cicada_containers::{ContainerSettings, DockerRuntime, FolderOutputStore, OutputStore};
use cicada_e2e::cluster::eventually;
use cicada_e2e::docker::{AGENT_IMAGES, docker_blocking};
use cicada_e2e::{AGENT_PREFIX, Class, agent_containers, remove_agent_containers, step};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::secs;

pub fn class() -> Class {
    Class {
        before_all: Some(step!(remove_containers).1),
        after_each: Some(step!(remove_containers).1),
        after_all: Some(step!(remove_containers).1),
        ..Class::new(
            "AgentRunDockerTest",
            vec![
                step!(a_command_run_completes_as_agent_with_the_runner_as_process_1),
                step!(a_result_the_schema_refuses_is_invalid_output),
                step!(a_cancelled_run_stops_and_removes_its_container),
                step!(claude_code_runs_in_its_image),
            ],
        )
    }
}

/// The test's runs.
struct E2eRuns;

impl Runs for E2eRuns {
    const TYPE: &'static str = "e2e.agent-run";
    const CONTAINER_TYPE: &'static str = "e2e.agent-container";
}

type Run = FlowRun<AgentRun<E2eRuns>>;
type RunState = FlowState<RunRequest, RunEnd>;

/// The uid of the images' user `agent`.
const AGENT_UID: &str = "10001";

async fn remove_containers() {
    remove_agent_containers();
}

/// A node on a SQLite file in its own folder, hosting the runs with the agent images as the catalog's `command` and
/// `claude-code`, never pulled.
struct Node {
    system: ActorSystem,
    outputs: Arc<FolderOutputStore>,
    _dir: TempDir,
}

impl Node {
    async fn start() -> Node {
        let dir = tempfile::tempdir().unwrap();
        let images: serde_json::Map<String, Value> = AGENT_IMAGES
            .iter()
            .map(|(target, tag)| ((*target).to_owned(), json!({"reference": tag, "pull": "never"})))
            .collect();
        let limits = json!({"time": "PT2M", "cpuMillis": 1000, "memoryBytes": 1u64 << 30, "outputBytes": 10u64 << 20});
        let config: CatalogConfig =
            serde_json::from_value(json!({"images": images, "limits": {"default": limits, "max": limits}})).unwrap();
        let mut settings = ContainerSettings::new(AGENT_PREFIX).unwrap();
        settings.poll_interval = Duration::from_millis(500);
        let runtime = DockerRuntime::connect().unwrap_or_else(|e| panic!("a Docker connection: {e}"));
        let outputs = Arc::new(FolderOutputStore::new(dir.path().join("outputs")));
        let runs = AgentRuns::<E2eRuns>::new(
            Arc::new(Catalog::new(config).unwrap()),
            Arc::new(runtime),
            settings,
            Arc::clone(&outputs) as Arc<dyn OutputStore>,
        );
        let store = Store::sqlite(dir.path().join("actors.db"), SqliteOptions::default()).await.unwrap();
        let system: ActorSystem = ActorSystem::builder(store).host(runs.flow()).host(runs.containers()).build();
        system.start().await.unwrap();
        Node { system, outputs, _dir: dir }
    }

    /// Starts the run `key` of a command run of `argv` on the image `image`, with `schema` as its output schema.
    async fn run(&self, key: &str, image: &str, argv: &[&str], schema: Option<Value>) -> Run {
        let mut spec = json!({"harness": {"kind": "command", "argv": argv}, "image": image, "prompt": "Report"});
        if let Some(schema) = schema {
            spec["outputSchema"] = schema;
        }
        let spec: RunSpec = serde_json::from_value(spec).unwrap();
        let run = FlowRun::named(key);
        assert!(run.start(&self.system, RunRequest::new(spec, Author::new("e2e", ["agents"]))).await.unwrap());
        run
    }

    async fn state(&self, run: &Run) -> anyhow::Result<RunState> {
        let snapshot = self.system.get_actor(&run.address()?).await?;
        Ok(serde_json::from_value(snapshot.ok_or_else(|| anyhow::anyhow!("no run"))?.state)?)
    }

    /// The state of `run` once it has ended: done, cancelled or failed, not running or still cancelling.
    async fn ended(&self, run: &Run) -> RunState {
        eventually("the run's end", secs(180), async || {
            let state = self.state(run).await?;
            Ok((!matches!(state.status, FlowStatus::Running | FlowStatus::Cancelling)).then_some(state))
        })
        .await
    }

    /// The end of `run`, which must be done.
    async fn end(&self, run: &Run) -> RunEnd {
        let state = self.ended(run).await;
        assert_eq!(state.status, FlowStatus::Done, "{state:?}");
        state.output.unwrap()
    }

    async fn stop(self) {
        self.system.stop().await;
    }
}

/// Waits until no `cicada-rs-e2e-agent-*` container is left: a run removes its container after it answers.
async fn no_container_left() {
    eventually("no agent container left", secs(30), async || Ok(agent_containers().is_empty().then_some(()))).await;
}

/// The result of the first run: the user, process 1 and the owners of `/work` and `/out`, all strings.
fn report_schema() -> Value {
    json!({"type": "object", "required": ["uid", "pid1", "work", "out"], "additionalProperties": false,
        "properties": {"uid": {"type": "string"}, "pid1": {"type": "string"}, "work": {"type": "string"},
        "out": {"type": "string"}}})
}

/// Scenarios: The command image, and A completed run. Its result proves the user, that the runner is process 1, that
/// the static binary runs in Debian, which has no musl loader, and who owns `/work` and `/out`.
async fn a_command_run_completes_as_agent_with_the_runner_as_process_1() {
    let node = Node::start().await;
    let script = r#"printf '{"uid":"%s","pid1":"%s","work":"%s","out":"%s"}' "$(id -u)" \
        "$(tr '\0' ' ' < /proc/1/cmdline | sed 's/ $//')" "$(stat -c %u /work)" "$(stat -c %u /out)" \
        > /out/result.json"#;
    let run = node.run("completed", "command", &["sh", "-c", script], Some(report_schema())).await;
    let end = node.end(&run).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}");
    let expected =
        json!({"uid": AGENT_UID, "pid1": "/usr/local/bin/cicada-sandbox run", "work": AGENT_UID, "out": AGENT_UID});
    assert_eq!(end.result, Some(expected));
    assert!(end.outputs.as_deref().is_some_and(|name| name.starts_with(AGENT_PREFIX)), "{end:?}");
    no_container_left().await;
    node.stop().await;
}

/// Scenario: An invalid result.
async fn a_result_the_schema_refuses_is_invalid_output() {
    let node = Node::start().await;
    let script = r#"printf '{"uid":10001}' > /out/result.json"#;
    let run = node.run("invalid", "command", &["sh", "-c", script], Some(report_schema())).await;
    let end = node.end(&run).await;
    assert_eq!((end.outcome, &end.result), (RunOutcome::InvalidOutput, &None), "{end:?}");
    no_container_left().await;
    node.stop().await;
}

/// Scenario: A cancelled run. The run is cancelled once its container runs; its cleanup stops the container, waits
/// for its end and removes it.
async fn a_cancelled_run_stops_and_removes_its_container() {
    let node = Node::start().await;
    let run = node.run("cancelled", "command", &["sleep", "300"], None).await;
    let filter = format!("name=^{AGENT_PREFIX}");
    eventually("the agent container runs", secs(60), async || {
        let running = docker_blocking(&["ps", "-q", "--filter", &filter, "--filter", "status=running"]);
        Ok((running.ok() && !running.text.trim().is_empty()).then_some(()))
    })
    .await;
    node.system.send(&run, FlowMsg::Cancel).await.unwrap();
    let state = node.ended(&run).await;
    assert_eq!((state.status, &state.output), (FlowStatus::Cancelled, &None), "{state:?}");
    no_container_left().await;
    node.stop().await;
}

/// Scenario: The Claude Code image. `claude --version` runs through a run, as the image's user, on no network, and the
/// transcript in the run's outputs shows the pinned version.
async fn claude_code_runs_in_its_image() {
    let node = Node::start().await;
    let run = node.run("claude", "claude-code", &["claude", "--version"], None).await;
    let end = node.end(&run).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}");
    let outputs = end.outputs.as_deref().unwrap();
    let transcript = node.outputs.read_file(outputs, "/out/transcript.jsonl").await.unwrap().expect("a transcript");
    let transcript = String::from_utf8(transcript.contents).unwrap();
    assert!(transcript.contains("2.1.346 (Claude Code)"), "{transcript}");
    no_container_left().await;
    node.stop().await;
}
