//! Flows across languages and containers (T07): the stock server of `images/server` under a compose project of its own,
//! with its Docker socket and with tokens, a TypeScript worker (`e2e/typescript/worker.ts`, run by the host's `node`)
//! and a Rust worker in this process, both over HTTP. A TypeScript flow runs a container through `cicada.container`,
//! and one whose log and file are read over HTTP when the container is gone; a TypeScript parent awaits a Rust child,
//! and a Rust parent a TypeScript child; a run cancelled while its container works leaves none. The quickstart of
//! `typescript/examples/quickstart` runs as its README says, with the packed package, against the same server. The
//! dashboard of `typescript/examples/dashboard` runs beside a flow that runs a container, with a token that only reads.
//! A worker that `bun build --compile` made for Linux (`e2e/typescript/bun-worker.ts`) runs in a container on the
//! server's network, is killed while its flow sleeps, and the run ends after the worker is started again (T13).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use cicada::api::containers::{ContainerJobStatus, ContainerLogSource};
use cicada::{ActorAddress, SendOptions, TypeName, Worker};
use cicada_actors::{Flow, FlowActor, FlowOutcome, FlowRun, FlowState, Step, Target};
use cicada_client::{ContainerLogQuery, ContainersQuery};
use cicada_e2e::cluster::{Node, eventually, run_id};
use cicada_e2e::docker::{docker, docker_blocking, root, stock};
use cicada_e2e::{Class, logs_dir, save_logs, step};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::secs;

/// The Rust flow that a TypeScript parent asks for: it doubles its input.
struct RustChild;

impl Flow for RustChild {
    const TYPE: &'static str = "e2e.rust-child";
    type Input = u32;
    type Output = u32;

    async fn run(&self, step: &mut Step, n: u32) -> Result<u32, cicada::prelude::HandlerError> {
        step.run("double", |_key| async move { Ok::<_, cicada::prelude::HandlerError>(n * 2) }).await
    }
}

/// A TypeScript flow as Rust sees it: its type name and the types of its input and output. Nothing hosts it here.
struct TsChild;

impl Flow for TsChild {
    const TYPE: &'static str = "ts.child";
    type Input = u32;
    type Output = u32;

    async fn run(&self, _step: &mut Step, _n: u32) -> Result<u32, cicada::prelude::HandlerError> {
        Err(cicada::prelude::HandlerError::permanent("ts.child runs in the TypeScript worker"))
    }
}

/// The input of the Rust parent: the key of the child run, and its input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct ParentInput {
    key: String,
    n: u32,
}

/// The Rust flow that starts the TypeScript child, waits for it, and adds one.
struct RustParent;

impl Flow for RustParent {
    const TYPE: &'static str = "e2e.rust-parent";
    type Input = ParentInput;
    type Output = u32;

    async fn run(&self, step: &mut Step, input: ParentInput) -> Result<u32, cicada::prelude::HandlerError> {
        let run = FlowRun::<TsChild>::named(input.key);
        let initial = FlowState::<u32, u32>::new(input.n);
        let request = step.request_flow::<TsChild>("kid", Target::child(&run, &initial)).await?;
        match step.wait("kid-done", &request).await? {
            FlowOutcome::FlowDone { output, .. } => Ok(output + 1),
            other => Err(cicada::prelude::HandlerError::permanent(format!("the TypeScript child ended: {other:?}"))),
        }
    }
}

/// The TypeScript flows, as Rust names them to start and cancel their runs. Their input is JSON.
macro_rules! typescript_flow {
    ($name:ident, $type:literal) => {
        struct $name;

        impl Flow for $name {
            const TYPE: &'static str = $type;
            type Input = Value;
            type Output = Value;

            async fn run(&self, _step: &mut Step, _input: Value) -> Result<Value, cicada::prelude::HandlerError> {
                Err(cicada::prelude::HandlerError::permanent("this flow runs in the TypeScript worker"))
            }
        }
    };
}
typescript_flow!(TsScan, "ts.scan");
typescript_flow!(TsReport, "ts.report");
typescript_flow!(TsSleeper, "ts.sleeper");
typescript_flow!(TsParent, "ts.parent");
typescript_flow!(TsTalker, "ts.talker");
typescript_flow!(BunPause, "bun.pause");

/// The tokens of the server: `OPERATOR` for this process, and what a user gives to each program. The one of the
/// quickstart's client is in the variables for reading and for a worker, which gives it both scopes.
const OPERATOR: &str = "e2e-flows-operator-token-0123456789abcdef";
const WORKER: &str = "e2e-flows-worker-token-0123456789abcdef";
const READER: &str = "e2e-flows-read-token-0123456789abcdef";
const CLIENT: &str = "e2e-flows-client-token-0123456789abcdef";

pub fn class() -> Class {
    Class {
        before_all: Some(step!(start).1),
        after_all: Some(step!(stop).1),
        ..Class::new(
            "TypeScriptFlowDockerTest",
            vec![
                step!(a_typescript_flow_runs_a_container_on_the_node),
                step!(the_log_and_the_files_of_a_container_are_read_when_it_is_gone),
                step!(a_typescript_parent_awaits_a_rust_child),
                step!(a_rust_parent_awaits_a_typescript_child),
                step!(a_cancel_while_the_container_runs_leaves_no_container),
                step!(the_dashboard_shows_the_node_with_a_read_token),
                step!(the_quickstart_runs_as_its_readme_says),
                step!(a_compiled_bun_worker_runs_a_flow_and_goes_on_after_a_kill),
            ],
        )
    }
}

/// The server, the Rust worker and the TypeScript worker's process.
struct Parts {
    node: Node,
    worker: Worker,
    typescript: Mutex<Option<Child>>,
}

static PARTS: OnceLock<Parts> = OnceLock::new();

fn parts() -> &'static Parts {
    PARTS.get().expect("the class started")
}

async fn start() {
    let up = ["up", "-d", "--no-build", "--wait"];
    let (workers, readers) = (format!("worker:{WORKER},client:{CLIENT}"), format!("reader:{READER},client:{CLIENT}"));
    let env = [
        ("CICADA_NO_AUTH", "false"),
        ("CICADA_OPERATOR_TOKEN", OPERATOR),
        ("CICADA_WORKER_TOKEN", &workers),
        ("CICADA_READ_TOKEN", &readers),
    ];
    stock::FLOWS.compose(&stock::FILES, &env, &up).await.unwrap();
    let address = stock::FLOWS.compose(&stock::FILES, &[], &["port", "cicada", "8080"]).await.unwrap().text;
    let port =
        address.trim().strip_prefix("127.0.0.1:").unwrap_or_else(|| panic!("open to this machine only: {address}"));
    let node = Node::new("flows-server", port.parse().unwrap(), true, Some(OPERATOR));

    // The TypeScript worker first, so that its types are there when the Rust flows ask for them.
    let log = std::fs::File::create(logs_dir().join("typescript-worker.log")).or_else(|_| {
        std::fs::create_dir_all(logs_dir())?;
        std::fs::File::create(logs_dir().join("typescript-worker.log"))
    });
    let log = log.expect("a log file");
    let child = Command::new("node")
        .arg("e2e/typescript/worker.ts")
        .current_dir(root())
        .env("CICADA_SERVER", format!("http://127.0.0.1:{port}"))
        .env("CICADA_TOKEN", WORKER)
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .expect("`node` (version 26 or later) runs e2e/typescript/worker.ts");
    let worker =
        Worker::builder(node.client.clone()).host(FlowActor::new(RustChild)).host(FlowActor::new(RustParent)).build();
    worker.start().await.expect("the Rust worker registers its flows");
    let parts = Parts { node, worker, typescript: Mutex::new(Some(child)) };
    let node = &parts.node;
    eventually("the TypeScript flows are registered", secs(60), async || {
        let types = node.client.types().await?;
        let have = |name: &str| types.iter().any(|t| t.name.as_str() == name);
        Ok(["ts.scan", "ts.report", "ts.sleeper", "ts.talker", "ts.parent", "ts.child", "ts.refuser", "e2e.rust-child"]
            .iter()
            .all(|name| have(name))
            .then_some(()))
    })
    .await;
    assert!(PARTS.set(parts).is_ok(), "the class starts once");
}

/// The container of the compiled Bun worker, on the network of the class's compose project.
const BUN_WORKER: &str = "cicada-rs-e2e-flows-bun-worker";

async fn stop() {
    // Before the project goes: a container on its network keeps the network.
    let log = docker_blocking(&["logs", BUN_WORKER]);
    if log.ok() {
        let _ = std::fs::write(logs_dir().join("typescript-bun-worker.log"), log.text);
    }
    docker_blocking(&["rm", "-f", "-v", BUN_WORKER]);
    if let Some(parts) = PARTS.get() {
        parts.worker.stop().await;
        let child = parts.typescript.lock().unwrap().take();
        if let Some(mut child) = child {
            // `node` ends on SIGTERM through the signal of its worker; kill it when it does not.
            let _ = Command::new("kill").arg(child.id().to_string()).status();
            let ended = tokio::time::timeout(secs(10), async {
                loop {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await;
            if ended.is_err() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    save_logs("typescript-flows", &stock::FLOWS.logs_blocking());
    stock::FLOWS.down_blocking();
}

/// The key of a run of this test run.
fn key(what: &str) -> String {
    format!("{what}-{}", run_id())
}

async fn a_typescript_flow_runs_a_container_on_the_node() {
    let node = &parts().node;
    let run = FlowRun::<TsScan>::named(key("scan")).start(&node.client, json!({ "word": "hello" })).await.unwrap();
    let outcome = run.result(secs(120)).await.unwrap();
    let FlowOutcome::FlowDone { output, .. } = outcome else { panic!("{outcome:?}") };
    assert_eq!(output, json!({ "ok": true, "code": 0, "logs": "hello\n" }));
    eventually("the container is removed", secs(30), async || {
        Ok(stock::containers(stock::FLOWS_JOB_PREFIX).is_empty().then_some(()))
    })
    .await;
}

/// The image keeps logs and files without a setting: after the container is gone its whole log, of more lines than the
/// end holds, and the file that it left are read over HTTP.
async fn the_log_and_the_files_of_a_container_are_read_when_it_is_gone() {
    let client = &parts().node.client;
    let key = key("report");
    let run = FlowRun::<TsReport>::named(&key).start(client, json!({})).await.unwrap();
    let outcome = run.result(secs(120)).await.unwrap();
    let FlowOutcome::FlowDone { output, .. } = outcome else { panic!("{outcome:?}") };
    assert_eq!(output, json!({ "code": 0, "stored": 1 }));

    let query = ContainersQuery::new().prefix(format!("cicada.container/{key}-report-"));
    let job = eventually("the container is removed", secs(30), async || {
        Ok(client.list_containers(&query).await?.items.pop().filter(|job| job.removed))
    })
    .await;
    let name = job.name.expect("the name of its container");
    assert!(name.starts_with(stock::FLOWS_JOB_PREFIX) && stock::containers(&name).is_empty(), "{name}");

    let log = client.read_container_log(&job.address, &ContainerLogQuery::new()).await.unwrap().unwrap();
    assert_eq!((log.source, log.ended, log.cut), (ContainerLogSource::Store, true, false));
    let lines: Vec<String> = log.items.into_iter().map(|line| line.text).collect();
    assert_eq!(lines, (1..=300).map(|n| n.to_string()).collect::<Vec<_>>());

    let files = client.list_container_files(&job.address).await.unwrap().unwrap();
    assert_eq!((files.items.len(), files.items[0].path.as_str()), (1, "/out/report.txt"));
    let file = client.download_container_file(&job.address, "/out/report.txt").await.unwrap().unwrap();
    assert_eq!(file.bytes().await.unwrap(), b"all well\n");
}

async fn a_typescript_parent_awaits_a_rust_child() {
    let node = &parts().node;
    let input = json!({ "key": key("rust-kid"), "n": 20 });
    let run = FlowRun::<TsParent>::named(key("ts-parent")).start(&node.client, input).await.unwrap();
    let outcome = run.result(secs(60)).await.unwrap();
    let FlowOutcome::FlowDone { output, .. } = outcome else { panic!("{outcome:?}") };
    assert_eq!(output, json!(41), "the Rust child doubled 20, and the parent added one");
}

async fn a_rust_parent_awaits_a_typescript_child() {
    let node = &parts().node;
    let input = ParentInput { key: key("ts-kid"), n: 20 };
    let run = FlowRun::<RustParent>::named(key("rust-parent")).start(&node.client, input).await.unwrap();
    let outcome = run.result(secs(60)).await.unwrap();
    assert!(matches!(outcome, FlowOutcome::FlowDone { output: 41, .. }), "{outcome:?}");
}

async fn a_cancel_while_the_container_runs_leaves_no_container() {
    let node = &parts().node;
    let run = FlowRun::<TsSleeper>::named(key("sleeper")).start(&node.client, json!({})).await.unwrap();
    eventually("its container runs", secs(60), async || {
        Ok((!stock::containers(stock::FLOWS_JOB_PREFIX).is_empty()).then_some(()))
    })
    .await;
    run.cancel().await.unwrap();
    let outcome = run.result(secs(90)).await.unwrap();
    assert!(matches!(outcome, FlowOutcome::FlowCancelled { .. }), "{outcome:?}");
    eventually("no container is left", secs(60), async || {
        Ok(stock::containers(stock::FLOWS_JOB_PREFIX).is_empty().then_some(()))
    })
    .await;
}

/// Runs `program` with `args` in `dir` to its end, with the variables `env`, and gives its output; a failure panics
/// with what the program printed.
async fn run_in(dir: &Path, program: &str, args: &[&str], env: &[(&str, &str)]) -> String {
    let mut command = tokio::process::Command::new(program);
    command.args(args).current_dir(dir).stdin(Stdio::null()).envs(env.iter().copied()).kill_on_drop(true);
    let output = command.output().await.unwrap_or_else(|e| panic!("`{program}` starts: {e}"));
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    assert!(
        output.status.success(),
        "`{program} {}` ended with {}:\n{}\n{}",
        args.join(" "),
        output.status,
        text(&output.stdout),
        text(&output.stderr)
    );
    text(&output.stdout)
}

/// A child process that is killed when this goes out of scope, also when a test panics.
struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Copies `files` of `typescript/examples/<example>` to a folder of its own and installs the package there, as the
/// example's README says: packed from a copy of `typescript/`, so that the checkout gets no `node_modules` or `dist`.
/// The folder goes away with what this returns, also when the test fails.
async fn installed(example: &str, files: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let typescript = root().join("typescript");
    let work = tempfile::tempdir().expect("a folder of its own");
    let copy = work.path().join("typescript");
    std::fs::create_dir(&copy).unwrap();
    for entry in ["package.json", "package-lock.json", "tsconfig.json", "tsconfig.build.json", "src"] {
        run_in(work.path(), "cp", &["-R", typescript.join(entry).to_str().unwrap(), copy.to_str().unwrap()], &[]).await;
    }
    run_in(&copy, "npm", &["ci", "--no-audit", "--no-fund"], &[]).await;
    let packed =
        run_in(&copy, "npm", &["pack", "--silent", "--pack-destination", work.path().to_str().unwrap()], &[]).await;
    let archive = work.path().join(packed.lines().last().expect("npm pack names the file").trim());
    let project = work.path().join(example);
    std::fs::create_dir(&project).unwrap();
    for file in files {
        std::fs::copy(typescript.join("examples").join(example).join(file), project.join(file)).unwrap();
    }
    run_in(&project, "npm", &["install", "--no-audit", "--no-fund", archive.to_str().unwrap()], &[]).await;
    (work, project)
}

/// The dashboard as its README gives it, with a token that only reads, while a flow of the TypeScript worker runs a
/// container: it shows the run, an open failure, both workers and the log to its end. The key of the failed actor, its
/// error and the lines of the container hold sequences that clear a terminal, and none comes through.
async fn the_dashboard_shows_the_node_with_a_read_token() {
    let node = &parts().node;
    let (_work, project) = installed("dashboard", &["package.json", "dashboard.ts"]).await;
    let refuser = ActorAddress::of(&TypeName::parse("ts.refuser").unwrap(), &format!("\u{1b}[2J{}", run_id())).unwrap();
    let refused = node.client.send_message(&refuser, "Refuse", json!({}), SendOptions::new()).await.unwrap();
    node.await_finished(&refused.id).await;

    let run = FlowRun::<TsTalker>::named(key("talker")).start(&node.client, json!({})).await.unwrap();
    let address = format!("ts.talker/{}", key("talker"));
    let running = ContainersQuery::new().status(ContainerJobStatus::Running);
    let job = eventually("its container runs", secs(60), async || {
        Ok(node.client.list_containers(&running).await?.items.pop().map(|job| job.address.to_string()))
    })
    .await;

    let server = format!("http://127.0.0.1:{}", node.port);
    let env = [("CICADA_SERVER", server.as_str()), ("CICADA_TOKEN", READER)];
    let printed = tokio::time::timeout(secs(60), run_in(&project, "node", &["dashboard.ts"], &env))
        .await
        .expect("the dashboard ends with the container");
    let line = |parts: &[&str]| printed.lines().any(|line| parts.iter().all(|part| line.contains(part)));
    assert!(line(&[" running, ", " failed", "FLOW RUNS: "]), "{printed}");
    assert!(line(&["running", &address]), "{printed}");
    assert!(line(&[refuser.as_str(), "Refuse", r"refused \u{1b}[2J\u{202e}"]), "{printed}");
    assert!(line(&["e2e-ts-worker", "alive", "node "]), "{printed}");
    assert!(line(&["LOG OF", &job, "from container"]), "{printed}");
    assert!(line(&[r"talk 1 \u{1b}[2J"]) && line(&[r"talk 20 \u{1b}[2J"]), "{printed}");
    assert!(line(&["ended: succeeded"]), "{printed}");
    let drives = |c: char| (c.is_control() && c != '\n') || c == '\u{202e}';
    assert!(!printed.contains(drives), "{printed:?}");

    let outcome = run.result(secs(60)).await.unwrap();
    assert!(matches!(outcome, FlowOutcome::FlowDone { .. }), "{outcome:?}");
}

/// The quickstart as its README gives it: a worker with a `worker` token, and `node start.ts` with one that also reads,
/// against the stock server and its Docker.
async fn the_quickstart_runs_as_its_readme_says() {
    let node = &parts().node;
    let server = format!("http://127.0.0.1:{}", node.port);
    let (_work, project) = installed("quickstart", &["package.json", "flow.ts", "worker.ts", "start.ts"]).await;

    let log = std::fs::File::create(logs_dir().join("typescript-quickstart-worker.log")).expect("a log file");
    let _worker = Killed(
        Command::new("node")
            .arg("worker.ts")
            .current_dir(&project)
            .env("CICADA_SERVER", &server)
            .env("CICADA_TOKEN", WORKER)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .expect("`node` runs the quickstart's worker"),
    );
    let name = format!("E2E{}", run_id());
    let printed = tokio::time::timeout(secs(240), async {
        eventually("the quickstart's flow is registered", secs(60), async || {
            let types = node.client.types().await?;
            Ok(types.iter().any(|t| t.name.as_str() == "quickstart.welcome").then_some(()))
        })
        .await;
        let env = [("CICADA_SERVER", server.as_str()), ("CICADA_TOKEN", CLIENT)];
        run_in(&project, "node", &["start.ts", &name], &env).await
    })
    .await
    .expect("the quickstart's script ends in time");
    assert!(printed.contains(&format!("greeting: 'Welcome, {name}!'")), "{printed}");
    assert!(printed.contains("approvedBy: 'you'"), "{printed}");
    assert!(printed.contains("greeted: "), "{printed}");
}

/// A worker that `bun build --compile` made for Linux: it runs in a container on the server's network, does the first
/// step of a flow, is killed while the flow sleeps, and is started again after the sleep: the run goes on in the new
/// process and ends. The target is the architecture of the Docker machine.
async fn a_compiled_bun_worker_runs_a_flow_and_goes_on_after_a_kill() {
    let node = &parts().node;
    let arch = docker_blocking(&["info", "--format", "{{.Architecture}}"]).text;
    let target = match arch.trim() {
        "aarch64" | "arm64" => "bun-linux-arm64",
        "x86_64" | "amd64" => "bun-linux-x64",
        other => panic!("no Bun target for the Docker architecture {other}"),
    };
    let folder = tempfile::tempdir().expect("a folder of its own");
    let program = folder.path().join("worker");
    let program_path = program.to_str().unwrap();
    let args = ["build", "--compile", "--target", target, "--outfile", program_path, "e2e/typescript/bun-worker.ts"];
    run_in(root(), "bun", &args, &[]).await;

    docker_blocking(&["rm", "-f", "-v", BUN_WORKER]);
    let network = format!("{}_default", stock::FLOWS_PROJECT);
    let token = format!("CICADA_TOKEN={WORKER}");
    let created = ["create", "--name", BUN_WORKER, "--network", &network, "-e", "CICADA_SERVER=http://cicada:8080"];
    let created = docker(&[&created[..], &["-e", &token, "debian:12-slim", "/worker"]].concat(), secs(180), true).await;
    created.unwrap();
    docker(&["cp", program_path, &format!("{BUN_WORKER}:/worker")], secs(120), true).await.unwrap();
    docker(&["start", BUN_WORKER], secs(60), true).await.unwrap();
    eventually("the Bun worker registers its flow", secs(60), async || {
        let types = node.client.types().await?;
        Ok(types.iter().any(|t| t.name.as_str() == "bun.pause").then_some(()))
    })
    .await;

    let key = key("bun");
    let run = FlowRun::<BunPause>::named(&key).start(&node.client, json!({})).await.unwrap();
    // The run's state shows the sleep when the first step is done and the turn is over: nothing runs in the worker now.
    let address = ActorAddress::of(&TypeName::parse("bun.pause").unwrap(), &key).unwrap();
    eventually("the run sleeps", secs(60), async || {
        let view = node.client.get_actor(&address).await?;
        let sleeps = |entry: &Value| entry["kind"] == "sleep" && entry["id"] == "pause";
        let journal = view.as_ref().and_then(|view| view.state["journal"].as_array());
        Ok(journal.is_some_and(|journal| journal.iter().any(sleeps)).then_some(()))
    })
    .await;
    docker(&["kill", BUN_WORKER], secs(30), true).await.unwrap();
    // The sleep is 12 seconds: wait until it is over, so that the run waits for a worker that is not there.
    tokio::time::sleep(secs(14)).await;
    let ended = tokio::time::timeout(secs(1), run.result(secs(1))).await;
    assert!(!matches!(ended, Ok(Ok(FlowOutcome::FlowDone { .. }))), "the run ended without its worker: {ended:?}");

    docker(&["start", BUN_WORKER], secs(60), true).await.unwrap();
    let outcome = run.result(secs(90)).await.unwrap();
    let FlowOutcome::FlowDone { output, .. } = outcome else { panic!("{outcome:?}") };
    let (first, last) = (output["first"].as_str().unwrap(), output["last"].as_str().unwrap());
    assert!(output["runtime"].as_str().unwrap().starts_with("bun 1."), "{output}");
    assert!(!first.is_empty() && first != last, "the second step ran in another start of the program: {output}");
}
