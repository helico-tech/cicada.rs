//! The agent run of `cicada-agents` on real Docker, with the images of `images/agent/Dockerfile` that the suite builds
//! at its start (`AGENT_IMAGES`), and the fake `claude` of `e2e/images/fake-claude` (`FAKE_CLAUDE_IMAGE`): in the test
//! process, a node on a SQLite file hosts `AgentRuns` and its doors with `DockerRuntime`, a `FolderOutputStore` and a
//! folder of secrets, on real time, and each test starts one run: a command run, or a Claude Code run of the fake with
//! its door on an egress network the test makes with the suite's label, or a command run with a profile and its door
//! there too. An agent container and a door carry no label
//! of their own, so everything is named `cicada-rs-e2e-agent-*` (a door `cicada-rs-e2e-agent-door-*`), its run's
//! network too: the hooks remove that, and the suite's teardown too.

use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::ActorSystem;
use cicada::store::{SqliteOptions, Store};
use cicada_actors::{FlowMsg, FlowRun, FlowState, FlowStatus, ReplyRoute};
use cicada_agents::{
    ActorTools, AgentRun, AgentRuns, Author, Catalog, CatalogConfig, DoorContainer, FolderSecrets, PatchState, RunEnd,
    RunOutcome, RunRequest, RunSpec, Runs, ToolCall, ToolDef, ToolProvider, ToolReply, Transcript,
};
use cicada_containers::{
    Container, ContainerError, ContainerRuntime, ContainerSettings, ContainerSpec, ContainerStatus, ContainerSummary,
    CopyDir, CopyFile, CopyLimits, CopyOut, DockerRuntime, FolderOutputStore, FollowedLine, Label, LogCursor,
    LogFollow, LogPage, NetworkInfo, NetworkRemoval, NetworkSpec, OutputStore, RuntimeInfo, Swept, VolumeSpec,
};
use cicada_e2e::cluster::eventually;
use cicada_e2e::docker::{AGENT_IMAGES, FAKE_CLAUDE_IMAGE, cli, docker_blocking};
use cicada_e2e::{
    AGENT_PREFIX, CONTAINER_LABEL, Class, agent_containers, agent_networks, remove_agent_leftovers, step,
};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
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
                step!(a_run_has_no_way_out_and_its_network_goes_with_it),
                step!(a_result_the_schema_refuses_is_invalid_output),
                step!(a_cancelled_run_stops_and_removes_its_container),
                step!(claude_code_runs_in_its_image),
                step!(a_runs_transcript_is_read_while_it_runs_and_after),
                step!(a_run_gives_back_its_changes_as_a_patch),
                step!(a_run_checks_out_of_a_reftable_mirror_on_both_images),
                step!(a_claude_code_runs_door_answers_on_its_run_network_only),
                step!(a_runs_egress_passes_a_listed_host_only),
                step!(a_command_runs_egress_goes_through_its_door),
                step!(a_killed_doors_counts_are_marked_incomplete),
                step!(the_pinned_claude_code_asks_for_the_models_of_its_run),
                step!(a_node_killed_before_its_door_has_its_files_loses_no_run),
                step!(a_runs_tools_go_through_its_doors_mcp),
                step!(the_apps_tools_go_through_its_doors_mcp),
                step!(one_run_feeds_the_next),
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

/// The real key of the door test, in the node's secret folder; no part of it reaches the agent.
const TEST_KEY: &str = "sk-ant-e2e-not-a-key";

/// The uid of the images' user `agent`.
const AGENT_UID: &str = "10001";

async fn remove_containers() {
    remove_agent_leftovers();
}

/// A node on a SQLite file in its own folder, hosting the runs with the agent images as the catalog's `command` and
/// `claude-code`, never pulled.
struct Node {
    system: ActorSystem,
    runs: AgentRuns<E2eRuns>,
    outputs: Arc<FolderOutputStore>,
    _dir: Arc<TempDir>,
}

impl Node {
    async fn start() -> Node {
        Node::with_mounts(json!({})).await
    }

    /// A node whose catalog has `mounts`.
    async fn with_mounts(mounts: Value) -> Node {
        Node::with_catalog(mounts, None).await
    }

    /// A node whose catalog has `mounts`, the door section and the LLM section `llm`, with the image `fake-claude` and
    /// a secret folder that holds the door's key.
    async fn with_catalog(mounts: Value, llm: Option<Value>) -> Node {
        Node::with_config(mounts, llm, json!({})).await
    }

    /// A node as [`Node::with_catalog`] gives, whose catalog has the fields of `more` too, such as its egress profiles,
    /// MCP servers or app tools; its secret folder holds [`REMOTE_SECRET`] as `remote-token` and [`APP_SECRET`] as
    /// `app-tools` too.
    async fn with_config(mounts: Value, llm: Option<Value>, more: Value) -> Node {
        let runtime = DockerRuntime::connect().unwrap_or_else(|e| panic!("a Docker connection: {e}"));
        Node::open(Arc::new(tempfile::tempdir().unwrap()), Arc::new(runtime), mounts, llm, more).await
    }

    /// A node as [`Node::with_config`] gives, on the folder `dir`, which another node may have used before it, with the
    /// container runtime `runtime`.
    async fn open(
        dir: Arc<TempDir>,
        runtime: Arc<dyn ContainerRuntime>,
        mounts: Value,
        llm: Option<Value>,
        more: Value,
    ) -> Node {
        let mut images: serde_json::Map<String, Value> = AGENT_IMAGES
            .iter()
            .map(|(target, tag)| ((*target).to_owned(), json!({"reference": tag, "pull": "never"})))
            .collect();
        images.insert("fake-claude".into(), json!({"reference": FAKE_CLAUDE_IMAGE, "pull": "never"}));
        let limits = json!({"time": "PT2M", "cpuMillis": 1000, "memoryBytes": 1u64 << 30, "outputBytes": 10u64 << 20});
        let mut config = json!({"images": images, "mounts": mounts, "limits": {"default": limits, "max": limits}});
        config["door"] = door_section();
        config.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        if let Some(llm) = llm {
            config["llm"] = llm;
        }
        let config: CatalogConfig = serde_json::from_value(config).unwrap();
        let secrets = dir.path().join("secrets");
        std::fs::create_dir_all(&secrets).unwrap();
        std::fs::write(secrets.join("anthropic-key"), format!("{TEST_KEY}\n")).unwrap();
        std::fs::write(secrets.join("remote-token"), format!("  {REMOTE_SECRET}\n")).unwrap();
        std::fs::write(secrets.join(APP_SECRET_NAME), format!("{APP_SECRET}\n")).unwrap();
        let mut settings = ContainerSettings::new(AGENT_PREFIX).unwrap();
        settings.poll_interval = Duration::from_millis(500);
        let outputs = Arc::new(FolderOutputStore::new(dir.path().join("outputs")));
        let runs = AgentRuns::<E2eRuns>::new(
            Arc::new(Catalog::new(config).unwrap()),
            runtime,
            settings,
            Arc::clone(&outputs) as Arc<dyn OutputStore>,
        )
        .with_secrets(Arc::new(FolderSecrets::new(secrets)));
        let store = Store::sqlite(dir.path().join("actors.db"), SqliteOptions::default()).await.unwrap();
        let system: ActorSystem = ActorSystem::builder(store)
            .host(runs.flow())
            .host(runs.containers())
            .host(runs.door())
            .host(ActorTools::inbox())
            .host(EchoDeskActor)
            .build();
        system.start().await.unwrap();
        Node { system, runs, outputs, _dir: dir }
    }

    /// Starts the run `key` of a command run of `argv` on the image `image`, with `schema` as its output schema.
    async fn run(&self, key: &str, image: &str, argv: &[&str], schema: Option<Value>) -> Run {
        self.run_with(key, image, argv, schema, json!({})).await
    }

    /// Starts the run `key` as [`run`](Self::run) does, with the spec's fields `extra` too.
    async fn run_with(&self, key: &str, image: &str, argv: &[&str], schema: Option<Value>, extra: Value) -> Run {
        let mut spec = json!({"harness": {"kind": "command", "argv": argv}, "image": image, "prompt": "Report"});
        if let Some(schema) = schema {
            spec["outputSchema"] = schema;
        }
        spec.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let spec: RunSpec = serde_json::from_value(spec).unwrap();
        let run = FlowRun::named(key);
        assert!(
            run.start(&self.system, RunRequest::new(spec, Author::new("e2e", ["agents"]))).await.unwrap().created()
        );
        run
    }

    /// The transcript of the run `key` from `from`.
    async fn transcript(&self, key: &str, from: u64) -> Transcript {
        self.runs.transcript(&self.system, key, from).await.unwrap().expect("the run")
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

    /// The state of the door actor of `run`, for a failure's message: its phase, errors, end and pending end, as a
    /// `doorEnd` that ran out its 2 minutes leaves no other trace.
    async fn door_state(&self, run: &Run) -> String {
        let Some(Ok(setup)) = self.state(run).await.ok().and_then(|state| state.result::<Value>("setup")) else {
            return "the run saved no setup".to_owned();
        };
        let door = Container::<DoorContainer<E2eRuns>>::named(setup["container"].as_str().unwrap_or_default());
        match self.system.get_actor(&door.address().unwrap()).await {
            Ok(Some(snapshot)) => {
                let state = &snapshot.state;
                let (phase, errors) = (&state["phase"], &state["errors"]);
                format!("the door's phase {phase}, errors {errors}, end {}, pending {}", state["end"], state["pending"])
            }
            other => format!("no door actor: {other:?}"),
        }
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

/// Waits until no `cicada-rs-e2e-agent-*` container or network is left: a run removes its container, and then its
/// network, after it answers.
async fn no_container_left() {
    eventually("no agent container or network left", secs(30), async || {
        Ok((agent_containers().is_empty() && agent_networks().is_empty()).then_some(()))
    })
    .await;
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

/// Scenario: No way out. While a command run runs, its container is on its run's network, as `agent`, and on no
/// other; the network is internal, isolated and labelled with the run; a TCP connect to a public address fails; and
/// after the run the network is gone.
async fn a_run_has_no_way_out_and_its_network_goes_with_it() {
    let node = Node::start().await;
    let script = r#"if timeout 5 bash -c 'exec 3<>/dev/tcp/1.1.1.1/443' 2>/dev/null; then c=open; else c=failed; fi
        printf '{"connect":"%s"}' "$c" > /out/result.json; sleep 5"#;
    let schema = json!({"type": "object", "required": ["connect"], "properties": {"connect": {"type": "string"}}});
    let run = node.run("no-way-out", "command", &["sh", "-c", script], Some(schema)).await;
    let filter = format!("name=^{AGENT_PREFIX}");
    let container = eventually("the agent container runs", secs(60), async || {
        let running =
            docker_blocking(&["ps", "--filter", &filter, "--filter", "status=running", "--format", "{{.Names}}"]);
        Ok(running.ok().then(|| running.text.split_whitespace().next().map(str::to_owned)).flatten())
    })
    .await;
    let inspected = docker_blocking(&["inspect", "-f", "{{json .NetworkSettings.Networks}}", &container]);
    assert!(inspected.ok(), "{}", inspected.text);
    let networks: serde_json::Map<String, Value> = serde_json::from_str(inspected.text.trim()).unwrap();
    let network = format!("{container}-net");
    assert_eq!(networks.keys().collect::<Vec<_>>(), [&network], "its run's network and no other");
    let aliases = &networks[&network]["Aliases"];
    assert!(aliases.as_array().is_some_and(|a| a.contains(&json!("agent"))), "{aliases}");
    let format = concat!(
        r#"{{.Internal}} {{index .Options "com.docker.network.bridge.gateway_mode_ipv4"}} "#,
        r#"{{index .Labels "cicada.agent-run"}}"#,
    );
    let flags = docker_blocking(&["network", "inspect", "-f", format, &network]);
    assert_eq!(flags.text.trim(), "true isolated e2e.agent-run/no-way-out");

    let end = node.end(&run).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}");
    assert_eq!(end.result, Some(json!({"connect": "failed"})), "no route out");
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

/// Scenario: The Claude Code image. `claude --version` runs through a run, as the image's user, on its run's network,
/// and the transcript in the run's outputs shows the pinned version.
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

/// Reads `transcript` to its end, at most `within`: each event's `seq` and JSON.
async fn read_to_end(transcript: &mut Transcript, within: Duration) -> Vec<(u64, Value)> {
    let mut events = Vec::new();
    let read = async {
        while let Some(item) = transcript.next().await {
            let line = item.unwrap_or_else(|e| panic!("the transcript failed: {e}"));
            events.push((line.seq, serde_json::from_str::<Value>(&line.line).unwrap()));
        }
    };
    tokio::time::timeout(within, read).await.expect("the transcript's end");
    events
}

/// Scenarios: Live on the run's node, and Late viewer, on Docker. A command run writes `one`, then `two` after 4
/// seconds: a reader on its node gets `one` while the run still runs, then every event to the end, in `seq` order;
/// a reader after the end gets the same events from `/out/transcript.jsonl`.
async fn a_runs_transcript_is_read_while_it_runs_and_after() {
    let node = Node::start().await;
    let run = node.run("transcript", "command", &["sh", "-c", "echo one; sleep 4; echo two"], None).await;
    let mut live = node.transcript("transcript", 1).await;
    let mut events = Vec::new();
    let first = async {
        while let Some(item) = live.next().await {
            let line = item.unwrap_or_else(|e| panic!("the transcript failed: {e}"));
            let event: Value = serde_json::from_str(&line.line).unwrap();
            let one = event["text"] == "one";
            events.push((line.seq, event));
            if one {
                return;
            }
        }
        panic!("the transcript ended before `one`: {events:?}");
    };
    tokio::time::timeout(secs(90), first).await.expect("`one` while the run runs");
    let state = node.state(&run).await.unwrap();
    assert_eq!(state.status, FlowStatus::Running, "read live, before the run's end");
    events.extend(read_to_end(&mut live, secs(60)).await);

    let seqs: Vec<u64> = events.iter().map(|(seq, _)| *seq).collect();
    assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]), "each seq once, in order: {seqs:?}");
    assert!(events.iter().any(|(_, event)| event["text"] == "two"), "{events:?}");
    assert_eq!(events.last().map(|(_, event)| event["kind"].clone()), Some(json!("ended")), "{events:?}");
    assert_eq!(node.end(&run).await.outcome, RunOutcome::Completed);

    let mut late = node.transcript("transcript", 1).await;
    let after = read_to_end(&mut late, secs(30)).await;
    assert_eq!(after, events, "the same events from the transcript file");
    no_container_left().await;
    node.stop().await;
}

/// Runs git in `dir` without the machine's own config.
fn git(dir: &std::path::Path, args: &[&str]) -> String {
    try_git(dir, args).unwrap_or_else(|stderr| panic!("git {args:?}: {stderr}"))
}

/// Runs git in `dir` as [`git`] does: its output, or its error output when it fails.
fn try_git(dir: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=E2E", "-c", "user.email=e2e@example.com", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(String::from_utf8(output.stdout).unwrap().trim().to_owned())
}

/// Scenarios: Committed and loose changes, and A detached process, on Docker: the image's git, a mirror that belongs
/// to another user, read-only, the kills as process 1, and the move into `/out`. The command edits a tracked file,
/// adds one, and starts a process outside its group that would write into `/work` and `/out` later; the patch in the
/// outputs applies to the commit on the host, and `end.json` says it is written.
async fn a_run_gives_back_its_changes_as_a_patch() {
    use std::os::unix::fs::PermissionsExt;

    let repo = tempfile::tempdir().unwrap();
    std::fs::set_permissions(repo.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    git(repo.path(), &["init", "--quiet"]);
    std::fs::write(repo.path().join("a.txt"), "one\n").unwrap();
    git(repo.path(), &["add", "a.txt"]);
    git(repo.path(), &["commit", "--quiet", "-m", "first"]);
    let commit = git(repo.path(), &["rev-parse", "HEAD"]);
    let mounts = json!({"repo": {"kind": "bind", "source": repo.path(), "target": "/mnt/repo"}});
    let node = Node::with_mounts(mounts).await;

    let script = "echo two >> a.txt && echo new > b.txt || exit 1; \
        setsid sh -c 'sleep 2; echo late > /work/late.txt; echo late > /out/late.txt' > /dev/null 2>&1 &";
    let spec = json!({"harness": {"kind": "command", "argv": ["sh", "-c", script]}, "image": "command",
        "prompt": "Change", "mounts": ["repo"], "checkout": {"mount": "repo", "commit": commit}, "changes": true});
    let run = FlowRun::named("changes");
    let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("e2e", ["agents"]));
    assert!(run.start(&node.system, request).await.unwrap().created());
    let end = node.end(&run).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}");
    let changes = end.changes.clone().expect("the changes");
    assert_eq!((changes.base.as_str(), changes.patch, &changes.error), (commit.as_str(), PatchState::Written, &None));

    let outputs = end.outputs.as_deref().unwrap();
    let end_json = node.outputs.read_file(outputs, "/out/end.json").await.unwrap().expect("end.json");
    let end_json: Value = serde_json::from_slice(&end_json.contents).unwrap();
    assert_eq!(end_json["changes"], json!({"base": commit, "patch": "written"}));
    assert!(node.outputs.read_file(outputs, "/out/late.txt").await.unwrap().is_none(), "the detached process");
    let patch = node.outputs.read_file(outputs, "/out/changes/changes.patch").await.unwrap().expect("the patch");
    let text = String::from_utf8(patch.contents.clone()).unwrap();
    assert!(text.contains("+two") && text.contains("b.txt") && !text.contains("late.txt"), "{text}");
    let scratch = tempfile::tempdir().unwrap();
    let file = scratch.path().join("changes.patch");
    std::fs::write(&file, &patch.contents).unwrap();
    git(repo.path(), &["apply", "--check", file.to_str().unwrap()]);
    no_container_left().await;
    node.stop().await;
}

/// Scenario: A reftable mirror, on Docker. The host's git makes a repository with `--ref-format=reftable`, one commit
/// and two branches whose names differ only in case, and a bare mirror of it with `--ref-format=reftable`, as Factory
/// makes its mirrors. A command run with changes on the `command` image, and one on `claude-code`, checks the commit
/// out of that mirror and writes `git rev-parse HEAD` of `/work` as its result: each completes with the commit as its
/// result and as its changes' base, so the runner's clone and the changes step's both read reftable.
async fn a_run_checks_out_of_a_reftable_mirror_on_both_images() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    std::fs::create_dir(&source).unwrap();
    if let Err(stderr) = try_git(&source, &["init", "--quiet", "--ref-format=reftable"]) {
        panic!("the host's git makes the reftable mirror, which needs git 2.45 or later: {stderr}");
    }
    std::fs::write(source.join("a.txt"), "one\n").unwrap();
    git(&source, &["add", "a.txt"]);
    git(&source, &["commit", "--quiet", "-m", "first"]);
    git(&source, &["branch", "Topic"]);
    git(&source, &["branch", "topic"]);
    let commit = git(&source, &["rev-parse", "HEAD"]);
    let mirror = dir.path().join("mirror.git");
    git(dir.path(), &["clone", "--quiet", "--mirror", "--ref-format=reftable", "source", "mirror.git"]);
    assert_eq!(git(&mirror, &["rev-parse", "--show-ref-format"]), "reftable");
    let branches = git(&mirror, &["for-each-ref", "--format=%(refname)", "refs/heads"]);
    let branches: Vec<&str> = branches.lines().filter(|name| name.eq_ignore_ascii_case("refs/heads/topic")).collect();
    assert_eq!(branches, ["refs/heads/Topic", "refs/heads/topic"], "two branches that differ only in case");
    std::fs::set_permissions(&mirror, std::fs::Permissions::from_mode(0o755)).unwrap();
    let node = Node::with_mounts(json!({"mirror": {"kind": "bind", "source": mirror, "target": "/mnt/mirror"}})).await;

    let schema = json!({"type": "object", "required": ["head"], "additionalProperties": false,
        "properties": {"head": {"type": "string"}}});
    let script = r#"printf '{"head":"%s"}' "$(git -C /work rev-parse HEAD)" > /out/result.json"#;
    let checkout = json!({"mounts": ["mirror"], "checkout": {"mount": "mirror", "commit": commit}, "changes": true});
    for image in ["command", "claude-code"] {
        let key = format!("reftable-{image}");
        let run = node.run_with(&key, image, &["sh", "-c", script], Some(schema.clone()), checkout.clone()).await;
        let end = node.end(&run).await;
        assert_eq!(end.outcome, RunOutcome::Completed, "{image}: {end:?}");
        assert_eq!(end.result, Some(json!({"head": commit})), "{image}: the commit, checked out");
        let changes = end.changes.clone().unwrap_or_else(|| panic!("{image}: the changes: {end:?}"));
        assert_eq!((changes.base.as_str(), &changes.error), (commit.as_str(), &None), "{image}: {end:?}");
        no_container_left().await;
    }
    node.stop().await;
}

/// The operator's egress network of the door test, made by the test with the suite's label, so the suite's teardown
/// removes it too.
const EGRESS: &str = "cicada-rs-e2e-egress";

/// Makes the egress network anew, with the suite's label, after removing the egress test's server, which a failed run
/// of it may have left on it.
fn create_egress_network() {
    let label = format!("{}={}", CONTAINER_LABEL.0, CONTAINER_LABEL.1);
    docker_blocking(&["rm", "-f", EGRESS_TARGET]);
    docker_blocking(&["network", "rm", EGRESS]);
    let created = docker_blocking(&["network", "create", "--label", &label, EGRESS]);
    assert!(created.ok(), "{}", created.text);
}

/// The catalog's door section: the suite's door image and egress network.
fn door_section() -> Value {
    let door = AGENT_IMAGES.iter().find(|(target, _)| *target == "door").unwrap().1;
    json!({"image": {"reference": door, "pull": "never"}, "egressNetwork": EGRESS})
}

/// The catalog's LLM section of the door test: two models at Anthropic's prices of 2026-12-13, Claude Haiku 5.5 with
/// its step past 100,000 tokens of prompt, and the key in `anthropic-key`.
fn llm_section() -> Value {
    let opus = json!({"input": 4, "output": 20, "cacheWrite5m": 5, "cacheWrite1h": 8, "cacheRead": 0.2,
        "serverToolRequest": 0.01, "contextTokens": 1_000_000});
    let haiku = json!({"input": 0.1, "output": 0.5, "cacheWrite5m": 0.125, "cacheWrite1h": 0.2, "cacheRead": 0.01,
        "serverToolRequest": 0.01, "contextTokens": 1_000_000, "above": {"tokens": 100_000, "input": 0.5,
        "output": 2.5, "cacheWrite5m": 0.625, "cacheWrite1h": 1, "cacheRead": 0.05}});
    json!({
        "upstream": "https://api.anthropic.com",
        "keySecret": "anthropic-key",
        "models": {"claude-opus-5-5": opus, "claude-haiku-5-5": haiku},
        "defaultModel": "claude-opus-5-5",
        "budget": {"default": 1}
    })
}

/// Scenario: The door before the agent, on Docker. A `claudeCode` run of the fake `claude` starts its door on the run's
/// network, as `door`, and on the egress network; nothing answers on the door's address on the egress network; the
/// fake's ask of `door:8080/ready` gets the door's `204`, which is in the run's outputs; and nothing of the run is left
/// after. Scenario: Through the door with the token. The fake, whose image sets `ANTHROPIC_API_KEY=image-key`, gets
/// the door's URL and the run token instead, and asks the door `GET /v1/models` with it (`404`: the token passed, the
/// path is refused) and with another key (`401`); the agent container's environment, Claude Code's and the run file
/// hold no part of the test's key.
async fn a_claude_code_runs_door_answers_on_its_run_network_only() {
    let label = format!("{}={}", CONTAINER_LABEL.0, CONTAINER_LABEL.1);
    create_egress_network();
    let node = Node::with_catalog(json!({}), Some(llm_section())).await;
    let spec = json!({"harness": {"kind": "claudeCode"}, "image": "fake-claude", "prompt": "Ask the door"});
    let run = FlowRun::named("door");
    let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("e2e", ["agents"]));
    assert!(run.start(&node.system, request).await.unwrap().created());

    let filter = format!("name=^{AGENT_PREFIX}door-");
    let door = eventually("the door runs", secs(60), async || {
        let running =
            docker_blocking(&["ps", "--filter", &filter, "--filter", "status=running", "--format", "{{.Names}}"]);
        Ok(running.ok().then(|| running.text.split_whitespace().next().map(str::to_owned)).flatten())
    })
    .await;
    let inspected = docker_blocking(&["inspect", "-f", "{{json .NetworkSettings.Networks}}", &door]);
    assert!(inspected.ok(), "{}", inspected.text);
    let networks: serde_json::Map<String, Value> = serde_json::from_str(inspected.text.trim()).unwrap();
    let run_network = format!("{}-net", door.replacen("door-", "", 1));
    let mut names: Vec<&str> = networks.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, [run_network.as_str(), EGRESS], "the run's network and the egress network");
    let aliases = &networks[&run_network]["Aliases"];
    assert!(aliases.as_array().is_some_and(|a| a.contains(&json!("door"))), "{aliases}");

    let address = networks[EGRESS]["IPAddress"].as_str().unwrap().to_owned();
    assert!(!address.is_empty(), "{networks:?}");
    let probe = format!("if timeout 3 bash -c 'exec 3<>/dev/tcp/{address}/8080'; then echo open; else echo closed; fi");
    let command = AGENT_IMAGES[0].1;
    let probed = docker_blocking(&[
        "run",
        "--rm",
        "--label",
        &label,
        "--network",
        EGRESS,
        "--entrypoint",
        "bash",
        command,
        "-c",
        &probe,
    ]);
    assert!(probed.ok(), "{}", probed.text);
    assert!(probed.text.lines().any(|line| line == "closed"), "nothing answers on the egress network: {}", probed.text);

    let agent = door.replacen("door-", "", 1);
    let agent_env = eventually("the agent runs", secs(60), async || {
        let env = docker_blocking(&["inspect", "-f", "{{json .Config.Env}}", &agent]);
        Ok(env.ok().then_some(env.text))
    })
    .await;
    assert!(!agent_env.contains(TEST_KEY), "no key in the agent container's environment: {agent_env}");

    let end = node.end(&run).await;
    let outputs = end.outputs.as_deref().unwrap_or_else(|| panic!("the agent ran: {end:?}"));
    let read = async |path: &str| {
        let file = node.outputs.read_file(outputs, path).await.unwrap();
        file.map(|file| String::from_utf8(file.contents).unwrap()).unwrap_or_default()
    };
    let ready = read("/out/door-ready.txt").await;
    assert!(ready.starts_with("HTTP/1.1 204"), "the door's answer: {ready:?}; {end:?}");
    let secret: Value = node.state(&run).await.unwrap().result("secret").unwrap().unwrap();
    let token = secret["token"].as_str().unwrap();
    assert_eq!(read("/out/door-key.txt").await, format!("{token}\n"), "the run token, not the image's key");
    let models = read("/out/door-models.txt").await;
    let statuses: Vec<&str> = models.lines().map(|line| line.split(' ').nth(1).unwrap_or_default()).collect();
    assert_eq!(statuses, ["404", "401"], "the token passes and the path is refused; another key is not: {models}");
    let env = read("/out/env.txt").await;
    assert!(env.lines().any(|line| line == "ANTHROPIC_BASE_URL=http://door:8080"), "{env}");
    assert!(!env.contains("image-key") && !env.contains(TEST_KEY), "no other key in Claude Code's environment: {env}");
    let run_json = read("/out/run.json").await;
    assert!(run_json.contains(r#""door":{"url":"http://door:8080","token":"#), "{run_json}");
    assert!(!run_json.contains(TEST_KEY), "no key in the run file: {run_json}");
    // Scenario: The door's usage in the end, read from the door's `/out` in the real output store: the fake's two
    // asks are refused, the path and the other key, and nothing went upstream.
    let door_read: Option<Value> = node.state(&run).await.unwrap().result("doorRead").and_then(Result::ok);
    let door_state = node.door_state(&run).await;
    let llm = end.llm.as_ref().unwrap_or_else(|| panic!("the door's usage: {door_read:?}; {door_state}; {end:?}"));
    let refused: Vec<(&str, u64)> = llm.refusals.iter().map(|(rule, n)| (rule.as_str(), *n)).collect();
    assert_eq!(refused, [("path", 1), ("token", 1)], "{llm:?}");
    assert!(llm.requests.is_empty() && llm.models.is_empty(), "{llm:?}");
    assert_eq!((llm.cost_nano_usd, llm.budget_exceeded), (0, false));
    assert!(!end.counts_incomplete, "the door came to its end: {door_read:?}");
    // Scenario: A run with a door: its end names the door's outputs, which hold its `usage.json`.
    let door_outputs = end.door_outputs.as_deref().unwrap_or_else(|| panic!("the door's outputs: {end:?}"));
    assert_eq!(door_outputs, door, "the door's container's name");
    let usage = node.outputs.read_file(door_outputs, "/out/usage.json").await.unwrap().expect("the door's usage.json");
    let usage: Value = serde_json::from_slice(&usage.contents).unwrap();
    assert_eq!(usage["format"], 1, "kept under the key the end names: {usage}");
    no_container_left().await;
    let removed = docker_blocking(&["network", "rm", EGRESS]);
    assert!(removed.ok(), "{}", removed.text);
    node.stop().await;
}

/// The HTTP server of the egress test on the egress network, under the names [`PRIVATE_OK`] and [`PUBLIC_ONLY`]; with
/// the suite's label, and not the agents' prefix, so no run waits for its removal.
const EGRESS_TARGET: &str = "cicada-rs-e2e-egress-target";

/// The server's name that the test profile lists with `private`: its private address may be used.
const PRIVATE_OK: &str = "private-ok.e2e.test";

/// The server's name that the test profile lists without `private`: it has only a private address, so it is refused.
const PUBLIC_ONLY: &str = "public-only.e2e.test";

/// The fake's `NO_PROXY` and `no_proxy`, as its image sets neither: the loopback names and the door's host.
const DIRECT: &str = "localhost,127.0.0.1,::1,door";

/// A name the test profile does not list.
const UNLISTED: &str = "unlisted.e2e.test";

/// Scenario: The end reports egress, on Docker. A server on the egress network answers under two names; the catalog's
/// profile lists one with `private` and the other without, marked `exit` alone, so the trifecta rule lets it through.
/// The fake `claude` asks for both and a third name through the proxy the runner gives it: the first passes, the second
/// is refused `egressPrivate`, the third `egressHost`, and the run's end counts one tunnel and the two refused names.
async fn a_runs_egress_passes_a_listed_host_only() {
    start_egress_target();
    let profile = json!({"e2e": {"marks": ["exit"], "hosts": [
        {"host": PRIVATE_OK, "port": 8080, "private": true}, {"host": PUBLIC_ONLY, "port": 8080}
    ]}});
    let node = Node::with_config(json!({}), Some(llm_section()), json!({"egress": profile})).await;
    let urls = [PRIVATE_OK, PUBLIC_ONLY, UNLISTED].map(|name| format!("http://{name}:8080/"));
    let spec = json!({"harness": {"kind": "claudeCode"}, "image": "fake-claude", "egress": "e2e",
        "prompt": format!("Fetch {}", urls.join(" "))});
    let run = FlowRun::named("egress");
    let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("e2e", ["agents"]));
    assert!(run.start(&node.system, request).await.unwrap().created());

    let end = node.end(&run).await;
    let outputs = end.outputs.as_deref().unwrap_or_else(|| panic!("the agent ran: {end:?}"));
    let read = async |path: &str| {
        let file = node.outputs.read_file(outputs, path).await.unwrap();
        file.map(|file| String::from_utf8(file.contents).unwrap()).unwrap_or_default()
    };
    let secret: Value = node.state(&run).await.unwrap().result("secret").unwrap().unwrap();
    let token = secret["token"].as_str().unwrap();
    let env = read("/out/env.txt").await;
    assert_proxies_at_the_door(&env, token);
    let asked = read("/out/egress.txt").await;
    let expected = format!("{} 200 200\n{} 403 000\n{} 403 000\n", urls[0], urls[1], urls[2]);
    assert_eq!(asked, expected, "the listed private name passes, the others are refused; {end:?}");

    let door_read: Option<Value> = node.state(&run).await.unwrap().result("doorRead").and_then(Result::ok);
    let door_state = node.door_state(&run).await;
    let llm = end.llm.as_ref().unwrap_or_else(|| panic!("the door's usage: {door_read:?}; {door_state}; {end:?}"));
    assert_eq!((llm.refusals.get("egressPrivate"), llm.refusals.get("egressHost")), (Some(&1), Some(&1)), "{llm:?}");
    let egress = end.egress.as_ref().unwrap_or_else(|| panic!("the door's egress: {door_read:?}; {door_state}"));
    let refused: Vec<(&str, u64)> = egress.refused_hosts.iter().map(|(host, n)| (host.as_str(), *n)).collect();
    assert_eq!((egress.tunnels, refused), (1, vec![(PUBLIC_ONLY, 1), (UNLISTED, 1)]));
    no_container_left().await;
    remove_egress_target();
    node.stop().await;
}

/// Asserts that `env`, a program's environment, has the four proxy variables at the door with `token`, and
/// `NO_PROXY` and `no_proxy` [`DIRECT`].
fn assert_proxies_at_the_door(env: &str, token: &str) {
    for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        let line = format!("{name}=http://run:{token}@door:8080");
        assert!(env.lines().any(|seen| seen == line), "{line} in {env}");
    }
    assert!(
        ["NO_PROXY", "no_proxy"].iter().all(|name| env.lines().any(|line| line == format!("{name}={DIRECT}"))),
        "{env}"
    );
}

/// Scenario: A command run with a profile, on Docker (sandbox-door-command). A `command` run of `sh` in the fake's
/// image, under a catalog with a door section and no LLM section, with the profile listing [`PRIVATE_OK`] alone, gets a
/// door without the LLM: the runner gives the program the
/// proxy variables at the door with the run token and none of the LLM's, and `curl` through them reaches the egress
/// test's server under that name while [`UNLISTED`] is refused. The end counts one tunnel, the refused name, and an
/// `llm` without requests, and names the door's outputs; the program's environment holds no part of the test's key.
async fn a_command_runs_egress_goes_through_its_door() {
    start_egress_target();
    let profile = json!({"e2e": {"marks": ["exit"], "hosts": [{"host": PRIVATE_OK, "port": 8080, "private": true}]}});
    let node = Node::with_config(json!({}), None, json!({"egress": profile})).await;
    let urls = [PRIVATE_OK, UNLISTED].map(|name| format!("http://{name}:8080/"));
    let script = format!(
        "env > /out/env.txt; for url in {}; do printf '%s %s\\n' \"$url\" \"$(curl -s -p -o /dev/null --max-time 20 \
         -w '%{{http_connect}} %{{http_code}}' \"$url\")\" >> /out/egress.txt; done",
        urls.join(" ")
    );
    let extra = json!({"egress": "e2e"});
    let run = node.run_with("command-egress", "fake-claude", &["sh", "-c", &script], None, extra).await;

    let end = node.end(&run).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}");
    let outputs = end.outputs.as_deref().unwrap();
    let read = async |path: &str| {
        let file = node.outputs.read_file(outputs, path).await.unwrap();
        file.map(|file| String::from_utf8(file.contents).unwrap()).unwrap_or_default()
    };
    let secret: Value = node.state(&run).await.unwrap().result("secret").unwrap().unwrap();
    assert_eq!(secret.as_object().unwrap().len(), 1, "the token only: {secret}");
    let token = secret["token"].as_str().unwrap();
    let env = read("/out/env.txt").await;
    assert_proxies_at_the_door(&env, token);
    assert!(!env.lines().any(|line| line.starts_with("ANTHROPIC_BASE_URL=")), "none of the LLM's: {env}");
    assert!(!env.contains(&format!("ANTHROPIC_API_KEY={token}")), "{env}");
    assert!(!env.contains(TEST_KEY), "{env}");
    let asked = read("/out/egress.txt").await;
    assert_eq!(asked, format!("{} 200 200\n{} 403 000\n", urls[0], urls[1]), "{end:?}");

    let door_state = node.door_state(&run).await;
    let llm = end.llm.as_ref().unwrap_or_else(|| panic!("the door's usage: {door_state}; {end:?}"));
    assert!(llm.requests.is_empty() && llm.models.is_empty(), "{llm:?}");
    assert_eq!((llm.refusals.get("egressHost"), llm.cost_nano_usd), (Some(&1), 0), "{llm:?}");
    let egress = end.egress.as_ref().unwrap_or_else(|| panic!("the door's egress: {door_state}"));
    let refused: Vec<(&str, u64)> = egress.refused_hosts.iter().map(|(host, n)| (host.as_str(), *n)).collect();
    assert_eq!((egress.tunnels, refused), (1, vec![(UNLISTED, 1)]));
    assert!(end.door_outputs.is_some(), "{end:?}");
    no_container_left().await;
    remove_egress_target();
    node.stop().await;
}

/// `DockerRuntime` on a node that is killed before its first door has its files: that start runs the door as the node
/// does, without writing a file, and is then cut off, as Docker sees the end of a killed node, and never returns.
struct KilledAtTheDoor {
    docker: DockerRuntime,
    killed: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl ContainerRuntime for KilledAtTheDoor {
    async fn start_with_files(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        if !name.starts_with(&format!("{AGENT_PREFIX}door-")) {
            return self.docker.start_with_files(name, files).await;
        }
        let mut start = tokio::process::Command::new(cli())
            .args(["start", "-a", "-i", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        while self.docker.inspect(name).await? != ContainerStatus::Running {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        start.kill().await.unwrap();
        self.killed.store(true, Ordering::SeqCst);
        std::future::pending().await
    }

    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.docker.create(spec).await
    }
    async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        self.docker.copy_in(name, files).await
    }
    async fn make_dirs(&self, name: &str, dirs: &[CopyDir]) -> Result<(), ContainerError> {
        self.docker.make_dirs(name, dirs).await
    }
    async fn start(&self, name: &str) -> Result<(), ContainerError> {
        self.docker.start(name).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.docker.inspect(name).await
    }
    async fn has_label(&self, name: &str, label: &Label) -> Result<Option<bool>, ContainerError> {
        self.docker.has_label(name, label).await
    }
    async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError> {
        self.docker.logs(name, tail_lines).await
    }
    async fn logs_since(&self, name: &str, from: Option<LogCursor>, max: u32) -> Result<LogPage, ContainerError> {
        self.docker.logs_since(name, from, max).await
    }
    async fn logs_tail(&self, name: &str, max: u32) -> Result<Vec<FollowedLine>, ContainerError> {
        self.docker.logs_tail(name, max).await
    }
    async fn follow_logs(&self, name: &str, from: Option<LogCursor>) -> Result<LogFollow, ContainerError> {
        self.docker.follow_logs(name, from).await
    }
    async fn copy_out(&self, name: &str, path: &str, limits: CopyLimits) -> Result<CopyOut, ContainerError> {
        self.docker.copy_out(name, path, limits).await
    }
    async fn stop(&self, name: &str, grace: Duration) -> Result<(), ContainerError> {
        self.docker.stop(name, grace).await
    }
    async fn remove(&self, name: &str) -> Result<(), ContainerError> {
        self.docker.remove(name).await
    }
    async fn list(&self, label: &Label) -> Result<Vec<ContainerSummary>, ContainerError> {
        self.docker.list(label).await
    }
    async fn ensure_network(&self, spec: &NetworkSpec) -> Result<(), ContainerError> {
        self.docker.ensure_network(spec).await
    }
    async fn remove_network(&self, name: &str) -> Result<NetworkRemoval, ContainerError> {
        self.docker.remove_network(name).await
    }
    async fn inspect_network(&self, name: &str) -> Result<Option<NetworkInfo>, ContainerError> {
        self.docker.inspect_network(name).await
    }
    async fn ensure_volume(&self, spec: &VolumeSpec) -> Result<(), ContainerError> {
        self.docker.ensure_volume(spec).await
    }
    async fn sweep(&self, label: &Label) -> Result<Swept, ContainerError> {
        self.docker.sweep(label).await
    }
    async fn info(&self) -> Result<RuntimeInfo, ContainerError> {
        self.docker.info().await
    }
}

/// Scenario: A door that is killed, on Docker. The program of a command run with a profile has started, and `docker
/// kill` ends its door: the run completes, and its end says that what the door counted may not be all.
async fn a_killed_doors_counts_are_marked_incomplete() {
    create_egress_network();
    let more = json!({"egress": {"e2e": {"marks": ["exit"], "hosts": [{"host": PRIVATE_OK}]}}});
    let node = Node::with_config(json!({}), None, more).await;
    let argv = ["sh", "-c", "echo started; sleep 5"];
    let run = node.run_with("door-killed", "command", &argv, None, json!({"egress": "e2e"})).await;
    let mut transcript = node.transcript("door-killed", 1).await;
    let started = async {
        while let Some(item) = transcript.next().await {
            let line = item.unwrap_or_else(|e| panic!("the transcript failed: {e}"));
            if serde_json::from_str::<Value>(&line.line).unwrap()["text"] == "started" {
                return;
            }
        }
        panic!("the transcript ended before the program started");
    };
    tokio::time::timeout(secs(90), started).await.expect("the program starts");
    let (door, _) = container_of(&format!("{AGENT_PREFIX}door-")).expect("the door");
    let killed = docker_blocking(&["kill", &door]);
    assert!(killed.ok(), "{}", killed.text);

    let end = node.end(&run).await;
    let door_state = node.door_state(&run).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{door_state}; {end:?}");
    assert!(end.llm.is_some() && end.counts_incomplete, "{door_state}; {end:?}");
    no_container_left().await;
    let removed = docker_blocking(&["network", "rm", EGRESS]);
    assert!(removed.ok(), "{}", removed.text);
    node.stop().await;
}

/// Scenarios: The models that the pinned Claude Code asks for, and Thoughts that are not kept. In the `claude-code`
/// image, without a network, `claude_code.mjs` puts a made-up LLM behind the image's own runner and door, whose first
/// answer calls a subagent by each model name and each built-in type.
///
/// - By itself Claude Code asks for a model of its own for `sonnet`, `haiku` and `fable`. A door that lets only opus
///   through refuses these three.
/// - The runner points the names at the run's model, so all of the subagents ask for that one, and at a model of the
///   name that the run names too.
/// - For Claude Opus 4.6 it sends the beta `context-1m-2025-08-07` with a subagent of another name, and for the others
///   no beta that the guide's catalog lacks. A door without that beta refuses these three.
/// - With `keepThoughts: false` no thought of the LLM is in the log or `/out`, and Claude Code goes on from the
///   session, with its calls and its answer and without any thinking block, redacted ones included.
/// - It goes on so too after it compacted the session by itself: with the summary, and with the call that it preserved.
async fn the_pinned_claude_code_asks_for_the_models_of_its_run() {
    let node = Node::start().await;
    let inputs = json!({"inputs": {"claude_code.mjs": include_str!("claude_code.mjs")}});
    let run = node.run_with("models", "claude-code", &["node", "/in/claude_code.mjs"], None, inputs).await;
    let end = node.end(&run).await;
    let outputs = end.outputs.as_deref().unwrap();
    let read = async |path: &str| {
        let file = node.outputs.read_file(outputs, path).await.unwrap();
        file.map(|file| String::from_utf8(file.contents).unwrap()).unwrap_or_default()
    };
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}\n{}", read("/out/transcript.jsonl").await);
    let report: Value = serde_json::from_str(&read("/out/report.json").await).unwrap();
    let (opus, haiku, older) = ("claude-opus-5-5", "claude-haiku-5-5", "claude-opus-4-6");
    let expected = json!({
        "byItself": {"code": 0, "main": [opus], "betas": [], "thinks": true,
            "subagents": ["claude-fable-5-2", haiku, opus, "claude-sonnet-5-5"]},
        "refused": {"main": [opus], "subagents": [opus], "betas": [], "refusals": {"model": 3}, "complete": true},
        "oneModel": {"outcome": "completed", "main": [opus], "subagents": [opus], "betas": [], "refusals": {},
            "complete": true},
        "twoModels": {"outcome": "completed", "main": [opus], "subagents": [haiku, opus], "betas": [], "refusals": {},
            "complete": true},
        "withoutBeta": {"outcome": "completed", "main": [older], "subagents": [older], "betas": [],
            "refusals": {"beta": 3}, "complete": true},
        "withBeta": {"outcome": "completed", "main": [older], "subagents": [older],
            "betas": ["context-1m-2025-08-07"], "refusals": {}, "complete": true},
        "kept": {"log": false, "out": false},
        "goesOn": {"code": 0, "thinks": false, "calls": 7, "results": 7, "answered": true},
        "compacted": {"outcome": "completed", "summaries": 1, "kept": false, "code": 0, "thinks": false, "calls": 1,
            "results": 1, "answered": true, "summary": true, "parts": [3]}
    });
    assert_eq!(report, expected);
    no_container_left().await;
    node.stop().await;
}

/// The id of the container whose name starts with `prefix`, running or not, and its state; `None` when there is none.
fn container_of(prefix: &str) -> Option<(String, String)> {
    let filter = format!("name=^{prefix}");
    let found = docker_blocking(&["ps", "-a", "--no-trunc", "--filter", &filter, "--format", "{{.ID}} {{.State}}"]);
    assert!(found.ok(), "{}", found.text);
    let line = found.text.lines().next()?;
    line.split_once(' ').map(|(id, state)| (id.to_owned(), state.to_owned()))
}

/// Scenario: A node killed while a run's door starts, on Docker. The first node, on a runtime of its own that ends with
/// everything in it, is lost between the start of the door and the write of its files: the door ends without its
/// command. A second node on the same store takes the run over after the lease: it makes the door again, with its
/// files, and the agent, which waited for it, reaches the listed name and completes in the container it started in.
async fn a_node_killed_before_its_door_has_its_files_loses_no_run() {
    start_egress_target();
    let more = json!({"egress": {"e2e": {"marks": ["exit"],
        "hosts": [{"host": PRIVATE_OK, "port": 8080, "private": true}]}}});
    let dir = Arc::new(tempfile::tempdir().unwrap());
    let connect = || DockerRuntime::connect().unwrap_or_else(|e| panic!("a Docker connection: {e}"));
    let script = format!(
        "echo ran >> /out/runs.txt; \
         curl -s -p -o /dev/null --max-time 20 -w '%{{http_code}}' http://{PRIVATE_OK}:8080/ \
         > /out/egress.txt; sleep 5"
    );

    let first = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let killed = Arc::new(AtomicBool::new(false));
    let runtime = Arc::new(KilledAtTheDoor { docker: connect(), killed: Arc::clone(&killed) });
    let (node_dir, node_more) = (Arc::clone(&dir), more.clone());
    let started = first.spawn(async move {
        let node = Node::open(node_dir, runtime, json!({}), None, node_more).await;
        let extra = json!({"egress": "e2e"});
        let run = node.run_with("door-lost", "fake-claude", &["sh", "-c", &script], None, extra).await;
        (node, run)
    });
    let (lost_node, run) = started.await.unwrap();
    eventually("the kill at the door's start", secs(60), async || Ok(killed.load(Ordering::SeqCst).then_some(())))
        .await;
    first.shutdown_background();
    drop(lost_node);
    let door = format!("{AGENT_PREFIX}door-");
    let lost_door = eventually("the door ended without its files", secs(30), async || {
        Ok(container_of(&door).and_then(|(id, state)| (state == "exited").then_some(id)))
    })
    .await;

    let node = Node::open(dir, Arc::new(connect()), json!({}), None, more).await;
    eventually("the door made again", secs(90), async || {
        Ok(container_of(&door).filter(|(id, state)| *id != lost_door && state == "running").map(|_| ()))
    })
    .await;
    let end = node.end(&run).await;
    let door_state = node.door_state(&run).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{door_state}; {end:?}");
    let outputs = end.outputs.as_deref().unwrap();
    for (path, contents) in [("/out/runs.txt", "ran\n"), ("/out/egress.txt", "200")] {
        let file = node.outputs.read_file(outputs, path).await.unwrap().unwrap_or_else(|| panic!("no {path}"));
        assert_eq!(String::from_utf8(file.contents).unwrap(), contents, "{path}");
    }
    assert_eq!(end.egress.as_ref().map(|egress| egress.tunnels), Some(1), "{door_state}");
    no_container_left().await;
    remove_egress_target();
    node.stop().await;
}

/// Makes the egress network anew and starts the egress test's server on it, answering `ok` on port 8080 under
/// [`PRIVATE_OK`] and [`PUBLIC_ONLY`].
fn start_egress_target() {
    let label = format!("{}={}", CONTAINER_LABEL.0, CONTAINER_LABEL.1);
    create_egress_network();
    let serve = "require('http').createServer((request, response) => response.end('ok')).listen(8080)";
    let image = AGENT_IMAGES.iter().find(|(target, _)| *target == "claude-code").unwrap().1;
    let started = docker_blocking(&[
        "run",
        "-d",
        "--name",
        EGRESS_TARGET,
        "--label",
        &label,
        "--network",
        EGRESS,
        "--network-alias",
        PRIVATE_OK,
        "--network-alias",
        PUBLIC_ONLY,
        "--entrypoint",
        "node",
        image,
        "-e",
        serve,
    ]);
    assert!(started.ok(), "{}", started.text);
}

/// Removes the egress test's server and the egress network.
fn remove_egress_target() {
    let removed = docker_blocking(&["rm", "-f", EGRESS_TARGET]);
    assert!(removed.ok(), "{}", removed.text);
    let removed = docker_blocking(&["network", "rm", EGRESS]);
    assert!(removed.ok(), "{}", removed.text);
}

/// The value of the MCP server's secret in the node's secret folder, which the folder holds with whitespace at both ends.
const REMOTE_SECRET: &str = "e2e-remote-token";

/// Scenario: The door gets the servers, on Docker. The catalog's MCP server `remote` is at a `.invalid` host, with the
/// secret `remote-token` and the tool `search`; a run that asks for `remote/search` gives its door the secret, trimmed,
/// as `/in/mcp-remote.key`, and Claude Code's MCP config the server `door` with the run token. The fake `claude` asks
/// it as Claude Code would: `tools/list` lists no tool, as the server cannot be reached; a call of `remote__search` is
/// a tool error naming the cause; one of `remote__other` is refused (`-32602`). The end counts the call, its error and
/// the refusal. A working call is the door's own tests', as a server in Docker would need a certificate the door trusts.
async fn a_runs_tools_go_through_its_doors_mcp() {
    create_egress_network();
    let mcp = json!({"remote": {"url": "https://mcp.invalid/mcp", "secret": "remote-token",
        "tools": {"search": {"marks": []}}}});
    let node = Node::with_config(json!({}), Some(llm_section()), json!({"mcp": mcp})).await;
    let spec = json!({"harness": {"kind": "claudeCode"}, "image": "fake-claude", "tools": ["remote/search"],
        "prompt": "Use the tools mcp remote__search remote__other"});
    let run = FlowRun::named("mcp");
    let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("e2e", ["agents"]));
    assert!(run.start(&node.system, request).await.unwrap().created());

    let filter = format!("name=^{AGENT_PREFIX}door-");
    let key = eventually("the door's key file", secs(60), async || {
        let running =
            docker_blocking(&["ps", "--filter", &filter, "--filter", "status=running", "--format", "{{.Names}}"]);
        let Some(door) = running.text.split_whitespace().next().filter(|_| running.ok()) else { return Ok(None) };
        let read = docker_blocking(&["exec", door, "cat", "/in/mcp-remote.key"]);
        Ok(read.ok().then_some(read.text))
    })
    .await;
    assert_eq!(key, REMOTE_SECRET, "the secret, trimmed at both ends");

    let end = node.end(&run).await;
    let outputs = end.outputs.as_deref().unwrap_or_else(|| panic!("the agent ran: {end:?}"));
    let read = async |path: &str| {
        let file = node.outputs.read_file(outputs, path).await.unwrap();
        file.map(|file| String::from_utf8(file.contents).unwrap()).unwrap_or_default()
    };
    let secret: Value = node.state(&run).await.unwrap().result("secret").unwrap().unwrap();
    let token = secret["token"].as_str().unwrap();
    let config: Value = serde_json::from_str(&read("/out/mcp-config.json").await).unwrap();
    let door =
        json!({"type": "http", "url": "http://door:8080/mcp", "headers": {"Authorization": format!("Bearer {token}")}});
    assert_eq!(config["mcpServers"]["door"], door, "{config}");
    assert!(config["mcpServers"]["cicada"].is_object(), "{config}");
    let mcp_err = read("/out/mcp.err").await;
    let answers: Value = serde_json::from_str(&read("/out/mcp.json").await)
        .unwrap_or_else(|e| panic!("the fake's answers: {e}; {mcp_err}; {end:?}"));
    let methods: Vec<(&str, u64)> = answers
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["method"].as_str().unwrap(), a["status"].as_u64().unwrap()))
        .collect();
    assert_eq!(methods, [("initialize", 200), ("tools/list", 200), ("tools/call", 200), ("tools/call", 200)]);
    assert_eq!(answers[1]["body"]["result"]["tools"], json!([]), "the server cannot be reached: {answers}");
    let called = &answers[2]["body"]["result"];
    assert_eq!(called["isError"], true, "{answers}");
    let text = called["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.starts_with("the door could not call remote__search: "), "{text}");
    assert_eq!(answers[3]["body"]["error"]["code"], -32602, "{answers}");

    let door_read: Option<Value> = node.state(&run).await.unwrap().result("doorRead").and_then(Result::ok);
    let door_state = node.door_state(&run).await;
    let calls = end.mcp.as_ref().unwrap_or_else(|| panic!("the door's calls: {door_read:?}; {door_state}; {end:?}"));
    let search = calls.tools["remote/search"];
    assert_eq!((calls.tools.len(), search.calls, search.errors), (1, 1, 1), "{calls:?}");
    assert_eq!(end.llm.as_ref().unwrap().refusals.get("mcpTool"), Some(&1), "{end:?}");
    no_container_left().await;
    let removed = docker_blocking(&["network", "rm", EGRESS]);
    assert!(removed.ok(), "{}", removed.text);
    node.stop().await;
}

/// The route's secret of the app tools test, 64 hex digits, in the node's secret folder as [`APP_SECRET_NAME`].
const APP_SECRET: &str = "9e2d4c6b8a0f1e3d5c7b9a8f6e4d2c0b1a3f5e7d9c8b6a4f2e0d1c3b5a7f9e8d";

/// The name of the app's secret, which the catalog's app section and the route both name.
const APP_SECRET_NAME: &str = "app-tools";

/// The desk of the app's tools of the test, `e2e.echo-desk/desk`: it answers `echo` with its `query` and the run that
/// asked, and any other tool with the error `no such order`; it keeps the names of the tools asked.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct EchoDesk(String);

impl ActorRef for EchoDesk {
    const TYPE: &'static str = "e2e.echo-desk";
    type Message = EchoDeskMsg;
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum EchoDeskMsg {
    /// A call of the tool `tool` by the run `run` with `input`.
    Ask { tool: String, run: String, input: Value, reply: ReplyRoute<ToolReply> },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
struct EchoDeskState {
    asked: Vec<String>,
}

struct EchoDeskActor;

impl Actor for EchoDeskActor {
    type Ref = EchoDesk;
    type State = EchoDeskState;

    async fn handle(&self, turn: &mut Turn<Self>, message: EchoDeskMsg) -> HandlerResult {
        let EchoDeskMsg::Ask { tool, run, input, reply } = message;
        let answer = match tool.as_str() {
            "echo" => {
                let query = input["query"].as_str().unwrap_or_default();
                ToolReply::Result { value: Value::String(format!("{query} from {run}")) }
            }
            _ => ToolReply::Error { message: "no such order".into() },
        };
        turn.state_mut().asked.push(tool);
        reply.send(turn, &answer).await?;
        Ok(())
    }
}

/// The app's tools of the test: `echo`, `lookup` and `other`, each a message to the [`EchoDesk`]; `other` is not the
/// run's.
fn desk_tools(system: &ActorSystem) -> ActorTools {
    let schema = json!({"type": "object", "properties": {"query": {"type": "string"}}});
    ["echo", "lookup", "other"].into_iter().fold(ActorTools::new(system.clone()), |tools, name| {
        let def = ToolDef::new(name, format!("The {name} tool"), schema.clone()).unwrap();
        tools
            .tool(def, Duration::from_secs(30), |call: &ToolCall, reply| {
                let (tool, run, input) = (call.tool.clone(), call.run.to_string(), call.input.clone());
                Ok((EchoDesk("desk".into()), EchoDeskMsg::Ask { tool, run, input, reply }))
            })
            .unwrap()
    })
}

/// Scenario: The app's tools through the door, on Docker. The test process serves the node's tool route
/// (`AgentRuns::tools_router`) with the `ActorTools` of [`desk_tools`] on a port of the Mac's loopback, which the door
/// reaches at `host.docker.internal`, the name Docker Desktop and OrbStack give the host; another Docker needs that
/// name. The catalog's app section names that URL over plain HTTP, the secret `app-tools` the route has too, and the
/// tools `echo` and `lookup`. A run that asks for both gives its door the server `app` at the run's route: the fake
/// `claude` lists only `app__echo` and `app__lookup`, calls `app__echo` and gets the desk's answer with the run's
/// address, and calls `app__lookup` and gets the desk's error reply as a tool error; `app__other` is refused (`-32602`)
/// and never reaches the app. The end counts the calls under `app/echo` and `app/lookup`, with no error: the door
/// counts only its own, and `lookup`'s is the app's.
async fn the_apps_tools_go_through_its_doors_mcp() {
    create_egress_network();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = json!({"url": format!("http://host.docker.internal:{port}/"), "secret": APP_SECRET_NAME,
        "tools": {"echo": {"marks": []}, "lookup": {"marks": []}}});
    let node = Node::with_config(json!({}), Some(llm_section()), json!({"app": app})).await;
    let desk = EchoDesk("desk".into());
    node.system.create(&desk, &EchoDeskState::default()).await.unwrap();
    let provider: Arc<dyn ToolProvider> = Arc::new(desk_tools(&node.system));
    let router = node.runs.tools_router(provider, APP_SECRET_NAME);
    let server = tokio::spawn(async move { axum::serve(listener, router).await });
    let spec = json!({"harness": {"kind": "claudeCode"}, "image": "fake-claude", "tools": ["app/echo", "app/lookup"],
        "prompt": "Use the tools mcp app__echo app__lookup app__other"});
    let run = FlowRun::named("app-tools");
    let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("e2e", ["agents"]));
    assert!(run.start(&node.system, request).await.unwrap().created());

    let end = node.end(&run).await;
    let outputs = end.outputs.as_deref().unwrap_or_else(|| panic!("the agent ran: {end:?}"));
    let read = async |path: &str| {
        let file = node.outputs.read_file(outputs, path).await.unwrap();
        file.map(|file| String::from_utf8(file.contents).unwrap()).unwrap_or_default()
    };
    let mcp_err = read("/out/mcp.err").await;
    let answers: Value = serde_json::from_str(&read("/out/mcp.json").await)
        .unwrap_or_else(|e| panic!("the fake's answers: {e}; {mcp_err}; {end:?}"));
    let listed: Vec<&str> =
        answers[1]["body"]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    let door_state = node.door_state(&run).await;
    assert_eq!(listed, ["app__echo", "app__lookup"], "only the run's tools: {answers}; {door_state}");
    let called = &answers[2]["body"]["result"];
    assert_eq!(called["isError"], Value::Null, "{answers}");
    assert_eq!(called["content"][0]["text"], "cicada from e2e.agent-run/app-tools", "{answers}");
    let looked_up = &answers[3]["body"]["result"];
    assert_eq!(looked_up["isError"], true, "{answers}");
    assert_eq!(looked_up["content"][0]["text"], "no such order", "{answers}");
    assert_eq!(answers[4]["body"]["error"]["code"], -32602, "{answers}");
    let asked = node.system.get_actor(&desk.address().unwrap()).await.unwrap().expect("the desk").state;
    assert_eq!(asked["asked"], json!(["echo", "lookup"]), "app__other never reached the app");

    let door_read: Option<Value> = node.state(&run).await.unwrap().result("doorRead").and_then(Result::ok);
    let calls = end.mcp.as_ref().unwrap_or_else(|| panic!("the door's calls: {door_read:?}; {door_state}; {end:?}"));
    let (echo, lookup) = (calls.tools["app/echo"], calls.tools["app/lookup"]);
    assert_eq!(calls.tools.len(), 2, "{calls:?}");
    assert_eq!(
        (echo.calls, echo.errors, lookup.calls, lookup.errors),
        (1, 0, 1, 0),
        "the reply's error is the app's, not the door's: {calls:?}"
    );
    no_container_left().await;
    server.abort();
    let removed = docker_blocking(&["network", "rm", EGRESS]);
    assert!(removed.ok(), "{}", removed.text);
    node.stop().await;
}

/// Scenario: One run feeds the next. A command run writes `/out/result.json`; a second run names it as its stored
/// input `prev.json`, and its program reads it at `/in/prev.json`, mode 644, and copies it into its own result.
async fn one_run_feeds_the_next() {
    let node = Node::start().await;
    let schema = json!({"type": "object", "required": ["n"], "properties": {"n": {"type": "integer"}}});
    let write = r#"printf '{"n":7}' > /out/result.json"#;
    let first = node.run("producer", "command", &["sh", "-c", write], Some(schema)).await;
    let end = node.end(&first).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}");
    let outputs = end.outputs.clone().expect("the producer's outputs");
    let record = node.outputs.read_file(&outputs, "/cicada/run.json").await.unwrap().expect("the producer's record");
    assert_eq!(serde_json::from_slice::<Value>(&record.contents).unwrap(), json!({"format": 1, "marks": {}}));

    let script = r#"printf '{"copied":%s,"mode":"%s"}' "$(cat /in/prev.json)" "$(stat -c %a /in/prev.json)" \
        > /out/result.json"#;
    let stored = json!({"storedInputs": {"prev.json": {"outputs": outputs, "path": "result.json"}}});
    let second = node.run_with("consumer", "command", &["sh", "-c", script], None, stored).await;
    let end = node.end(&second).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}");
    let consumer = end.outputs.as_deref().expect("the consumer's outputs");
    let result = node.outputs.read_file(consumer, "/out/result.json").await.unwrap().expect("the consumer's result");
    let result: Value = serde_json::from_slice(&result.contents).unwrap();
    assert_eq!(result, json!({"copied": {"n": 7}, "mode": "644"}));
    no_container_left().await;
    node.stop().await;
}
