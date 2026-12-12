//! The agent run of `cicada-agents` on real Docker, with the images of `images/agent/Dockerfile` that the suite builds
//! at its start (`AGENT_IMAGES`), and the fake `claude` of `e2e/images/fake-claude` (`FAKE_CLAUDE_IMAGE`): in the test
//! process, a node on a SQLite file hosts `AgentRuns` and its doors with `DockerRuntime`, a `FolderOutputStore` and a
//! folder of secrets, on real time, and each test starts one run: a command run, or a Claude Code run of the fake with
//! its door on an egress network the test makes with the suite's label. An agent container and a door carry no label
//! of their own, so everything is named `cicada-rs-e2e-agent-*` (a door `cicada-rs-e2e-agent-door-*`), its run's
//! network too: the hooks remove that, and the suite's teardown too.

use std::sync::Arc;
use std::time::Duration;

use cicada::ActorRef;
use cicada::runtime::ActorSystem;
use cicada::store::{SqliteOptions, Store};
use cicada_actors::{FlowMsg, FlowRun, FlowState, FlowStatus};
use cicada_agents::{
    AgentRun, AgentRuns, Author, Catalog, CatalogConfig, FolderSecrets, PatchState, RunEnd, RunOutcome, RunRequest,
    RunSpec, Runs, Transcript,
};
use cicada_containers::{ContainerSettings, DockerRuntime, FolderOutputStore, OutputStore};
use cicada_e2e::cluster::eventually;
use cicada_e2e::docker::{AGENT_IMAGES, FAKE_CLAUDE_IMAGE, docker_blocking};
use cicada_e2e::{
    AGENT_PREFIX, CONTAINER_LABEL, Class, agent_containers, agent_networks, remove_agent_leftovers, step,
};
use futures::StreamExt;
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
                step!(a_claude_code_runs_door_answers_on_its_run_network_only),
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
    _dir: TempDir,
}

impl Node {
    async fn start() -> Node {
        Node::with_mounts(json!({})).await
    }

    /// A node whose catalog has `mounts`.
    async fn with_mounts(mounts: Value) -> Node {
        Node::with_catalog(mounts, None).await
    }

    /// A node whose catalog has `mounts` and the LLM section `llm`, with the image `fake-claude` and a secret folder
    /// that holds the door's key.
    async fn with_catalog(mounts: Value, llm: Option<Value>) -> Node {
        let dir = tempfile::tempdir().unwrap();
        let mut images: serde_json::Map<String, Value> = AGENT_IMAGES
            .iter()
            .map(|(target, tag)| ((*target).to_owned(), json!({"reference": tag, "pull": "never"})))
            .collect();
        images.insert("fake-claude".into(), json!({"reference": FAKE_CLAUDE_IMAGE, "pull": "never"}));
        let limits = json!({"time": "PT2M", "cpuMillis": 1000, "memoryBytes": 1u64 << 30, "outputBytes": 10u64 << 20});
        let mut config = json!({"images": images, "mounts": mounts, "limits": {"default": limits, "max": limits}});
        if let Some(llm) = llm {
            config["llm"] = llm;
        }
        let config: CatalogConfig = serde_json::from_value(config).unwrap();
        let secrets = dir.path().join("secrets");
        std::fs::create_dir(&secrets).unwrap();
        std::fs::write(secrets.join("anthropic-key"), format!("{TEST_KEY}\n")).unwrap();
        let mut settings = ContainerSettings::new(AGENT_PREFIX).unwrap();
        settings.poll_interval = Duration::from_millis(500);
        let runtime = DockerRuntime::connect().unwrap_or_else(|e| panic!("a Docker connection: {e}"));
        let outputs = Arc::new(FolderOutputStore::new(dir.path().join("outputs")));
        let runs = AgentRuns::<E2eRuns>::new(
            Arc::new(Catalog::new(config).unwrap()),
            Arc::new(runtime),
            settings,
            Arc::clone(&outputs) as Arc<dyn OutputStore>,
        )
        .with_secrets(Arc::new(FolderSecrets::new(secrets)));
        let store = Store::sqlite(dir.path().join("actors.db"), SqliteOptions::default()).await.unwrap();
        let system: ActorSystem =
            ActorSystem::builder(store).host(runs.flow()).host(runs.containers()).host(runs.door()).build();
        system.start().await.unwrap();
        Node { system, runs, outputs, _dir: dir }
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
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=E2E", "-c", "user.email=e2e@example.com", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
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

    let script = "echo two >> a.txt && echo new > b.txt \
        && setsid sh -c 'sleep 2; echo late > /work/late.txt; echo late > /out/late.txt' > /dev/null 2>&1 &";
    let spec = json!({"harness": {"kind": "command", "argv": ["sh", "-c", script]}, "image": "command",
        "prompt": "Change", "mounts": ["repo"], "checkout": {"mount": "repo", "commit": commit}, "changes": true});
    let run = FlowRun::named("changes");
    let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("e2e", ["agents"]));
    assert!(run.start(&node.system, request).await.unwrap());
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

/// The operator's egress network of the door test, made by the test with the suite's label, so the suite's teardown
/// removes it too.
const EGRESS: &str = "cicada-rs-e2e-egress";

/// The catalog's LLM section of the door test: the suite's door image, one model, and the key in `anthropic-key`.
fn llm_section() -> Value {
    let price = json!({"input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
        "serverToolRequest": 0.01, "contextTokens": 1_000_000});
    let door = AGENT_IMAGES.iter().find(|(target, _)| *target == "door").unwrap().1;
    json!({
        "image": {"reference": door, "pull": "never"},
        "upstream": "https://api.anthropic.com",
        "keySecret": "anthropic-key",
        "egressNetwork": EGRESS,
        "models": {"claude-opus-5-5": price},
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
    docker_blocking(&["network", "rm", EGRESS]);
    let created = docker_blocking(&["network", "create", "--label", &label, EGRESS]);
    assert!(created.ok(), "{}", created.text);
    let node = Node::with_catalog(json!({}), Some(llm_section())).await;
    let spec = json!({"harness": {"kind": "claudeCode"}, "image": "fake-claude", "prompt": "Ask the door"});
    let run = FlowRun::named("door");
    let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("e2e", ["agents"]));
    assert!(run.start(&node.system, request).await.unwrap());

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
    let llm = end.llm.as_ref().unwrap_or_else(|| panic!("the door's usage: {door_read:?}; {end:?}"));
    let refused: Vec<(&str, u64)> = llm.refusals.iter().map(|(rule, n)| (rule.as_str(), *n)).collect();
    assert_eq!(refused, [("path", 1), ("token", 1)], "{llm:?}");
    assert!(llm.requests.is_empty() && llm.models.is_empty(), "{llm:?}");
    assert_eq!((llm.cost_nano_usd, llm.budget_exceeded), (0, false));
    let usage = node.outputs.read_file(&door, "/out/usage.json").await.unwrap().expect("the door's usage.json");
    let usage: Value = serde_json::from_slice(&usage.contents).unwrap();
    assert_eq!(usage["format"], 1, "kept under the door's name: {usage}");
    no_container_left().await;
    let removed = docker_blocking(&["network", "rm", EGRESS]);
    assert!(removed.ok(), "{}", removed.text);
    node.stop().await;
}
