//! The scratch step of `sandbox-real-run` (design, decision 1): Claude Code runs through the door against the real
//! Anthropic API, one per step, on this machine's Docker. Kept uncompiled as
//! `openspec/changes/sandbox-real-run/recording-step.rs`; to run it, copy it to `e2e/tests/suite/real_run.rs`, add
//! `mod real_run;` and `real_run::class()` to `main.rs`, and run one step at a time:
//! `CICADA_E2E=1 CICADA_E2E_ONLY=RealRunRecording::real_run_a cargo test -p cicada-e2e -- --nocapture`.
//!
//! The real key is read only by `FolderSecrets` on `~/.config/cicada`, as `anthropic.key`; nothing here reads, copies
//! or prints it. Everything a run leaves (the node's SQLite file, the output store with the agent's and the door's
//! `/out`, the door's log, the end) goes to `real-run/<step>/` under the session's scratch folder, outside the
//! repository.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cicada::prelude::*;
use cicada::runtime::ActorSystem;
use cicada::store::{SqliteOptions, Store};
use cicada_actors::{FlowRun, FlowState, FlowStatus};
use cicada_agents::{AgentRun, AgentRuns, Author, Catalog, CatalogConfig, FolderSecrets, RunEnd, RunRequest, Runs};
use cicada_containers::{ContainerSettings, DockerRuntime, FolderOutputStore, OutputStore};
use cicada_e2e::docker::{AGENT_IMAGES, docker_blocking};
use cicada_e2e::{AGENT_PREFIX, CONTAINER_LABEL, Class, remove_agent_leftovers, step};
use serde_json::{Value, json};

pub fn class() -> Class {
    Class {
        before_all: Some(step!(remove_containers).1),
        after_all: Some(step!(remove_containers).1),
        ..Class::new(
            "RealRunRecording",
            vec![
                step!(real_run_command),
                step!(real_run_a),
                step!(real_run_b),
                step!(real_run_c),
                step!(real_run_d),
            ],
        )
    }
}

async fn remove_containers() {
    remove_agent_leftovers();
}

/// Where each step keeps what its run leaves: outside the repository. This is the recording session's scratch folder;
/// a rerun sets its own scratch folder here.
const SCRATCH: &str = "/private/tmp/claude-501/s/382925752517/scratchpad/real-run";

/// The egress network of the door, with the suite's label.
const EGRESS: &str = "cicada-rs-e2e-egress";

/// A run's time limit (decision 1).
const TIME: &str = "PT5M";

/// How long the step waits for a run's end: past `PT5M`, the door's start and the run's cleanup.
const WAIT: Duration = Duration::from_secs(420);

struct RecordedRuns;

impl Runs for RecordedRuns {
    const TYPE: &'static str = "rec.agent-run";
    const CONTAINER_TYPE: &'static str = "rec.agent-container";
}

type Run = FlowRun<AgentRun<RecordedRuns>>;
type RunState = FlowState<RunRequest, RunEnd>;

/// The betas the pinned Claude Code sends (`llm.rs`'s rustdoc, from the first recording).
const BETAS: [&str; 10] = [
    "claude-code-20250219",
    "interleaved-thinking-2025-05-14",
    "context-management-2025-06-27",
    "per-turn-control-2026-07-01",
    "mid-conversation-tool-changes-2026-07-01",
    "thinking-token-count-2026-05-13",
    "effort-2025-11-24",
    "thinking-display-updates-2026-08-18",
    "advanced-tool-use-2025-11-20",
    "fallback-credit-2026-06-01",
];

/// The catalog's LLM section (decision 4): the prices of Anthropic's pricing page as fetched on 2026-12-13, Haiku 5.5
/// at its tier for prompts up to 100,000 tokens; web search $10 per 1,000.
fn llm_section() -> Value {
    let opus = json!({"input": 4, "output": 20, "cacheWrite5m": 5, "cacheWrite1h": 8, "cacheRead": 0.2,
        "serverToolRequest": 0.01, "contextTokens": 1_000_000});
    let haiku = json!({"input": 0.1, "output": 0.5, "cacheWrite5m": 0.125, "cacheWrite1h": 0.2, "cacheRead": 0.01,
        "serverToolRequest": 0.01, "contextTokens": 1_000_000});
    let door = AGENT_IMAGES.iter().find(|(target, _)| *target == "door").unwrap().1;
    json!({
        "image": {"reference": door, "pull": "never"},
        "upstream": "https://api.anthropic.com",
        "keySecret": "anthropic.key",
        "egressNetwork": EGRESS,
        "models": {"claude-opus-5-5": opus, "claude-haiku-5-5": haiku},
        "defaultModel": "claude-opus-5-5",
        "betas": BETAS,
        "budget": {"default": 0.1, "max": 0.4},
        "serverTools": {"web_search": {}}
    })
}

/// Runs git in `dir` without the machine's own config.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=Rec", "-c", "user.email=rec@example.com", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// The task's repository: one file of numbers, committed; its commit.
fn make_repo(dir: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(dir, &["init", "--quiet"]);
    std::fs::write(dir.join("numbers.txt"), "12\n7\n30\n1\n").unwrap();
    git(dir, &["add", "numbers.txt"]);
    git(dir, &["commit", "--quiet", "-m", "numbers"]);
    git(dir, &["rev-parse", "HEAD"])
}

/// The task's schema: the lines and the sum of `numbers.txt` (12 + 7 + 30 + 1 = 50 over 4 lines).
fn sum_schema() -> Value {
    json!({"type": "object", "required": ["lines", "sum"], "additionalProperties": false,
        "properties": {"lines": {"type": "integer"}, "sum": {"type": "integer"}}})
}

const SUM_PROMPT: &str = "Read the file numbers.txt in the working folder. Report, as your result, how many lines it \
    has and the sum of the numbers in it. Do nothing else.";

/// Makes the egress network anew, with the suite's label.
fn create_egress_network() {
    let label = format!("{}={}", CONTAINER_LABEL.0, CONTAINER_LABEL.1);
    docker_blocking(&["network", "rm", EGRESS]);
    let created = docker_blocking(&["network", "create", "--label", &label, EGRESS]);
    assert!(created.ok(), "{}", created.text);
}

/// Follows the logs of the run's door into `file` once its container runs, until it is gone.
fn follow_door_log(file: PathBuf) {
    std::thread::spawn(move || {
        let filter = format!("name=^{AGENT_PREFIX}door-");
        let started = Instant::now();
        while started.elapsed() < WAIT {
            let running = docker_blocking(&["ps", "--filter", &filter, "--format", "{{.Names}}"]);
            if let Some(door) = running.text.split_whitespace().next().filter(|_| running.ok()) {
                let out = std::fs::File::create(&file).unwrap();
                let err = out.try_clone().unwrap();
                let _ = std::process::Command::new("docker")
                    .args(["logs", "-f", "--timestamps", door])
                    .stdout(out)
                    .stderr(err)
                    .status();
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });
}

/// Starts a node on `base`, runs `spec` as the run `key`, waits for its end past the suite's 4-minute bound of a step
/// (blocking this worker, so the bound cannot drop the run), and writes the end to `base/end.json`.
async fn record(name: &str, spec: Value, checkout: bool) {
    tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(async move { record_inner(name, spec, checkout).await })
    })
}

async fn record_inner(name: &str, mut spec: Value, checkout: bool) {
    let base = PathBuf::from(SCRATCH).join(name);
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let repo = base.join("repo");
    let commit = make_repo(&repo);
    if checkout {
        spec["mounts"] = json!(["repo"]);
        spec["checkout"] = json!({"mount": "repo", "commit": commit});
    }
    create_egress_network();

    let images: serde_json::Map<String, Value> = AGENT_IMAGES
        .iter()
        .map(|(target, tag)| ((*target).to_owned(), json!({"reference": tag, "pull": "never"})))
        .collect();
    let limits = json!({"time": TIME, "cpuMillis": 2000, "memoryBytes": 2u64 << 30, "outputBytes": 50u64 << 20});
    let config = json!({"images": images,
        "mounts": {"repo": {"kind": "bind", "source": repo, "target": "/mnt/repo"}},
        "limits": {"default": limits, "max": limits}, "llm": llm_section()});
    let config: CatalogConfig = serde_json::from_value(config).unwrap();
    let home = std::env::var("HOME").unwrap();
    let secrets = FolderSecrets::new(PathBuf::from(home).join(".config/cicada"));
    let mut settings = ContainerSettings::new(AGENT_PREFIX).unwrap();
    settings.poll_interval = Duration::from_millis(500);
    let runtime = DockerRuntime::connect().unwrap_or_else(|e| panic!("a Docker connection: {e}"));
    let outputs = Arc::new(FolderOutputStore::new(base.join("outputs")));
    let runs = AgentRuns::<RecordedRuns>::new(
        Arc::new(Catalog::new(config).unwrap()),
        Arc::new(runtime),
        settings,
        Arc::clone(&outputs) as Arc<dyn OutputStore>,
    )
    .with_secrets(Arc::new(secrets));
    let store = Store::sqlite(base.join("actors.db"), SqliteOptions::default()).await.unwrap();
    let system: ActorSystem =
        ActorSystem::builder(store).host(runs.flow()).host(runs.containers()).host(runs.door()).build();
    system.start().await.unwrap();

    follow_door_log(base.join("door.log"));
    let run: Run = FlowRun::named(name);
    let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("rec", ["agents"]));
    let started = Instant::now();
    assert!(run.start(&system, request).await.unwrap());
    let state = loop {
        let snapshot = system.get_actor(&run.address().unwrap()).await.unwrap();
        if let Some(snapshot) = snapshot {
            let state: RunState = serde_json::from_value(snapshot.state).unwrap();
            if !matches!(state.status, FlowStatus::Running | FlowStatus::Cancelling) {
                break state;
            }
        }
        assert!(started.elapsed() < WAIT, "no end within {WAIT:?}");
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    let elapsed = started.elapsed();
    let state_json = serde_json::to_value(&state).unwrap();
    std::fs::write(base.join("end.json"), serde_json::to_vec_pretty(&state_json).unwrap()).unwrap();
    println!("REC {name}: status {:?} after {elapsed:.1?}", state.status);
    if let Some(end) = &state.output {
        println!("REC {name}: outcome {:?}, result {:?}", end.outcome, end.result);
        println!("REC {name}: llm {}", serde_json::to_string(&end.llm).unwrap());
        println!("REC {name}: outputs {:?}, door outputs {:?}", end.outputs, end.door_outputs);
    }
    system.stop().await;
    remove_agent_leftovers();
    docker_blocking(&["network", "rm", EGRESS]);
}

/// Task 1: a command run through the step completes (no API call): it reads the checkout's file.
async fn real_run_command() {
    let script = r#"printf '{"lines":%s,"sum":%s}' "$(wc -l < /work/numbers.txt)" \
        "$(awk '{s+=$1} END {print s}' /work/numbers.txt)" \
        > /out/result.json"#;
    let spec = json!({"harness": {"kind": "command", "argv": ["sh", "-c", script]}, "image": "command",
        "prompt": "Report", "outputSchema": sum_schema()});
    record("command", spec, true).await;
}

/// Run a: Haiku, budget $0.10, the task with its schema.
async fn real_run_a() {
    let spec = json!({"harness": {"kind": "claudeCode", "model": "claude-haiku-5-5", "budget": 0.1},
        "image": "claude-code", "prompt": SUM_PROMPT, "outputSchema": sum_schema()});
    record("a", spec, true).await;
}

/// Run b: the default model, Opus 5.5, budget $0.40, the same task.
async fn real_run_b() {
    let spec = json!({"harness": {"kind": "claudeCode", "budget": 0.4},
        "image": "claude-code", "prompt": SUM_PROMPT, "outputSchema": sum_schema()});
    record("b", spec, true).await;
}

/// Run c: Haiku, budget $0.001, run a's task: the first request costs more, the next is refused.
async fn real_run_c() {
    let spec = json!({"harness": {"kind": "claudeCode", "model": "claude-haiku-5-5", "budget": 0.001},
        "image": "claude-code", "prompt": SUM_PROMPT, "outputSchema": sum_schema()});
    record("c", spec, true).await;
}

/// Run d: Haiku with `web_search`, budget $0.10, a task that needs one WebSearch; no mount, as the search is
/// `untrusted` and `exit` and a mount `private` (the trifecta rule).
async fn real_run_d() {
    let schema = json!({"type": "object", "required": ["year", "url"], "additionalProperties": false,
        "properties": {"year": {"type": "integer"}, "url": {"type": "string"}}});
    let prompt = "Use the WebSearch tool exactly once to find the year in which version 1.0 of the Rust programming \
        language was released. Report, as your result, the year and the URL of a search result that says so. Do \
        nothing else.";
    let spec = json!({"harness": {"kind": "claudeCode", "model": "claude-haiku-5-5", "budget": 0.1,
        "serverTools": ["web_search"]}, "image": "claude-code", "prompt": prompt, "outputSchema": schema});
    record("d", spec, false).await;
}
