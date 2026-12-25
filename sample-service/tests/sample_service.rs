//! The sample node over HTTP, run as `App::run_with` runs it, on SQLite (and on PostgreSQL when `CICADA_PG_URL` is
//! set); and the binary itself, stopped with SIGTERM.

use std::ffi::OsString;
use std::future::Future;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cicada::ActorRef;
use cicada::api::MessageState;
use cicada::prelude::*;
use cicada_actors::{
    DeadLetters, DeadLettersState, HeartbeatStatus, HeartbeatWatch, HeartbeatWatchMsg, HeartbeatWatchState,
};
use cicada_app::{AppError, Env};
use cicada_client::ActorClient;
use cicada_examples::registry::DeviceRegistry;
use cicada_examples::saga::{Inventory, InventoryMsg, InventoryState, Order, OrderMsg, OrderState, OrderStatus};
use cicada_sample_service::app::Definition;
use cicada_sample_service::e2e::{
    Counter, CounterMsg, CounterState, EffectLog, Flaky, FlakyMsg, FlakyState, Recorder, RecorderMsg, RecorderState,
    Slow, SlowMsg, SlowState, flaky_retry,
};
use cicada_sample_service::{Catalog, OLD_VARIABLES, Sample, SampleConfig, refuse_old_variables};
use reqwest::StatusCode;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

fn vars(pairs: &[(&str, &str)]) -> Env {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

/// The environment of a node `test-node` on the SQLite file `db`.
fn env(db: &std::path::Path) -> Env {
    vars(&[
        ("CICADA_STORE", &db.display().to_string()),
        ("CICADA_NODE_ID", "test-node"),
        ("CICADA_POLL_INTERVAL", "50ms"),
    ])
}

/// An output that the test reads while the node writes to it.
#[derive(Clone, Default)]
struct Out(Arc<Mutex<Vec<u8>>>);

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Out {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

/// A sample node served on a random local port.
struct Node {
    base: String,
    http: reqwest::Client,
    api: ActorClient,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<Result<(), AppError>>>,
}

impl Node {
    /// `serve --listen 127.0.0.1:0 <flags>` with `env`.
    async fn start(env: &Env, flags: &[&str]) -> Self {
        Self::start_as(Sample::new, env, flags).await
    }

    /// `serve --listen 127.0.0.1:0 <flags>` with `env`, of the sample's `definition`; with `--no-auth` when `env` has
    /// neither `API_TOKEN` nor `SAMPLE_TOKENS`.
    async fn start_as(definition: Definition, env: &Env, flags: &[&str]) -> Self {
        let mut line = vec!["cicada-sample-service", "serve", "--listen", "127.0.0.1:0"];
        if !env.contains_key("API_TOKEN") && !env.contains_key("SAMPLE_TOKENS") {
            line.push("--no-auth");
        }
        line.extend(flags);
        Self::run(definition, args(&line), env).await
    }

    /// The node of the command `line`, once it listens.
    async fn run(definition: Definition, line: Vec<OsString>, env: &Env) -> Self {
        let Sample { app } = definition(&line, env).expect("the sample's variables");
        let out = Out::default();
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(app.run_with(line, env.clone(), out.clone(), async move {
            let _ = stopped.await;
        }));
        let started = Instant::now();
        let base = loop {
            // Only complete lines: the last one may still be arriving in pieces.
            let text = out.text();
            let complete = text.rsplit_once('\n').map_or("", |(done, _)| done);
            if let Some(l) = complete.lines().find(|l| l.starts_with("Listening on ")) {
                break l.trim_start_matches("Listening on ").to_owned();
            }
            if task.is_finished() {
                panic!("the node ended: {:?}", task.await.unwrap());
            }
            assert!(started.elapsed() < Duration::from_secs(20), "the node did not listen");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let token = env.get("API_TOKEN").map(String::as_str);
        let api = ActorClient::with_client(&base, authorized(token));
        Self { base, http: reqwest::Client::new(), api, stop: Some(stop), task: Some(task) }
    }

    async fn get(&self, path: &str) -> reqwest::Response {
        self.http.get(format!("{}{path}", self.base)).send().await.unwrap()
    }

    /// The stored watches as `(target, watcher)`, over HTTP.
    async fn watches(&self) -> Vec<(String, String)> {
        let page: serde_json::Value = self.get("/watches").await.json().await.unwrap();
        let text = |w: &serde_json::Value, key: &str| w[key].as_str().unwrap().to_owned();
        page["items"].as_array().unwrap().iter().map(|w| (text(w, "target"), text(w, "watcher"))).collect()
    }

    /// Stops the node, as SIGTERM does.
    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        self.task.take().unwrap().await.unwrap().expect("served until the stop");
    }
}

fn authorized(token: Option<&str>) -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(token) = token {
        headers.insert(reqwest::header::AUTHORIZATION, format!("Bearer {token}").parse().unwrap());
    }
    reqwest::Client::builder().default_headers(headers).build().unwrap()
}

/// Runs `test` against a node on `env`, then stops the node.
async fn with_node(env: Env, flags: &[&str], test: impl AsyncFnOnce(&Node)) {
    let node = Node::start(&env, flags).await;
    test(&node).await;
    node.stop().await;
}

async fn eventually<Fut: Future<Output = bool>>(what: &str, mut condition: impl FnMut() -> Fut) {
    let started = Instant::now();
    while !condition().await {
        assert!(started.elapsed() < Duration::from_secs(10), "Timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

struct TempDb {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

fn temp_db() -> TempDb {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("actors.db");
    TempDb { _dir: dir, path }
}

#[test]
fn the_sample_reads_its_own_variables() {
    let config =
        SampleConfig::from_vars(&vars(&[("API_TOKEN", "secret"), ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://otel:4318")]))
            .unwrap();
    assert_eq!(config.api_token.as_deref(), Some("secret"));
    assert!(config.telemetry);
    assert!(!format!("{config:?}").contains("secret"));
    assert_eq!(SampleConfig::from_vars(&vars(&[])).unwrap(), SampleConfig::default());
    let lines = format!("worker sha256:{}", "ab".repeat(32));
    let config = SampleConfig::from_vars(&vars(&[("SAMPLE_TOKENS", &lines)])).unwrap();
    assert_eq!(config.tokens.as_deref(), Some(lines.as_str()));
}

/// sample-execution, Scenario: Both variables.
#[test]
fn api_token_with_sample_tokens_is_refused() {
    let both = vars(&[("API_TOKEN", "secret"), ("SAMPLE_TOKENS", "worker sha256:00")]);
    let error = SampleConfig::from_vars(&both).unwrap_err().0;
    assert!(error.contains("API_TOKEN") && error.contains("SAMPLE_TOKENS") && !error.contains("secret"), "{error}");
    for definition in [Sample::new as Definition, Sample::executor] {
        assert!(definition(&args(&["sample", "serve"]), &both).is_err());
    }
}

/// sample-execution, Scenario: No auth variable. The sample never opts out by itself; the binary exits with code 2.
#[cfg(unix)]
#[test]
fn the_sample_without_an_auth_variable_refuses_to_serve() {
    use std::process::Command;

    let db = temp_db();
    let output = Command::new(env!("CARGO_BIN_EXE_cicada-sample-service"))
        .args(["serve", "--listen", "127.0.0.1:0"])
        .env_clear()
        .env("CICADA_STORE", &db.path)
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("serve needs auth") && stderr.contains("--no-auth"), "{stderr}");
    assert!(!db.path.exists(), "the store was not opened");
}

/// An old variable stops the start of a node, and the error names the new one.
#[test]
fn an_old_variable_stops_the_start_and_names_the_new_one() {
    for (old, new) in OLD_VARIABLES {
        let error = Sample::new(&args(&["sample", "serve"]), &vars(&[(old, "x")])).unwrap_err();
        assert!(error.0.contains(&format!("{old} (use {new})")), "{old}: {error}");
    }
    let error = refuse_old_variables(&vars(&[("DATABASE_URL", "postgres://u:secret@db/x"), ("HOSTED_TYPES", "none")]));
    let error = error.unwrap_err().0;
    assert!(error.contains("DATABASE_URL (use CICADA_STORE)") && error.contains("HOSTED_TYPES (use CICADA_TYPES)"));
    assert!(!error.contains("secret"), "{error}");
    assert!(Sample::new(&args(&["sample", "worker"]), &vars(&[("PORT", "8080")])).is_err());
    assert!(Sample::executor(&args(&["sample", "worker"]), &vars(&[("PORT", "8080")])).is_err(), "the executor too");
    assert!(Sample::executor(&args(&["sample", "get", "actors"]), &vars(&[("PORT", "8080")])).is_ok());
    assert!(Sample::new(&args(&["sample", "get", "actors"]), &vars(&[("PORT", "8080")])).is_ok(), "not a node");
    assert!(refuse_old_variables(&vars(&[("PORT", " ")])).is_ok(), "a blank variable is unset");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_type_runs_on_one_node_and_the_singletons_are_created_at_start() {
    let db = temp_db();
    with_node(env(&db.path), &[], async |node| {
        let api = &node.api;
        assert!(api.health().await.unwrap());
        assert!(api.get(&DeviceRegistry).await.unwrap().is_some());
        assert!(api.get(&DeadLetters::default()).await.unwrap().is_some());
        let watches = node.watches().await;
        assert!(watches.contains(&("*".to_owned(), "cicada.dead-letters/_".to_owned())), "{watches:?}");
        let expected = Catalog::new("x", EffectLog::new()).types().len();
        assert_eq!(api.types().await.unwrap().len(), expected);
        let info: serde_json::Value = node.get("/").await.json().await.unwrap();
        assert_eq!(info["node"], "test-node");
        assert_eq!(info["types"].as_array().unwrap().len(), expected);
        assert!(info.get("store").is_none() && info.get("groups").is_none(), "{info}");
        assert_eq!(node.get("/ready").await.status(), StatusCode::OK);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_saga_runs_over_http() {
    let db = temp_db();
    with_node(env(&db.path), &[], async |node| {
        let api = &node.api;
        let apple = Inventory { sku: "apple".into() };
        let order = Order { id: "o1".into() };
        api.create(&apple, &InventoryState::default()).await.unwrap();
        api.send(&apple, InventoryMsg::Restock { quantity: 5 }).await.unwrap();
        api.create(&order, &OrderState::default()).await.unwrap();
        api.send(&order, OrderMsg::PlaceOrder { sku: "apple".into(), quantity: 2, amount_cents: 1_000 }).await.unwrap();
        eventually("order completed", || async {
            api.state::<_, OrderState>(&order).await.unwrap().is_some_and(|s| s.status == OrderStatus::Completed)
        })
        .await;
        assert_eq!(api.state::<_, InventoryState>(&apple).await.unwrap().unwrap().available, 3);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_e2e_actors_record_node_attempt_and_effects() {
    let db = temp_db();
    with_node(env(&db.path), &[], async |node| {
        let api = &node.api;
        let slow = Slow { id: "s".into() };
        let counter = Counter { id: "c".into() };
        let recorder = Recorder { id: "r".into() };
        api.create(&slow, &SlowState::default()).await.unwrap();
        let nap = api.send(&slow, SlowMsg::Sleep { millis: 100, label: Some("nap".into()) }).await.unwrap();
        api.create(&counter, &CounterState::default()).await.unwrap();
        for seq in 1..=20 {
            api.send(&counter, CounterMsg::Step { seq, hold_millis: 0 }).await.unwrap();
        }
        api.create(&recorder, &RecorderState::default()).await.unwrap();
        api.send(&recorder, RecorderMsg::Record { label: "effect-1".into(), sleep_millis: 0 }).await.unwrap();

        eventually("slow done", || async {
            api.status(&nap.id).await.unwrap().is_some_and(|s| s.status == MessageState::Done)
        })
        .await;
        let runs = api.state::<_, SlowState>(&slow).await.unwrap().unwrap().runs;
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].node, "test-node");
        assert_eq!(runs[0].attempt, 1);
        assert_eq!(runs[0].label.as_deref(), Some("nap"));

        eventually("counter done", || async {
            api.state::<_, CounterState>(&counter).await.unwrap().is_some_and(|s| s.count == 20)
        })
        .await;
        let state = api.state::<_, CounterState>(&counter).await.unwrap().unwrap();
        assert_eq!(state.out_of_order, 0);
        assert_eq!(state.overlaps, 0);
        assert_eq!(state.entries.iter().map(|e| e.seq).collect::<Vec<_>>(), (1..=20).collect::<Vec<_>>());

        eventually("recorded", || async {
            api.state::<_, RecorderState>(&recorder).await.unwrap().is_some_and(|s| s.records.len() == 1)
        })
        .await;
        let effects = node.get("/e2e/effects?actor=e2e.recorder/r").await.text().await.unwrap();
        assert!(effects.contains(r#""label":"effect-1""#) && effects.contains(r#""node":"test-node""#), "{effects}");
        let all = node.get("/e2e/effects").await.text().await.unwrap();
        assert!(all.contains(r#""label":"nap""#) && all.contains(r#""messageId""#), "{all}");
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn flaky_messages_are_retried_and_final_failures_reach_the_dead_letters() {
    let db = temp_db();
    with_node(env(&db.path), &[], async |node| {
        let api = &node.api;
        let flaky = Flaky { id: "f".into() };
        let retried = SendOptions::new().retry(flaky_retry());
        api.create(&flaky, &FlakyState::default()).await.unwrap();
        // Succeeds on the third attempt.
        api.send_with(&flaky, FlakyMsg::Attempt { times: 2 }, retried.clone()).await.unwrap();
        // Never succeeds.
        let failing = api.send_with(&flaky, FlakyMsg::Attempt { times: 5 }, retried).await.unwrap();
        // No policy: fails at its first error.
        let unretried = api.send(&flaky, FlakyMsg::Attempt { times: 1 }).await.unwrap();
        eventually("flaky succeeded", || async {
            api.state::<_, FlakyState>(&flaky).await.unwrap().is_some_and(|s| s.succeeded == 1)
        })
        .await;
        assert_eq!(api.state::<_, FlakyState>(&flaky).await.unwrap().unwrap().last_attempt, 3);

        // The failing message is retried in place: one id, pending with its failures, then failed once.
        eventually("failing message failed", || async {
            api.status(&failing.id).await.unwrap().is_some_and(|s| s.status == MessageState::Failed)
        })
        .await;
        let status = api.status(&failing.id).await.unwrap().unwrap();
        assert_eq!(status.failures, 2);
        assert_eq!(status.message.retry, Some(flaky_retry()));
        let status = api.status(&unretried.id).await.unwrap().unwrap();
        assert_eq!(status.status, MessageState::Failed);
        assert_eq!(status.failures, 0);
        assert_eq!(status.message.retry, None);

        eventually("dead letters recorded", || async {
            api.state::<_, DeadLettersState>(&DeadLetters::default())
                .await
                .unwrap()
                .is_some_and(|s| s.letters.contains_key(&failing.id))
        })
        .await;
        let letters = api.state::<_, DeadLettersState>(&DeadLetters::default()).await.unwrap().unwrap().letters;
        assert_eq!(letters.len(), 2);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_api_token_the_api_requires_the_bearer_token() {
    let db = temp_db();
    let mut env = env(&db.path);
    env.insert("API_TOKEN".into(), "s3cret".into());
    with_node(env, &[], async |node| {
        assert_eq!(node.get("/health").await.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(node.get("/e2e/effects").await.status(), StatusCode::UNAUTHORIZED);
        let wrong = node.http.get(format!("{}/health", node.base)).bearer_auth("s3creT").send().await.unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        let right = node.http.get(format!("{}/health", node.base)).bearer_auth("s3cret").send().await.unwrap();
        assert_eq!(right.status(), StatusCode::OK);
        assert!(node.api.health().await.unwrap());
        assert_eq!(node.get("/").await.status(), StatusCode::OK); // node info stays public
        assert_eq!(node.get("/ready").await.status(), StatusCode::OK); // and readiness, for probes
    })
    .await;
}

/// A variable of a shell that is set up for `serve` puts no login on a developer's node.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dev_leaves_the_check_of_the_api_token_out() {
    let line = args(&["cicada-sample-service", "dev", "--listen", "127.0.0.1:0"]);
    let env = vars(&[("API_TOKEN", "s3cret")]);
    // `dev` keeps its store in the current folder; no other test of this process looks at it.
    let folder = tempfile::tempdir().unwrap();
    std::env::set_current_dir(folder.path()).unwrap();
    let node = Node::run(Sample::new, line, &env).await;
    assert_eq!(node.get("/actors").await.status(), StatusCode::OK);
    assert_eq!(node.get("/e2e/effects").await.status(), StatusCode::OK);
    node.stop().await;
    std::env::set_current_dir(std::env::temp_dir()).unwrap();
}

/// sample-execution, Scenario: Scoped tokens.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_sample_tokens_serve_checks_scoped_tokens() {
    use sha2::Digest;
    let worker = "worker-0123456789abcdef0123456789abcdef";
    let hash: String = sha2::Sha256::digest(worker.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let db = temp_db();
    let mut env = env(&db.path);
    env.insert("SAMPLE_TOKENS".into(), format!("# the E2E worker\nworker sha256:{hash}\n"));
    with_node(env, &[], async |node| {
        let call = |method: reqwest::Method, path: &str| {
            node.http.request(method, format!("{}{path}", node.base)).bearer_auth(worker).json(&serde_json::json!({}))
        };
        let leases = call(reqwest::Method::POST, "/leases").send().await.unwrap().status();
        assert!(leases != StatusCode::UNAUTHORIZED && leases != StatusCode::FORBIDDEN, "{leases}");
        let delete = call(reqwest::Method::DELETE, "/actors/e2e.counter/c").send().await.unwrap().status();
        assert_eq!(delete, StatusCode::FORBIDDEN);
        assert_eq!(node.get("/actors").await.status(), StatusCode::UNAUTHORIZED);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_only_node_accepts_sends_for_types_other_nodes_registered() {
    // A node hosting the E2E types registers them first (same SQLite file), then a node hosting nothing serves the API.
    let db = temp_db();
    let counter = Counter { id: "c".into() };
    let e2e_only = ["--types", "e2e.slow,e2e.counter,e2e.recorder,e2e.flaky"];
    with_node(env(&db.path), &e2e_only, async |node| {
        let info: serde_json::Value = node.get("/").await.json().await.unwrap();
        assert_eq!(info["types"].as_array().unwrap().len(), 4, "{info}");
        assert!(
            node.api.get(&DeadLetters::default()).await.unwrap().is_none(),
            "no singleton of a type it does not host"
        );
        node.api.create(&counter, &CounterState::default()).await.unwrap();
    })
    .await;
    with_node(env(&db.path), &["--types", "none"], async |node| {
        let api = &node.api;
        let sent = api.send(&counter, CounterMsg::Step { seq: 1, hold_millis: 0 }).await.unwrap();
        // Nobody here runs it.
        assert_eq!(api.status(&sent.id).await.unwrap().map(|s| s.status), Some(MessageState::Pending));
        let address = counter.address().unwrap();
        let refused = api.send_message(&address, "Nope", serde_json::json!({}), SendOptions::new()).await;
        assert_eq!(refused.unwrap_err().status(), Some(422));
        assert!(api.status(&MessageId::new("unknown").unwrap()).await.unwrap().is_none());
        let info = node.get("/").await.text().await.unwrap();
        assert!(info.contains(r#""types":[]"#), "{info}");
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_shutdown_the_node_stops_and_the_port_is_closed() {
    let db = temp_db();
    let node_id = format!("shutdown-{}", std::process::id());
    let node = Node::start(&env(&db.path), &["--node-id", &node_id]).await;
    let base = node.base.clone();
    assert_eq!(node.get("/ready").await.status(), StatusCode::OK);
    // `GET /` names the node: once this one ended, the node of another test may have the port.
    let answers = async || match reqwest::get(&base).await {
        Ok(answer) => answer.text().await.is_ok_and(|info| info.contains(&node_id)),
        Err(_) => false,
    };
    assert!(answers().await);
    node.stop().await;
    assert!(!answers().await, "the port is closed");
}

/// sample-execution, Scenario: A flag overrides the environment locally. `--node-id` wins over `CICADA_NODE_ID`
/// (`test-node`), and the records and effects of the E2E actors name the id the node runs as.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_node_id_flag_overrides_the_variable_in_records_and_effects() {
    let db = temp_db();
    with_node(env(&db.path), &["--node-id", "flagged"], async |node| {
        let api = &node.api;
        let info: serde_json::Value = node.get("/").await.json().await.unwrap();
        assert_eq!(info["node"], "flagged");
        let counter = Counter { id: "c".into() };
        let recorder = Recorder { id: "r".into() };
        api.create(&counter, &CounterState::default()).await.unwrap();
        api.send(&counter, CounterMsg::Step { seq: 1, hold_millis: 0 }).await.unwrap();
        api.create(&recorder, &RecorderState::default()).await.unwrap();
        api.send(&recorder, RecorderMsg::Record { label: "e".into(), sleep_millis: 0 }).await.unwrap();
        eventually("both ran", || async {
            let counted = api.state::<_, CounterState>(&counter).await.unwrap().is_some_and(|s| s.count == 1);
            counted && api.state::<_, RecorderState>(&recorder).await.unwrap().is_some_and(|s| s.records.len() == 1)
        })
        .await;
        assert_eq!(api.state::<_, CounterState>(&counter).await.unwrap().unwrap().entries[0].node, "flagged");
        assert_eq!(api.state::<_, RecorderState>(&recorder).await.unwrap().unwrap().records[0].node, "flagged");
        let effects = node.get("/e2e/effects?actor=e2e.recorder/r").await.text().await.unwrap();
        assert!(effects.contains(r#""node":"flagged""#), "{effects}");
    })
    .await;
}

/// app, Scenario: A host with an async main. The binary's `main` is async and calls `run_async`: it serves, and stops
/// on SIGTERM with exit code 0.
#[cfg(unix)]
#[test]
fn the_binary_serves_and_stops_on_sigterm_with_exit_code_0() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let db = temp_db();
    let mut child = Command::new(env!("CARGO_BIN_EXE_cicada-sample-service"))
        .args(["serve", "--listen", "127.0.0.1:0", "--no-auth"])
        .env_clear()
        .env("CICADA_STORE", &db.path)
        .env("RUST_LOG", "warn")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts");
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let base = loop {
        let line = lines.next().expect("a line before the end").unwrap();
        if let Some(base) = line.strip_prefix("Listening on ") {
            break base.to_owned();
        }
    };
    let mut socket = std::net::TcpStream::connect(base.trim_start_matches("http://")).unwrap();
    socket.write_all(b"GET /ready HTTP/1.1\r\nHost: node\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut socket, &mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let killed = Command::new("kill").args(["-TERM", &child.id().to_string()]).status().unwrap();
    assert!(killed.success());
    let status = child.wait().unwrap();
    let mut stderr = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut stderr).unwrap();
    assert_eq!(status.code(), Some(0), "{stderr}");
}

/// app, Scenario: The binary's stdout is closed. The first write of the binary, `Listening on`, fails: it still
/// answers, and stops on SIGTERM with exit code 0.
#[cfg(unix)]
#[test]
fn the_binary_with_a_closed_stdout_serves_and_stops_on_sigterm_with_exit_code_0() {
    use std::process::{Command, Stdio};

    let db = temp_db();
    // The reader is gone before the spawn, so the first write always fails; dropping it later would race the write.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    // A file, so the subscriber's own error lines cannot fill a pipe and block the child.
    let stderr = tempfile::NamedTempFile::new().unwrap();
    let log = || std::fs::read_to_string(stderr.path()).unwrap();
    let node_id = format!("closed-stdout-{}", std::process::id());
    let started = Instant::now();
    // Port 0 would be told on stdout alone, which is closed. So a free port, and another one when something took it in
    // between: the node says so and ends. `GET /` names the node, so that no other node on the port passes for it.
    let mut child = 'node: loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let address = format!("127.0.0.1:{port}");
        let mut child = Command::new(env!("CARGO_BIN_EXE_cicada-sample-service"))
            .args(["serve", "--listen", &address, "--no-auth", "--node-id", &node_id])
            .env_clear()
            .env("CICADA_STORE", &db.path)
            .env("RUST_LOG", "info")
            .stdout(writer.try_clone().unwrap())
            .stderr(Stdio::from(stderr.reopen().unwrap()))
            .spawn()
            .expect("the binary starts");
        let get = |path: &str| -> Option<String> {
            let mut socket = std::net::TcpStream::connect(&address).ok()?;
            socket.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
            write!(socket, "GET {path} HTTP/1.1\r\nHost: node\r\nConnection: close\r\n\r\n").ok()?;
            let mut answer = String::new();
            std::io::Read::read_to_string(&mut socket, &mut answer).ok()?;
            Some(answer)
        };
        loop {
            if get("/").is_some_and(|answer| answer.contains(&node_id))
                && get("/ready").is_some_and(|answer| answer.starts_with("HTTP/1.1 200"))
            {
                break 'node child;
            }
            if let Some(status) = child.try_wait().unwrap() {
                let taken = log().contains(&format!("cannot listen on {address}"));
                assert!(taken, "the binary ended before it was ready: {status}: {}", log());
                continue 'node;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "GET /ready did not answer 200: {}", log());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let killed = Command::new("kill").args(["-TERM", &child.id().to_string()]).status().unwrap();
    assert!(killed.success());
    let stopped = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if stopped.elapsed() > Duration::from_secs(20) {
            child.kill().unwrap();
            panic!("the binary did not stop on SIGTERM: {}", log());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(0), "{}", log());
}

// ---- the executor: the sample without bootstrap ----

/// A `worker` of a sample definition, running in the background until [`Worker::stop`].
struct Worker {
    out: Out,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<Result<(), AppError>>,
}

impl Worker {
    /// `worker <flags>` of `definition` with `env`.
    fn spawn(definition: Definition, env: &Env, flags: &[&str]) -> Self {
        let line = worker_line(flags);
        let Sample { app } = definition(&line, env).expect("the sample's variables");
        let out = Out::default();
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(app.run_with(line, env.clone(), out.clone(), async move {
            let _ = stopped.await;
        }));
        Self { out, stop: Some(stop), task }
    }

    /// Stops the worker, as SIGTERM does; how it ended.
    async fn stop(mut self) -> Result<(), AppError> {
        let _ = self.stop.take().unwrap().send(());
        self.task.await.unwrap()
    }
}

fn worker_line(flags: &[&str]) -> Vec<OsString> {
    let mut line = vec!["cicada-sample-executor", "worker"];
    line.extend(flags);
    args(&line)
}

/// Runs `worker <flags>` of `definition` with `env` until it ends by itself; its error.
async fn worker_fails(definition: Definition, env: &Env, flags: &[&str]) -> AppError {
    let line = worker_line(flags);
    let Sample { app } = definition(&line, env).expect("the sample's variables");
    let run = app.run_with(line, env.clone(), Out::default(), std::future::pending());
    tokio::time::timeout(Duration::from_secs(20), run).await.expect("the worker ends").expect_err("a failure")
}

impl Node {
    /// The names of the registered types, sorted.
    async fn type_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.api.types().await.unwrap().into_iter().map(|t| t.name.to_string()).collect();
        names.sort();
        names
    }

    /// `GET <path>` with the bearer `token`.
    async fn get_as(&self, path: &str, token: &str) -> reqwest::Response {
        self.http.get(format!("{}{path}", self.base)).bearer_auth(token).send().await.unwrap()
    }

    /// Asserts that no singleton of the sample and no watch exists (with the bearer `token`, if any).
    async fn assert_no_bootstrap(&self, token: Option<&str>) {
        let api = &self.api;
        assert!(api.get(&DeviceRegistry).await.unwrap().is_none(), "no singleton");
        assert!(api.get(&DeadLetters::default()).await.unwrap().is_none(), "no dead letters");
        let watches = match token {
            Some(token) => self.get_as("/watches", token).await,
            None => self.get("/watches").await,
        };
        let watches: serde_json::Value = watches.json().await.unwrap();
        assert_eq!(watches["items"], serde_json::json!([]), "no watch");
    }

    /// Creates the counter `id`, sends it one step and waits until it ran; the node its entry names.
    async fn count_once(&self, id: &str) -> String {
        let api = &self.api;
        let counter = Counter { id: id.into() };
        api.create(&counter, &CounterState::default()).await.unwrap();
        api.send(&counter, CounterMsg::Step { seq: 1, hold_millis: 0 }).await.unwrap();
        eventually("the step ran", || async {
            api.state::<_, CounterState>(&counter).await.unwrap().is_some_and(|s| s.count == 1)
        })
        .await;
        api.state::<_, CounterState>(&counter).await.unwrap().unwrap().entries[0].node.clone()
    }
}

fn catalog_names() -> Vec<String> {
    let mut names: Vec<String> =
        Catalog::new("x", EffectLog::new()).types().iter().map(|t| t.type_name().to_owned()).collect();
    names.sort();
    names
}

/// sample-execution, Scenario: The executor keeps the App command surface: its `serve` has the catalog, the routes
/// and the API token of the sample, and creates no singleton and no watch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_executor_serves_the_catalog_and_routes_without_bootstrap() {
    let db = temp_db();
    let mut env = env(&db.path);
    env.insert("API_TOKEN".into(), "s3cret".into());
    let node = Node::start_as(Sample::executor, &env, &[]).await;
    assert_eq!(node.type_names().await, catalog_names(), "the same catalog as the sample");
    node.assert_no_bootstrap(Some("s3cret")).await;
    assert_eq!(node.get("/health").await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(node.get("/e2e/effects").await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(node.get_as("/e2e/effects", "s3cret").await.status(), StatusCode::OK);
    let info: serde_json::Value = node.get("/").await.json().await.unwrap();
    assert_eq!(info["node"], "test-node");
    assert_eq!(node.get("/ready").await.status(), StatusCode::OK);
    node.stop().await;
}

/// sample-execution, Scenario: The executor keeps the App command surface: a `worker` on the store registers the
/// catalog without bootstrap, and its records name the `--node-id` it runs as.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_executor_works_on_the_store_without_bootstrap() {
    let db = temp_db();
    let server = Node::start(&env(&db.path), &["--types", "none"]).await;
    let worker = Worker::spawn(Sample::executor, &env(&db.path), &["--node-id", "worker-1"]);
    eventually("the worker registered the catalog", || async { server.type_names().await == catalog_names() }).await;
    server.assert_no_bootstrap(None).await;
    assert_eq!(server.count_once("store").await, "worker-1");
    worker.stop().await.expect("exit code 0");
    server.stop().await;
}

/// The environment of an HTTP worker of the executor: an ambient store it must not open, a node id the flag overrides,
/// the server's `API_TOKEN` (not a client token) and no config file.
fn executor_env(ambient: &std::path::Path) -> Env {
    vars(&[
        ("CICADA_STORE", &ambient.display().to_string()),
        ("CICADA_NODE_ID", "worker-env"),
        ("CICADA_POLL_INTERVAL", "50ms"),
        ("CICADA_CONFIG", "/nonexistent/cicada/config.toml"),
        ("API_TOKEN", "s3cret"),
    ])
}

/// sample-execution, Scenario: HTTP execution without a database. Scenario: Bootstrap belongs to a host or caller.
/// Scenario: Remote worker identity is distinct from the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_executor_runs_the_sample_over_http_without_a_database_or_bootstrap() {
    let db = temp_db();
    let mut server_env = env(&db.path);
    server_env.insert("API_TOKEN".into(), "s3cret".into());
    let server = Node::start(&server_env, &["--types", "none"]).await;
    let dir = tempfile::tempdir().unwrap();
    let ambient = dir.path().join("never.db");
    let mut env = executor_env(&ambient);
    env.insert("CICADA_TOKEN".into(), "s3cret".into());
    let flags = ["--server", &server.base, "--types", "e2e.counter,e2e.recorder", "--node-id", "worker-flag"];
    let worker = Worker::spawn(Sample::executor, &env, &flags);
    eventually("the worker registered its types", || async { server.type_names().await.len() == 2 }).await;
    assert_eq!(server.type_names().await, ["e2e.counter", "e2e.recorder"], "only the selected types");
    server.assert_no_bootstrap(Some("s3cret")).await;

    assert_eq!(server.count_once("http").await, "worker-flag", "the worker's id, not the environment's");
    let api = &server.api;
    let recorder = Recorder { id: "http".into() };
    api.create(&recorder, &RecorderState::default()).await.unwrap();
    api.send(&recorder, RecorderMsg::Record { label: "remote".into(), sleep_millis: 0 }).await.unwrap();
    eventually("recorded", || async {
        api.state::<_, RecorderState>(&recorder).await.unwrap().is_some_and(|s| s.records.len() == 1)
    })
    .await;
    assert_eq!(api.state::<_, RecorderState>(&recorder).await.unwrap().unwrap().records[0].node, "worker-flag");
    let info: serde_json::Value = server.get("/").await.json().await.unwrap();
    assert_eq!(info["node"], "test-node", "the server keeps its own id");
    let effects = server.get_as("/e2e/effects", "s3cret").await.text().await.unwrap();
    assert_eq!(effects, "[]", "the effect happened in the worker, whose log has no route");

    assert!(!worker.out.text().contains("Listening on"), "the worker serves nothing: {}", worker.out.text());
    worker.stop().await.expect("exit code 0");
    assert!(!ambient.exists(), "the ambient store was not opened");
    server.stop().await;
}

/// The counters whose key starts with `started-`, on `node`.
async fn started_counters(node: &Node) -> Vec<String> {
    let page = node.api.list_actors("e2e.counter/started-", None, None).await.unwrap();
    page.items.iter().map(ToString::to_string).collect()
}

/// The log of this test binary, captured once for every test: the start hook ends with "Sample node <id>: hosting …",
/// the sign that a worker's hook finished. A test waits for lines with an id of its own.
fn captured_log() -> &'static Out {
    static LOG: OnceLock<Out> = OnceLock::new();
    LOG.get_or_init(|| {
        let out = Out::default();
        let writer = out.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
        tracing::subscriber::set_global_default(subscriber).expect("no other subscriber in this test binary");
        out
    })
}

/// How many times the start hook of the node or worker `id` has finished, by its log line.
fn hooks_finished(id: &str) -> usize {
    let line = format!("Sample node {id}: hosting");
    captured_log().text().lines().filter(|l| l.contains(&line)).count()
}

/// sample-execution, Scenario: The original sample as a worker over HTTP (its start hook creates the counter of its
/// worker id and sends it one step; a restart with the same id sends a duplicate).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sample_as_a_worker_over_http_runs_its_start_hook_and_a_restart_sends_a_duplicate() {
    let db = temp_db();
    let server = Node::start(&env(&db.path), &["--types", "none"]).await;
    let dir = tempfile::tempdir().unwrap();
    let ambient = dir.path().join("never.db");
    let flags = ["--server", &server.base, "--types", "e2e.counter,cicada.dead-letters", "--node-id", "boot-worker"];
    let counter = Counter { id: "started-boot-worker".into() };
    captured_log();
    for run in 1..=2 {
        let worker = Worker::spawn(Sample::new, &executor_env(&ambient), &flags);
        // The sign that this run's own hook finished: its log line, after the create, the send and the watch.
        eventually("this run's start hook finished", || async { hooks_finished("boot-worker") == run }).await;
        eventually("the step of the start hook ran", || async {
            server.api.state::<_, CounterState>(&counter).await.unwrap().is_some_and(|s| s.count >= 1)
        })
        .await;
        let id = MessageId::new("started-boot-worker").unwrap();
        assert_eq!(server.api.status(&id).await.unwrap().unwrap().status, MessageState::Done, "run {run}");
        assert!(server.api.get(&DeadLetters::default()).await.unwrap().is_some(), "run {run}: the dead letters");
        assert_eq!(server.watches().await, [("*".to_owned(), "cicada.dead-letters/_".to_owned())], "run {run}");
        worker.stop().await.expect("exit code 0");
    }
    let state = server.api.state::<_, CounterState>(&counter).await.unwrap().unwrap();
    assert_eq!((state.count, state.entries.len()), (1, 1), "the restart's send was a duplicate: {state:?}");
    let address = counter.address().unwrap();
    let mailbox = server.api.mailbox(&address, None, None).await.unwrap().unwrap();
    assert!(mailbox.items.is_empty(), "no second step waits either: {:?}", mailbox.items);
    assert_eq!(state.entries[0].node, "boot-worker");
    assert!(!ambient.exists(), "the ambient store was not opened");
    server.stop().await;
}

/// sample-execution, Scenario: No start counter on the store.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_the_store_the_start_hook_creates_no_start_counter() {
    captured_log();
    let db = temp_db();
    let server = Node::start(&env(&db.path), &[]).await;
    let worker = Worker::spawn(Sample::new, &env(&db.path), &["--node-id", "store-worker"]);
    eventually("the store worker's start hook finished", || async { hooks_finished("store-worker") == 1 }).await;
    assert!(server.api.get(&DeadLetters::default()).await.unwrap().is_some(), "the hooks ran");
    assert_eq!(started_counters(&server).await, Vec::<String>::new());
    worker.stop().await.expect("exit code 0");
    server.stop().await;
}

// ---- the heartbeat watch: hosted, but started only by a caller ----

impl Node {
    /// Creates the counter `key` as the alarm target and the heartbeat watch `key` with a one-hour silence, checks
    /// that it waits with no timer, sends it `Beat` and checks that it is alive with the armed `Expire` pending. It
    /// does not wait for the deadline.
    async fn beat_once(&self, key: &str) {
        let api = &self.api;
        let target = Counter { id: key.into() };
        api.create(&target, &CounterState::default()).await.unwrap();
        let watch = HeartbeatWatch::named(key);
        let alarm = CounterMsg::Step { seq: 1, hold_millis: 0 };
        let settings = HeartbeatWatchState::new(Duration::from_secs(3600), &target, alarm).unwrap();
        api.create(&watch, &settings).await.unwrap();
        let state = || async { api.state::<_, HeartbeatWatchState>(&watch).await.unwrap().unwrap() };
        let waiting = state().await;
        assert_eq!((waiting.status, waiting.last_beat_at, waiting.armed), (HeartbeatStatus::Waiting, None, None));
        let address = watch.address().unwrap();
        let pending = || async { api.mailbox(&address, None, None).await.unwrap().unwrap().items };
        assert!(pending().await.is_empty(), "no timer before the first Beat");

        api.send(&watch, HeartbeatWatchMsg::Beat).await.unwrap();
        eventually("the Beat ran", || async { state().await.status == HeartbeatStatus::Alive }).await;
        let alive = state().await;
        assert!(alive.last_beat_at.is_some(), "{alive:?}");
        let armed = alive.armed.expect("an armed timer");
        let pending = pending().await;
        assert_eq!(pending.len(), 1, "{pending:?}");
        assert_eq!((&pending[0].message.id, pending[0].message.message_type.as_str()), (&armed, "Expire"));
        assert_eq!(pending[0].state, MessageState::Pending);
        assert_eq!(api.state::<_, CounterState>(&target).await.unwrap().unwrap().count, 0, "no alarm yet");
    }
}

/// sample-execution, Scenario: Both execution definitions select the same type. Scenario: Hosting alone does not
/// start a watch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_definitions_host_the_heartbeat_watch_by_all_and_by_name_not_by_none_and_start_no_watch() {
    let name = HeartbeatWatch::TYPE;
    let prefix = format!("{name}/");
    for (definition, bootstrap) in [(Sample::new as Definition, true), (Sample::executor as Definition, false)] {
        for (flags, hosted) in [(vec![], true), (vec!["--types", name], true), (vec!["--types", "none"], false)] {
            let db = temp_db();
            let node = Node::start_as(definition, &env(&db.path), &flags).await;
            let names = node.type_names().await;
            assert_eq!(names.iter().any(|n| n == name), hosted, "{flags:?}: {names:?}");
            if flags.len() == 2 && hosted {
                assert_eq!(names, [name], "only the selected type");
            }
            let api = &node.api;
            assert!(api.list_actors(&prefix, None, None).await.unwrap().items.is_empty(), "no watch at start");
            assert!(api.list_pending(&prefix, None, None).await.unwrap().items.is_empty(), "no Beat or timer");
            if bootstrap && flags.is_empty() {
                assert!(api.get(&DeadLetters::default()).await.unwrap().is_some(), "the sample's bootstrap stays");
            } else if !bootstrap {
                node.assert_no_bootstrap(None).await;
            }
            node.stop().await;
        }
    }
}

/// sample-execution, Scenario: A caller explicitly starts a round, on the original sample's direct-store hosting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_caller_starts_a_heartbeat_round_on_the_sample() {
    let db = temp_db();
    with_node(env(&db.path), &[], async |node| node.beat_once("direct").await).await;
}

/// sample-execution, Scenario: A caller explicitly starts a round, through an HTTP worker of the executor behind a
/// send-only server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_caller_starts_a_heartbeat_round_through_the_executor_over_http() {
    let db = temp_db();
    let mut server_env = env(&db.path);
    server_env.insert("API_TOKEN".into(), "s3cret".into());
    let server = Node::start(&server_env, &["--types", "none"]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut env = executor_env(&dir.path().join("never.db"));
    env.insert("CICADA_TOKEN".into(), "s3cret".into());
    let types = format!("e2e.counter,{}", HeartbeatWatch::TYPE);
    let worker = Worker::spawn(Sample::executor, &env, &["--server", &server.base, "--types", &types]);
    eventually("the worker registered its types", || async { server.type_names().await.len() == 2 }).await;
    server.beat_once("http").await;
    worker.stop().await.expect("exit code 0");
    server.stop().await;
}

/// sample-execution, Scenario: Existing command and error policy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_executor_keeps_the_token_target_and_type_rules() {
    let db = temp_db();
    let mut server_env = env(&db.path);
    server_env.insert("API_TOKEN".into(), "s3cret".into());
    let server = Node::start(&server_env, &["--types", "none"]).await;
    let dir = tempfile::tempdir().unwrap();
    let ambient = dir.path().join("never.db");
    let base = server.base.as_str();
    let store = db.path.to_str().unwrap();
    let with_token = |token: &str| {
        let mut env = executor_env(&ambient);
        env.insert("CICADA_TOKEN".into(), token.into());
        env
    };
    for (env, flags, code, says) in [
        (executor_env(&ambient), vec!["--server", base], 1, "401"),
        (with_token("wrong"), vec!["--server", base], 1, "401"),
        (with_token("s3cret"), vec!["--server", base, "--store", store], 2, "not both"),
        (with_token("s3cret"), vec!["--server", base, "--types", "nope"], 2, "does not host nope"),
    ] {
        let error = worker_fails(Sample::executor, &env, &flags).await;
        assert_eq!(error.exit_code(), code, "{flags:?}: {error}");
        assert!(error.to_string().contains(says), "{flags:?}: {error}");
        assert!(!error.to_string().contains("wrong"), "the token is not printed: {error}");
    }
    assert!(server.type_names().await.is_empty(), "nothing registered");
    assert!(!ambient.exists(), "the ambient store was not opened");
    server.stop().await;
}

/// sample-execution, Scenario: The executor keeps the App command surface: the binary has the help and the version
/// of `cicada-app` under its own name, and `cargo run` without `--bin` still runs the sample node.
#[test]
fn the_executor_binary_has_the_app_help_and_version_and_the_node_stays_the_default() {
    use std::process::Command;

    let run = |flag: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_cicada-sample-executor"))
            .arg(flag)
            .env_clear()
            .output()
            .expect("the binary runs");
        assert!(output.status.success(), "{flag}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(run("--version").trim(), format!("cicada-sample-executor {}", env!("CARGO_PKG_VERSION")));
    let help = run("--help");
    assert!(help.contains("Usage: cicada-sample-executor"), "{help}");
    assert!(help.contains("serve") && help.contains("worker") && help.contains("get"), "{help}");
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    assert!(manifest.lines().any(|l| l.trim() == r#"default-run = "cicada-sample-service""#), "{manifest}");
}

/// The node on PostgreSQL (`CICADA_STORE`), in a schema of its own. Skipped without `CICADA_PG_URL`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_node_runs_on_postgres() {
    let Ok(url) = std::env::var("CICADA_PG_URL") else {
        eprintln!("CICADA_PG_URL is not set; skipping");
        return;
    };
    let schema = format!("sample_{}", uuid_like());
    let mut env = env(std::path::Path::new("unused.db"));
    env.insert("CICADA_STORE".into(), url);
    env.insert("CICADA_STORE_SCHEMA".into(), schema);
    env.insert("CICADA_CONCURRENCY".into(), "4".into());
    with_node(env, &[], async |node| {
        let api = &node.api;
        assert!(api.health().await.unwrap());
        assert!(api.get(&DeviceRegistry).await.unwrap().is_some());
        let counter = Counter { id: "pg".into() };
        api.create(&counter, &CounterState::default()).await.unwrap();
        for seq in 1..=5 {
            api.send(&counter, CounterMsg::Step { seq, hold_millis: 0 }).await.unwrap();
        }
        eventually("counter done", || async {
            api.state::<_, CounterState>(&counter).await.unwrap().is_some_and(|s| s.count == 5)
        })
        .await;
    })
    .await;
}

/// 12 hex digits from the clock, for a fresh schema name.
fn uuid_like() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    format!("{:012x}", nanos & 0xffff_ffff_ffff)
}
