//! The flow routes on virtual time with `TestActors`, and their OpenAPI document. The served node, the client and the
//! commands are tested in `cicada-client` and `cicada-app`.
#![cfg(feature = "http")]

use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::runtime::RegisterContractResult;
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowMsg, FlowOutcome, FlowRun, FlowState, ReplyRoute, Step, flow_routes,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;

const SECOND: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Job {
    text: String,
    #[serde(default)]
    sleep: u64,
}

/// Fails with `bad`, and with `undone`, whose cleanup does a step; waits for the signal `go` with `ask`, or sleeps and
/// returns the length of its text.
struct Work;

impl Flow for Work {
    const TYPE: &'static str = "test.work";
    type Input = Job;
    type Output = usize;

    async fn run(&self, step: &mut Step, job: Job) -> Result<usize, HandlerError> {
        if job.text == "ask" {
            return Ok(step.signal::<String>("go").await?.len());
        }
        if job.sleep > 0 {
            step.sleep("nap", Duration::from_secs(job.sleep)).await?;
        }
        if job.text == "bad" || job.text == "undone" {
            return Err(HandlerError::permanent("bad text"));
        }
        Ok(job.text.len())
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, job: Job) -> HandlerResult {
        if job.text == "bad" {
            return Ok(());
        }
        cleanup.run("undo", |_key| async { Ok::<_, HandlerError>(()) }).await
    }
}

/// Takes nothing and returns nothing: its output is `null`.
struct Quiet;

impl Flow for Quiet {
    const TYPE: &'static str = "test.quiet";
    type Input = ();
    type Output = ();

    async fn run(&self, _step: &mut Step, _: ()) -> HandlerResult {
        Ok(())
    }
}

/// A plain actor.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Counter {
    name: String,
}

impl ActorRef for Counter {
    const TYPE: &'static str = "counter";
    type Message = CounterMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CounterMsg {
    Add,
}

struct CounterActor;

impl Actor for CounterActor {
    type Ref = Counter;
    type State = NoState;

    async fn handle(&self, _: &mut Turn<Self>, _: CounterMsg) -> HandlerResult {
        Ok(())
    }
}

async fn node() -> (TestActors, Router) {
    let test = TestActors::builder()
        .with(|node| node.host(FlowActor::new(Work)).host(FlowActor::new(Quiet)).host(CounterActor))
        .build()
        .await
        .unwrap();
    let routes = flow_routes(test.system().clone()).into();
    (test, routes)
}

/// The status and the body of `method path` with `body`.
async fn call(routes: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder().method(method).uri(path);
    let request = match body {
        Some(body) => request.header("content-type", "application/json").body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    };
    let response = routes.clone().oneshot(request.unwrap()).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn input(text: &str) -> Option<Value> {
    Some(json!({"input": {"text": text}}))
}

fn sleeping(text: &str, sleep: u64) -> Option<Value> {
    Some(json!({"input": {"text": text, "sleep": sleep}}))
}

fn work(key: &str) -> FlowRun<Work> {
    FlowRun::named(key)
}

/// The types of the messages that wait for `key`.
async fn pending(test: &TestActors, key: &str) -> Vec<String> {
    test.pending(&work(key)).await.into_iter().map(|m| m.message_type).collect()
}

#[tokio::test(start_paused = true)]
async fn a_run_is_started_read_and_done() {
    let (test, routes) = node().await;
    let (status, body) = call(&routes, "PUT", "/flows/test.work/w1", input("abc")).await;
    assert_eq!((status, body), (StatusCode::CREATED, json!({"run": "test.work/w1", "created": true})));
    let started = cicada::time::format_instant(test.now());
    test.run_until_idle().await;

    let (status, body) = call(&routes, "GET", "/flows/test.work/w1", None).await;
    assert_eq!(status, StatusCode::OK);
    let expected = json!({
        "run": "test.work/w1", "type": "test.work", "key": "w1", "status": "done", "output": 3, "failure": null,
        "waiting": null, "startedAt": started, "endedAt": body["endedAt"], "retries": 0, "labels": {}, "parent": null,
        "paused": false, "nextTurnAt": null, "turnRunning": false, "failures": 0, "lastError": null, "stuck": null
    });
    assert_eq!(body, expected, "neither the input nor the steps");
    assert!(body["endedAt"].is_string());
}

#[tokio::test(start_paused = true)]
async fn a_flow_without_an_input_starts_without_a_body_and_its_null_is_an_output() {
    let (test, routes) = node().await;
    assert_eq!(call(&routes, "PUT", "/flows/test.quiet/q1", None).await.0, StatusCode::CREATED);
    let (_, running) = call(&routes, "GET", "/flows/test.quiet/q1", None).await;
    assert_eq!(running.get("output"), None, "a run that is not done has none: {running}");
    test.run_until_idle().await;
    let (_, done) = call(&routes, "GET", "/flows/test.quiet/q1", None).await;
    assert_eq!((&done["status"], done.get("output")), (&json!("done"), Some(&Value::Null)));
}

#[tokio::test(start_paused = true)]
async fn an_input_that_does_not_fit_is_refused_with_a_reason_and_creates_nothing() {
    let (test, routes) = node().await;
    for body in [json!({"input": {"text": 5}}), json!({"input": {}}), json!({})] {
        let (status, problem) = call(&routes, "PUT", "/flows/test.work/w1", Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(problem["type"], "urn:cicada:problem:invalid-state");
        assert_eq!(problem["title"], "Invalid input");
        assert_eq!(
            problem["detail"],
            "The input does not fit the contract of test.work, as `input` of its state: State does not match the \
             registered schema; GET /types/test.work has it"
        );
        assert!(!test.exists(&work("w1")).await);
    }
    let (status, _) = call(&routes, "PUT", "/flows/test.work/w1", Some(json!({"inputs": 1}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a field that is not known");
    let (status, _) = call(&routes, "PUT", "/flows/test.work", input("abc")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a path without a key");
}

#[tokio::test(start_paused = true)]
async fn a_second_start_keeps_the_run_and_its_input_and_sends_nothing() {
    let (test, routes) = node().await;
    call(&routes, "PUT", "/flows/test.work/w1", sleeping("abc", 60)).await;
    let again = async || call(&routes, "PUT", "/flows/test.work/w1", input("a longer text")).await;
    let existed = (StatusCode::OK, json!({"run": "test.work/w1", "created": false}));

    assert_eq!(again().await, existed);
    assert_eq!(pending(&test, "w1").await, ["Continue"], "the one of the first start, not handled yet");
    test.run_until_idle().await;
    let before = (test.version(&work("w1")).await, test.pending(&work("w1")).await);
    assert_eq!(again().await, existed);
    assert_eq!((test.version(&work("w1")).await, test.pending(&work("w1")).await), before, "nothing was sent");

    test.advance_time_by(60 * SECOND).await;
    assert_eq!(call(&routes, "GET", "/flows/test.work/w1", None).await.1["output"], 3, "the first input");
    assert_eq!(again().await, existed);
    assert_eq!(pending(&test, "w1").await, [""; 0], "an ended run gets nothing either");
    assert_eq!(test.list("test.work/").await.len(), 1);
}

/// The process ended between the create and the `Continue`.
#[tokio::test(start_paused = true)]
async fn a_start_that_was_cut_off_goes_on_with_the_next_one() {
    let (test, routes) = node().await;
    test.create(&work("w1"), &FlowRun::<Work>::initial(Job { text: "abc".into(), sleep: 0 })).await;
    assert_eq!(test.run_until_idle().await, 0, "it exists and nothing starts it");

    let (status, body) = call(&routes, "PUT", "/flows/test.work/w1", input("abc")).await;
    assert_eq!((status, &body["created"]), (StatusCode::OK, &json!(false)));
    test.run_until_idle().await;
    assert_eq!(call(&routes, "GET", "/flows/test.work/w1", None).await.1["output"], 3);
}

#[tokio::test(start_paused = true)]
async fn a_read_with_a_wait_answers_at_the_end_of_the_run() {
    let (test, routes) = node().await;
    call(&routes, "PUT", "/flows/test.work/w1", sleeping("abc", 20)).await;
    let started = test.now();
    let read = async { (call(&routes, "GET", "/flows/test.work/w1?wait=60s", None).await, test.now()) };
    let (((status, body), at), _) = tokio::join!(read, test.advance_time_by(60 * SECOND));
    assert_eq!((status, &body["status"], &body["output"]), (StatusCode::OK, &json!("done"), &json!(3)));
    assert!(at >= started + 20 * SECOND && at <= started + 22 * SECOND, "{at}");
}

#[tokio::test(start_paused = true)]
async fn a_wait_that_is_over_answers_with_the_run_as_it_is() {
    let (test, routes) = node().await;
    call(&routes, "PUT", "/flows/test.work/w1", input("ask")).await;
    test.run_until_idle().await;
    let started = test.now();
    let (status, body) = call(&routes, "GET", "/flows/test.work/w1?wait=PT5S", None).await;
    assert_eq!((status, &body["status"], &body["waiting"]), (StatusCode::OK, &json!("running"), &json!("go")));
    assert_eq!(test.now(), started + 5 * SECOND);

    for query in ["wait=61s", "wait=soon", "wait=5s&retries=-1", "wait"] {
        let (status, _) = call(&routes, "GET", &format!("/flows/test.work/w1?{query}"), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
    }
    assert_eq!(call(&routes, "GET", "/flows/test.work/w1?wait=60s", None).await.0, StatusCode::OK);
}

/// `serve` stops its node first and then waits for the open requests.
#[tokio::test(start_paused = true)]
async fn a_wait_ends_when_the_node_stops() {
    let (test, routes) = node().await;
    call(&routes, "PUT", "/flows/test.work/w1", input("ask")).await;
    test.run_until_idle().await;
    let started = test.now();
    let stop = async {
        tokio::time::sleep(3 * SECOND).await;
        test.system().stop().await;
    };
    let ((status, body), ()) = tokio::join!(call(&routes, "GET", "/flows/test.work/w1?wait=60s", None), stop);
    assert_eq!((status, &body["status"]), (StatusCode::OK, &json!("running")));
    assert!(test.now() <= started + 5 * SECOND, "within a poll of the stop");
}

#[tokio::test(start_paused = true)]
async fn a_run_takes_a_signal_until_it_has_ended() {
    let (test, routes) = node().await;
    call(&routes, "PUT", "/flows/test.work/w1", input("ask")).await;
    let signal = async |body: Value| call(&routes, "POST", "/flows/test.work/w1/signals", Some(body)).await;
    let go = json!({"name": "go", "value": "abcd", "id": "s1"});

    let (status, body) = signal(go.clone()).await;
    assert_eq!((status, &body["id"]), (StatusCode::ACCEPTED, &json!("s1")));
    assert!(body["deliverAt"].is_string());
    assert_eq!(signal(go.clone()).await.0, StatusCode::OK, "its id again");
    test.run_until_idle().await;
    assert_eq!(call(&routes, "GET", "/flows/test.work/w1", None).await.1["output"], 4);

    assert_eq!(signal(go).await.0, StatusCode::OK, "a repeat after the end that the signal brought");
    let (status, problem) = signal(json!({"name": "go", "value": null})).await;
    assert_eq!((status, &problem["type"]), (StatusCode::CONFLICT, &json!("urn:cicada:problem:flow-run-conflict")));
    assert_eq!(problem["detail"], "test.work/w1 is done and takes no more signals");

    let (status, problem) = signal(json!({"name": "the go", "value": 1})).await;
    assert_eq!((status, &problem["title"]), (StatusCode::UNPROCESSABLE_ENTITY, &json!("Invalid signal")));
    assert_eq!(signal(json!({"name": "go"})).await.0, StatusCode::BAD_REQUEST, "no value");
    let (status, _) = call(&routes, "POST", "/flows/test.work/w1/signals", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no body");
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_run_runs_its_cleanup_and_ends() {
    let (test, routes) = node().await;
    call(&routes, "PUT", "/flows/test.work/w1", input("ask")).await;
    test.run_until_idle().await;
    let cancel = async || call(&routes, "POST", "/flows/test.work/w1/cancel", None).await;
    assert_eq!(cancel().await.0, StatusCode::ACCEPTED);
    test.run_until_idle().await;
    assert_eq!(call(&routes, "GET", "/flows/test.work/w1", None).await.1["status"], "cancelled");
    let state: FlowState<Job, usize> = test.state(&work("w1")).await;
    assert_eq!(state.cleanup.len(), 1);

    assert_eq!(cancel().await.0, StatusCode::ACCEPTED, "an ended run keeps its end");
    test.run_until_idle().await;
    assert_eq!(call(&routes, "GET", "/flows/test.work/w1", None).await.1["status"], "cancelled");
}

#[tokio::test(start_paused = true)]
async fn a_failed_run_is_retried_and_a_wait_skips_the_old_failure() {
    let (test, routes) = node().await;
    call(&routes, "PUT", "/flows/test.work/w1", sleeping("bad", 10)).await;
    let retry = async || call(&routes, "POST", "/flows/test.work/w1/retry", None).await;
    let (status, problem) = retry().await;
    assert_eq!((status, &problem["type"]), (StatusCode::CONFLICT, &json!("urn:cicada:problem:flow-run-conflict")));
    assert_eq!(problem["detail"], "test.work/w1 is running and goes on; only a failed or a stuck run can be retried");

    test.advance_time_by(10 * SECOND).await;
    let (_, failed) = call(&routes, "GET", "/flows/test.work/w1?wait=5s", None).await;
    assert_eq!((&failed["status"], &failed["failure"]), (&json!("failed"), &json!("bad text")));
    assert_eq!((failed.get("output"), failed.get("notRetryable")), (None, None));

    let (status, body) = retry().await;
    assert_eq!((status, &body["retries"]), (StatusCode::ACCEPTED, &json!(1)));
    let read = call(&routes, "GET", "/flows/test.work/w1?wait=30s&retries=1", None);
    let ((_, again), _) = tokio::join!(read, test.advance_time_by(30 * SECOND));
    assert_eq!((&again["status"], &again["retries"]), (&json!("failed"), &json!(1)), "{again}");
}

/// A cleanup that did a step forbids a retry: the run says so, and so does the refusal.
#[tokio::test(start_paused = true)]
async fn a_failed_run_that_cannot_be_retried_says_why() {
    let (test, routes) = node().await;
    call(&routes, "PUT", "/flows/test.work/w1", input("undone")).await;
    test.run_until_idle().await;
    let (_, run) = call(&routes, "GET", "/flows/test.work/w1", None).await;
    let (status, problem) = call(&routes, "POST", "/flows/test.work/w1/retry", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(run["notRetryable"].as_str().is_some_and(|why| why.contains("its cleanup ran")), "{run}");
    assert_eq!(run["notRetryable"], problem["detail"]);
}

/// The five calls for the run `at`.
fn calls(at: &str) -> [(&'static str, String, Option<Value>); 5] {
    [
        ("PUT", format!("/flows/{at}"), Some(json!({"input": null}))),
        ("GET", format!("/flows/{at}?wait=5s"), None),
        ("POST", format!("/flows/{at}/signals"), Some(json!({"name": "go", "value": 1}))),
        ("POST", format!("/flows/{at}/cancel"), None),
        ("POST", format!("/flows/{at}/retry"), None),
    ]
}

/// The container job by its registered contract, a counter and a type nobody registered; an actor of the first two
/// exists.
#[tokio::test(start_paused = true)]
async fn a_type_that_is_no_flow_is_not_found_on_every_route() {
    let (test, routes) = node().await;
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/reference/contracts/cicada.container.json");
    let container: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let messages = serde_json::from_value(container["messages"].clone()).unwrap();
    let name = cicada::TypeName::parse("cicada.container").unwrap();
    let contract = Contract::new(name, container["state"].clone(), messages);
    let registered = test.system().register_contract(&contract).await.unwrap();
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
    test.create(&Counter { name: "c1".into() }, &json!({})).await;

    for (at, detail) in [
        ("cicada.container/c1", "The type cicada.container is no flow"),
        ("counter/c1", "The type counter is no flow"),
        ("test.nothing/c1", "No registered type test.nothing"),
    ] {
        for (method, path, body) in calls(at) {
            let (status, problem) = call(&routes, method, &path, body).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
            assert_eq!(
                (&problem["type"], &problem["detail"]),
                (&json!("urn:cicada:problem:no-such-type"), &json!(detail))
            );
        }
    }
    assert_eq!(test.pending(&Counter { name: "c1".into() }).await.len(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_run_that_does_not_exist_is_not_found_on_every_route_but_the_start() {
    let (_test, routes) = node().await;
    for (method, path, body) in calls("test.work/nobody").into_iter().skip(1) {
        let (status, problem) = call(&routes, method, &path, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
        assert_eq!(problem["type"], "urn:cicada:problem:no-such-instance", "{method} {path}");
    }
}

/// The other start is a message `Start`, which asks for the outcome; a start on a run that waits for it sends nothing.
#[tokio::test(start_paused = true)]
async fn a_start_leaves_a_run_that_another_message_starts() {
    let (test, routes) = node().await;
    test.create(&work("w1"), &FlowRun::<Work>::initial(Job { text: "abc".into(), sleep: 0 })).await;
    let caller = ReplyRoute::<FlowOutcome<usize>>::actor(ActorAddress::parse("counter/c1").unwrap());
    test.system().send(&work("w1"), FlowMsg::start(caller)).await.unwrap();
    call(&routes, "PUT", "/flows/test.work/w1", input("abc")).await;
    assert_eq!(pending(&test, "w1").await, ["Start"]);
}

// ---- the document ----

/// The document of the routes.
async fn document() -> Value {
    let (test, _) = node().await;
    flow_routes(test.system().clone()).document().clone()
}

/// The document holds the ten routes and no other. Those of one run and the types take a `worker` token, every read a
/// `read` token.
#[tokio::test(start_paused = true)]
async fn the_document_names_the_ten_routes_with_their_scopes() {
    let document = document().await;
    let mut described: Vec<(String, String, Value)> = Vec::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            described.push((path.clone(), method.to_uppercase(), operation["security"].clone()));
        }
    }
    let mut listed: Vec<(String, String, Value)> = [
        ("/flows", "GET", &["read"][..]),
        ("/flows/stats", "GET", &["read"]),
        ("/flows/types", "GET", &["read", "worker"]),
        ("/flows/bulk-cancel", "POST", &["operator"]),
        ("/flows/bulk-retry", "POST", &["operator"]),
        ("/flows/{type}/{key}", "PUT", &["worker"]),
        ("/flows/{type}/{key}", "GET", &["read", "worker"]),
        ("/flows/{type}/{key}/signals", "POST", &["worker"]),
        ("/flows/{type}/{key}/cancel", "POST", &["worker"]),
        ("/flows/{type}/{key}/retry", "POST", &["worker"]),
    ]
    .map(|(path, method, scopes)| {
        let security = scopes.iter().map(|scope| json!({"bearer": [scope]})).collect();
        (path.to_owned(), method.to_owned(), Value::Array(security))
    })
    .to_vec();
    let place = |route: &(String, String, Value)| (route.0.clone(), route.1.clone());
    described.sort_by_key(place);
    listed.sort_by_key(place);
    assert_eq!(described, listed);
}

/// A start needs no body, for a flow without an input; a signal needs one.
#[tokio::test(start_paused = true)]
async fn the_document_marks_only_the_body_of_a_signal_as_required() {
    let paths = &document().await["paths"];
    let required = |body: &Value| body.get("required").and_then(Value::as_bool).unwrap_or(false);
    let start = &paths["/flows/{type}/{key}"]["put"]["requestBody"];
    assert!(start["content"].is_object() && !required(start), "{start}");
    assert!(required(&paths["/flows/{type}/{key}/signals"]["post"]["requestBody"]));
}
