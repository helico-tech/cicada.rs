//! `cicada-sample-executor worker --server` from the sample image: a send-only server that checks the scoped tokens of a
//! read-only mounted tokens file (ADR 0087) and the executor on a docker network of their own, both started with
//! `docker run`. The executor gets its entry point overridden, no health check, no database volume, an ambient
//! `CICADA_STORE` it cannot reach and the worker token in `CICADA_TOKEN`; the harness uses the operator token.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use reqwest::Method;

use cicada::api::MessageState;
use cicada_actors::{FlowMsg, FlowRun, FlowState, FlowStatus};
use cicada_e2e::cluster::{Node, eventually, run_id};
use cicada_e2e::docker::{IMAGE, SingleNode, docker};
use cicada_e2e::{Class, EXECUTOR_CONTAINERS, EXECUTOR_NETWORK, save_logs, step};
use cicada_examples::registry::DeviceRegistry;
use cicada_sample_service::e2e::{Counter, CounterMsg, CounterState, E2eFlow, E2eFlowInput, FLOW_SLEEP};

use crate::secs;

/// The executor's token, of the `worker` scope.
const WORKER_TOKEN: &str = "e2e-worker-token-0123456789abcdef01234567";
/// The harness's token, of the `operator` scope.
const OPERATOR_TOKEN: &str = "e2e-operator-token-0123456789abcdef012345";
/// Where the server reads its tokens file.
const TOKENS_FILE: &str = "/run/cicada/tokens";
/// The executor's worker id, given with `--node-id`; its `CICADA_NODE_ID` names another.
const WORKER_ID: &str = "exec-worker";

pub fn class() -> Class {
    Class {
        before_all: Some(step!(start).1),
        after_all: Some(step!(stop).1),
        ..Class::new(
            "SampleExecutorTest",
            vec![
                step!(the_executor_registers_the_selected_types_without_bootstrap),
                step!(the_original_sample_runs_its_start_hook_as_a_worker_over_http),
                step!(a_counter_runs_under_the_worker_id),
                step!(get_workers_lists_the_executor_and_get_nodes_only_the_server),
                step!(a_worker_token_creates_sends_and_watches_and_no_more),
                step!(a_flow_runs_in_the_worker_over_http),
                step!(sigterm_stops_the_executor_with_exit_code_0),
            ],
        )
    }
}

/// The tokens file on the host: one worker and one operator hash.
fn tokens_file() -> PathBuf {
    cicada_e2e::logs_dir().with_file_name("e2e-tokens").join("executor-tokens")
}

fn hash_line(scope: &str, token: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(token.as_bytes());
    format!("{scope} sha256:{}\n", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// The send-only server `exec-server` on host port 9095, checking the tokens of its tokens file; the harness's node
/// uses the operator token.
fn server() -> &'static SingleNode {
    static NODE: OnceLock<SingleNode> = OnceLock::new();
    NODE.get_or_init(|| {
        let env =
            [("CICADA_NODE_ID", "exec-server"), ("CICADA_TOKENS_FILE", TOKENS_FILE), ("CICADA_POLL_INTERVAL", "200ms")];
        SingleNode::new(EXECUTOR_CONTAINERS[0], 9095, &env, None, Some(OPERATOR_TOKEN))
            .with_file(tokens_file(), TOKENS_FILE)
            .on_network(EXECUTOR_NETWORK, &["--types", "none"])
    })
}

/// The server as the executor reaches it from the host: with the worker token.
fn as_worker() -> &'static Node {
    static NODE: OnceLock<Node> = OnceLock::new();
    NODE.get_or_init(|| Node::new("exec-server", 9095, false, Some(WORKER_TOKEN)))
}

fn node() -> &'static Node {
    &server().node
}

fn executor() -> &'static str {
    EXECUTOR_CONTAINERS[1]
}

async fn start() {
    remove_all().await;
    let file = tokens_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text =
        format!("# SampleExecutorTest\n{}{}", hash_line("worker", WORKER_TOKEN), hash_line("operator", OPERATOR_TOKEN));
    std::fs::write(&file, text).unwrap();
    docker(&["network", "create", EXECUTOR_NETWORK], secs(60), true).await.unwrap();
    server().start().await.unwrap();
    server().await_healthy().await;
    let target = format!("http://{}:8080", server().name);
    let token = format!("CICADA_TOKEN={WORKER_TOKEN}");
    #[rustfmt::skip]
    let args = [
        "run", "-d", "--name", executor(), "--network", EXECUTOR_NETWORK, "--no-healthcheck",
        "--entrypoint", "/usr/local/bin/cicada-sample-executor",
        "-e", &token,
        "-e", "CICADA_STORE=postgres://cicada:cicada@127.0.0.1:1/unreachable",
        "-e", "CICADA_NODE_ID=exec-env",
        "-e", "CICADA_POLL_INTERVAL=200ms",
        IMAGE,
        "worker", "--server", &target, "--types", "e2e.counter,e2e.slow,e2e.flow,cicada.dead-letters", "--node-id", WORKER_ID,
    ];
    docker(&args, secs(120), true).await.unwrap();
}

/// Removes both containers with their anonymous volumes, and the network (none of them an error when absent).
async fn remove_all() {
    for container in EXECUTOR_CONTAINERS {
        let _ = docker(&["rm", "-f", "-v", container], secs(60), false).await;
    }
    let _ = docker(&["network", "rm", "-f", EXECUTOR_NETWORK], secs(60), false).await;
}

async fn stop() {
    let executor_logs = docker(&["logs", "--timestamps", executor()], secs(60), false)
        .await
        .map(|o| o.text)
        .unwrap_or_else(|e| e.to_string());
    let boot_logs = docker(&["logs", "--timestamps", EXECUTOR_CONTAINERS[2]], secs(60), false)
        .await
        .map(|o| o.text)
        .unwrap_or_else(|e| e.to_string());
    save_logs(
        "executor",
        &format!(
            "{}\n----- executor -----\n{executor_logs}\n----- boot worker -----\n{boot_logs}",
            server().logs().await
        ),
    );
    remove_all().await;
}

async fn the_executor_registers_the_selected_types_without_bootstrap() {
    let node = node();
    let names = eventually("the executor registered its types", secs(90), async || {
        let mut names: Vec<String> = node.client.types().await?.into_iter().map(|t| t.name.to_string()).collect();
        names.sort();
        Ok((names.len() == 4).then_some(names))
    })
    .await;
    assert_eq!(names, ["cicada.dead-letters", "e2e.counter", "e2e.flow", "e2e.slow"]);
    assert!(node.client.get(&DeviceRegistry).await.unwrap().is_none(), "no singleton");
    let dead_letters = node.get("/actors/cicada.dead-letters/_").await;
    assert_eq!(dead_letters.status, 404, "no dead letters: {dead_letters}");
    let watches = node.get("/watches").await;
    assert_eq!(watches.status, 200, "{watches}");
    assert_eq!(watches.json()["items"], serde_json::json!([]), "no watch: {watches}");
}

/// The original sample as `worker --server` with the worker token (ADR 0088): its start hook creates
/// `e2e.counter/started-boot-worker` and sends it one step, which any worker that hosts `e2e.counter` may run;
/// `cicada.dead-letters/_` and the `*` watch may exist already, so only the counter proves the hook ran.
async fn the_original_sample_runs_its_start_hook_as_a_worker_over_http() {
    let boot = EXECUTOR_CONTAINERS[2];
    let target = format!("http://{}:8080", server().name);
    let token = format!("CICADA_TOKEN={WORKER_TOKEN}");
    #[rustfmt::skip]
    let args = [
        "run", "-d", "--name", boot, "--network", EXECUTOR_NETWORK, "--no-healthcheck",
        "--entrypoint", "/usr/local/bin/cicada-sample-service",
        "-e", &token,
        "-e", "CICADA_STORE=postgres://cicada:cicada@127.0.0.1:1/unreachable",
        "-e", "CICADA_POLL_INTERVAL=200ms",
        IMAGE,
        "worker", "--server", &target, "--types", "e2e.counter,cicada.dead-letters", "--node-id", "boot-worker",
    ];
    docker(&args, secs(120), true).await.unwrap();
    let node = node();
    let counter = Counter { id: "started-boot-worker".into() };
    let state = eventually("the start hook's step ran", secs(90), async || {
        let state: Option<CounterState> = node.client.state(&counter).await?;
        Ok(state.filter(|s| s.count >= 1))
    })
    .await;
    let seqs: Vec<i64> = state.entries.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, [1], "exactly one step with seq 1: {state:?}");
    docker(&["stop", "-t", "15", boot], secs(60), true).await.unwrap();
    let exit = docker(&["inspect", "-f", "{{.State.ExitCode}}", boot], secs(60), true).await.unwrap();
    assert_eq!(exit.text.trim(), "0", "the exit code after SIGTERM");
}

async fn a_counter_runs_under_the_worker_id() {
    let node = node();
    let counter = Counter { id: format!("executor-{}", run_id()) };
    node.client.create(&counter, &CounterState::default()).await.unwrap();
    let sent = node.client.send(&counter, CounterMsg::Step { seq: 1, hold_millis: 0 }).await.unwrap();
    assert_eq!(node.await_finished(&sent.id).await.status, MessageState::Done);
    let entries = node.state::<CounterState, _>(&counter).await.entries;
    assert_eq!(entries.iter().map(|e| e.node.as_str()).collect::<Vec<_>>(), [WORKER_ID]);
    assert_eq!(node.get("/").await.text("/node").as_deref(), Some("exec-server"), "the server keeps its id");
}

/// The worker list (ADR 0084): the executor's lease requests give it a row under its worker id, with its types, next
/// to the row of the original sample's worker of the step before; the node view keeps only the server.
async fn get_workers_lists_the_executor_and_get_nodes_only_the_server() {
    let node = node();
    let workers = node.client.workers().await.unwrap();
    let ids: Vec<&str> = workers.iter().map(|w| w.id.as_str()).collect();
    assert!(ids.contains(&WORKER_ID) && ids.iter().all(|id| [WORKER_ID, "boot-worker"].contains(id)), "{workers:?}");
    let executor = workers.iter().find(|w| w.id.as_str() == WORKER_ID).unwrap();
    let mut hosted = executor.hosted.clone();
    hosted.sort();
    assert_eq!(hosted, ["cicada.dead-letters", "e2e.counter", "e2e.flow", "e2e.slow"]);
    assert_eq!(executor.status, cicada::runtime::NodeHealth::Alive);
    let nodes = node.client.nodes().await.unwrap();
    assert_eq!(nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["exec-server"], "{nodes:?}");
}

/// The scopes (ADR 0087): the worker token creates, sends and sets a watch, and is refused the operator's routes; the
/// operator token reads and deletes; no token is `401`; `/ready` needs none.
async fn a_worker_token_creates_sends_and_watches_and_no_more() {
    let (node, worker) = (node(), as_worker());
    let counter = Counter { id: format!("scoped-{}", run_id()) };
    let path = format!("/actors/e2e.counter/{}", counter.id);
    assert!(worker.client.create(&counter, &CounterState::default()).await.unwrap().created, "201");
    let sent = worker.client.send(&counter, CounterMsg::Step { seq: 1, hold_millis: 0 }).await.unwrap();
    assert!(!sent.duplicate, "202");
    let dead_letters = worker.request(Method::PUT, "/actors/cicada.dead-letters/_", Some(r#"{"state":{}}"#)).await;
    let status = dead_letters.unwrap().status;
    assert!(status == 201 || status == 200, "the dead letters: {status}");
    let watch = worker.request(Method::PUT, "/watches", Some(r#"{"target":"*","watcher":"cicada.dead-letters/_"}"#));
    let watch = watch.await.unwrap();
    assert!(watch.status == 201 || watch.status == 200, "the watch: {watch}");
    let refused = worker.request(Method::DELETE, &path, None).await.unwrap();
    assert_eq!((refused.status, refused.text("/type").as_deref()), (403, Some("urn:cicada:problem:forbidden")));
    assert_eq!(worker.request(Method::GET, "/actors", None).await.unwrap().status, 403);
    assert_eq!(node.request_as(Method::GET, &path, None, None).await.unwrap().status, 401, "no token");
    assert_eq!(node.request_as(Method::GET, "/ready", None, None).await.unwrap().status, 200);
    assert_eq!(node.await_finished(&sent.id).await.status, MessageState::Done);
    assert_eq!(node.get(&path).await.status, 200, "the operator reads");
    assert_eq!(node.delete(&path).await.status, 204, "the operator deletes");
}

/// A durable flow through the HTTP turn routes: only the executor hosts `e2e.flow`, so every turn of the parent run and
/// of the child it starts ran in the worker. Both end done, the parent with 2, so the child's `FlowDone` reached it as
/// its `Reply`; each counter holds one step under the worker id; and two durable sleeps took at least their time.
async fn a_flow_runs_in_the_worker_over_http() {
    let node = node();
    let key = format!("flow-{}", run_id());
    let child_key = format!("{key}-child");
    let (parent, child) = (FlowRun::<E2eFlow>::named(&key), FlowRun::<E2eFlow>::named(&child_key));
    let input = E2eFlowInput { counter: key.clone(), child: Some(child_key.clone()) };
    assert!(node.client.create(&parent, &FlowState::<E2eFlowInput, u32>::new(input)).await.unwrap().created);
    let sent_at = Instant::now();
    node.client.send(&parent, FlowMsg::Continue).await.unwrap();
    let state = eventually("the parent run is done", secs(60), async || {
        let state: Option<FlowState<E2eFlowInput, u32>> = node.client.state(&parent).await?;
        Ok(state.filter(|s| s.status != FlowStatus::Running))
    })
    .await;
    let elapsed = sent_at.elapsed();
    assert_eq!((state.status, state.output), (FlowStatus::Done, Some(2)), "{state:?}");
    assert!(elapsed >= FLOW_SLEEP * 2, "two sleeps of {FLOW_SLEEP:?} took {elapsed:?}");
    let state = node.state::<FlowState<E2eFlowInput, u32>, _>(&child).await;
    assert_eq!((state.status, state.output), (FlowStatus::Done, Some(1)), "{state:?}");
    for id in [key, child_key] {
        let entries = node.state::<CounterState, _>(&Counter { id }).await.entries;
        assert_eq!(entries.iter().map(|e| e.node.as_str()).collect::<Vec<_>>(), [WORKER_ID], "{entries:?}");
    }
}

async fn sigterm_stops_the_executor_with_exit_code_0() {
    docker(&["stop", "-t", "15", executor()], secs(60), true).await.unwrap();
    let state = docker(&["inspect", "-f", "{{.State.ExitCode}} {{.State.OOMKilled}}", executor()], secs(60), true)
        .await
        .unwrap();
    assert_eq!(state.text.trim(), "0 false", "the exit code after SIGTERM");
}
