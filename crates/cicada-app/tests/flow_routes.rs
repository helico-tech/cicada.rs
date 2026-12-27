//! Flow runs on a served node (ADR 0122): the commands `run`, `get run`, `get runs`, `signal run`, `cancel run`,
//! `cancel runs`, `retry run` and `retry runs` against the routes of `App::routes(cicada::actors::flow_routes)`, and
//! what protects those routes and a host's own. In real time, on a SQLite file and a port of the loopback address.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use cicada::prelude::*;
use cicada_actors::{Flow, FlowActor, FlowRun, FlowRuns, Step, flow_routes};
use cicada_app::App;
use cicada_axum::ApiRoutes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::common::{CounterActor, Running, TempDb, eventually, no_config, run};

const OPEN: [&str; 5] = ["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"];

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct User {
    email: String,
}

/// Waits for the signal `approval` and returns what it said; `broken@` fails the first time.
struct Onboarding;

static FAILED_ONCE: AtomicBool = AtomicBool::new(false);

impl Flow for Onboarding {
    const TYPE: &'static str = "flows.onboarding";
    type Input = User;
    type Output = Value;

    async fn run(&self, step: &mut Step, user: User) -> Result<Value, HandlerError> {
        if user.email.starts_with("quick@") {
            return Ok(json!({"account": "a1"}));
        }
        if user.email.starts_with("broken@") {
            return step
                .run("mail", |_key| async move {
                    if FAILED_ONCE.swap(true, Ordering::SeqCst) {
                        return Ok(json!("mailed"));
                    }
                    Err(HandlerError::permanent("no mail server"))
                })
                .await;
        }
        step.signal::<Value>("approval").await
    }
}

fn app() -> App {
    App::new().host(FlowActor::new(Onboarding)).host(CounterActor).project(FlowRuns).routes(flow_routes)
}

/// Runs `myapp --server <base> <args>` as an operator does; its output, or its error.
async fn myapp(base: &str, args: &[&str]) -> Result<String, String> {
    let line = [&["myapp", "--server", base], args].concat();
    run(app(), &no_config(), &line).await.map_err(|e| {
        assert_eq!(e.exit_code(), 1, "{e}");
        e.to_string()
    })
}

/// Waits until `run` waits for the signal `approval`, however long its first turn takes on a busy machine.
async fn waits_for_approval(base: &str, run: &str) {
    eventually("the run waits for approval", || async {
        let table = myapp(base, &["get", "run", run]).await.unwrap();
        table.lines().nth(1).unwrap().split_whitespace().nth(2) == Some("approval")
    })
    .await;
}

const QUICK: &str = r#"{"email":"quick@example.com"}"#;
const SLOW: &str = r#"{"email":"a@example.com"}"#;

#[tokio::test]
async fn run_starts_a_flow_and_with_wait_prints_its_output() {
    let db = TempDb::new();
    let (node, base) = Running::serve(app(), &db.env(), &OPEN).await;

    let done = myapp(&base, &["run", "flows.onboarding/u1", "--input", QUICK, "--wait"]).await.unwrap();
    assert_eq!(done, "run flows.onboarding/u1 started\n{\n  \"account\": \"a1\"\n}\n");
    let again = myapp(&base, &["run", "flows.onboarding/u1", "--input", SLOW]).await.unwrap();
    assert_eq!(again, "run flows.onboarding/u1 exists; its first input stays, this one is not used\n");
    let runs = myapp(&base, &["get", "actors", "--prefix", "flows."]).await.unwrap();
    assert_eq!(runs.lines().count(), 2, "one run: {runs}");

    let json = myapp(&base, &["-o", "json", "run", "flows.onboarding/u1", "--input", QUICK, "--wait=5s"]).await;
    let json: Value = serde_json::from_str(&json.unwrap()).unwrap();
    assert_eq!(
        (&json["created"], &json["status"], &json["output"]),
        (&json!(false), &json!("done"), &json!({"account": "a1"}))
    );

    let refused = myapp(&base, &["run", "flows.onboarding/u2", "--input", "{}"]).await.unwrap_err();
    assert!(refused.contains("422 Invalid input: The input does not fit the contract of flows.onb"), "{refused}");
    let none = myapp(&base, &["run", "counter/c1"]).await.unwrap_err();
    assert!(none.contains("The type counter is no flow"), "{none}");
    node.stop().await.unwrap();
}

#[tokio::test]
async fn a_run_is_read_signalled_and_cancelled_from_the_command_line() {
    let db = TempDb::new();
    let (node, base) = Running::serve(app(), &db.env(), &OPEN).await;
    myapp(&base, &["run", "flows.onboarding/u1", "--input", SLOW]).await.unwrap();
    waits_for_approval(&base, "flows.onboarding/u1").await;

    let late = myapp(&base, &["get", "run", "flows.onboarding/u1", "--wait=500ms"]).await.unwrap_err();
    assert_eq!(late, "timed out after 500ms: run flows.onboarding/u1 is still running, waiting for approval");
    let now = myapp(&base, &["get", "run", "flows.onboarding/u1", "--wait=0s"]).await.unwrap_err();
    assert_eq!(now, "timed out after 0s: run flows.onboarding/u1 is still running, waiting for approval");
    let table = myapp(&base, &["get", "run", "flows.onboarding/u1"]).await.unwrap();
    let cells: Vec<&str> = table.lines().nth(1).unwrap().split_whitespace().collect();
    assert_eq!(cells[..4], ["flows.onboarding/u1", "running", "approval", "0"], "{table}");

    let args = ["signal", "run", "flows.onboarding/u1", "approval", "--value", r#"{"ok":true}"#];
    assert_eq!(myapp(&base, &args).await.unwrap(), "signal approval sent to run flows.onboarding/u1\n");
    let done = myapp(&base, &["get", "run", "flows.onboarding/u1", "--wait"]).await.unwrap();
    assert_eq!(done, "{\n  \"ok\": true\n}\n");
    let over = myapp(&base, &args).await.unwrap_err();
    assert!(over.contains("flows.onboarding/u1 is done and takes no more signals"), "{over}");

    myapp(&base, &["run", "flows.onboarding/u2", "--input", SLOW]).await.unwrap();
    let cancelled = myapp(&base, &["cancel", "run", "flows.onboarding/u2"]).await.unwrap();
    assert_eq!(cancelled, "run flows.onboarding/u2 asked to cancel\n");
    let ended = myapp(&base, &["get", "run", "flows.onboarding/u2", "--wait"]).await.unwrap_err();
    assert_eq!(ended, "run flows.onboarding/u2 was cancelled");

    for args in [
        &["get", "run", "flows.onboarding/u9"][..],
        &["get", "run", "flows.onboarding/u9", "--wait"],
        &["signal", "run", "flows.onboarding/u9", "approval"],
        &["cancel", "run", "flows.onboarding/u9"],
        &["retry", "run", "flows.onboarding/u9"],
    ] {
        assert_eq!(myapp(&base, args).await.unwrap_err(), "run flows.onboarding/u9 not found", "{args:?}");
    }
    node.stop().await.unwrap();
}

#[tokio::test]
async fn the_runs_are_listed_from_the_command_line() {
    let db = TempDb::new();
    let (node, base) = Running::serve(app(), &db.env(), &OPEN).await;
    // One after the other: the list is ordered by the milliseconds of the start.
    for (key, input) in [("a", QUICK), ("b", SLOW), ("c", QUICK)] {
        myapp(&base, &["run", &format!("flows.onboarding/{key}"), "--input", input]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // The first cell of each line, without the header.
    let runs = |args: &'static [&'static str]| {
        let base = base.clone();
        async move {
            let table = myapp(&base, &[&["get", "runs"], args].concat()).await.unwrap();
            assert!(table.starts_with("RUN "), "{table}");
            let cells = |line: &str| line.split_whitespace().next().unwrap().replace("flows.onboarding/", "");
            table.lines().skip(1).map(cells).collect::<Vec<_>>()
        }
    };
    eventually("two runs are done", || async { runs(&["--status", "done"]).await == ["c", "a"] }).await;
    // The list follows the runs: `b` may come later than the other two, and its signal later than `b`.
    let running = ["get", "runs", "--status", "running", "-o", "json"];
    let waiting = || async {
        let json: Value = serde_json::from_str(&myapp(&base, &running).await.unwrap()).unwrap();
        json[0]["waiting"] == "approval"
    };
    eventually("the list has the third, which waits", waiting).await;
    assert_eq!(runs(&[]).await, ["c", "b", "a"]);
    assert_eq!(runs(&["--asc", "--limit", "2"]).await, ["a", "b"]);
    assert_eq!(runs(&["--limit", "1", "--all"]).await, ["c", "b", "a"]);
    assert_eq!(runs(&["--status", "running", "--status", "failed", "--type", "flows.onboarding"]).await, ["b"]);
    assert_eq!(runs(&["--prefix", "flows.onboarding/c"]).await, ["c"]);
    assert_eq!(runs(&["--ended-since", "2020-01-01T00:00:00Z", "--limit", "1", "--all"]).await, ["c", "a"]);
    assert_eq!(runs(&["--ended-until", "2020-01-01T00:00:00Z"]).await, [""; 0]);
    assert_eq!(
        runs(&["--started-since", "2020-01-01T00:00:00Z", "--started-until", "2020-01-02T00:00:00Z"]).await.len(),
        0
    );
    assert!(runs(&["--parent", "flows.onboarding/a"]).await.is_empty());
    assert!(runs(&["--label", "team=core"]).await.is_empty());

    // The list has no outputs, so its table says nothing about them.
    let headers = async |args: &[&str]| {
        let table = myapp(&base, &[args, &["-o", "wide"]].concat()).await.unwrap();
        table.lines().next().unwrap().split_whitespace().map(str::to_owned).collect::<Vec<_>>()
    };
    let one =
        ["RUN", "STATUS", "WAITING", "RETRIES", "STUCK", "STARTED", "ENDED", "FAILURE", "OUTPUT", "NOT-RETRYABLE"];
    let one = [&one[..], &["NEXT-TURN"]].concat();
    assert_eq!(headers(&["get", "run", "flows.onboarding/a"]).await, one);
    assert_eq!(headers(&["get", "runs"]).await, [&one[..8], &one[9..]].concat());

    let json = myapp(&base, &running).await.unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!((&json[0]["key"], &json[0]["waiting"]), (&json!("b"), &json!("approval")), "{json}");
    node.stop().await.unwrap();
}

/// A run that was only created is stuck, as after a start that was cut off.
#[tokio::test]
async fn a_stuck_run_is_found_explained_and_moved_on_from_the_command_line() {
    let db = TempDb::new();
    let (node, base) = Running::serve(app(), &db.env(), &OPEN).await;
    myapp(&base, &["run", "flows.onboarding/u1", "--input", SLOW, "--label", "team=core"]).await.unwrap();
    // Before the pause below, which would hold up its first turn.
    waits_for_approval(&base, "flows.onboarding/u1").await;
    let state = json!(FlowRun::<Onboarding>::initial(User { email: "a@example.com".to_owned() })).to_string();
    myapp(&base, &["create", "actor", "flows.onboarding/u2", "--state", &state]).await.unwrap();

    let stuck = || async { myapp(&base, &["get", "runs", "--stuck"]).await.unwrap() };
    eventually("the list has the stuck run", || async { stuck().await.contains("flows.onboarding/u2") }).await;
    let table = stuck().await;
    let cells: Vec<&str> = table.lines().nth(1).unwrap().split_whitespace().collect();
    assert_eq!(cells[..5], ["flows.onboarding/u2", "running", "-", "0", "notStarted"], "{table}");
    let one = myapp(&base, &["get", "run", "flows.onboarding/u2"]).await.unwrap();
    let why = "\nstuck: its start ended before its first turn\n`retry run` moves it on\n";
    assert!(one.ends_with(why), "{one}");
    let late = myapp(&base, &["get", "run", "flows.onboarding/u2", "--wait=0s"]).await.unwrap_err();
    assert!(late.ends_with("is still running, stuck; see `get run flows.onboarding/u2`"), "{late}");

    myapp(&base, &["pause", "flows.onboarding/u1"]).await.unwrap();
    let paused = myapp(&base, &["get", "run", "flows.onboarding/u1"]).await.unwrap();
    assert!(paused.contains("\npaused: it does nothing until `resume flows.onboarding/u1`\n"), "{paused}");

    let retried = myapp(&base, &["retry", "run", "flows.onboarding/u2"]).await.unwrap();
    assert_eq!(retried, "run flows.onboarding/u2 retried\n");
    let waits = || async { myapp(&base, &["get", "run", "flows.onboarding/u2"]).await.unwrap() };
    eventually("it waits for its signal", || async { waits().await.contains("\nSTEP") }).await;
    let run = waits().await;
    let step: Vec<&str> = run.lines().last().unwrap().split_whitespace().collect();
    assert_eq!(step[..4], ["approval", "main", "signal", "open"], "{run}");
    assert!(!run.contains("stuck:"), "{run}");

    let json = myapp(&base, &["get", "run", "flows.onboarding/u1", "-o", "json"]).await.unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!((&json["labels"], &json["steps"][0]["id"]), (&json!({"team": "core"}), &json!("approval")), "{json}");
    node.stop().await.unwrap();
}

#[tokio::test]
async fn many_runs_are_cancelled_and_retried_from_the_command_line() {
    let db = TempDb::new();
    let (node, base) = Running::serve(app(), &db.env(), &OPEN).await;
    for key in ["a", "b", "c"] {
        let run = format!("flows.onboarding/{key}");
        myapp(&base, &["run", &run, "--input", SLOW, "--label", &format!("tenant={key}")]).await.unwrap();
    }
    // Two starts that were cut off.
    let state = json!(FlowRun::<Onboarding>::initial(User { email: "a@example.com".to_owned() })).to_string();
    for key in ["x", "y"] {
        myapp(&base, &["create", "actor", &format!("flows.onboarding/{key}"), "--state", &state]).await.unwrap();
    }
    let listed = || async { myapp(&base, &["get", "runs"]).await.unwrap().lines().count() };
    eventually("the list has every run", || async { listed().await == 6 }).await;

    let retry = ["retry", "runs", "--prefix", "flows.onboarding/", "--stuck"];
    assert_eq!(myapp(&base, &retry).await.unwrap(), "2 runs retried\n");
    assert_eq!(myapp(&base, &retry).await.unwrap(), "0 runs retried\n");
    let retry = ["retry", "runs", "--prefix", "", "--ended-until", "2026-01-01T00:00:00Z", "-o", "json"];
    let json: Value = serde_json::from_str(&myapp(&base, &retry).await.unwrap()).unwrap();
    assert_eq!(json, json!({"affected": 0, "more": false, "complete": true}));
    let cancel = ["cancel", "runs", "--label", "tenant=b"];
    assert_eq!(myapp(&base, &cancel).await.unwrap(), "1 runs asked to cancel\n");
    let cancel = ["cancel", "runs", "--run", "flows.onboarding/a", "--run", "flows.onboarding/c"];
    assert_eq!(myapp(&base, &cancel).await.unwrap(), "2 runs asked to cancel\n");
    for key in ["a", "b", "c"] {
        let ended = myapp(&base, &["get", "run", &format!("flows.onboarding/{key}"), "--wait"]).await.unwrap_err();
        assert_eq!(ended, format!("run flows.onboarding/{key} was cancelled"));
    }
    node.stop().await.unwrap();
}

#[tokio::test]
async fn a_server_that_keeps_no_list_of_runs_says_what_adds_it() {
    for (app, expected) in [
        (App::new().host(CounterActor), "App::project(cicada::actors::FlowRuns)"),
        (App::new().host(CounterActor).routes(flow_routes), ".project(cicada_actors::FlowRuns)"),
    ] {
        let db = TempDb::new();
        let (node, base) = Running::serve(app, &db.env(), &OPEN).await;
        let error = myapp(&base, &["get", "runs"]).await.unwrap_err();
        assert!(error.contains(expected), "{error}");
        for verb in ["cancel", "retry"] {
            let error = myapp(&base, &[verb, "runs", "--prefix", ""]).await.unwrap_err();
            let routes = expected.starts_with("App").then_some("App::routes(cicada::actors::flow_routes)");
            assert!(error.contains(routes.unwrap_or(expected)), "{error}");
        }
        node.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_failed_run_is_retried_from_the_command_line() {
    let db = TempDb::new();
    let (node, base) = Running::serve(app(), &db.env(), &OPEN).await;
    let input = r#"{"email":"broken@example.com"}"#;
    let failed = myapp(&base, &["run", "flows.onboarding/u1", "--input", input, "--wait"]).await.unwrap_err();
    assert!(failed.starts_with("run flows.onboarding/u1 failed: ") && failed.contains("no mail server"), "{failed}");
    let retried = myapp(&base, &["retry", "run", "flows.onboarding/u1", "--wait"]).await.unwrap();
    assert_eq!(retried, "run flows.onboarding/u1 retried\n\"mailed\"\n", "not the failure from before");
    let refused = myapp(&base, &["retry", "run", "flows.onboarding/u1"]).await.unwrap_err();
    assert!(refused.contains("only a failed run can be retried"), "{refused}");
    node.stop().await.unwrap();
}

#[tokio::test]
async fn a_server_without_the_routes_is_told_apart_from_a_run_that_is_missing() {
    let db = TempDb::new();
    let plain = App::new().host(FlowActor::new(Onboarding));
    let (node, base) = Running::serve(plain, &db.env(), &OPEN).await;
    for args in [
        &["run", "flows.onboarding/u1", "--input", QUICK][..],
        &["get", "run", "flows.onboarding/u1"],
        &["signal", "run", "flows.onboarding/u1", "approval"],
        &["cancel", "run", "flows.onboarding/u1"],
        &["retry", "run", "flows.onboarding/u1"],
    ] {
        let error = myapp(&base, args).await.unwrap_err();
        assert!(error.contains("App::routes(cicada::actors::flow_routes)"), "{args:?}: {error}");
    }
    node.stop().await.unwrap();
}

/// The check for web pages (ADR 0112) refuses a name such as `myhost.local` with a `403` too: the error is that
/// refusal, with what allows the name, and says nothing of missing routes.
#[tokio::test]
async fn a_refused_host_is_not_told_as_missing_routes() {
    let db = TempDb::new();
    let (node, base) = Running::serve(app(), &db.env(), &OPEN).await;
    // A proxy on loopback that names the node `myhost.local`, as a client on the network does.
    let node_url = base.clone();
    let proxy = Router::new().fallback(move |request: axum::extract::Request| {
        let url = format!("{node_url}{}", request.uri());
        async move {
            let request = reqwest::Client::new().request(request.method().clone(), url).header("host", "myhost.local");
            let answer = request.send().await.unwrap();
            let status = answer.status();
            let headers = [("content-type", "application/problem+json")];
            (status, headers, answer.text().await.unwrap())
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let named = format!("http://{}", listener.local_addr().unwrap());
    let served = tokio::spawn(async move { axum::serve(listener, proxy).await.unwrap() });

    for args in [
        &["run", "flows.onboarding/u1", "--input", QUICK][..],
        &["get", "run", "flows.onboarding/u1"],
        &["signal", "run", "flows.onboarding/u1", "approval"],
        &["cancel", "run", "flows.onboarding/u1"],
        &["retry", "run", "flows.onboarding/u1"],
    ] {
        let error = myapp(&named, args).await.unwrap_err();
        assert!(error.starts_with("403 Forbidden: the Host header names 'myhost.local'"), "{args:?}: {error}");
        assert!(error.contains("--allowed-hosts myhost.local") && !error.contains("App::routes"), "{error}");
    }
    served.abort();
    node.stop().await.unwrap();
}

/// `serve` waits for open requests when it stops: one that waits for a run's end does not hold it up.
#[tokio::test]
async fn an_open_wait_does_not_hold_up_the_stop_of_the_node() {
    let db = TempDb::new();
    let arrived = Arc::new(AtomicBool::new(false));
    let seen = arrived.clone();
    let app = app().http(move |router, _| {
        router.layer(axum::middleware::map_request(move |request: axum::extract::Request| {
            seen.fetch_or(request.uri().query() == Some("wait=60s"), Ordering::SeqCst);
            async { request }
        }))
    });
    let (node, base) = Running::serve(app, &db.env(), &OPEN).await;
    myapp(&base, &["run", "flows.onboarding/u1", "--input", SLOW]).await.unwrap();
    let waiting = tokio::spawn(reqwest::get(format!("{base}/flows/flows.onboarding/u1?wait=60s")));
    eventually("the node has the request", || async { arrived.load(Ordering::SeqCst) }).await;
    // From its arrival to its wait, which nothing outside shows; a stop before the wait passes too.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let stopping = Instant::now();
    node.stop().await.unwrap();
    assert!(stopping.elapsed() < Duration::from_secs(10), "{:?}", stopping.elapsed());
    let answer = waiting.await.unwrap().unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.json::<Value>().await.unwrap()["status"], "running");
}

// ---- what protects the routes ----

const WORKER_TOKEN: &str = "worker-0123456789abcdef0123456789abcdef";
const OPERATOR_TOKEN: &str = "operator-0123456789abcdef0123456789abcdef";
const READ_TOKEN: &str = "read-0123456789abcdef0123456789abcdef";

fn sha256_line(scope: &str, token: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(token.as_bytes());
    format!("{scope} sha256:{}\n", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// Routes of the host's own, one of them named as an open route of the API and one as a worker's.
fn own_routes(_: ActorSystem) -> Router {
    Router::new()
        .route("/reports", get(|| async { "report" }))
        .route("/tenants/health", get(|| async { "secret" }))
        .route("/tenants/types", get(|| async { "secret" }))
}

const OWN: [&str; 3] = ["/reports", "/tenants/health", "/tenants/types"];

/// The five calls for a run, in an order in which each succeeds, with their status.
const CALLS: [(&str, &str, &str, StatusCode); 5] = [
    ("PUT", "", r#"{"input":{"email":"a@example.com"}}"#, StatusCode::CREATED),
    ("GET", "", "", StatusCode::OK),
    ("POST", "/signals", r#"{"name":"other","value":null}"#, StatusCode::ACCEPTED),
    ("POST", "/cancel", "", StatusCode::ACCEPTED),
    ("POST", "/retry", "", StatusCode::CONFLICT),
];

/// The status of `method path` with `headers`.
async fn status(base: &str, method: &str, path: &str, body: &str, headers: &[(&str, &str)]) -> StatusCode {
    let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
    let mut request = reqwest::Client::new().request(method, format!("{base}{path}")).body(body.to_owned());
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.send().await.unwrap().status()
}

#[tokio::test]
async fn with_tokens_a_worker_token_reaches_the_flow_routes_and_no_route_of_the_host() {
    let db = TempDb::new();
    let lines = [("worker", WORKER_TOKEN), ("operator", OPERATOR_TOKEN), ("read", READ_TOKEN)];
    let lines: String = lines.into_iter().map(|(scope, token)| sha256_line(scope, token)).collect();
    let guarded = app().routes(own_routes).tokens(lines);
    let (node, base) = Running::serve(guarded, &db.env(), &OPEN[..4]).await;
    let bearer = |token| format!("Bearer {token}");
    let (worker, operator) = (bearer(WORKER_TOKEN), bearer(OPERATOR_TOKEN));
    let (worker, operator) = ([("authorization", worker.as_str())], [("authorization", operator.as_str())]);

    for (method, below, body, _) in CALLS {
        let path = format!("/flows/flows.onboarding/u1{below}");
        assert_eq!(status(&base, method, &path, body, &[]).await, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    for (key, token) in [("u1", &worker), ("u2", &operator)] {
        for (method, below, body, expected) in CALLS {
            let path = format!("/flows/flows.onboarding/{key}{below}");
            assert_eq!(status(&base, method, &path, body, token).await, expected, "{method} {path}");
        }
    }
    let read = bearer(READ_TOKEN);
    let read = [("authorization", read.as_str())];
    for (method, below, body, expected) in CALLS {
        let path = format!("/flows/flows.onboarding/u1{below}");
        let expected = if method == "GET" { expected } else { StatusCode::FORBIDDEN };
        assert_eq!(status(&base, method, &path, body, &read).await, expected, "read {method} {path}");
    }
    // A plain `Router` says nothing of its routes, so also a `GET` needs `operator`.
    for path in OWN {
        assert_eq!(status(&base, "GET", path, "", &[]).await, StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(status(&base, "GET", path, "", &read).await, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(status(&base, "GET", path, "", &worker).await, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(status(&base, "GET", path, "", &operator).await, StatusCode::OK, "{path}");
    }
    // The API itself is as it was, and so is a path without a route.
    assert_eq!(status(&base, "GET", "/actors/flows.onboarding/u1", "", &worker).await, StatusCode::FORBIDDEN);
    assert_eq!(status(&base, "GET", "/types", "", &worker).await, StatusCode::OK);
    assert_eq!(status(&base, "GET", "/health", "", &[]).await, StatusCode::OK);
    assert_eq!(status(&base, "GET", "/no/such/route", "", &[]).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(&base, "GET", "/no/such/route", "", &worker).await, StatusCode::FORBIDDEN);
    assert_eq!(status(&base, "GET", "/no/such/route", "", &operator).await, StatusCode::NOT_FOUND);
    node.stop().await.unwrap();
}

/// A worker token on a node without the routes: the token check refuses the path before anything can say it is missing.
#[tokio::test]
async fn a_worker_token_on_a_server_without_the_routes_gets_the_hint_too() {
    let db = TempDb::new();
    let plain = App::new().host(FlowActor::new(Onboarding)).tokens(sha256_line("worker", WORKER_TOKEN));
    let (node, base) = Running::serve(plain, &db.env(), &OPEN[..4]).await;
    let args = ["--token", WORKER_TOKEN, "get", "run", "flows.onboarding/u1"];
    let error = myapp(&base, &args).await.unwrap_err();
    assert!(error.contains("App::routes(cicada::actors::flow_routes)"), "{error}");
    node.stop().await.unwrap();
}

/// A token that is limited to other types: the refusal is the server's own, for each of the calls and for the handle.
#[tokio::test]
async fn a_limited_token_is_told_its_line_and_not_of_missing_routes() {
    let db = TempDb::new();
    let line = sha256_line("worker", WORKER_TOKEN).trim_end().to_owned() + " shop hosts=shop.*";
    let (node, base) = Running::serve(app().tokens(line), &db.env(), &OPEN[..4]).await;
    let why = "the token shop may not call flows.onboarding; its line has hosts=shop.*";
    let run = "flows.onboarding/u1";
    for args in [
        &["run", run, "--input", QUICK][..],
        &["get", "run", run],
        &["signal", "run", run, "approval"],
        &["cancel", "run", run],
        &["retry", "run", run],
    ] {
        let args = [&["--token", WORKER_TOKEN], args].concat();
        let error = myapp(&base, &args).await.unwrap_err();
        assert!(error.contains(why) && !error.contains("App::routes"), "{args:?}: {error}");
    }
    let bearer = format!("Bearer {WORKER_TOKEN}").parse().unwrap();
    let http =
        reqwest::Client::builder().default_headers([("authorization".parse().unwrap(), bearer)].into_iter().collect());
    let client = cicada_client::ActorClient::with_client(&base, http.build().unwrap());
    let error = FlowRun::<Onboarding>::named("u1").handle(&client).status().await.unwrap_err();
    assert!(matches!(&error, cicada::ActorApiError::Fatal(text) if text.contains(why)), "{error}");
    node.stop().await.unwrap();
}

/// Under a prefix the routes are not at the address of the command line: a `worker` token is told so, limited or not. At
/// the address with the prefix a limited one is told its line, as a route under a prefix of the host has no rule.
#[tokio::test]
async fn the_routes_under_a_prefix_are_told_as_missing_without_it() {
    for (words, refused) in [("", false), (" shop hosts=shop.*", true)] {
        let db = TempDb::new();
        let line = sha256_line("worker", WORKER_TOKEN).trim_end().to_owned() + words;
        let app = App::new().host(FlowActor::new(Onboarding)).routes(|system| flow_routes(system).nest("/v1"));
        let (node, base) = Running::serve(app.tokens(line), &db.env(), &OPEN[..4]).await;
        for args in [&["get", "run", "flows.onboarding/u1"][..], &["cancel", "run", "flows.onboarding/u1"]] {
            let args = [&["--token", WORKER_TOKEN], args].concat();
            let error = myapp(&base, &args).await.unwrap_err();
            assert!(error.contains("App::routes(cicada::actors::flow_routes)"), "{words:?} {args:?}: {error}");
        }
        if refused {
            let args = ["--token", WORKER_TOKEN, "get", "run", "flows.onboarding/u1"];
            let error = myapp(&format!("{base}/v1"), &args).await.unwrap_err();
            assert!(error.contains("the token shop may not use this route; its line has hosts=shop.*"), "{error}");
        }
        node.stop().await.unwrap();
    }
}

/// A `read` token on a node with the routes: the refusal of a write is the token's, and no route is missing.
#[tokio::test]
async fn a_write_that_a_read_token_may_not_do_is_not_told_as_missing_routes() {
    let db = TempDb::new();
    let (node, base) = Running::serve(app().tokens(sha256_line("read", READ_TOKEN)), &db.env(), &OPEN[..4]).await;
    let error = myapp(&base, &["--token", READ_TOKEN, "cancel", "run", "flows.onboarding/u1"]).await.unwrap_err();
    assert!(error.contains("needs the worker or operator scope") && !error.contains("App::routes"), "{error}");
    node.stop().await.unwrap();
}

#[tokio::test]
async fn without_tokens_a_web_page_reaches_none_of_the_merged_routes() {
    let db = TempDb::new();
    let (node, base) = Running::serve(app().routes(own_routes), &db.env(), &OPEN).await;
    let pages = [("host", "evil.example"), ("origin", "https://evil.example"), ("sec-fetch-site", "cross-site")];
    for page in pages {
        for (method, below, body, _) in CALLS {
            let path = format!("/flows/flows.onboarding/u1{below}");
            assert_eq!(
                status(&base, method, &path, body, &[page]).await,
                StatusCode::FORBIDDEN,
                "{page:?} {method} {path}"
            );
        }
        for path in OWN {
            assert_eq!(status(&base, "GET", path, "", &[page]).await, StatusCode::FORBIDDEN, "{page:?} {path}");
        }
    }
    for (method, below, body, expected) in CALLS {
        let path = format!("/flows/flows.onboarding/u1{below}");
        assert_eq!(status(&base, method, &path, body, &[]).await, expected, "{method} {path}");
    }
    assert_eq!(status(&base, "GET", "/reports", "", &[]).await, StatusCode::OK);
    node.stop().await.unwrap();
}

/// A path that the API has already fails the start, with axum's reason.
#[tokio::test]
async fn a_merged_route_that_the_api_has_fails_the_start() {
    let db = TempDb::new();
    let app = app().routes(|_| Router::new().route("/actors", get(|| async { "mine" })));
    let error = run(app, &db.env(), &OPEN).await.unwrap_err();
    assert!(error.to_string().contains("the HTTP routes cannot be built") && error.exit_code() == 1, "{error}");
}

/// `GET /openapi.json` of a node of `app`.
async fn served_document(app: App) -> Value {
    let db = TempDb::new();
    let (node, base) = Running::serve(app, &db.env(), &OPEN).await;
    let document = reqwest::get(format!("{base}/openapi.json")).await.unwrap().json().await.unwrap();
    node.stop().await.unwrap();
    document
}

/// The document of a node describes the routes it serves: those of flow runs only when the app added them, and none of
/// a plain router.
#[tokio::test]
async fn the_document_of_a_node_has_the_flow_routes_when_the_app_added_them() {
    let with = served_document(app().routes(own_routes)).await;
    assert_eq!(with["paths"]["/flows/{type}/{key}"]["put"]["operationId"], "startFlowRun");
    assert!(with["components"]["schemas"]["FlowRunView"].is_object());
    assert!(with["paths"]["/actors"].is_object() && with["paths"].get("/reports").is_none());
    let without = served_document(App::new().host(CounterActor)).await;
    let paths = without["paths"].as_object().unwrap();
    assert!(paths.contains_key("/actors") && paths.keys().all(|path| !path.starts_with("/flows")), "{paths:?}");
    assert!(without["components"]["schemas"].get("FlowRunView").is_none());
}

/// Routes of a host with a document of their own, whose schema `name` is a string.
fn described(name: &'static str) -> impl FnOnce(ActorSystem) -> ApiRoutes + Send + 'static {
    move |_| {
        let schema = json!({"$ref": format!("#/components/schemas/{name}")});
        let ok = json!({"description": "ok", "content": {"application/json": {"schema": schema}}});
        let operation =
            |scope: Value| json!({"get": {"operationId": "x", "responses": {"200": ok.clone()}, "security": scope}});
        let document = json!({
            "paths": {
                "/described/open": operation(json!([])),
                "/described/worker": operation(json!([{"bearer": ["worker"]}])),
                "/described/operator": operation(json!([{"bearer": ["operator"]}])),
            },
            "components": {"schemas": {name: {"type": "string"}}},
        });
        let router = Router::new()
            .route("/described/open", get(|| async { "open" }))
            .route("/described/worker", get(|| async { "worker" }))
            .route("/described/operator", get(|| async { "operator" }));
        ApiRoutes::new(router, document)
    }
}

/// Two crates with one schema name for two things: the start fails with the name, before the node is there.
#[tokio::test]
async fn one_schema_name_with_two_contents_fails_the_start_with_the_name() {
    let db = TempDb::new();
    let error = run(app().routes(described("FlowRunView")), &db.env(), &OPEN).await.unwrap_err();
    assert!(error.to_string().contains("the HTTP routes cannot be built") && error.exit_code() == 1, "{error}");
    assert!(error.to_string().contains("`FlowRunView`"), "{error}");
}

/// The token check takes the scope of a host's described route from its description.
#[tokio::test]
async fn a_described_route_of_the_host_needs_the_scope_it_states() {
    let db = TempDb::new();
    let lines = sha256_line("worker", WORKER_TOKEN) + &sha256_line("operator", OPERATOR_TOKEN);
    let guarded = app().routes(described("Report")).tokens(lines);
    let (node, base) = Running::serve(guarded, &db.env(), &OPEN[..4]).await;
    let (worker, operator) = (format!("Bearer {WORKER_TOKEN}"), format!("Bearer {OPERATOR_TOKEN}"));
    let (ok, unauthorized, forbidden) = (StatusCode::OK, StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN);
    for (path, expected) in [
        ("/described/open", [ok, ok, ok]),
        ("/described/worker", [unauthorized, ok, ok]),
        ("/described/operator", [unauthorized, forbidden, ok]),
    ] {
        let tokens = [&[][..], &[("authorization", worker.as_str())], &[("authorization", operator.as_str())]];
        for (headers, expected) in tokens.into_iter().zip(expected) {
            assert_eq!(status(&base, "GET", path, "", headers).await, expected, "{path} {headers:?}");
        }
    }
    node.stop().await.unwrap();
}

/// What the description of the flow routes gives them, and what they lose without it: added by a call of their own next
/// to a router of the host, also under a prefix of `ApiRoutes::nest`, a `worker` token reaches them and the document has
/// them; merged or nested into a plain `Router`, they work, need `operator` and are in no document.
#[tokio::test]
async fn the_flow_routes_keep_their_scope_and_document_unless_a_plain_router_takes_them_in() {
    let lines = sha256_line("worker", WORKER_TOKEN) + &sha256_line("operator", OPERATOR_TOKEN);
    let app = || App::new().host(FlowActor::new(Onboarding)).tokens(lines.clone());
    let own_call = app().routes(own_routes).routes(flow_routes);
    let prefixed = app().routes(own_routes).routes(|system| flow_routes(system).nest("/v1"));
    let merged = app().routes(|system| own_routes(system.clone()).merge(flow_routes(system)));
    let nested = app().routes(|system| Router::new().nest("/v1", flow_routes(system).into()));
    for (case, app, prefix, described) in [
        ("a call", own_call, "", true),
        ("nest", prefixed, "/v1", true),
        ("merged", merged, "", false),
        ("nested", nested, "/v1", false),
    ] {
        let db = TempDb::new();
        let (node, base) = Running::serve(app, &db.env(), &OPEN[..4]).await;
        let (worker, operator) = (format!("Bearer {WORKER_TOKEN}"), format!("Bearer {OPERATOR_TOKEN}"));
        let (worker, operator) = ([("authorization", worker.as_str())], [("authorization", operator.as_str())]);
        for (method, below, body, expected) in CALLS {
            let path = format!("{prefix}/flows/flows.onboarding/u1{below}");
            assert_eq!(status(&base, method, &path, body, &[]).await, StatusCode::UNAUTHORIZED, "{case}: {path}");
            let by_worker = if described { expected } else { StatusCode::FORBIDDEN };
            assert_eq!(status(&base, method, &path, body, &worker).await, by_worker, "{case}: {method} {path}");
            if !described {
                assert_eq!(status(&base, method, &path, body, &operator).await, expected, "{case}: {method} {path}");
            }
        }
        let request = reqwest::Client::new().get(format!("{base}/openapi.json")).bearer_auth(OPERATOR_TOKEN);
        let document: Value = request.send().await.unwrap().json().await.unwrap();
        let paths = document["paths"].as_object().unwrap();
        assert_eq!(paths.contains_key(&format!("{prefix}/flows/{{type}}/{{key}}")), described, "{case}");
        assert_eq!(paths.keys().any(|path| path.contains("/flows/")), described, "{case}: {:?}", paths.keys());
        node.stop().await.unwrap();
    }
}
