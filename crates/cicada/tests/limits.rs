//! What a `worker` token reaches that is limited to actor types (ADR 0146), on a node as `App` guards it: requests, and
//! the effects in the report of a turn. `scopes.rs` has every route.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use axum::routing::get;
use cicada::actor::contract_of;
use cicada::actors::{Flow, FlowActor, FlowRun, Step, flow_routes};
use cicada::agents::{AgentRuns, Catalog, Runs};
use cicada::app::{App, Env};
use cicada::axum::ApiRoutes;
use cicada::containers::{
    ContainerActor, ContainerRoutes, ContainerRuntime, ContainerSettings, ContainerSpec, ContainerState, FakeRuntime,
    LogLine, LogStream, MemoryOutputStore, PREFIX_LABEL, Run,
};
use cicada::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tower::ServiceExt;

/// A flow of the node, which the token `shop` only calls: its output is what its step `check` gave.
struct Report;

impl Flow for Report {
    const TYPE: &'static str = "crm.report";
    type Input = String;
    type Output = String;

    async fn run(&self, step: &mut Step, name: String) -> Result<String, HandlerError> {
        step.run("check", |_key| async move { Ok::<_, HandlerError>(format!("checked {name}")) }).await
    }
}

/// The agent runs of the node, whose agent `scanner` is an image that is there already.
struct Scans;

impl Runs for Scans {
    const TYPE: &'static str = "crm.agent-run";
    const CONTAINER_TYPE: &'static str = "crm.agent-container";
}

fn scans(runtime: &FakeRuntime) -> AgentRuns<Scans> {
    let limits = json!({"time": "PT5M", "cpuMillis": 1000, "memoryBytes": 1 << 30, "outputBytes": 1 << 20});
    let catalog = json!({"images": {"scanner": {"reference": "scanner:1", "pull": "never"}},
        "limits": {"default": limits, "max": limits}});
    let catalog = Catalog::new(serde_json::from_value(catalog).unwrap()).unwrap();
    let settings = ContainerSettings::new("scan-").unwrap();
    AgentRuns::new(Arc::new(catalog), Arc::new(runtime.clone()), settings, Arc::new(MemoryOutputStore::new()))
}

/// Routes of the host's own, described as ones that take a `worker` token.
fn host_routes() -> ApiRoutes {
    let paths = ["/host/work", "/host/node", "/host/flows/{type}/{key}"];
    let router = paths.iter().fold(Router::new(), |router, path| router.route(path, get(|| async { "{}" })));
    let described = json!({"get": {"security": [{"bearer": ["worker"]}], "responses": {}}});
    let paths: serde_json::Map<_, _> = paths.iter().map(|path| ((*path).to_owned(), described.clone())).collect();
    ApiRoutes::new(router, json!({"paths": paths}))
}

/// The token of `name`.
fn token(name: &str) -> String {
    format!("{name}-0123456789abcdef0123456789abcdef")
}

/// A line of `App::tokens` for the token of `name`, with these `words`.
fn line(name: &str, scopes: &str, words: &str) -> String {
    let digest: String = Sha256::digest(token(name)).iter().map(|b| format!("{b:02x}")).collect();
    format!("{scopes} sha256:{digest} {name} {words}\n")
}

/// A node that hosts the flow [`Report`], the container job and the agent runs [`Scans`], with the tokens `admin` of an
/// operator, `runner` of a worker without a limit and `shop` of one with a limit.
struct Node {
    routes: Router,
    runtime: FakeRuntime,
    stop: oneshot::Sender<()>,
    serving: tokio::task::JoinHandle<Result<(), cicada::app::AppError>>,
    _folder: tempfile::TempDir,
}

impl Node {
    async fn start(words: &str) -> Self {
        Self::start_with(words, |routes| routes).await
    }

    /// [`Self::start`] with what the host makes of the routes.
    async fn start_with(words: &str, mount: impl FnOnce(Router) -> Router + Send + 'static) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("a.db");
        let runtime = FakeRuntime::new();
        let jobs = ContainerActor::generic(runtime.clone(), ContainerSettings::new("job-").unwrap());
        let containers = ContainerRoutes::new(runtime.clone()).actor(&jobs);
        let scans = scans(&runtime);
        let (send, receive) = oneshot::channel();
        let app = App::new()
            .host(FlowActor::new(Report))
            .host(jobs)
            .routes(flow_routes)
            .routes(move |system| containers.build(system))
            .host(scans.flow())
            .host(scans.containers())
            .routes(move |system| scans.routes(system))
            .tokens(line("admin", "operator", "") + &line("runner", "worker", "") + &line("shop", "worker", words))
            .routes(|_| host_routes())
            .http(move |routes, _| {
                let routes = mount(routes);
                let _ = send.send(routes.clone());
                routes
            });
        let args = ["app", "serve", "--listen", "127.0.0.1:0", "--store", store.to_str().unwrap()];
        let args = args.map(Into::into).to_vec();
        let (stop, stopped) = oneshot::channel::<()>();
        let mut serving = tokio::spawn(app.run_with(args, Env::new(), std::io::sink(), async move {
            let _ = stopped.await;
        }));
        let Ok(routes) = receive.await else { panic!("serve ended: {:?}", (&mut serving).await) };
        let node = Self { routes, runtime, stop, serving, _folder: folder };
        // The routes are there before the node has registered its types.
        for name in ["cicada.container", Report::TYPE, Scans::TYPE] {
            let known = async |path: String| node.get("admin", &path).await.0 == StatusCode::OK;
            while !known(format!("/types/{name}")).await && !known(format!("/api/types/{name}")).await {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
        node
    }

    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.serving.await.unwrap().unwrap();
    }

    /// The answer to `method path` with the token of `name`: its status and its JSON.
    async fn ask(&self, name: &str, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::builder().method(method).uri(path);
        let request = request.header("authorization", format!("Bearer {}", token(name)));
        let request = request.header("content-type", "application/json");
        let body = if body.is_null() { Body::empty() } else { Body::from(body.to_string()) };
        let answer = self.routes.clone().oneshot(request.body(body).unwrap()).await.unwrap();
        let status = answer.status();
        let bytes = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    async fn get(&self, name: &str, path: &str) -> (StatusCode, Value) {
        self.ask(name, Method::GET, path, Value::Null).await
    }
}

/// An actor of the program that the token `shop` belongs to. No node hosts it: these tests lease its turns.
#[cicada::actor_ref(type = "shop.order", message = OrderMsg)]
struct Order {
    id: String,
}

#[cicada::message]
enum OrderMsg {
    Go,
    Failed(cicada::Failed),
    Stopped(cicada::Stopped),
}

#[cicada::state]
#[derive(Default)]
struct OrderState {
    count: u32,
}

struct OrderActor;

impl Actor for OrderActor {
    type Ref = Order;
    type State = OrderState;

    async fn handle(&self, _turn: &mut Turn<Self>, _message: OrderMsg) -> HandlerResult {
        unreachable!("the tests report the turns themselves")
    }
}

const LIMIT: &str = "hosts=shop.* calls=crm.report";
/// The end of every refusal under [`LIMIT`].
const LINE: &str = "; its line has hosts=shop.* calls=crm.report";

impl Node {
    /// Asks with `shop` and checks the refusal.
    async fn refuses(&self, method: Method, path: &str, body: Value, what: &str) {
        let (status, problem) = self.ask("shop", method.clone(), path, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {problem}");
        assert_eq!(problem["type"], "urn:cicada:problem:forbidden");
        assert_eq!(problem["detail"], format!("the token shop may not {what}{LINE}"));
        let prefix = path.split('?').next().unwrap();
        assert_eq!(problem["instance"], prefix);
    }

    /// Asks with the token of `name` and checks that it was let in.
    async fn done(&self, name: &str, method: Method, path: &str, body: Value) -> Value {
        let (status, answer) = self.ask(name, method.clone(), path, body).await;
        assert!(status.is_success(), "{method} {path} as {name}: {status} {answer}");
        answer
    }

    /// Registers the type `name` with the contract of [`OrderActor`], and gives its hash.
    async fn register(&self, token: &str, name: &str) -> String {
        let contract = contract_of::<OrderActor>().unwrap().to_json();
        let body = json!({"state": contract["state"], "messages": contract["messages"]});
        let registered = self.done(token, Method::PUT, &format!("/types/{name}"), body).await;
        registered["hash"].as_str().unwrap().to_owned()
    }

    /// Creates the actor `name/x`, sends it `Go` and leases that turn, all with one token.
    async fn lease(&self, token: &str, name: &str) -> Value {
        let hash = self.register(token, name).await;
        self.done(token, Method::PUT, &format!("/actors/{name}/x"), json!({"state": {"count": 0}})).await;
        self.done(token, Method::POST, &format!("/actors/{name}/x/messages"), json!({"type": "Go"})).await;
        let body = json!({"owner": "w", "types": {name: hash}, "limit": 1});
        let leased = self.done(token, Method::POST, "/leases", body).await;
        leased["leases"][0].clone()
    }

    async fn complete(&self, token: &str, lease: &Value, report: Value) -> Value {
        let body = json!({"actor": lease["actor"], "epoch": lease["epoch"], "messageId": lease["message"]["id"],
            "report": report});
        self.done(token, Method::POST, "/leases/complete", body).await
    }

    /// Reports a turn of `shop.order/x` with `effects`, which the limit refuses with `what`: the report is rejected and
    /// nothing of it applies, and the failure that the worker reports next ends the message.
    async fn refuses_effect(&self, effects: Value, what: &str) {
        let lease = self.lease("shop", "shop.order").await;
        let report = json!({"kind": "returned", "state": {"kind": "set", "value": {"count": 7}}, "effects": effects});
        let answer = self.complete("shop", &lease, report).await;
        let reason = format!("the token shop may not {what}{LINE}");
        let failure = json!({"cause": "commit", "retryable": false, "reason": reason});
        assert_eq!(answer, json!({"result": "rejected", "failure": failure}), "{effects}");
        let order = self.done("admin", Method::GET, "/actors/shop.order/x", Value::Null).await;
        assert_eq!((&order["state"]["count"], &order["version"]), (&json!(0), &lease["version"]), "{effects}");
        assert_eq!(self.done("admin", Method::GET, "/watches", Value::Null).await["items"], json!([]), "{effects}");

        let failed = json!({"kind": "failed", "cause": "commit", "retryable": false, "reason": reason});
        assert_eq!(self.complete("shop", &lease, failed).await["outcome"]["kind"], "failed");
        let message = format!("/messages/{}", lease["message"]["id"].as_str().unwrap());
        let ended = self.done("admin", Method::GET, &message, Value::Null).await;
        assert_eq!((&ended["status"], &ended["error"]), (&json!("failed"), &json!(reason)), "{ended}");
        self.done("admin", Method::DELETE, "/actors/shop.order/x", Value::Null).await;
    }
}

/// A state of [`Report`] whose step `check` is saved already.
fn saved_step() -> Value {
    json!({"input": "a", "journal": [{"kind": "step", "id": "check", "result": "mine"}]})
}

fn new_run() -> Value {
    serde_json::to_value(FlowRun::<Report>::initial("a".to_owned())).unwrap()
}

fn new_job() -> Value {
    serde_json::to_value(ContainerState::new(Run::image("alpine:3"))).unwrap()
}

#[tokio::test]
async fn a_called_flow_starts_from_its_input() {
    let node = Node::start(LIMIT).await;
    let what = "start crm.report, which it does not host, with more than its input";
    let fields = [("journal", saved_step()["journal"].clone()), ("status", json!("cancelling")), ("tries", json!(1))];
    let reply = json!({"actor": {"to": "crm.report/b"}});
    let more = [("reply", reply), ("armed", json!("m")), ("rerun", json!(true)), ("unknown", json!({}))];
    for (field, value) in fields.into_iter().chain(more) {
        let mut state = new_run();
        state[field] = value;
        node.refuses(Method::PUT, "/actors/crm.report/a", json!({"state": state}), what).await;
    }
    assert_eq!(node.get("admin", "/actors/crm.report/a").await.0, StatusCode::NOT_FOUND);

    node.done("shop", Method::PUT, "/actors/crm.report/a", json!({"state": new_run()})).await;
    node.done("shop", Method::PUT, "/actors/crm.report/b", json!({"state": {"input": "a"}})).await;
    node.done("shop", Method::POST, "/actors/crm.report/a/messages", json!({"type": "Continue"})).await;
    let run = node.done("shop", Method::GET, "/flows/crm.report/a?wait=30s", Value::Null).await;
    assert_eq!((&run["status"], &run["output"]), (&json!("done"), &json!("checked a")));

    // One that hosts the type writes any state of it.
    node.done("runner", Method::PUT, "/actors/crm.report/c", json!({"state": saved_step()})).await;
    node.stop().await;
}

#[tokio::test]
async fn a_type_that_is_not_registered_has_no_new_state() {
    let node = Node::start("hosts=shop.* calls=crm.later").await;
    let (status, problem) = node.ask("shop", Method::PUT, "/actors/crm.later/a", json!({"state": new_run()})).await;
    assert_eq!((status, &problem["type"]), (StatusCode::NOT_FOUND, &json!("urn:cicada:problem:no-such-type")));
    let lease = node.lease("shop", "shop.order").await;
    let creates = json!([{"address": "crm.later/a", "state": new_run(), "child": true}]);
    let report = json!({"kind": "returned", "state": {"kind": "unchanged"}, "effects": {"creates": creates}});
    let answer = node.complete("shop", &lease, report).await;
    assert_eq!(answer["failure"]["reason"], "Create of crm.later/a: its type is not registered");
    node.stop().await;
}

#[tokio::test]
async fn the_routes_of_a_called_run_give_no_results_of_its_steps() {
    let node = Node::start(LIMIT).await;
    let run = "/flows/crm.report/a";
    node.done("shop", Method::PUT, run, json!({"input": "a"})).await;
    let open =
        node.done("shop", Method::GET, &format!("{run}?wait=30s&include=input&include=steps"), Value::Null).await;
    assert_eq!((&open["output"], &open["input"]), (&json!("checked a"), &json!("a")));
    assert_eq!((&open["steps"][0]["id"], &open["steps"][0]["result"]), (&json!("check"), &Value::Null), "{open}");
    let what = "read the results of the steps of crm.report, which it does not host";
    for query in ["include=results", "include=steps&include=results", "%69nclude=%72esults"] {
        node.refuses(Method::GET, &format!("{run}?{query}"), Value::Null, what).await;
    }
    node.done("runner", Method::GET, &format!("{run}?include=results"), Value::Null).await;
    node.done("shop", Method::POST, &format!("{run}/cancel"), Value::Null).await;
    let (status, _) = node.ask("shop", Method::POST, &format!("{run}/retry"), Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT, "a run that is done");
    node.refuses(Method::GET, "/flows/shopping.cart/a", Value::Null, "call shopping.cart").await;
    node.stop().await;
}

/// The routes of one container job serve a limited token the types that it calls and that others host.
#[tokio::test]
async fn the_container_routes_serve_types_that_are_called_and_hosted_by_others() {
    let node = Node::start("hosts=shop.* calls=cicada.container").await;
    let line = "; its line has hosts=shop.* calls=cicada.container";
    let contract = node.done("shop", Method::GET, "/types/cicada.container", Value::Null).await;
    let own = json!({"state": contract["state"], "messages": contract["messages"]});
    node.done("shop", Method::PUT, "/types/shop.job", own).await;

    // A container of another job, with the label that its actor gives it.
    let mut other = ContainerSpec::new("agent-r", "alpine:3");
    other.labels.insert(PREFIX_LABEL.to_owned(), "agent-".to_owned());
    node.runtime.create(&other).await.unwrap();
    node.runtime.start("agent-r").await.unwrap();
    node.runtime.push_log("agent-r", LogLine::new(cicada::time::from_micros(1), LogStream::Out, "of another"));
    let mut names_it = new_job();
    for (field, value) in [("name", "agent-r"), ("phase", "started"), ("goal", "run")] {
        names_it[field] = json!(value);
    }

    // Not a type that it hosts itself.
    node.done("shop", Method::PUT, "/actors/shop.job/r", json!({"state": names_it})).await;
    let what = "read a container of shop.job, which it hosts";
    for route in ["", "/log", "/log/stream"] {
        let (status, problem) = node.get("shop", &format!("/containers/shop.job/r{route}")).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{route}");
        assert_eq!(problem["detail"], format!("the token shop may not {what}{line}"));
    }

    // A job that it only calls starts from its request.
    let job = "/actors/cicada.container/r";
    let (status, problem) = node.ask("shop", Method::PUT, job, json!({"state": names_it})).await;
    let what = "start cicada.container, which it does not host, with more than its request";
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(problem["detail"], format!("the token shop may not {what}{line}"));
    let mut started = new_job();
    started["goal"] = json!("run");
    node.done("shop", Method::PUT, job, json!({"state": started})).await;
    node.done("shop", Method::POST, &format!("{job}/messages"), json!({"type": "Check"})).await;
    while node.done("shop", Method::GET, "/containers/cicada.container/r", Value::Null).await["status"] != "running" {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    node.runtime.push_log("job-r", LogLine::new(cicada::time::from_micros(1), LogStream::Out, "of its own"));
    let log = node.done("shop", Method::GET, "/containers/cicada.container/r/log", Value::Null).await;
    assert_eq!(log["items"][0]["text"], "of its own");
    let (status, _) = node.get("shop", "/containers/cicada.container/r/files").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    node.stop().await;
}

/// A program that calls the type of the agent runs reads and stops them; the runs of other types are out of its reach.
#[tokio::test]
async fn the_routes_of_agent_runs_serve_the_types_that_are_called_and_hosted_by_others() {
    let node = Node::start("hosts=shop.* calls=crm.agent-run").await;
    let line = "; its line has hosts=shop.* calls=crm.agent-run";
    let reads = ["transcript", "files", "files/content?path=report.json"];
    let routes = |name: &str| {
        let reads = reads.map(|route| (Method::GET, format!("/agent-runs/{name}/r/{route}")));
        reads.into_iter().chain([(Method::POST, format!("/agent-runs/{name}/r/stop"))]).collect::<Vec<_>>()
    };
    for (method, path) in routes("crm.agent-container").into_iter().chain(routes("shop.agent-run")) {
        let (status, problem) = node.ask("shop", method.clone(), &path, Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {problem}");
        let what = match (path.contains("shop."), &method) {
            (false, _) => "call crm.agent-container",
            (true, &Method::POST) => "stop an agent run of shop.agent-run, which it hosts",
            (true, _) => "read an agent run of shop.agent-run, which it hosts",
        };
        assert_eq!(problem["detail"], format!("the token shop may not {what}{line}"));
    }

    let run = "/flows/crm.agent-run/r";
    let spec = json!({"harness": {"kind": "command", "argv": ["scan"]}, "image": "scanner", "prompt": ""});
    node.done("shop", Method::PUT, run, json!({"input": {"author": {"id": "app"}, "spec": spec}})).await;
    let stop = "/agent-runs/crm.agent-run/r/stop";
    loop {
        let (status, problem) = node.ask("shop", Method::POST, stop, Value::Null).await;
        if status == StatusCode::NO_CONTENT {
            break;
        }
        let kind = "urn:cicada:problem:agent-run-not-started";
        assert_eq!((status, &problem["type"]), (StatusCode::CONFLICT, &json!(kind)), "{problem}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let end = node.done("shop", Method::GET, &format!("{run}?wait=30s"), Value::Null).await;
    assert_eq!(end["output"]["outcome"], "stopped", "{end}");
    for (method, path) in routes("crm.agent-run") {
        let (status, problem) = node.ask("shop", method.clone(), &path, Value::Null).await;
        let reached = if path.ends_with("report.json") { StatusCode::NOT_FOUND } else { StatusCode::OK };
        let reached = if method == Method::POST { StatusCode::NO_CONTENT } else { reached };
        assert_eq!(status, reached, "{method} {path}: {problem}");
    }
    node.stop().await;
}

#[tokio::test]
async fn a_send_to_another_type_is_refused() {
    let node = Node::start(LIMIT).await;
    let sends = json!([
        {"id": "m1", "to": "shop.order/x", "type": "Go", "payload": {}},
        {"id": "m2", "to": "cicada.container/x", "type": "Stop", "payload": {}, "retryOf": "m0"},
    ]);
    node.refuses_effect(json!({"sends": sends}), "call cicada.container").await;
    assert_eq!(node.get("admin", "/messages/m1").await.0, StatusCode::NOT_FOUND);
    node.stop().await;
}

#[tokio::test]
async fn a_create_of_another_type_or_of_a_run_with_saved_steps_is_refused() {
    let node = Node::start(LIMIT).await;
    for child in [false, true] {
        let create = |address: &str, state: Value| json!({"address": address, "state": state, "child": child});
        let other = json!({"creates": [create("cicada.container/x", new_job())]});
        node.refuses_effect(other, "call cicada.container").await;
        let what = "start crm.report, which it does not host, with more than its input";
        let two = [create("crm.report/a", new_run()), create("crm.report/b", saved_step())];
        node.refuses_effect(json!({"creates": two}), what).await;
        assert_eq!(node.get("admin", "/actors/crm.report/a").await.0, StatusCode::NOT_FOUND);
    }
    node.stop().await;
}

#[tokio::test]
async fn a_watch_of_other_types_is_refused() {
    let node = Node::start("hosts=shop.* calls=crm.report").await;
    node.register("shop", "shop.order").await;
    for target in ["*", "cicada.container/x", "cicada.container", "crm.report", "crm", "shop", "shopping"] {
        let effect = json!({"watches": [{"target": target, "set": true}]});
        node.refuses_effect(effect, &format!("watch {target}")).await;
        let watch = json!({"target": target, "watcher": "shop.order/x"});
        node.refuses(Method::PUT, "/watches", watch, &format!("watch {target}")).await;
    }
    let watch = json!({"target": "crm.report/a", "watcher": "crm.report/a"});
    node.refuses(Method::PUT, "/watches", watch, "host crm.report").await;
    node.stop().await;
}

#[tokio::test]
async fn a_control_of_a_type_that_it_only_calls_is_refused() {
    let node = Node::start(LIMIT).await;
    for effect in ["pause", "resume", "purge", "delete"] {
        let controls = json!([{"effect": effect, "actor": "crm.report/a"}]);
        let what = "pause, resume, purge or delete crm.report/a, which it does not host";
        node.refuses_effect(json!({"controls": controls}), what).await;
    }
    node.stop().await;
}

/// Everything that a limited token may do in one turn: it starts a run as a flow does (`request_flow`), and acts on its
/// own types.
#[tokio::test]
async fn the_effects_on_its_own_and_its_called_types_apply() {
    let node = Node::start(LIMIT).await;
    let lease = node.lease("shop", "shop.order").await;
    node.done("shop", Method::PUT, "/actors/shop.order/y", json!({"state": {"count": 0}})).await;
    let watches = ["crm.report/a", "shop.order/y", "shop.order"].map(|target| json!({"target": target, "set": true}));
    let removed = json!({"target": "*", "set": false});
    let effects = json!({
        "creates": [{"address": "crm.report/a", "state": new_run(), "child": true},
            {"address": "shop.order/z", "state": {"count": 3}, "child": false}],
        "sends": [{"id": "m1", "to": "crm.report/a", "type": "Continue", "payload": {}},
            {"id": "m2", "to": "shop.order/z", "type": "Go", "payload": {}}],
        "watches": watches.into_iter().chain([removed]).collect::<Vec<_>>(),
        "controls": [{"effect": "pause", "actor": "shop.order/y"}],
        "cancels": ["m0"],
    });
    let report = json!({"kind": "returned", "state": {"kind": "set", "value": {"count": 1}}, "effects": effects});
    let answer = node.complete("shop", &lease, report).await;
    assert_eq!((&answer["result"], &answer["outcome"]["kind"]), (&json!("completed"), &json!("done")), "{answer}");
    let run = node.done("shop", Method::GET, "/flows/crm.report/a?wait=30s", Value::Null).await;
    assert_eq!((&run["output"], &run["parent"]), (&json!("checked a"), &json!("shop.order/x")));
    for target in ["crm.report/b", "shop.order"] {
        node.done("shop", Method::PUT, "/watches", json!({"target": target, "watcher": "shop.order/x"})).await;
    }
    node.stop().await;
}

/// Whoever hosts the type renews, releases and completes its turns.
#[tokio::test]
async fn a_lease_of_another_type_is_out_of_reach() {
    let node = Node::start("hosts=shop.* calls=crm.report calls=crm.order").await;
    let line = "; its line has hosts=shop.* calls=crm.report calls=crm.order";
    let lease = node.lease("runner", "crm.order").await;
    let (actor, epoch) = (&lease["actor"], &lease["epoch"]);
    let report = json!({"kind": "returned", "state": {"kind": "set", "value": {"count": 9}}, "effects": {}});
    let complete = json!({"actor": actor, "epoch": epoch, "messageId": lease["message"]["id"], "report": report});
    let held = json!({"actor": actor, "epoch": epoch});
    let types = json!({"owner": "w", "types": {"crm.order": "sha256:0", "shop.order": "sha256:0"}, "limit": 1});
    for (path, body) in
        [("/renew", held.clone()), ("/release", held.clone()), ("/complete", complete.clone()), ("", types)]
    {
        let (status, problem) = node.ask("shop", Method::POST, &format!("/leases{path}"), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {problem}");
        assert_eq!(problem["detail"], format!("the token shop may not host crm.order{line}"));
    }
    let renewed = node.done("runner", Method::POST, "/leases/renew", held).await;
    assert_eq!(renewed["result"], "renewed", "the lease is as it was");
    let done = node.done("runner", Method::POST, "/leases/complete", complete).await;
    assert_eq!(done["result"], "completed");

    let contract = contract_of::<OrderActor>().unwrap().to_json();
    let body = json!({"state": contract["state"], "messages": contract["messages"], "version": 2});
    let (status, _) = node.ask("shop", Method::PUT, "/types/crm.order", body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    node.stop().await;
}

/// The check and the handler read one path alike, however it is written and wherever a host serves the API.
#[tokio::test]
async fn an_encoded_type_and_a_prefix_change_nothing() {
    let node = Node::start_with(LIMIT, |routes| Router::new().nest("/api", routes)).await;
    node.done("shop", Method::PUT, "/api/actors/crm.report/a", json!({"state": new_run()})).await;
    node.done("shop", Method::GET, "/api/flows/crm.report/a", Value::Null).await;
    for (method, path, body, what) in [
        (Method::PUT, "/api/actors/cicada.container/a", json!({"state": new_job()}), "call cicada.container"),
        (Method::GET, "/api/flows/cicada.container/a", Value::Null, "call cicada.container"),
        (Method::GET, "/api/containers/cicada.container/a/log", Value::Null, "call cicada.container"),
        (Method::GET, "/api/agent-runs/crm.agent-run/a/files", Value::Null, "call crm.agent-run"),
        (Method::POST, "/api/agent-runs/crm.agent-run/a/stop", Value::Null, "call crm.agent-run"),
        (Method::PUT, "/api/types/%63rm.report", json!({"state": {}, "messages": {}}), "host crm.report"),
        (Method::GET, "/api/actors", Value::Null, ""),
    ] {
        if what.is_empty() {
            assert_eq!(node.get("shop", path).await.0, StatusCode::FORBIDDEN);
        } else {
            node.refuses(method, path, body, what).await;
        }
    }
    // A type has no character that is encoded, so an encoded one is no type: the check says so as the handler does.
    for name in ["%63icada.container", "crm%2Ereport", "crm.report%2Fa", "Crm.report"] {
        let path = format!("/api/actors/{name}/a");
        let (status, _) = node.ask("shop", Method::PUT, &path, json!({"state": new_job()})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
    }
    let (status, _) = node.ask("shop", Method::PUT, "/api//actors/crm.report/a", json!({"state": new_run()})).await;
    assert_ne!(status, StatusCode::OK);
    node.stop().await;
}

/// A route that a host adds takes a `worker` token when its description says so, and has no rule for a limited one.
#[tokio::test]
async fn a_route_that_a_host_adds_is_closed_to_a_limited_token() {
    let node = Node::start(LIMIT).await;
    for path in ["/host/work", "/host/node", "/host/flows/crm.report/a"] {
        node.done("runner", Method::GET, path, Value::Null).await;
        node.refuses(Method::GET, path, Value::Null, "use this route").await;
    }
    node.stop().await;
}
