//! Flows across languages and containers (T07): the stock server of `images/server` under a compose project of its own,
//! with its Docker socket, a TypeScript worker (`e2e/typescript/worker.ts`, run by the host's `node`) and a Rust worker in
//! this process, both over HTTP. A TypeScript flow runs a container through `cicada.container`; a TypeScript parent
//! awaits a Rust child, and a Rust parent a TypeScript child; a run cancelled while its container works leaves none.

use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use cicada::Worker;
use cicada_actors::{Flow, FlowActor, FlowOutcome, FlowRun, FlowState, Step, Target};
use cicada_e2e::cluster::{Node, eventually, run_id};
use cicada_e2e::docker::{root, stock};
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
typescript_flow!(TsSleeper, "ts.sleeper");
typescript_flow!(TsParent, "ts.parent");

pub fn class() -> Class {
    Class {
        before_all: Some(step!(start).1),
        after_all: Some(step!(stop).1),
        ..Class::new(
            "TypeScriptFlowDockerTest",
            vec![
                step!(a_typescript_flow_runs_a_container_on_the_node),
                step!(a_typescript_parent_awaits_a_rust_child),
                step!(a_rust_parent_awaits_a_typescript_child),
                step!(a_cancel_while_the_container_runs_leaves_no_container),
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
    stock::FLOWS.compose(&stock::FILES, &[], &up).await.unwrap();
    let address = stock::FLOWS.compose(&stock::FILES, &[], &["port", "cicada", "8080"]).await.unwrap().text;
    let port =
        address.trim().strip_prefix("127.0.0.1:").unwrap_or_else(|| panic!("open to this machine only: {address}"));
    let node = Node::new("flows-server", port.parse().unwrap(), true, None);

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
        Ok(["ts.scan", "ts.sleeper", "ts.parent", "ts.child", "e2e.rust-child"]
            .iter()
            .all(|name| have(name))
            .then_some(()))
    })
    .await;
    assert!(PARTS.set(parts).is_ok(), "the class starts once");
}

async fn stop() {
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
