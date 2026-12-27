//! `serve` and `worker` through `App::run_with`, on a SQLite file in a temporary folder and a port of the loopback
//! address, in real time (and on PostgreSQL when `CICADA_PG_URL` is set).

mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use cicada::api::{CallerView, MessageState, NodeView, TokenScope};
use cicada::observer::{ObservedTurn, TurnEnd, TurnObserver, TurnStart};
use cicada::runtime::{NodeConfig, NodeState};
use cicada::store::{MessageStatus, NodeId, OutcomeStatus, SqliteOptions};
use cicada::{ActorSystem, Store};
use cicada_app::{App, AppError, Env, HttpContext, node_command};
use cicada_client::ActorClient;
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

#[path = "../../cicada-core/src/tests/postgres/connect.rs"]
mod pg;

use crate::common::{
    Counter, CounterActor, CounterMsg, CounterState, OtherCounterActor, Registry, RegistryActor, Running, TempDb, args,
    env_of, eventually, no_config, run,
};

fn counter_app() -> App {
    App::new().host(CounterActor)
}

/// `serve` on a port of the loopback address, without auth.
const LOOPBACK_ANY: [&str; 5] = ["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"];

/// `serve` on a port of the loopback address, with the auth the app gives.
const LOOPBACK_AUTH: [&str; 4] = ["myapp", "serve", "--listen", "127.0.0.1:0"];

/// The node rows once there are at least `count`: `serve` listens before its node has written its row.
async fn listed_nodes(client: &ActorClient, count: usize) -> Vec<NodeView> {
    eventually("the node rows", || async { client.nodes().await.unwrap().len() >= count }).await;
    client.nodes().await.unwrap()
}

#[tokio::test]
async fn node_config_for_sees_the_selected_types_in_host_order_and_flags_win() {
    for (flags, selected, override_id) in [
        (&[][..], &["registry", "counter"][..], None),
        (&["--types", "registry"][..], &["registry"][..], None),
        (&["--types", "none"][..], &[][..], None),
        (&["--types", "counter,registry", "--node-id", "other"][..], &["registry", "counter"][..], Some("other")),
    ] {
        let db = TempDb::new();
        let (chosen, mut choice) = tokio::sync::oneshot::channel();
        let app = App::new().host(RegistryActor).host(CounterActor).node_config_for(move |types| {
            assert_eq!(types, selected);
            let mut config = NodeConfig::default();
            if types.contains(&"counter") {
                config.node_id = NodeId::new("runner").unwrap();
            }
            chosen.send(config.node_id.clone()).unwrap();
            Ok(config)
        });
        let args: Vec<_> = LOOPBACK_ANY.into_iter().chain(flags.iter().copied()).collect();
        let (node, base) = Running::serve(app, &db.env(), &args).await;
        let chosen = choice.try_recv().unwrap();
        let nodes = listed_nodes(&ActorClient::new(&base), 1).await;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].id.as_str(), override_id.unwrap_or(chosen.as_str()));
        node.stop().await.unwrap();
    }
}

#[tokio::test]
async fn the_last_node_config_builder_call_wins() {
    let fixed = || NodeConfig { node_id: NodeId::new("fixed").unwrap(), ..NodeConfig::default() };
    let hook = || NodeConfig { node_id: NodeId::new("hook").unwrap(), ..NodeConfig::default() };
    let apps = [
        (counter_app().node_config_for(|_| panic!("replaced by node_config")).node_config(fixed()), "fixed"),
        (counter_app().node_config(fixed()).node_config_for(move |_| Ok(hook())), "hook"),
    ];
    for (app, expected) in apps {
        let db = TempDb::new();
        let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_ANY).await;
        assert_eq!(listed_nodes(&ActorClient::new(&base), 1).await[0].id.as_str(), expected);
        node.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_node_config_hook_error_fails_before_opening_the_store() {
    let db = TempDb::new();
    let app = counter_app().node_config_for(|_| Err(anyhow::anyhow!("identity is locked").context("load identity")));
    let error = run(app, &db.env(), &["myapp", "worker"]).await.unwrap_err();
    assert_eq!(error.exit_code(), 1);
    assert_eq!(error.to_string(), "load identity: identity is locked");
    assert!(!db.path.exists(), "the store was not opened");
}

#[tokio::test]
async fn a_bad_flag_or_variable_skips_the_node_config_hook() {
    let db = TempDb::new();
    let mut bad_env = db.env();
    bad_env.insert("CICADA_POLL_INTERVAL".into(), "soon".into());
    let cases = [
        (db.env(), &["myapp", "worker", "--types", "absent"][..], "--types"),
        (bad_env, &["myapp", "worker"][..], "CICADA_POLL_INTERVAL"),
    ];
    for (env, args, setting) in cases {
        let app = counter_app().node_config_for(|_| panic!("settings did not pass validation"));
        let error = run(app, &env, args).await.unwrap_err();
        assert_eq!(error.exit_code(), 2, "{error}");
        assert!(error.to_string().contains(setting), "{error}");
    }
}

#[tokio::test]
async fn help_and_version_skip_the_node_config_hook() {
    for args in [&["myapp", "serve", "--help"][..], &["myapp", "--version"][..]] {
        let app = counter_app().node_config_for(|_| panic!("the command does not run a node"));
        assert!(!run(app, &no_config(), args).await.unwrap().is_empty());
    }
}

async fn status(client: &ActorClient, id: &cicada::store::MessageId) -> Option<MessageState> {
    client.status(id).await.unwrap().map(|s| s.status)
}

/// The types registered in the SQLite file `db`.
async fn registered(db: &TempDb) -> usize {
    let store = Store::sqlite(&db.path, SqliteOptions::default()).await.unwrap();
    let types = ActorSystem::builder(store.clone()).build().types().await.unwrap().len();
    store.close().await;
    types
}

/// The header of every answer of a [`tagged`] app, with its tag.
const TAG: &str = "x-test-app";

/// `app` with a header of its own on every answer of its routes, and its tag for [`answers`].
fn tagged(app: App) -> (App, String) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let tag = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst));
    let value = tag.clone();
    let app = app.http(move |api, _| {
        api.layer(middleware::from_fn(move |request: Request, next: Next| {
            let value = value.clone();
            async move { ([(TAG, value)], next.run(request).await).into_response() }
        }))
    });
    (app, tag)
}

/// Whether the [`tagged`] app of `tag` answers HTTP on `port` within half a second. Once its node ended, the node of
/// another test may have the port.
async fn answers(port: u16, tag: &str) -> bool {
    let http = reqwest::Client::builder().timeout(Duration::from_millis(500)).build().unwrap();
    let answer = http.get(format!("http://127.0.0.1:{port}/health")).send().await;
    answer.is_ok_and(|a| a.headers().get(TAG).is_some_and(|value| value == tag))
}

/// Scenario: Serve, create and send. Scenario: The address it listens on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serve_creates_and_sends_over_http_and_answers_ready() {
    let db = TempDb::new();
    let (app, tag) = tagged(counter_app());
    let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_ANY).await;
    let port: u16 = base.strip_prefix("http://127.0.0.1:").expect("the loopback address").parse().unwrap();
    assert_ne!(port, 0);
    assert_eq!(node.out.text(), format!("Listening on {base}\n"), "one line");

    let client = ActorClient::new(&base);
    let counter = Counter { name: "c".into() };
    client.create(&counter, &CounterState::default()).await.unwrap();
    let sent = client.send(&counter, CounterMsg::Add { amount: 5 }).await.unwrap();
    eventually("done", || async { status(&client, &sent.id).await == Some(MessageState::Done) }).await;
    assert_eq!(client.state::<_, CounterState>(&counter).await.unwrap().unwrap().count, 5);
    assert_eq!(reqwest::get(format!("{base}/ready")).await.unwrap().status(), StatusCode::OK);
    assert!(answers(port, &tag).await, "the API answers");
    node.stop().await.expect("stopped in good order");
    assert!(!answers(port, &tag).await, "the port is closed");
}

/// `--max-body` and `CICADA_MAX_BODY` size the bodies the API takes; without them it is 1 MiB.
#[tokio::test]
async fn max_body_raises_the_limit_of_a_request_body() {
    // Over 2 MiB, axum's own default, which must not cut in either.
    let body = format!(r#"{{"state":{{"count":7}}}}{}"#, " ".repeat(2 << 20));
    let db = TempDb::new();
    let (node, base) = Running::serve(counter_app(), &db.env(), &LOOPBACK_ANY).await;
    // The head alone: the server refuses the length and closes, which can break the pipe of a client still sending.
    let mut stream = tokio::net::TcpStream::connect(base.strip_prefix("http://").unwrap()).await.unwrap();
    let head = format!(
        "PUT /actors/counter/c HTTP/1.1\r\nHost: node\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut status = [0; 12];
    stream.read_exact(&mut status).await.unwrap();
    assert_eq!(std::str::from_utf8(&status).unwrap(), "HTTP/1.1 413");
    drop(stream);
    node.stop().await.unwrap();

    let raised = [&LOOPBACK_ANY[..], &["--max-body", "3145728"]].concat();
    let variable = ("CICADA_MAX_BODY".to_owned(), "3145728".to_owned());
    for (line, variable) in [(&raised[..], None), (&LOOPBACK_ANY, Some(variable))] {
        let db = TempDb::new();
        let mut env = db.env();
        env.extend(variable);
        let (node, base) = Running::serve(counter_app(), &env, line).await;
        let request = reqwest::Client::new().put(format!("{base}/actors/counter/c"));
        let answer = request.header(header::CONTENT_TYPE, "application/json").body(body.clone()).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::CREATED, "{line:?}");
        node.stop().await.unwrap();
    }

    let db = TempDb::new();
    for bad in ["0", "2MiB"] {
        let line = [&LOOPBACK_ANY[..], &["--max-body", bad]].concat();
        let error = run(counter_app(), &db.env(), &line).await.unwrap_err();
        assert!(error.exit_code() == 2 && error.to_string().contains("--max-body"), "{error}");
        let mut env = db.env();
        env.insert("CICADA_MAX_BODY".into(), bad.into());
        let error = run(counter_app(), &env, &LOOPBACK_ANY).await.unwrap_err();
        assert!(error.exit_code() == 2 && error.to_string().contains("CICADA_MAX_BODY"), "{error}");
    }
    assert!(!db.path.exists(), "nothing started");
}

/// Scenario: Stopping.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_lets_the_running_turn_finish_while_the_api_answers_and_ready_says_503() {
    let db = TempDb::new();
    let mut env = db.env();
    env.insert("CICADA_SHUTDOWN_GRACE_PERIOD".into(), "10s".into());
    let (mut node, base) = Running::serve(counter_app(), &env, &LOOPBACK_ANY).await;
    let client = ActorClient::new(&base);
    let counter = Counter { name: "c".into() };
    client.create(&counter, &CounterState::default()).await.unwrap();
    let held = client.send(&counter, CounterMsg::Hold { millis: 1500 }).await.unwrap();
    eventually("running", || async { status(&client, &held.id).await == Some(MessageState::Running) }).await;

    node.signal();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!node.is_finished(), "the turn is still running");
    assert_eq!(reqwest::get(format!("{base}/ready")).await.unwrap().status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(reqwest::get(format!("{base}/types")).await.unwrap().status(), StatusCode::OK, "the API answers");
    node.ended().await.expect("exit code 0");

    let store = Store::sqlite(&db.path, SqliteOptions::default()).await.unwrap();
    let system = ActorSystem::builder(store.clone()).build();
    let finished = system.status(&held.id).await.unwrap();
    assert!(
        matches!(finished, Some(MessageStatus::Finished(ref o)) if o.status == OutcomeStatus::Done),
        "{finished:?}"
    );
    store.close().await;
}

/// Scenario: The address is taken.
#[tokio::test]
async fn an_address_that_is_taken_fails_before_the_node_starts() {
    let db = TempDb::new();
    let taken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = taken.local_addr().unwrap().to_string();
    let ran = Arc::new(AtomicBool::new(false));
    let flag = ran.clone();
    let app = counter_app().on_start(move |_| async move {
        flag.store(true, Ordering::SeqCst);
        Ok(())
    });
    let error = run(app, &db.env(), &["myapp", "serve", "--listen", &address, "--no-auth"]).await.unwrap_err();
    assert_eq!(error.exit_code(), 1);
    assert!(error.to_string().contains(&format!("cannot listen on {address}")), "{error}");
    assert!(!ran.load(Ordering::SeqCst), "on_start did not run");
    assert_eq!(registered(&db).await, 0, "no node started: nothing was registered");
}

/// Scenario: The node cannot start.
#[tokio::test]
async fn a_node_that_cannot_start_fails_with_the_problem_and_nothing_listens() {
    let db = TempDb::new();
    let store = Store::sqlite(&db.path, SqliteOptions::default()).await.unwrap();
    ActorSystem::builder(store.clone()).host(OtherCounterActor).build().initialize().await.unwrap();
    store.close().await;
    let (app, seen) = recording_app();
    let (app, tag) = tagged(app);
    let error = run(app, &db.env(), &LOOPBACK_ANY).await.unwrap_err();
    assert_eq!(error.exit_code(), 1);
    assert!(error.to_string().contains("the node cannot start") && error.to_string().contains("contract"), "{error}");
    assert!(!answers(bound_port(&seen), &tag).await, "nothing listens");
}

/// Scenario: Label precedence: an invalid label of the host fails the start (exit code 1), an invalid flag is a usage
/// error (exit code 2).
#[tokio::test]
async fn an_invalid_label_of_the_host_fails_the_start_and_one_of_the_flag_the_command_line() {
    let db = TempDb::new();
    let blank = NodeConfig { label: Some(" ".into()), ..NodeConfig::default() };
    let error = run(counter_app().node_config(blank), &db.env(), &["myapp", "worker"]).await.unwrap_err();
    assert_eq!(error.exit_code(), 1, "{error}");
    assert!(error.to_string().contains("label must not be blank"), "{error}");
    let error = run(counter_app(), &db.env(), &["myapp", "worker", "--node-label", " "]).await.unwrap_err();
    assert_eq!(error.exit_code(), 2, "{error}");
    assert!(error.to_string().contains("--node-label"), "{error}");
}

/// Scenario: A stop while the store is waited for.
#[tokio::test]
async fn a_stop_while_the_store_is_waited_for_ends_at_once() {
    let mut env = no_config();
    env.insert("CICADA_STORE".into(), "postgres://cicada:cicada@127.0.0.1:1/cicada".into());
    let mut node = Running::spawn(counter_app(), &env, &["myapp", "worker"]);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!node.is_finished(), "it waits for the store");
    let stopped = Instant::now();
    node.signal();
    node.ended().await.expect("exit code 0");
    assert!(stopped.elapsed() < Duration::from_millis(500), "{:?}", stopped.elapsed());
}

/// Scenario: A stop during an operator command.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_operator_command_does_not_look_at_the_stop() {
    let db = TempDb::new();
    let slow = |api: Router, _: &ActorSystem| {
        api.layer(middleware::from_fn(|request: Request, next: Next| async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            next.run(request).await
        }))
    };
    let (node, base) = Running::serve(counter_app().http(slow), &db.env(), &LOOPBACK_ANY).await;
    ActorClient::new(&base).create(&Counter { name: "c".into() }, &CounterState::default()).await.unwrap();
    let out = common::Out::default();
    let command = counter_app().node_config_for(|_| panic!("the operator command does not run a node")).run_with(
        args(&["myapp", "get", "actors", "--server", &base]),
        no_config(),
        out.clone(),
        std::future::ready(()),
    );
    command.await.expect("the command goes on");
    assert!(out.text().contains("counter/c"), "{}", out.text());
    node.stop().await.unwrap();
}

/// Scenario: A stop while `on_start` runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_while_on_start_runs_drops_it_and_no_request_is_taken() {
    struct Dropped(Arc<AtomicBool>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let db = TempDb::new();
    let (began, dropped) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (b, d) = (began.clone(), dropped.clone());
    let (app, seen) = recording_app();
    let (app, tag) = tagged(app);
    let app = app.on_start(move |_| async move {
        let _guard = Dropped(d);
        b.store(true, Ordering::SeqCst);
        std::future::pending::<anyhow::Result<()>>().await
    });
    let mut node = Running::spawn(app, &db.env(), &LOOPBACK_ANY);
    eventually("on_start began", || async { began.load(Ordering::SeqCst) }).await;
    assert!(!answers(bound_port(&seen), &tag).await, "no request is taken while on_start runs");
    node.signal();
    let out = node.out.clone();
    node.ended().await.expect("exit code 0");
    assert!(dropped.load(Ordering::SeqCst), "the function was dropped");
    assert!(!out.text().contains("Listening"), "{}", out.text());
}

/// Scenario: A worker next to a serving node.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_handles_what_a_serving_node_that_hosts_nothing_accepts() {
    let db = TempDb::new();
    let started = Arc::new(AtomicBool::new(false));
    let flag = started.clone();
    let worker_app = counter_app().on_start(move |_| async move {
        flag.store(true, Ordering::SeqCst);
        Ok(())
    });
    let worker = Running::spawn(worker_app, &db.env(), &["myapp", "worker"]);
    eventually("the worker started", || async { started.load(Ordering::SeqCst) }).await;
    let (server, base) = Running::serve(
        counter_app(),
        &db.env(),
        &["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth", "--types", "none"],
    )
    .await;
    let client = ActorClient::new(&base);
    let counter = Counter { name: "c".into() };
    client.create(&counter, &CounterState::default()).await.unwrap();
    let sent = client.send(&counter, CounterMsg::Add { amount: 2 }).await.unwrap();
    eventually("done", || async { status(&client, &sent.id).await == Some(MessageState::Done) }).await;
    let nodes = listed_nodes(&client, 2).await;
    let hosting: Vec<usize> = nodes.iter().map(|n| n.hosted.len()).collect();
    assert!(hosting.contains(&0) && hosting.contains(&1), "{nodes:?}");
    server.stop().await.unwrap();
    worker.stop().await.unwrap();
}

async fn require_token(request: Request, next: Next) -> Response {
    match request.headers().get(header::AUTHORIZATION) {
        Some(value) if value == "Bearer t1" => next.run(request).await,
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

/// Scenario: A layer of the host. Scenario: A route of the host.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_layer_of_the_host_covers_the_api_and_not_ready_nor_a_route_merged_after_it() {
    let db = TempDb::new();
    let app = counter_app().http(|api, system| {
        let node = system.node_id().to_string();
        api.layer(middleware::from_fn(require_token)).merge(Router::new().route("/info", get(move || async { node })))
    });
    let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_ANY).await;
    let http = reqwest::Client::new();
    assert_eq!(http.get(format!("{base}/types")).send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    let with_token = http.get(format!("{base}/types")).bearer_auth("t1").send().await.unwrap();
    assert_eq!(with_token.status(), StatusCode::OK);
    assert_eq!(http.get(format!("{base}/ready")).send().await.unwrap().status(), StatusCode::OK);
    let info = http.get(format!("{base}/info")).send().await.unwrap();
    assert_eq!(info.status(), StatusCode::OK, "merged after the layer");
    assert!(!info.text().await.unwrap().is_empty());
    node.stop().await.unwrap();
}

/// Scenario: A route `/ready` of the host.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_route_ready_of_the_host_is_never_reached() {
    let db = TempDb::new();
    let app = counter_app().http(|api, _| api.merge(Router::new().route("/ready", get(|| async { "the host's" }))));
    let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_ANY).await;
    let ready = reqwest::get(format!("{base}/ready")).await.unwrap();
    assert_eq!(ready.status(), StatusCode::OK);
    let body = ready.text().await.unwrap();
    assert!(body.contains("\"node\"") && !body.contains("the host's"), "App answers: {body}");
    node.stop().await.unwrap();
}

/// Scenario: A route of the host that clashes with the API.
#[tokio::test]
async fn a_route_that_clashes_with_the_api_fails_before_the_node_starts() {
    let db = TempDb::new();
    let ran = Arc::new(AtomicBool::new(false));
    let flag = ran.clone();
    let app = counter_app()
        .http(|api, _| api.merge(Router::new().route("/health", get(|| async { "mine" }))))
        .on_start(move |_| async move {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        });
    let error = run(app, &db.env(), &LOOPBACK_ANY).await.unwrap_err();
    assert_eq!(error.exit_code(), 1);
    assert!(error.to_string().contains("the HTTP routes cannot be built"), "{error}");
    assert!(!ran.load(Ordering::SeqCst));
    assert_eq!(registered(&db).await, 0, "the node did not start");
}

/// `counter_app` with a function of `App::http_with` that records its context.
fn recording_app() -> (App, Arc<Mutex<Option<HttpContext>>>) {
    let seen = Arc::new(Mutex::new(None));
    let record = seen.clone();
    let app = counter_app().http_with(move |api, _, ctx| {
        *record.lock().unwrap() = Some(ctx.clone());
        api
    });
    (app, seen)
}

/// The port that the app of [`recording_app`] got for port 0.
fn bound_port(seen: &Mutex<Option<HttpContext>>) -> u16 {
    seen.lock().unwrap().as_ref().expect("the address was bound").listen.port()
}

/// Scenario: Port 0.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_with_sees_the_bound_address_of_port_0() {
    let db = TempDb::new();
    let (app, seen) = recording_app();
    let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_ANY).await;
    let ctx = seen.lock().unwrap().clone().expect("the function ran");
    assert_eq!(format!("http://{}", ctx.listen), base);
    assert_ne!(ctx.listen.port(), 0);
    assert!(ctx.listen.ip().is_loopback());
    assert!(!ctx.token_check, "no tokens file");
    node.stop().await.unwrap();
}

/// Scenario: Both methods.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_and_http_with_apply_in_the_order_of_the_calls() {
    let db = TempDb::new();
    let app = counter_app()
        .http(|api, _| api.route("/a", get(|| async { "a" })))
        .http_with(|api, _, _| api.layer(middleware::from_fn(require_token)));
    let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_ANY).await;
    let http = reqwest::Client::new();
    assert_eq!(http.get(format!("{base}/a")).send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(http.get(format!("{base}/a")).bearer_auth("t1").send().await.unwrap().status(), StatusCode::OK);
    node.stop().await.unwrap();
}

/// Scenario: An actor that must exist.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_start_creates_an_actor_before_the_first_request() {
    let db = TempDb::new();
    let app = App::new().host(RegistryActor).on_start(|system| async move {
        system.create(&Registry, &cicada::NoState {}).await?;
        Ok(())
    });
    let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_ANY).await;
    assert!(ActorClient::new(&base).get(&Registry).await.unwrap().is_some());
    node.stop().await.unwrap();
}

/// Scenario: In a worker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_start_runs_once_in_a_worker_after_the_node_started() {
    let db = TempDb::new();
    let (runs, started) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
    let (r, s) = (runs.clone(), started.clone());
    let app = counter_app().on_start(move |system| async move {
        let node = system.store_node().expect("a worker on the store");
        s.store(node.state() == NodeState::Started, Ordering::SeqCst);
        r.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    let worker = Running::spawn(app, &db.env(), &["myapp", "worker"]);
    eventually("on_start ran", || async { runs.load(Ordering::SeqCst) == 1 }).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    worker.stop().await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(started.load(Ordering::SeqCst), "after the node started");
}

/// Scenario: The function fails.
#[tokio::test]
async fn a_failing_on_start_stops_the_node_and_fails_the_command() {
    let db = TempDb::new();
    let (app, seen) = recording_app();
    let (app, tag) = tagged(app);
    let app = app.on_start(|_| async { anyhow::bail!("the dead letters cannot be created") });
    let error = run(app, &db.env(), &LOOPBACK_ANY).await.unwrap_err();
    assert_eq!(error.exit_code(), 1);
    assert_eq!(error.to_string(), "the dead letters cannot be created");
    assert!(!answers(bound_port(&seen), &tag).await, "nothing listens");
    let store = Store::sqlite(&db.path, SqliteOptions::default()).await.unwrap();
    let nodes = ActorSystem::builder(store.clone()).build().nodes().await.unwrap();
    assert!(nodes.is_empty(), "the node stopped and removed its row: {nodes:?}");
    store.close().await;
}

/// Counts the turns it is told of.
#[derive(Default)]
struct Seen {
    started: AtomicUsize,
    ended: Arc<AtomicUsize>,
}

struct SeenTurn(Arc<AtomicUsize>);

impl TurnObserver for Seen {
    fn turn_started(&self, _: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
        self.started.fetch_add(1, Ordering::SeqCst);
        Box::new(SeenTurn(self.ended.clone()))
    }
}

impl ObservedTurn for SeenTurn {
    fn turn_ended(self: Box<Self>, _: &TurnEnd<'_>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Scenario: An observer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_is_told_the_turns_of_the_node() {
    let db = TempDb::new();
    let seen = Arc::new(Seen::default());
    let (node, base) = Running::serve(counter_app().observe(seen.clone()), &db.env(), &LOOPBACK_ANY).await;
    let client = ActorClient::new(&base);
    let counter = Counter { name: "c".into() };
    client.create(&counter, &CounterState::default()).await.unwrap();
    client.send(&counter, CounterMsg::Add { amount: 1 }).await.unwrap();
    eventually("the end of the turn", || async { seen.ended.load(Ordering::SeqCst) == 1 }).await;
    assert_eq!(seen.started.load(Ordering::SeqCst), 1);
    node.stop().await.unwrap();
}

/// Scenario: A command of the host's binary. Without a server: the tests of `operator.rs`, as a test cannot own the
/// default address.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hosts_binary_has_the_operator_commands_over_http() {
    let db = TempDb::new();
    let (node, base) = Running::serve(counter_app(), &db.env(), &LOOPBACK_ANY).await;
    ActorClient::new(&base).create(&Counter { name: "c".into() }, &CounterState::default()).await.unwrap();
    let listed = run(counter_app(), &no_config(), &["myapp", "get", "actors", "--server", &base]).await.unwrap();
    assert!(listed.starts_with("ADDRESS") && listed.contains("counter/c"), "{listed}");
    node.stop().await.unwrap();
}

/// Scenario: An operator flag on `serve`.
#[tokio::test]
async fn serve_refuses_an_operator_flag_before_anything_starts() {
    let db = TempDb::new();
    let Err(AppError::Usage(error)) = run(counter_app(), &db.env(), &["myapp", "serve", "--token", "secret"]).await
    else {
        panic!("a usage error")
    };
    assert!(error.contains("App::tokens") && error.contains("App::http"), "{error}");
    assert!(!db.path.exists(), "no store was opened");
}

/// Scenario: No serve without types. (Scenario: An operator command of the plain binary is the whole of `tests/cli.rs`.)
#[tokio::test]
async fn a_binary_without_types_has_neither_serve_nor_worker() {
    let db = TempDb::new();
    for command in ["serve", "worker"] {
        let path = db.path.display().to_string();
        let Err(AppError::Usage(error)) = run(App::new(), &no_config(), &["cicada", command, "--store", &path]).await
        else {
            panic!("{command}: a usage error")
        };
        assert!(error.starts_with(&format!("unrecognized subcommand '{command}'")), "{error}");
    }
    assert!(!db.path.exists());
}

/// Scenario: Help.
#[tokio::test]
async fn the_help_of_a_hosts_binary_names_it_and_its_node_commands() {
    let help = run(counter_app(), &no_config(), &["myapp", "--help"]).await.unwrap();
    assert!(help.contains("Usage: myapp [OPTIONS] <COMMAND>"), "{help}");
    assert!(help.contains("\n  serve ") && help.contains("\n  worker ") && help.contains("\n  get "), "{help}");
    let serve = run(counter_app(), &no_config(), &["myapp", "serve", "--help"]).await.unwrap();
    for flag in ["--listen", "--store", "--types", "--retention", "--max-lost-claims", "CICADA_STORE"] {
        assert!(serve.contains(flag), "{flag}: {serve}");
    }
}

/// Scenario: A command line that cannot be read. Scenario: A value that cannot be read. Scenario: No store.
#[tokio::test]
async fn a_command_line_or_a_variable_that_cannot_be_read_is_a_usage_error() {
    let db = TempDb::new();
    let flag = run(counter_app(), &db.env(), &["myapp", "serve", "--lease-ttl", "soon"]).await.unwrap_err();
    assert!(matches!(flag, AppError::Usage(_)) && flag.exit_code() == 2, "{flag}");
    let mut env = db.env();
    env.insert("CICADA_LEASE_TTL".into(), "soon".into());
    let variable = run(counter_app(), &env, &["myapp", "worker"]).await.unwrap_err();
    assert_eq!(variable.exit_code(), 2);
    assert!(variable.to_string().contains("CICADA_LEASE_TTL"), "{variable}");
    let no_store = run(counter_app(), &no_config(), &["myapp", "serve"]).await.unwrap_err();
    assert_eq!(no_store.exit_code(), 2);
    assert!(no_store.to_string().contains("--store") && no_store.to_string().contains("CICADA_STORE"));
    let none = run(counter_app(), &db.env(), &["myapp", "worker", "--types", "none"]).await.unwrap_err();
    assert_eq!(none.exit_code(), 2, "{none}");
    let unknown = run(counter_app(), &db.env(), &["myapp", "serve", "--types", "counter,nope"]).await.unwrap_err();
    assert_eq!(unknown.exit_code(), 2, "{unknown}");
    assert!(!db.path.exists(), "nothing started");
}

/// Scenario: A PostgreSQL address without its slashes (no file is created). Scenario: An address of another kind.
#[tokio::test]
async fn a_mistyped_address_creates_no_file_and_is_not_printed() {
    let error = run(counter_app(), &no_config(), &["myapp", "serve", "--store", "postgres:db"]).await.unwrap_err();
    assert_eq!(error.exit_code(), 2);
    assert!(!std::path::Path::new("postgres:db").exists());
    let secret = run(counter_app(), &no_config(), &["myapp", "worker", "--store", "postgress://u:secret@h/db"]).await;
    let error = secret.unwrap_err().to_string();
    assert!(error.contains("postgres://") && !error.contains("secret"), "{error}");
}

/// An address given without `--store` is an argument clap does not know; its password stays out of the error.
#[tokio::test]
async fn a_usage_error_hides_the_password_of_an_address() {
    let line = ["myapp", "serve", "postgres://u:pw@h/db"];
    let Err(AppError::Usage(error)) = run(counter_app(), &no_config(), &line).await else { panic!("a usage error") };
    assert!(error.contains("'postgres://u:***@h/db'"), "{error}");
    assert!(!error.contains("pw"), "{error}");
}

/// The usage errors of the settings quote what the user gave, in a variable or a flag that clap does not read:
/// a password in it is hidden.
#[tokio::test]
async fn a_usage_error_of_the_settings_hides_the_password_of_an_address() {
    let db = TempDb::new();
    let address = "postgres://u:S3CRET@h/db";
    let mut env = db.env();
    env.insert("CICADA_LISTEN".into(), address.into());
    let listen = run(counter_app(), &env, &["myapp", "serve"]).await.unwrap_err();
    assert!(matches!(listen, AppError::Usage(_)), "{listen}");
    assert!(listen.to_string().starts_with("CICADA_LISTEN: invalid value 'postgres://u:***@h/db'"), "{listen}");
    assert!(!listen.to_string().contains("S3CRET"), "{listen}");

    let types = run(counter_app(), &db.env(), &["myapp", "serve", "--types", address]).await.unwrap_err();
    assert!(matches!(types, AppError::Usage(_)), "{types}");
    assert!(types.to_string().contains("does not host postgres://u:***@h/db"), "{types}");
    assert!(!types.to_string().contains("S3CRET"), "{types}");
    assert!(!db.path.exists(), "nothing started");
}

/// Scenario: Apostrophe in a clap-rejected argument. Scenario: Apostrophes in a settings error. Scenario: Adjacent
/// addresses. A raw `'` is legal in a password and clap quotes with `'`: the whole password is hidden all the same.
#[tokio::test]
async fn a_usage_error_hides_a_password_with_an_apostrophe_and_each_of_adjacent_addresses() {
    let db = TempDb::new();
    let line = ["myapp", "serve", "postgres://u:S3'CRET@h/db"];
    let Err(error) = run(counter_app(), &db.env(), &line).await else { panic!("a usage error") };
    assert!(matches!(error, AppError::Usage(_)) && error.exit_code() == 2, "{error}");
    let error = error.to_string();
    assert!(error.starts_with("unexpected argument 'postgres://u:***@h/db'"), "{error}");
    assert!(!error.contains("S3") && !error.contains("CRET"), "{error}");

    let mut env = db.env();
    env.insert("CICADA_LISTEN".into(), "postgres://o'neil:S3'CRET@h/db".into());
    let listen = run(counter_app(), &env, &["myapp", "serve"]).await.unwrap_err();
    assert!(matches!(listen, AppError::Usage(_)) && listen.exit_code() == 2, "{listen}");
    let listen = listen.to_string();
    assert!(listen.starts_with("CICADA_LISTEN: invalid value 'postgres://o'neil:***@h/db'"), "{listen}");
    assert!(!listen.contains("S3") && !listen.contains("CRET"), "{listen}");

    let line = ["myapp", "serve", "--types", "a://h,,b://u:secret@k"];
    let types = run(counter_app(), &db.env(), &line).await.unwrap_err();
    assert!(matches!(types, AppError::Usage(_)) && types.exit_code() == 2, "{types}");
    let types = types.to_string();
    assert!(types.starts_with("--types: an empty name in 'a://h,,b://u:***@k'"), "{types}");
    assert!(!types.contains("secret"), "{types}");
    assert!(!db.path.exists(), "nothing started");
}

/// A node setting that can be read and is not valid fails the start: exit code 1.
#[tokio::test]
async fn a_setting_that_is_not_valid_fails_the_start() {
    let db = TempDb::new();
    let error = run(counter_app(), &db.env(), &["myapp", "worker", "--concurrency", "0"]).await.unwrap_err();
    assert_eq!(error.exit_code(), 1, "{error}");
    assert!(error.to_string().contains("concurrency"), "{error}");
}

/// Scenario: Whether a node runs.
#[test]
fn node_command_reads_the_arguments_as_the_command_line_does() {
    let cases: [(&[&str], bool); 7] = [
        (&["myapp", "serve", "--store", "a.db"], true),
        (&["myapp", "worker"], true),
        (&["myapp", "get", "actors"], false),
        (&["myapp", "--help"], false),
        (&["myapp", "--context", "serve", "get", "actors"], false),
        (&["myapp", "serve", "--help"], false),
        (&["myapp", "serve", "--token", "x"], false),
    ];
    for (line, expected) in cases {
        assert_eq!(node_command(&args(line)), expected, "{line:?}");
    }
}

/// With `CICADA_PG_URL`: a pause of a type that waited in vain for a claim says over HTTP and on the command line that
/// the type is paused, and that a turn may still start (ADR 0140).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pause_that_waited_in_vain_for_a_claim_says_that_the_type_is_paused() {
    let Ok(url) = std::env::var("CICADA_PG_URL") else {
        eprintln!("CICADA_PG_URL is not set; skipping");
        return;
    };
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let schema = format!("app_pause_{:012x}", nanos & 0xffff_ffff_ffff);
    let none = no_config();
    let mut env = none.clone();
    env.insert("CICADA_STORE".into(), url.clone());
    env.insert("CICADA_STORE_SCHEMA".into(), schema.clone());
    env.insert("CICADA_POLL_INTERVAL".into(), "50ms".into());
    let (node, base) = Running::serve(counter_app(), &env, &LOOPBACK_ANY).await;
    let client = ActorClient::new(&base);
    let counter = Counter { name: "c".into() };
    client.create(&counter, &CounterState::default()).await.unwrap();
    let pause = ["myapp", "pause", "type", "counter", "--server", &base];
    let resume = ["myapp", "resume", "type", "counter", "--server", &base];
    run(counter_app(), &none, &pause).await.unwrap();
    let sent = client.send(&counter, CounterMsg::Add { amount: 1 }).await.unwrap();

    // The probe holds the row of the message, so the claim of the node hangs after the resume.
    let mut probe = pg::connect(&url).await.unwrap();
    let lock = format!("BEGIN; SELECT 1 FROM \"{schema}\".messages FOR UPDATE");
    sqlx::raw_sql(sqlx::AssertSqlSafe(lock)).execute(&mut probe).await.unwrap();
    run(counter_app(), &none, &resume).await.unwrap();
    let mut waiting = 0;
    for _ in 0..500 {
        let blocked =
            "SELECT count(*) FROM pg_locks WHERE pg_backend_pid() = ANY (pg_blocking_pids(pid)) AND NOT granted";
        waiting = sqlx::query_scalar::<_, i64>(blocked).fetch_one(&mut probe).await.unwrap();
        if waiting > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(waiting > 0, "the claim of the node waits for the probe");

    let http = reqwest::Client::new().post(format!("{base}/types/counter/pause")).send();
    let (answer, command) = tokio::join!(http, run(counter_app(), &none, &pause));
    let says = "The type counter is paused, but a claim from before the pause has not ended, so a turn of it may still \
                start; pause it again to wait for that claim";
    let answer = answer.unwrap();
    assert_eq!(answer.status(), 503);
    let problem: cicada::api::Problem = answer.json().await.unwrap();
    assert_eq!(problem.problem_type, cicada::api::problem_types::CLAIM_UNDER_WAY);
    assert_eq!(problem.detail.as_deref(), Some(says));
    let error = command.unwrap_err().to_string();
    assert!(error.contains(says), "{error}");
    assert!(client.get_type(&"counter".parse().unwrap()).await.unwrap().unwrap().paused);

    // Once the claim went on, a pause has nothing to wait for.
    sqlx::raw_sql("COMMIT").execute(&mut probe).await.unwrap();
    assert_eq!(run(counter_app(), &none, &pause).await.unwrap(), "type counter paused\n");
    eventually("the end of the claimed turn", || async {
        client.status(&sent.id).await.unwrap().is_some_and(|status| status.status == MessageState::Done)
    })
    .await;
    node.stop().await.unwrap();
    let drop = format!("DROP SCHEMA \"{schema}\" CASCADE");
    sqlx::raw_sql(sqlx::AssertSqlSafe(drop)).execute(&mut probe).await.unwrap();
}

/// With `CICADA_PG_URL`: a worker handles a message on PostgreSQL, in a schema of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_handles_a_message_on_postgres() {
    let Ok(url) = std::env::var("CICADA_PG_URL") else {
        eprintln!("CICADA_PG_URL is not set; skipping");
        return;
    };
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let schema = format!("app_{:012x}", nanos & 0xffff_ffff_ffff);
    let mut env: Env = env_of(std::path::Path::new("unused.db"));
    env.insert("CICADA_STORE".into(), url.clone());
    env.insert("CICADA_STORE_SCHEMA".into(), schema.clone());
    env.insert("CICADA_CONCURRENCY".into(), "2".into());
    let started = Arc::new(AtomicBool::new(false));
    let flag = started.clone();
    let app = counter_app().on_start(move |_| async move {
        flag.store(true, Ordering::SeqCst);
        Ok(())
    });
    let worker = Running::spawn(app, &env, &["myapp", "worker"]);
    eventually("the worker started", || async { started.load(Ordering::SeqCst) || worker.is_finished() }).await;
    assert!(!worker.is_finished(), "the worker runs");

    let options = || cicada::store::PostgresOptions::for_schema(&schema);
    let store = pg::retrying(|| Store::postgres(&url, options())).await.unwrap();
    let sender = ActorSystem::builder(store.clone()).build();
    let counter = Counter { name: "pg".into() };
    sender.create(&counter, &CounterState::default()).await.unwrap();
    let receipt = sender.send(&counter, CounterMsg::Add { amount: 3 }).await.unwrap();
    eventually("done", || async {
        matches!(sender.status(&receipt.id).await.unwrap(), Some(MessageStatus::Finished(o)) if o.status == OutcomeStatus::Done)
    })
    .await;
    store.close().await;
    worker.stop().await.unwrap();
}

// ---- the auth of `serve` (ADR 0087, ADR 0090, ADR 0126) ----

const WORKER_TOKEN: &str = "worker-0123456789abcdef0123456789abcdef";
const OPERATOR_TOKEN: &str = "operator-0123456789abcdef0123456789abcdef";

fn sha256_line(scope: &str, token: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(token.as_bytes());
    format!("{scope} sha256:{}\n", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// A node whose host gives `App::tokens` one worker and one operator token, and a comment.
struct Guarded {
    _db: TempDb,
    node: Running,
    base: String,
    http: reqwest::Client,
}

impl Guarded {
    async fn start(app: App) -> Self {
        Self::start_with(app, "").await
    }

    /// [`Self::start`] with `more` lines of tokens.
    async fn start_with(app: App, more: &str) -> Self {
        let db = TempDb::new();
        let text = format!(
            "# workers\n{}\n{}{more}",
            sha256_line("worker", WORKER_TOKEN),
            sha256_line("operator", OPERATOR_TOKEN)
        );
        let (node, base) = Running::serve(app.tokens(text), &db.env(), &LOOPBACK_AUTH).await;
        Self { _db: db, node, base, http: reqwest::Client::new() }
    }

    /// `method path` with `authorization` headers and a JSON body for PUT and POST.
    async fn call(&self, method: &str, path: &str, authorization: &[&str]) -> reqwest::Response {
        let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut request = self.http.request(method.clone(), format!("{}{path}", self.base));
        for value in authorization {
            request = request.header(header::AUTHORIZATION, *value);
        }
        if method == reqwest::Method::PUT || method == reqwest::Method::POST {
            request = request.header(header::CONTENT_TYPE, "application/json").body("{}");
        }
        request.send().await.unwrap()
    }
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

/// The routes a worker token reaches, with paths of this node.
const WORKER_CALLS: [(&str, &str); 12] = [
    ("GET", "/openapi.json"),
    ("GET", "/node"),
    ("GET", "/types"),
    ("GET", "/types/counter"),
    ("PUT", "/types/counter"),
    ("POST", "/leases"),
    ("POST", "/leases/renew"),
    ("POST", "/leases/release"),
    ("POST", "/leases/complete"),
    ("PUT", "/actors/counter/c1"),
    ("POST", "/actors/counter/c1/messages"),
    ("PUT", "/watches"),
];

/// Routes of the operator alone, and an unknown path.
const OPERATOR_CALLS: [(&str, &str); 4] = [
    ("DELETE", "/actors/counter/c1"),
    ("DELETE", "/types/counter"),
    ("POST", "/messages/m-1/cancel"),
    ("GET", "/no/such/route"),
];

/// Routes that a `read` token reaches and a `worker` token does not.
const READ_CALLS: [(&str, &str); 5] = [
    ("GET", "/actors"),
    ("HEAD", "/actors"),
    ("GET", "/actors/counter/c1"),
    ("GET", "/messages/m-1"),
    ("GET", "/stats"),
];

const READ_TOKEN: &str = "read-0123456789abcdef0123456789abcdef";
const BOTH_TOKEN: &str = "both-0123456789abcdef0123456789abcdef";

fn past_the_check(status: StatusCode) -> bool {
    status != StatusCode::UNAUTHORIZED && status != StatusCode::FORBIDDEN
}

/// Scenario: A worker leases, creates, sends and watches. Scenario: A worker token on an operator route. Scenario: A
/// worker token on an unknown path. Scenario: An operator token. Scenario: Health without a token.
#[tokio::test]
async fn a_worker_token_reaches_the_worker_routes_and_an_operator_token_every_route() {
    let g = Guarded::start(counter_app()).await;
    let worker = bearer(WORKER_TOKEN);
    let operator = bearer(OPERATOR_TOKEN);
    for (method, path) in WORKER_CALLS {
        let status = g.call(method, path, &[&worker]).await.status();
        assert!(past_the_check(status), "worker {method} {path}: {status}");
    }
    for (method, path) in OPERATOR_CALLS {
        let response = g.call(method, path, &[&worker]).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "worker {method} {path}");
        let problem: cicada::api::Problem = response.json().await.unwrap();
        assert_eq!(problem.problem_type, cicada::api::problem_types::FORBIDDEN);
        assert_eq!(problem.detail.as_deref(), Some("needs the operator scope"));
        assert_eq!(problem.instance.as_deref(), Some(path));
    }
    for (method, path) in READ_CALLS {
        let response = g.call(method, path, &[&worker]).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "worker {method} {path}");
        if method == "GET" {
            let problem: cicada::api::Problem = response.json().await.unwrap();
            assert_eq!(problem.detail.as_deref(), Some("needs the read or operator scope"));
        }
    }
    for (method, path) in WORKER_CALLS.into_iter().chain(OPERATOR_CALLS).chain(READ_CALLS) {
        let status = g.call(method, path, &[&operator]).await.status();
        assert!(past_the_check(status), "operator {method} {path}: {status}");
    }
    assert_eq!(g.call("GET", "/health", &[]).await.status(), StatusCode::OK);
    assert_eq!(g.call("GET", "/ready", &[]).await.status(), StatusCode::OK);
    assert_eq!(g.call("HEAD", "/health", &[]).await.status(), StatusCode::OK, "a HEAD probe");
    assert_eq!(g.call("HEAD", "/ready", &[]).await.status(), StatusCode::OK, "a HEAD probe");
    assert_eq!(g.call("HEAD", "/actors", &[]).await.status(), StatusCode::UNAUTHORIZED);
    assert!(
        ActorClient::new(&g.base).get(&Counter { name: "c1".into() }).await.is_err(),
        "a client without a token is refused"
    );
    let lower = g.call("POST", "/leases", &[&format!("bearer {WORKER_TOKEN}")]).await.status();
    assert!(past_the_check(lower), "Scenario: The scheme in lower case: {lower}");
    g.node.stop().await.unwrap();
}

/// A `read` token reads and changes nothing; it does not include `worker`, nor `worker` it.
#[tokio::test]
async fn a_read_token_reaches_what_reads_and_gets_403_on_a_write() {
    let g = Guarded::start_with(counter_app(), &sha256_line("read", READ_TOKEN)).await;
    let read = bearer(READ_TOKEN);
    for (method, path) in WORKER_CALLS.into_iter().chain(READ_CALLS).chain([("HEAD", "/types")]) {
        let status = g.call(method, path, &[&read]).await.status();
        assert_eq!(past_the_check(status), ["GET", "HEAD"].contains(&method), "read {method} {path}: {status}");
    }
    for (method, path) in OPERATOR_CALLS {
        assert_eq!(g.call(method, path, &[&read]).await.status(), StatusCode::FORBIDDEN, "read {method} {path}");
    }
    let refused = g.call("POST", "/leases", &[&read]).await.json::<cicada::api::Problem>().await.unwrap();
    assert_eq!(refused.detail.as_deref(), Some("needs the worker or operator scope"));
    g.node.stop().await.unwrap();
}

/// `GET /node` tells a caller what its token may do and its name; without a token there is no answer.
#[tokio::test]
async fn the_serving_node_names_the_scopes_and_the_name_of_the_callers_token() {
    let lines =
        sha256_line("read", READ_TOKEN) + &sha256_line("read,worker", BOTH_TOKEN).replace('\n', " shop-backend\n");
    let app =
        counter_app().version("shop 1.4").node_config(NodeConfig { label: Some("web".into()), ..Default::default() });
    let g = Guarded::start_with(app, &lines).await;
    let node = async |token: &str| {
        let answer = g.call("GET", "/node", &[&bearer(token)]).await;
        assert_eq!(answer.status(), StatusCode::OK, "{token}");
        answer.json::<serde_json::Value>().await.unwrap()
    };
    for (token, scopes, name) in [
        (READ_TOKEN, json!(["read"]), json!(null)),
        (WORKER_TOKEN, json!(["worker"]), json!(null)),
        (OPERATOR_TOKEN, json!(["operator"]), json!(null)),
        (BOTH_TOKEN, json!(["read", "worker"]), json!("shop-backend")),
    ] {
        let caller = &node(token).await["caller"];
        assert_eq!(caller, &json!({"auth": "tokens", "scopes": scopes, "name": name}), "{token}");
    }
    let view = node(READ_TOKEN).await;
    assert_eq!((&view["appVersion"], &view["label"], &view["dev"]), (&json!("shop 1.4"), &json!("web"), &json!(false)));
    assert_eq!(view["settings"]["store"], "sqlite");
    assert_eq!(view["operations"], node(OPERATOR_TOKEN).await["operations"], "not only what the token reaches");
    assert_eq!(g.call("GET", "/node", &[]).await.status(), StatusCode::UNAUTHORIZED);
    g.node.stop().await.unwrap();
}

/// Without a check of tokens everyone is an operator; with a check of the host's own the node knows only what a layer
/// of the host puts in the request.
#[tokio::test]
async fn the_serving_node_names_a_caller_without_tokens_as_open_and_one_of_the_host_as_the_host_says() {
    let caller = async |app: App, args: &[&str]| {
        let db = TempDb::new();
        let (node, base) = Running::serve(app, &db.env(), args).await;
        let view: serde_json::Value = reqwest::get(format!("{base}/node")).await.unwrap().json().await.unwrap();
        node.stop().await.unwrap();
        assert_eq!(view["appVersion"], json!(null), "a host without App::version says none");
        view["caller"].clone()
    };
    let open = caller(counter_app(), &LOOPBACK_ANY).await;
    assert_eq!(open, json!({"auth": "open", "scopes": ["operator"], "name": null}));
    let host = caller(counter_app().host_auth(), &LOOPBACK_AUTH).await;
    assert_eq!(host, json!({"auth": "host", "scopes": [], "name": null}));

    let known = CallerView { scopes: vec![TokenScope::Read], name: Some("jan".into()), ..CallerView::default() };
    let app = counter_app().host_auth().http(move |api, _| api.layer(axum::Extension(known)));
    let named = caller(app, &LOOPBACK_AUTH).await;
    assert_eq!(named, json!({"auth": "host", "scopes": ["read"], "name": "jan"}));
}

/// What a program that starts work and wants its end needs: `sendMessage` is a worker's, `getMessage` reads.
#[tokio::test]
async fn a_token_with_the_scopes_read_and_worker_sends_a_message_and_reads_its_outcome() {
    let lines = sha256_line("read,worker", BOTH_TOKEN).replace('\n', " shop-backend\n");
    let g = Guarded::start_with(counter_app(), &lines).await;
    let counter = Counter { name: "c1".into() };
    let client = |token: &str| {
        let mut headers = header::HeaderMap::new();
        headers.insert(header::AUTHORIZATION, bearer(token).parse().unwrap());
        ActorClient::with_client(&g.base, reqwest::Client::builder().default_headers(headers).build().unwrap())
    };
    let both = client(BOTH_TOKEN);
    both.create(&counter, &CounterState::default()).await.unwrap();
    let outcome = both.send_and_wait(&counter, CounterMsg::Add { amount: 2 }, Duration::from_secs(30)).await.unwrap();
    assert_eq!(outcome.status, MessageState::Done);
    let refused =
        client(WORKER_TOKEN).send_and_wait(&counter, CounterMsg::Add { amount: 1 }, Duration::from_secs(30)).await;
    assert!(refused.unwrap_err().to_string().contains("403"), "a worker token sends and cannot read");
    let delete = g.call("DELETE", "/actors/counter/c1", &[&bearer(BOTH_TOKEN)]).await;
    assert_eq!(delete.status(), StatusCode::FORBIDDEN, "two scopes are not `operator`");
    g.node.stop().await.unwrap();
}

/// Scenario: No token. Scenario: An unknown token. Scenario: Two Authorization headers. Scenario: A short token.
#[tokio::test]
async fn a_request_without_a_known_token_is_unauthorized_and_the_answer_holds_no_token() {
    let g = Guarded::start(counter_app()).await;
    let short = &WORKER_TOKEN[..31];
    let unknown = "unknown-0123456789abcdef0123456789abcdef";
    let cases: [Vec<String>; 6] = [
        vec![],
        vec![format!("Basic {WORKER_TOKEN}")],
        vec![bearer(WORKER_TOKEN), bearer(OPERATOR_TOKEN)],
        vec![bearer(short)],
        vec![bearer(unknown)],
        vec!["Bearer".to_owned()],
    ];
    for headers in cases {
        let values: Vec<&str> = headers.iter().map(String::as_str).collect();
        let response = g.call("PUT", "/actors/counter/c1", &values).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{headers:?}");
        let challenge = response.headers().get(header::WWW_AUTHENTICATE).map(|v| v.to_str().unwrap().to_owned());
        assert_eq!(challenge.as_deref(), Some("Bearer realm=\"cicada\""), "{headers:?}");
        let content_type = response.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap().to_owned();
        assert_eq!(content_type, "application/problem+json");
        let body = response.text().await.unwrap();
        for secret in [WORKER_TOKEN, OPERATOR_TOKEN, short, unknown] {
            assert!(!body.contains(secret), "{body}");
        }
        let problem: cicada::api::Problem = serde_json::from_str(&body).unwrap();
        assert_eq!(problem.problem_type, cicada::api::problem_types::UNAUTHORIZED);
        assert_eq!(problem.status, 401);
    }
    let operator = bearer(OPERATOR_TOKEN);
    assert_eq!(g.call("GET", "/actors/counter/c1", &[&operator]).await.status(), StatusCode::NOT_FOUND, "not created");
    g.node.stop().await.unwrap();
}

/// Scenario: A short token: a 31-character token is refused although its hash is in the file, and one character more
/// gets through.
#[tokio::test]
async fn a_short_token_whose_hash_is_listed_is_unauthorized() {
    let short = "short-token-0123456789abcdef0123";
    assert_eq!(short.chars().count(), 32);
    let short = &short[..31];
    let long = format!("{short}4");
    let more = format!("{}{}", sha256_line("operator", short), sha256_line("operator", &long));
    let g = Guarded::start_with(counter_app(), &more).await;
    let response = g.call("GET", "/actors", &[&bearer(short)]).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "a listed hash does not make a short token good");
    let problem: cicada::api::Problem = response.json().await.unwrap();
    assert_eq!(problem.problem_type, cicada::api::problem_types::UNAUTHORIZED);
    assert_eq!(g.call("GET", "/actors", &[&bearer(&long)]).await.status(), StatusCode::OK, "32 characters pass");
    g.node.stop().await.unwrap();
}

/// Scenario: A host layer and a host route.
#[tokio::test]
async fn a_host_layer_runs_before_the_check_and_a_host_route_needs_no_token() {
    let refuse = |request: Request, next: Next| async move {
        if request.headers().contains_key("x-host-pass") {
            next.run(request).await
        } else {
            StatusCode::IM_A_TEAPOT.into_response()
        }
    };
    let app = counter_app()
        .http(move |api, _| api.layer(middleware::from_fn(refuse)).route("/info", get(|| async { "info" })));
    let g = Guarded::start(app).await;
    assert_eq!(g.call("GET", "/actors", &[]).await.status(), StatusCode::IM_A_TEAPOT, "the host's layer first");
    let passed = g.http.get(format!("{}/actors", g.base)).header("x-host-pass", "1").send().await.unwrap();
    assert_eq!(passed.status(), StatusCode::UNAUTHORIZED, "then the token check");
    let info = g.call("GET", "/info", &[]).await;
    assert_eq!(info.status(), StatusCode::OK);
    assert_eq!(info.text().await.unwrap(), "info");
    g.node.stop().await.unwrap();
}

/// Scenario: A nested API. Scenario: The method keeps a worker out under a prefix.
#[tokio::test]
async fn under_a_prefix_the_scopes_hold_by_method_and_template() {
    let app = counter_app().http(|api, _| Router::new().nest("/api", api));
    let g = Guarded::start(app).await;
    let worker = bearer(WORKER_TOKEN);
    for (method, path) in WORKER_CALLS {
        let status = g.call(method, &format!("/api{path}"), &[&worker]).await.status();
        assert!(past_the_check(status), "worker {method} /api{path}: {status}");
    }
    for (method, path) in [("DELETE", "/api/actors/counter/c1"), ("GET", "/api/actors/counter/c1/messages")] {
        assert_eq!(g.call(method, path, &[&worker]).await.status(), StatusCode::FORBIDDEN, "{method} {path}");
    }
    assert_eq!(g.call("GET", "/api/health", &[]).await.status(), StatusCode::OK);
    g.node.stop().await.unwrap();
}

/// Scenario: No auth by choice.
#[tokio::test]
async fn with_no_auth_every_route_answers_without_a_token() {
    let db = TempDb::new();
    let (node, base) = Running::serve(counter_app(), &db.env(), &LOOPBACK_ANY).await;
    let http = reqwest::Client::new();
    for path in ["/actors", "/types", "/openapi.json"] {
        assert_eq!(http.get(format!("{base}{path}")).send().await.unwrap().status(), StatusCode::OK, "{path}");
    }
    node.stop().await.unwrap();
}

/// Sends `method` `path` with the `headers` to `base`: the status, and the detail of the problem of a refusal.
async fn as_browser(base: &str, method: &str, path: &str, headers: &[(&str, &str)]) -> (StatusCode, String) {
    let mut request = reqwest::Client::new().request(method.parse().unwrap(), format!("{base}{path}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    if status != StatusCode::FORBIDDEN {
        return (status, String::new());
    }
    assert_eq!(response.headers()[header::CONTENT_TYPE], cicada_axum::PROBLEM_JSON);
    let problem: cicada::api::Problem = response.json().await.unwrap();
    assert_eq!(problem.problem_type, cicada::api::problem_types::FORBIDDEN);
    assert_eq!(problem.instance.as_deref(), Some(path));
    (status, problem.detail.unwrap())
}

const EVIL_HOST: (&str, &str) = ("host", "evil.example:8080");
const EVIL_ORIGIN: (&str, &str) = ("origin", "https://evil.example");
const CROSS_SITE: (&str, &str) = ("sec-fetch-site", "cross-site");

/// A node without tokens refuses what a web page sends, on the API, on the routes and layers of the host and on a path
/// without a route, and lets the same requests of a local tool pass. `/ready` stays open to a probe by any name.
#[tokio::test]
async fn without_tokens_a_request_of_a_web_page_is_refused() {
    let db = TempDb::new();
    let app = counter_app()
        .http_with(|api, _, _| api.route("/dashboard", get(|| async { "page" }).post(|| async { "retried" })))
        .http(|api, _| api.layer(middleware::from_fn(|request: Request, next: Next| next.run(request))));
    let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_ANY).await;
    let routes = [
        ("GET", "/actors", StatusCode::OK),
        ("GET", "/health", StatusCode::OK),
        ("POST", "/actors/counter/none/mailbox/purge", StatusCode::NOT_FOUND),
        ("GET", "/dashboard", StatusCode::OK),
        ("POST", "/dashboard", StatusCode::OK),
        ("GET", "/no/such/route", StatusCode::NOT_FOUND),
    ];
    for (method, path, passes) in routes {
        for headers in [
            &[][..],
            &[("host", "localhost:8080")],
            &[("host", "127.0.0.1:8080")],
            &[("host", "actors:8080")],
            &[("host", "localhost:8080"), ("origin", "http://localhost:8080"), ("sec-fetch-site", "same-origin")],
        ] {
            assert_eq!(as_browser(&base, method, path, headers).await.0, passes, "{method} {path} {headers:?}");
        }
        for (header, named) in [(EVIL_HOST, "Host"), (EVIL_ORIGIN, "Origin"), (CROSS_SITE, "Sec-Fetch-Site")] {
            let (status, detail) = as_browser(&base, method, path, &[header]).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path} {header:?}");
            assert!(detail.contains(named), "{detail}");
        }
    }
    assert_eq!(as_browser(&base, "GET", "/ready", &[EVIL_HOST]).await.0, StatusCode::OK);
    node.stop().await.unwrap();
}

/// `--allowed-hosts` and `CICADA_ALLOWED_HOSTS` add names; the refusal of another name says how to allow it.
#[tokio::test]
async fn an_allowed_host_passes() {
    let node_name = ("host", "node.example.com:8080");
    let flag = [&LOOPBACK_ANY[..], &["--allowed-hosts", "ci.example, node.example.com"]].concat();
    let variable = ("CICADA_ALLOWED_HOSTS".to_owned(), "node.example.com".to_owned());
    for (line, variable) in [(&flag[..], None), (&LOOPBACK_ANY, Some(variable))] {
        let db = TempDb::new();
        let mut env = db.env();
        env.extend(variable);
        let (node, base) = Running::serve(counter_app(), &env, line).await;
        assert_eq!(as_browser(&base, "GET", "/actors", &[node_name]).await.0, StatusCode::OK, "{line:?}");
        let (status, detail) = as_browser(&base, "GET", "/actors", &[EVIL_HOST]).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(detail.contains("--allowed-hosts evil.example"), "{detail}");
        assert_eq!(as_browser(&base, "GET", "/actors", &[node_name, EVIL_ORIGIN]).await.0, StatusCode::FORBIDDEN);
        node.stop().await.unwrap();
    }
    let db = TempDb::new();
    for bad in ["*", "a.example,", "http://a.example", "a.example:8080"] {
        let line = [&LOOPBACK_ANY[..], &["--allowed-hosts", bad]].concat();
        let error = run(counter_app(), &db.env(), &line).await.unwrap_err();
        assert!(error.exit_code() == 2 && error.to_string().contains("--allowed-hosts"), "{error}");
        let mut env = db.env();
        env.insert("CICADA_ALLOWED_HOSTS".into(), bad.into());
        let error = run(counter_app(), &env, &LOOPBACK_ANY).await.unwrap_err();
        assert!(error.exit_code() == 2 && error.to_string().contains("CICADA_ALLOWED_HOSTS"), "{error}");
    }
    assert!(!db.path.exists(), "nothing started");
}

/// With auth of the host's, the check is only on the routes that the host puts behind `HttpContext::refuse_web_pages`.
#[tokio::test]
async fn with_auth_only_the_routes_the_host_names_refuse_web_pages() {
    let db = TempDb::new();
    let page = |path: &str| Router::new().route(path, get(|| async { "page" }));
    let app = counter_app()
        .host_auth()
        .http_with(move |api, _, ctx| api.merge(ctx.refuse_web_pages(page("/checked"))).merge(page("/open")));
    let line = [&LOOPBACK_AUTH[..], &["--allowed-hosts", "node.example.com"]].concat();
    let (node, base) = Running::serve(app, &db.env(), &line).await;
    for header in [EVIL_HOST, EVIL_ORIGIN, CROSS_SITE] {
        assert_eq!(as_browser(&base, "GET", "/checked", &[header]).await.0, StatusCode::FORBIDDEN, "{header:?}");
        assert_eq!(as_browser(&base, "GET", "/open", &[header]).await.0, StatusCode::OK, "{header:?}");
        assert_eq!(as_browser(&base, "GET", "/actors", &[header]).await.0, StatusCode::OK, "{header:?}");
        assert_eq!(as_browser(&base, "GET", "/no/such/route", &[header]).await.0, StatusCode::NOT_FOUND, "{header:?}");
    }
    let allowed = [("host", "node.example.com")];
    assert_eq!(as_browser(&base, "GET", "/checked", &allowed).await.0, StatusCode::OK);
    assert_eq!(as_browser(&base, "GET", "/checked", &[]).await.0, StatusCode::OK);
    node.stop().await.unwrap();
}

/// With tokens too a path without a route is a 404 when the node is called by a public name, and names no
/// `--allowed-hosts`. The fallback of the checked routes themselves is covered.
#[tokio::test]
async fn a_path_without_a_route_is_not_checked_and_a_fallback_of_the_host_is() {
    let page = || Router::new().route("/checked", get(|| async { "page" }));
    let guarded =
        Guarded::start(counter_app().http_with(move |api, _, ctx| api.merge(ctx.refuse_web_pages(page())))).await;
    for (path, status) in [("/checked", StatusCode::FORBIDDEN), ("/no/such/route", StatusCode::NOT_FOUND)] {
        assert_eq!(as_browser(&guarded.base, "GET", path, &[EVIL_HOST]).await.0, status, "{path}");
    }
    guarded.node.stop().await.unwrap();

    let app = counter_app()
        .http_with(move |api, _, ctx| api.merge(ctx.refuse_web_pages(page().fallback(|| async { "any page" }))));
    let guarded = Guarded::start(app).await;
    for path in ["/checked", "/any/other"] {
        assert_eq!(as_browser(&guarded.base, "GET", path, &[EVIL_HOST]).await.0, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(as_browser(&guarded.base, "GET", path, &[]).await.0, StatusCode::OK, "{path}");
    }
    guarded.node.stop().await.unwrap();
}

/// Scenario: The token check.
#[tokio::test]
async fn http_with_sees_whether_serve_checks_tokens() {
    let (app, seen) = recording_app();
    let without = TempDb::new();
    let (node, _) = Running::serve(app, &without.env(), &LOOPBACK_ANY).await;
    assert!(!seen.lock().unwrap().as_ref().unwrap().token_check);
    node.stop().await.unwrap();
    let (app, seen) = recording_app();
    let guarded = Guarded::start(app).await;
    assert!(seen.lock().unwrap().as_ref().unwrap().token_check);
    guarded.node.stop().await.unwrap();
}

/// Scenario: A left-over tokens file. Scenario: A plain token pasted into the tokens.
#[tokio::test]
async fn a_bad_line_or_a_left_over_tokens_file_is_a_usage_error_before_the_store_opens() {
    let db = TempDb::new();
    let plain = "0123456789abcdef".repeat(4);
    let pasted = counter_app().tokens(format!("# a pasted token\nworker {plain}\n"));
    let error = run(pasted, &db.env(), &LOOPBACK_AUTH).await.unwrap_err();
    assert_eq!(error.exit_code(), 2, "{error}");
    let text = error.to_string();
    assert!(text.starts_with("App::tokens: line 2") && !text.contains(&plain), "{error}");
    let mut env = db.env();
    env.insert("CICADA_TOKENS_FILE".into(), "/run/cicada/tokens".to_owned());
    let left_over = counter_app().tokens(sha256_line("worker", WORKER_TOKEN));
    let error = run(left_over, &env, &LOOPBACK_AUTH).await.unwrap_err();
    assert_eq!(error.exit_code(), 2, "{error}");
    assert!(error.to_string().starts_with("CICADA_TOKENS_FILE: ") && error.to_string().contains("App::tokens"));
    let error = run(counter_app(), &db.env(), &["myapp", "serve", "--tokens-file", "/run/cicada/tokens"]).await;
    assert_eq!(error.unwrap_err().exit_code(), 2, "the flag is unknown");
    assert!(!db.path.exists(), "the store was not opened");
}

/// Scenario: No auth and no opt-out.
#[tokio::test]
async fn serve_without_auth_fails_before_the_store_opens() {
    let db = TempDb::new();
    let error = run(counter_app(), &db.env(), &LOOPBACK_AUTH).await.unwrap_err();
    assert_eq!(error.exit_code(), 2, "{error}");
    let text = error.to_string();
    assert!(["App::tokens", "App::host_auth", "--no-auth"].iter().all(|name| text.contains(name)), "{text}");
    assert!(!db.path.exists(), "the store was not opened");
}

/// Scenario: Conflicting settings.
#[tokio::test]
async fn the_opt_out_with_the_host_s_auth_fails_before_the_store_opens() {
    let db = TempDb::new();
    let mut variable = db.env();
    variable.insert("CICADA_NO_AUTH".into(), "true".into());
    let tokens = || counter_app().tokens(sha256_line("worker", WORKER_TOKEN));
    let cases = [
        (tokens(), db.env(), "--no-auth", "App::tokens"),
        (tokens(), variable.clone(), "CICADA_NO_AUTH", "App::tokens"),
        (counter_app().host_auth(), db.env(), "--no-auth", "App::host_auth"),
        (counter_app().host_auth(), variable, "CICADA_NO_AUTH", "App::host_auth"),
    ];
    for (app, env, source, other) in cases {
        let flags: &[&str] = if source == "--no-auth" { &LOOPBACK_ANY } else { &LOOPBACK_AUTH };
        let error = run(app, &env, flags).await.unwrap_err();
        assert_eq!(error.exit_code(), 2, "{error}");
        assert!(error.to_string().starts_with(source) && error.to_string().contains(other), "{error}");
    }
    let mut yes = db.env();
    yes.insert("CICADA_NO_AUTH".into(), "yes".into());
    let error = run(counter_app(), &yes, &LOOPBACK_AUTH).await.unwrap_err();
    assert!(error.exit_code() == 2 && error.to_string().starts_with("CICADA_NO_AUTH: "), "{error}");
    assert!(!db.path.exists(), "the store was not opened");
}

/// Scenario: The host authenticates.
#[tokio::test]
async fn host_auth_alone_starts_and_the_host_s_layer_refuses() {
    let db = TempDb::new();
    let (app, seen) = recording_app();
    let app = app.host_auth().http(|api, _| api.layer(middleware::from_fn(require_token)));
    let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_AUTH).await;
    assert!(!seen.lock().unwrap().as_ref().unwrap().token_check, "no token check of App::tokens");
    let http = reqwest::Client::new();
    assert_eq!(http.get(format!("{base}/actors")).send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    node.stop().await.unwrap();
}

/// Scenario: The host authenticates (with tokens, both checks run).
#[tokio::test]
async fn host_auth_with_tokens_runs_both_checks() {
    let refuse = |request: Request, next: Next| async move {
        if request.headers().contains_key("x-host-pass") {
            next.run(request).await
        } else {
            StatusCode::IM_A_TEAPOT.into_response()
        }
    };
    let g = Guarded::start(counter_app().host_auth().http(move |api, _| api.layer(middleware::from_fn(refuse)))).await;
    assert_eq!(g.call("GET", "/actors", &[&bearer(OPERATOR_TOKEN)]).await.status(), StatusCode::IM_A_TEAPOT);
    let passed = g.http.get(format!("{}/actors", g.base)).header("x-host-pass", "1").send().await.unwrap();
    assert_eq!(passed.status(), StatusCode::UNAUTHORIZED, "then the token check");
    g.node.stop().await.unwrap();
}

/// A token function that counts its calls and returns `text`.
fn counted(
    calls: &Arc<AtomicUsize>,
    text: Result<String, &'static str>,
) -> impl FnOnce() -> anyhow::Result<String> + use<> {
    let calls = calls.clone();
    move || {
        calls.fetch_add(1, Ordering::SeqCst);
        text.map_err(anyhow::Error::msg)
    }
}

/// app, Scenario: Serve asks once (the token check is on). Scenario: Tokens from the host's function.
#[tokio::test]
async fn serve_asks_the_token_function_once_and_checks_its_tokens() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (app, seen) = recording_app();
    let app = app.tokens_with(counted(&calls, Ok(sha256_line("operator", OPERATOR_TOKEN))));
    let db = TempDb::new();
    let (node, base) = Running::serve(app, &db.env(), &LOOPBACK_AUTH).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(seen.lock().unwrap().as_ref().unwrap().token_check, "the token check is on");
    let http = reqwest::Client::new();
    assert_eq!(http.get(format!("{base}/actors")).send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    let with = http.get(format!("{base}/actors")).header(header::AUTHORIZATION, bearer(OPERATOR_TOKEN));
    assert_eq!(with.send().await.unwrap().status(), StatusCode::OK);
    node.stop().await.unwrap();
}

/// app, Scenario: Other commands never ask.
#[tokio::test]
async fn no_other_command_asks_the_token_function() {
    let calls = Arc::new(AtomicUsize::new(0));
    let app = || counter_app().tokens_with(counted(&calls, Ok(sha256_line("worker", WORKER_TOKEN))));
    let db = TempDb::new();
    let worker = Running::spawn(app(), &db.env(), &["myapp", "worker"]);
    eventually("the worker opened the store", || async { db.path.exists() }).await;
    worker.stop().await.unwrap();
    let error = run(app(), &no_config(), &["myapp", "--server", "http://127.0.0.1:1", "get", "actors"]).await;
    assert_eq!(error.unwrap_err().exit_code(), 1, "it tried the server");
    #[derive(clap::Args)]
    struct NoArgs {}
    let host = app().command("check", "A host command", |_: NoArgs, _| async { Ok(()) });
    run(host, &no_config(), &["myapp", "check"]).await.unwrap();
    run(app(), &no_config(), &["myapp", "serve", "--help"]).await.unwrap();
    run(app(), &no_config(), &["myapp", "--version"]).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// app, Scenarios: The opt-out. The function fails. A bad line. Conflicting settings (with `App::tokens_with`).
#[tokio::test]
async fn the_token_function_is_not_asked_with_the_opt_out_and_its_error_or_bad_line_fails_serve() {
    let db = TempDb::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let line = || Ok(sha256_line("worker", WORKER_TOKEN));
    let mut variable = db.env();
    variable.insert("CICADA_NO_AUTH".into(), "true".into());
    for (env, flags, source) in
        [(db.env(), &LOOPBACK_ANY[..], "--no-auth"), (variable, &LOOPBACK_AUTH, "CICADA_NO_AUTH")]
    {
        let error = run(counter_app().tokens_with(counted(&calls, line())), &env, flags).await.unwrap_err();
        assert_eq!(error.exit_code(), 2, "{error}");
        assert!(error.to_string().starts_with(source) && error.to_string().contains("App::tokens_with"), "{error}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0, "not asked with the opt-out");

    let failing = counter_app().tokens_with(counted(&calls, Err("the vault is sealed")));
    let error = run(failing, &db.env(), &LOOPBACK_AUTH).await.unwrap_err();
    assert!(error.exit_code() == 1 && error.to_string() == "the vault is sealed", "{error}");

    let plain = "0123456789abcdef".repeat(4);
    let pasted = counter_app().tokens_with(counted(&calls, Ok(format!("# pasted\nworker {plain}\n"))));
    let error = run(pasted, &db.env(), &LOOPBACK_AUTH).await.unwrap_err();
    let text = error.to_string();
    assert!(error.exit_code() == 2 && text.starts_with("App::tokens_with: line 2"), "{text}");
    assert!(!text.contains(&plain), "{text}");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(!db.path.exists(), "the store was not opened");
}

/// app, Scenario: The last call wins (of `App::tokens` and `App::tokens_with`).
#[tokio::test]
async fn the_last_call_of_tokens_or_tokens_with_wins() {
    let calls = Arc::new(AtomicUsize::new(0));
    let http = reqwest::Client::new();
    let status = |base: String, token: &'static str| {
        let request = http.get(format!("{base}/actors")).header(header::AUTHORIZATION, bearer(token));
        async move { request.send().await.unwrap().status() }
    };
    let function_later = counter_app()
        .tokens(sha256_line("operator", WORKER_TOKEN))
        .tokens_with(counted(&calls, Ok(sha256_line("operator", OPERATOR_TOKEN))));
    let db = TempDb::new();
    let (node, base) = Running::serve(function_later, &db.env(), &LOOPBACK_AUTH).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(status(base.clone(), OPERATOR_TOKEN).await, StatusCode::OK);
    assert_eq!(status(base, WORKER_TOKEN).await, StatusCode::UNAUTHORIZED);
    node.stop().await.unwrap();

    let lines_later = counter_app()
        .tokens_with(counted(&calls, Ok(sha256_line("operator", OPERATOR_TOKEN))))
        .tokens(sha256_line("operator", WORKER_TOKEN));
    let db = TempDb::new();
    let (node, base) = Running::serve(lines_later, &db.env(), &LOOPBACK_AUTH).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "the function is not called");
    assert_eq!(status(base.clone(), WORKER_TOKEN).await, StatusCode::OK);
    assert_eq!(status(base, OPERATOR_TOKEN).await, StatusCode::UNAUTHORIZED);
    node.stop().await.unwrap();
}

/// app, Scenario: Bad directives (of `App::log_default`), for `serve` and `worker`, whatever `RUST_LOG` says.
#[tokio::test]
async fn bad_log_directives_fail_serve_and_worker_before_the_store_opens() {
    let db = TempDb::new();
    let mut env = db.env();
    env.insert("RUST_LOG".into(), "info".into());
    for line in [&LOOPBACK_ANY[..], &["myapp", "worker"]] {
        let error = run(counter_app().log_default("myapp=loud"), &env, line).await.unwrap_err();
        assert_eq!(error.exit_code(), 2, "{line:?}: {error}");
        assert!(error.to_string().starts_with("App::log_default: ") && error.to_string().contains("myapp=loud"));
    }
    assert!(!db.path.exists(), "the store was not opened");
    let (node, _) = Running::serve(counter_app().log_default("info,myapp=debug"), &env, &LOOPBACK_ANY).await;
    node.stop().await.unwrap();
}
