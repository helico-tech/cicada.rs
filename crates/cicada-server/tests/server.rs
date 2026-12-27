//! The binary `cicada-server` as a user starts it: each test runs it in an empty folder of its own, with only the
//! variables it names, on a free port that it reads from the output, and stops it with SIGTERM.
#![cfg(unix)]

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use cicada::ActorAddress;
use cicada::api::containers::{ContainerJobStatus, ContainerLogSource};
use cicada_client::{ActorClient, ContainersQuery};
use cicada_conformance::app::{Probe, ProbeMsg, ProbeRef, ProbeState, start};
use cicada_containers::{CopyFile, FolderOutputStore, LogLine, LogPage, LogStream, OutputStore};
use serde_json::{Value, json};

#[path = "../../cicada-core/src/tests/postgres/connect.rs"]
#[allow(dead_code)] // the retry of a store
mod pg;

const PATIENCE: Duration = Duration::from_secs(30);

/// `program` in `folder` with only `env`, no config file and, unless `env` says otherwise, no Docker.
fn command(program: &str, folder: &Path, env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(folder)
        .env_clear()
        .env("CICADA_CONFIG", folder.join("no-config.toml"))
        .env("DOCKER_HOST", "unix:///nonexistent/docker.sock")
        .envs(env.iter().copied());
    command
}

/// What `cicada-server <args>` printed, on both outputs, and its exit code.
fn run(folder: &Path, env: &[(&str, &str)], args: &[&str]) -> (String, i32) {
    let output = command(env!("CARGO_BIN_EXE_cicada-server"), folder, env).args(args).output().unwrap();
    let text = [output.stdout, output.stderr].map(|bytes| String::from_utf8(bytes).unwrap()).concat();
    (text, output.status.code().unwrap())
}

/// A process that is killed when a test fails before it stopped it.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Process {
    /// Stops it with SIGTERM; its exit code. It blocks its thread, so a test that serves the process something, such as
    /// a fake Docker, needs `flavor = "multi_thread"`: a stop waits for the requests that are open.
    fn stop(mut self) -> i32 {
        let killed = Command::new("kill").args(["-TERM", &self.0.id().to_string()]).status().unwrap();
        assert!(killed.success());
        let stopped = Instant::now();
        while stopped.elapsed() < PATIENCE {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status.code().expect("an exit code");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the process did not stop on SIGTERM");
    }
}

/// Starts `cicada-server <args>` and waits for a line of its output with the text `mark`: the process, what it prints,
/// and the rest of that line.
fn start_until(
    folder: &Path,
    env: &[(&str, &str)],
    args: &[&str],
    mark: &str,
) -> (Process, Arc<Mutex<String>>, String) {
    let mut command = command(env!("CARGO_BIN_EXE_cicada-server"), folder, env);
    let mut process = Process(command.args(args).stdout(Stdio::piped()).spawn().unwrap());
    let lines = BufReader::new(process.0.stdout.take().unwrap()).lines();
    let output = Arc::new(Mutex::new(String::new()));
    let (found, rest) = std::sync::mpsc::channel();
    let (written, wanted) = (output.clone(), mark.to_owned());
    std::thread::spawn(move || {
        for line in lines.map_while(Result::ok) {
            if let Some((_, rest)) = line.split_once(&wanted) {
                let _ = found.send(rest.to_owned());
            }
            written.lock().unwrap().push_str(&(line + "\n"));
        }
    });
    match rest.recv_timeout(PATIENCE) {
        Ok(rest) => (process, output, rest),
        Err(e) => panic!("no line with {mark:?}: {e}\n{}", output.lock().unwrap()),
    }
}

/// A node of the binary.
struct Node {
    process: Process,
    base: String,
    output: Arc<Mutex<String>>,
}

impl Node {
    /// Starts `cicada-server <args> --listen 127.0.0.1:0` and reads its address from the line `Listening on <url>`.
    fn start(folder: &Path, env: &[(&str, &str)], args: &[&str]) -> Self {
        let args = [args, &["--listen", "127.0.0.1:0"]].concat();
        let (process, output, base) = start_until(folder, env, &args, "Listening on ");
        Self { process, base, output }
    }

    fn client(&self) -> ActorClient {
        ActorClient::new(&self.base)
    }

    fn output(&self) -> String {
        self.output.lock().unwrap().clone()
    }

    /// The status of `method path` with `token` and the JSON `body`, and the answer's JSON, null when it has none.
    async fn ask(&self, method: Method, path: &str, token: Option<&str>, body: Value) -> (StatusCode, Value) {
        let mut request = reqwest::Client::new().request(method, format!("{}{path}", self.base));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if !body.is_null() {
            request = request.json(&body);
        }
        let answer = request.send().await.unwrap();
        let status = answer.status();
        (status, answer.json().await.unwrap_or_default())
    }

    async fn get(&self, path: &str) -> Value {
        let (status, answer) = self.ask(Method::GET, path, None, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{path}: {answer}");
        answer
    }
}

/// Asks `check` until it gives a value.
async fn eventually<T>(what: &str, node: &Node, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = check().await {
            return value;
        }
        assert!(started.elapsed() < PATIENCE, "not in time: {what}\n{}", node.output());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The process of the test below: this test binary, started again, hosts the conformance app as a worker of
/// `CICADA_SERVER`. Cargo gives a test no path to a binary of another crate.
#[test]
#[ignore = "the worker process that a_worker_of_another_process_registers_its_type_and_runs_its_actors starts"]
fn worker_process() {
    if std::env::var_os("CICADA_SERVER").is_some() {
        let app = cicada_app::App::new().host(Probe::default()).on_start(start);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let args = ["worker", "worker"].map(Into::into).to_vec();
        runtime
            .block_on(app.run_with(args, std::env::vars().collect(), std::io::sink(), std::future::pending()))
            .unwrap();
    }
}

#[tokio::test]
async fn a_worker_of_another_process_registers_its_type_and_runs_its_actors() {
    let folder = tempfile::tempdir().unwrap();
    let node = Node::start(folder.path(), &[], &["dev"]);
    let program = std::env::current_exe().unwrap();
    let mut worker = command(program.to_str().unwrap(), folder.path(), &[("CICADA_SERVER", &node.base)]);
    let worker =
        Process(worker.args(["--ignored", "--exact", "worker_process"]).stdout(Stdio::null()).spawn().unwrap());
    let client = node.client();
    let state = |key: &str| {
        let actor = ProbeRef(key.to_owned());
        let client = client.clone();
        async move { client.state::<_, ProbeState>(&actor).await.unwrap() }
    };
    eventually("the worker's own start-up step ran", &node, async || state("a").await.filter(|s| s.pings == 1)).await;
    let probe = ProbeRef("b".into());
    client.create(&probe, &ProbeState::default()).await.unwrap();
    client.send(&probe, ProbeMsg::Ping {}).await.unwrap();
    eventually("the message from outside ran", &node, async || state("b").await.filter(|s| s.pings == 1)).await;
    drop(worker);
    assert_eq!(node.process.stop(), 0);
}

/// What a test kit relies on: the first folder holds the whole store, `/ready` answers, and a stop is clean.
#[tokio::test]
async fn dev_leaves_only_its_store_in_the_folder_it_runs_in() {
    let folder = tempfile::tempdir().unwrap();
    // Neither a store nor a token of a deployment reaches `dev`.
    let deployed = [("CICADA_STORE", "deployed.db"), ("CICADA_OPERATOR_TOKEN", "too short")];
    let node = Node::start(folder.path(), &deployed, &["dev"]);
    assert_eq!(reqwest::get(format!("{}/ready", node.base)).await.unwrap().status(), StatusCode::OK);
    assert_eq!(node.process.stop(), 0);
    let names = |path: &Path| -> BTreeSet<String> {
        let entries = std::fs::read_dir(path).unwrap();
        entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect()
    };
    assert_eq!(names(folder.path()), [".cicada".to_owned()].into());
    let store = names(&folder.path().join(".cicada"));
    assert!(store.iter().all(|name| name == ".gitignore" || name.starts_with("dev.db")), "{store:?}");
}

/// With `CICADA_PG_URL`: a user who sets nothing gets no warning about the pool, which has room for the two lists of the
/// server too, with any concurrency. A pool that is set stays as it is, and warns when it is too small.
#[tokio::test]
async fn on_postgresql_only_a_pool_that_was_set_too_small_warns() {
    let Ok(url) = std::env::var("CICADA_PG_URL") else {
        eprintln!("CICADA_PG_URL is not set; skipping");
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let nanos = SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let schema = format!("server_pool_{:012x}", nanos & 0xffff_ffff_ffff);
    let store = [("CICADA_STORE", url.as_str()), ("CICADA_STORE_SCHEMA", &schema), ("CICADA_NO_AUTH", "true")];
    for (set, expected) in [
        // Empty, as `images/server/compose.yml` passes a variable that nobody set.
        (("CICADA_STORE_POOL_SIZE", ""), None),
        (("CICADA_CONCURRENCY", "40"), None),
        (
            ("CICADA_STORE_POOL_SIZE", "21"),
            Some("21 connections, fewer than the 22 this node needs (concurrency 16 + 4 + 2 projections)"),
        ),
    ] {
        let node = Node::start(folder.path(), &[&store[..], &[set]].concat(), &["serve"]);
        let output = node.output();
        assert_eq!(node.process.stop(), 0);
        match expected {
            None => assert!(!output.contains("The PostgreSQL pool has"), "{set:?}: {output}"),
            Some(warning) => assert!(output.contains(warning), "{set:?}: {output}"),
        }
    }
    let mut probe = pg::connect(&url).await.unwrap();
    let drop = format!("DROP SCHEMA \"{schema}\" CASCADE");
    sqlx::raw_sql(sqlx::AssertSqlSafe(drop)).execute(&mut probe).await.unwrap();
}

#[tokio::test]
async fn the_runs_of_a_flow_that_a_worker_registers_are_in_the_list() {
    let folder = tempfile::tempdir().unwrap();
    let node = Node::start(folder.path(), &[], &["dev"]);
    let get_runs = ["get", "runs", "--server", &node.base, "-o", "json"];
    let (text, code) = run(folder.path(), &[], &get_runs);
    assert!(code == 0 && !text.contains("flows."), "no run yet: {text}");

    // As a worker in another language does: its type by contract, and a run of it.
    let state = json!({"type": "object", "properties": {"input": {}, "journal": {"type": "array"}}});
    let contract = json!({"version": 1, "state": state, "messages": {"Continue": {"type": "object"}}});
    let (status, answer) = node.ask(Method::PUT, "/types/flows.onboarding", None, contract).await;
    assert!(status.is_success(), "{status}: {answer}");
    let run_of = json!({"state": {"input": null, "status": "running"}});
    let (status, answer) = node.ask(Method::PUT, "/actors/flows.onboarding/user-42", None, run_of).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let rows = eventually("the row of the run", &node, async || {
        let (text, _) = run(folder.path(), &[], &get_runs);
        text.contains("user-42").then_some(text)
    })
    .await;
    assert!(rows.contains(r#""status": "running""#), "{rows}");
    assert_eq!(node.process.stop(), 0);
}

/// The types that only a server with a catalog hosts.
const AGENT_TYPES: [&str; 3] = ["cicada.agent-container", "cicada.agent-run", "cicada.agent-run.door"];

/// Writes a catalog of agent runs to `folder`; the variables that name it, and a folder for the outputs.
fn catalog(folder: &Path) -> [(&'static str, &'static str); 2] {
    let limits = r#"
        [limits]
        default = { time = "PT5M", cpuMillis = 1000, memoryBytes = 1073741824, outputBytes = 104857600 }
        max = { time = "PT1H", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 1073741824 }
    "#;
    std::fs::write(folder.join("agents.toml"), limits).unwrap();
    [("CICADA_AGENTS", "agents.toml"), ("CICADA_OUTPUTS", "kept")]
}

/// The names of the types that `node` knows, in order.
async fn types_of(node: &Node) -> Vec<String> {
    let types = node.get("/types").await;
    let names = types["items"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned());
    let mut names: Vec<String> = names.collect();
    names.sort_unstable();
    names
}

#[tokio::test]
async fn only_a_server_with_a_catalog_hosts_agent_runs() {
    let folder = tempfile::tempdir().unwrap();
    let with = Node::start(folder.path(), &catalog(folder.path()), &["dev"]);
    let mut types = types_of(&with).await;
    let info = "Agent runs may use what is in the catalog agents.toml";
    assert!(with.output().contains(info), "{}", with.output());
    assert_eq!(with.process.stop(), 0);
    let folder = tempfile::tempdir().unwrap();
    let without = Node::start(folder.path(), &[], &["dev"]);
    types.retain(|name| !AGENT_TYPES.contains(&&**name));
    assert_eq!(types_of(&without).await, types);
    assert_eq!(types.len(), 13);
    assert!(!without.output().contains("Agent runs"), "{}", without.output());
    assert_eq!(without.process.stop(), 0);
}

/// A secret can come after the start, so one that is missing or empty is a warning with its name and no more.
#[tokio::test]
async fn a_secret_that_cannot_be_read_is_a_warning() {
    let folder = tempfile::tempdir().unwrap();
    let env = [&catalog(folder.path())[..], &[("CICADA_AGENTS_SECRETS", "secrets")]].concat();
    let mut tools = std::fs::read_to_string(folder.path().join("agents.toml")).unwrap();
    std::fs::create_dir(folder.path().join("secrets")).unwrap();
    for (name, key) in [("blank", Some(" \n")), ("there", Some("s3cret")), ("missing", None)] {
        tools += &format!(
            "\n[mcp.{name}]\nurl = \"https://mcp.example.com/\"\nsecret = \"{name}-key\"\n\
             [mcp.{name}.tools]\nget_issue = {{ marks = [] }}\n"
        );
        if let Some(key) = key {
            std::fs::write(folder.path().join(format!("secrets/{name}-key")), key).unwrap();
        }
    }
    std::fs::write(folder.path().join("agents.toml"), tools).unwrap();
    let node = Node::start(folder.path(), &env, &["dev"]);
    let warnings = eventually("the warnings", &node, async || {
        let output = node.output();
        let all: Vec<String> = output.lines().filter(|l| l.contains("The secret ")).map(str::to_owned).collect();
        (all.len() >= 2).then_some(all)
    });
    let warnings = warnings.await;
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[0].contains("WARN") && warnings[0].contains("blank-key") && warnings[0].contains("is empty"));
    assert!(warnings[1].contains("missing-key") && warnings[1].contains("no such file"), "{warnings:?}");
    assert!(!node.output().contains("s3cret"));
    assert_eq!(node.process.stop(), 0);
}

#[tokio::test]
async fn the_guide_lists_the_types_that_the_binary_registers() {
    let folder = tempfile::tempdir().unwrap();
    let node = Node::start(folder.path(), &catalog(folder.path()), &["dev"]);
    let registered = types_of(&node).await;
    let guide = include_str!("../../../docs/guide/server.md");
    let mut listed: Vec<&str> = guide
        .lines()
        .filter_map(|line| line.strip_prefix("| [`cicada.")?.split_once('`'))
        .map(|(name, _)| name)
        .collect();
    listed.sort_unstable();
    let mut short: Vec<&str> = registered.iter().map(|name| name.strip_prefix("cicada.").unwrap()).collect();
    short.sort_unstable();
    assert_eq!(listed, short, "the table of docs/guide/server.md");
    assert_eq!(node.process.stop(), 0);
}

/// The guide says of each type what a token gets that only calls it. A new type goes into its table, or here when it
/// sends to no actor that its caller names.
#[tokio::test]
async fn the_guide_places_every_hosted_type_for_a_limited_token() {
    const SENDS_NOWHERE: [&str; 0] = [];
    let folder = tempfile::tempdir().unwrap();
    let node = Node::start(folder.path(), &catalog(folder.path()), &["dev"]);
    let hosted = types_of(&node).await;
    let guide = include_str!("../../../docs/guide/app.md");
    let (_, section) = guide.split_once("\n##### What a limit is not\n").unwrap();
    let section = section.split("\n#").next().unwrap();
    let rows = section.lines().filter_map(|line| line.strip_prefix("| `")?.split(" | ").next());
    let listed = rows.flat_map(|cell| cell.split(", ")).map(|name| name.trim_matches('`'));
    let mut placed: Vec<&str> = listed.chain(SENDS_NOWHERE).collect();
    placed.sort_unstable();
    assert_eq!(placed, hosted, "the table of `What a limit is not` in docs/guide/app.md, and SENDS_NOWHERE");
    assert_eq!(node.process.stop(), 0);
}

#[tokio::test]
async fn serve_checks_the_token_of_each_scope() {
    let folder = tempfile::tempdir().unwrap();
    let (operator, worker, read) = ("operator-".repeat(4), "worker-".repeat(5), "read-".repeat(7));
    let old = "old-worker-".repeat(3);
    let (named, both) = (format!("arjan:{operator}"), format!("vm1:{worker},vm1:{old}"));
    let env = [
        ("CICADA_STORE", "a.db"),
        ("CICADA_OPERATOR_TOKEN", named.as_str()),
        ("CICADA_WORKER_TOKEN", &both),
        ("CICADA_READ_TOKEN", &read),
    ];
    let node = Node::start(folder.path(), &env, &["serve"]);
    for (path, token, expected) in [
        ("/actors", None, StatusCode::UNAUTHORIZED),
        ("/actors", Some(operator.as_str()), StatusCode::OK),
        ("/actors", Some(&worker), StatusCode::FORBIDDEN),
        ("/actors", Some(&read), StatusCode::OK),
        ("/types", Some(&worker), StatusCode::OK),
        // The token before, until every client has the new one.
        ("/types", Some(&old), StatusCode::OK),
        // The routes of flow runs are there, for a worker token too: without them it would be a 403.
        ("/flows/flows.onboarding/a", Some(&worker), StatusCode::NOT_FOUND),
        ("/flows/flows.onboarding/a", None, StatusCode::UNAUTHORIZED),
    ] {
        assert_eq!(node.ask(Method::GET, path, token, Value::Null).await.0, expected, "{path}");
    }
    let purge = "/actors/cicada.topic/news/mailbox/purge";
    for (token, expected) in [(&read, StatusCode::FORBIDDEN), (&operator, StatusCode::NOT_FOUND)] {
        assert_eq!(node.ask(Method::POST, purge, Some(token), Value::Null).await.0, expected);
    }
    let logged = format!("cicada::audit: token=arjan method=POST path={purge} status=404");
    assert!(node.output().contains(&logged), "{}", node.output());
    assert!(node.output().contains("CICADA_CONTAINER_IMAGES names the ones that may"), "{}", node.output());
    assert_eq!(node.process.stop(), 0);
}

#[test]
fn serve_without_a_usable_token_says_which_variable_to_set() {
    let folder = tempfile::tempdir().unwrap();
    let serve = ["serve", "--store", "a.db"];
    let (text, code) = run(folder.path(), &[], &serve);
    assert!(code == 2 && text.contains("set CICADA_OPERATOR_TOKEN") && text.contains("--no-auth"), "{code}: {text}");
    assert!(!text.contains("App::"), "no Rust in the message: {text}");

    let long = "t".repeat(32);
    let both = [("CICADA_OPERATOR_TOKEN", long.as_str()), ("CICADA_NO_AUTH", "true")];
    let (text, code) = run(folder.path(), &both, &serve);
    assert!(code == 2 && text.contains("CICADA_NO_AUTH=true conflicts") && !text.contains("App::"), "{code}: {text}");

    let (text, code) = run(folder.path(), &[("CICADA_WORKER_TOKEN", "hunter2")], &serve);
    assert!(code == 1 && text.contains("CICADA_WORKER_TOKEN: ") && !text.contains("hunter2"), "{code}: {text}");
    assert!(!folder.path().join("a.db").exists(), "the store was not opened");
}

/// The bodies of the containers that were asked for, by the name in the query.
type Asked = Arc<Mutex<Vec<(String, Value)>>>;

/// A Docker daemon that has every image and refuses to create a container, after it kept what was asked for.
async fn fake_docker(State(asked): State<Asked>, method: Method, uri: Uri, body: Bytes) -> Response {
    let path = uri.path();
    if path.ends_with("/_ping") {
        return ([("Api-Version", "1.47")], "OK").into_response();
    }
    if path.ends_with("/version") {
        return axum::Json(json!({"Version": "27.0.0", "ApiVersion": "1.47", "MinAPIVersion": "1.24"})).into_response();
    }
    if path.contains("/images/") {
        return axum::Json(json!({"Id": "sha256:0"})).into_response();
    }
    if method == Method::POST && path.ends_with("/containers/create") {
        asked.lock().unwrap().push((uri.query().unwrap().to_owned(), serde_json::from_slice(&body).unwrap()));
        return (StatusCode::BAD_REQUEST, axum::Json(json!({"message": "refused by the test"}))).into_response();
    }
    (StatusCode::NOT_FOUND, axum::Json(json!({"message": "not here"}))).into_response()
}

/// The list of container jobs, one job, and both over the client and the commands.
#[tokio::test(flavor = "multi_thread")]
async fn a_container_job_is_in_the_list_and_can_be_read_without_its_environment() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let docker = format!("tcp://{}", listener.local_addr().unwrap());
    let daemon = Router::new().fallback(fake_docker).with_state(Asked::default());
    tokio::spawn(async move { axum::serve(listener, daemon).await.unwrap() });
    let folder = tempfile::tempdir().unwrap();
    let node = Node::start(folder.path(), &[("DOCKER_HOST", &docker)], &["dev"]);
    let cli = |args: &[&str]| run(folder.path(), &[], &[args, &["--server", &node.base]].concat());

    let request = json!({"image": "alpine:3", "env": {"TOKEN": "s3cret-token"}});
    let job = json!({"state": {"request": request, "goal": "run"}, "labels": {"team": "web"}});
    let (status, answer) = node.ask(Method::PUT, "/actors/cicada.container/build-42", None, job).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let check = json!({"type": "Check", "payload": {}});
    let (status, _) = node.ask(Method::POST, "/actors/cicada.container/build-42/messages", None, check).await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let query = ContainersQuery::new().status(ContainerJobStatus::Failed).label("team", "web");
    let client = node.client();
    // The removal is a turn of its own after the end, so the last change of the job.
    let listed = eventually("the refused job, removed", &node, async || {
        client.list_containers(&query).await.unwrap().items.pop().filter(|job| job.removed)
    })
    .await;
    assert_eq!((listed.key.as_str(), listed.name.as_deref()), ("build-42", Some("cicada-build-42")));
    assert_eq!((listed.started_at, listed.ended_at.is_some()), (None, true));
    let view = client.get_container(&listed.address).await.unwrap().unwrap();
    assert_eq!((&view.summary, view.log.source), (&listed, ContainerLogSource::None));
    assert!(view.end.unwrap().reason.contains("refused by the test"));
    let absent = ActorAddress::parse("cicada.container/none").unwrap();
    assert_eq!(client.get_container(&absent).await.unwrap(), None);

    let (table, code) = cli(&["get", "containers", "--type", "cicada.container", "--status", "failed"]);
    assert!(code == 0 && table.contains("cicada.container/build-42") && table.contains("failed"), "{table}");
    let (none, code) = cli(&["get", "containers", "--status", "running", "--status", "timedOut"]);
    assert!(code == 0 && !none.contains("build-42"), "{none}");
    let (table, code) = cli(&["get", "container", "cicada.container/build-42", "-o", "wide"]);
    assert!(code == 0 && table.contains("cicada-build-42") && table.contains("refused by the test"), "{table}");
    let (yaml, code) = cli(&["get", "container", "cicada.container/build-42", "-o", "yaml"]);
    assert!(code == 0 && yaml.contains("kind: notStarted") && !yaml.contains("s3cret-token"), "{yaml}");
    let (text, code) = cli(&["get", "container", "cicada.container/none"]);
    assert!(code == 1 && text.contains("container job cicada.container/none not found"), "{code}: {text}");
    let (text, code) = cli(&["get", "container", "cicada.topic/none"]);
    assert!(code == 1 && text.contains("The type cicada.topic is no container job"), "{code}: {text}");
    assert_eq!(node.process.stop(), 0);
}

/// The reason why this server runs every image by default: whoever may send a message gets a plain container, and
/// nothing of the machine with it.
///
/// If the list below no longer holds, a member was added to `cicada_containers::Run`. Every holder of a token of this
/// server can set it. If it gives more than a plain container (a mount, a network, a privilege), the server must not
/// take it by default: change that, or the default of `CICADA_CONTAINER_IMAGES`, and `docs/guide/server.md`, before
/// you change this list.
///
/// `outputs` is a path in the container itself, whose files the server copies out with a limit, and follows no link.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_cannot_ask_for_more_than_a_plain_container() {
    let asked = Asked::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let docker = format!("tcp://{}", listener.local_addr().unwrap());
    let daemon = Router::new().fallback(fake_docker).with_state(asked.clone());
    tokio::spawn(async move { axum::serve(listener, daemon).await.unwrap() });
    let folder = tempfile::tempdir().unwrap();
    let node = Node::start(folder.path(), &[("DOCKER_HOST", &docker)], &["dev"]);

    let contract = node.get("/types/cicada.container").await;
    let state = &contract["state"];
    let members: Vec<&str> = state["$defs"]["Run"]["properties"]
        .as_object()
        .unwrap_or_else(|| panic!("{contract}"))
        .keys()
        .map(|k| &**k)
        .collect();
    assert_eq!(
        members,
        ["image", "entrypoint", "cmd", "env", "workdir", "user", "cpuMillis", "memoryBytes", "timeout", "outputs"],
        "read the comment of this test"
    );

    let more = json!({
        "image": "alpine:3", "cmd": ["id"], "privileged": true, "network": "host", "networks": ["host"],
        "networkMode": "host", "pid": "host", "capAdd": ["ALL"], "devices": ["/dev/mem"], "secretFiles": true,
        "mounts": [{"source": "/", "target": "/host"}], "volumes": ["/:/host"], "binds": ["/:/host"],
        "hostConfig": {"Privileged": true, "Binds": ["/:/host"]}, "HostConfig": {"Privileged": true}
    });
    for (key, request) in [("plain", json!({"image": "alpine:3", "cmd": ["id"]})), ("more", more)] {
        let path = format!("/actors/cicada.container/{key}");
        let state = json!({"state": {"request": request, "goal": "run"}});
        let (status, answer) = node.ask(Method::PUT, &path, None, state).await;
        assert_eq!(status, StatusCode::CREATED, "{key}: {answer}");
        let check = json!({"type": "Check", "payload": {}});
        let (status, answer) = node.ask(Method::POST, &format!("{path}/messages"), None, check).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{key}: {answer}");
        eventually("Docker was asked", &node, async || {
            asked.lock().unwrap().iter().any(|(query, _)| query.contains(&format!("cicada-{key}"))).then_some(())
        })
        .await;
    }
    let asked = asked.lock().unwrap().clone();
    let body = |key: &str| &asked.iter().find(|(query, _)| query.contains(&format!("cicada-{key}"))).unwrap().1;
    assert_eq!(body("plain")["Cmd"], json!(["id"]), "{asked:?}");
    assert_eq!(body("more"), body("plain"), "a member that is not in the list is ignored");
    assert_eq!(node.process.stop(), 0);
}

/// Stores a log line and a file of the container `name` in the folder `root`, last changed `days` ago.
async fn store_old(root: &Path, name: &str, days: u64) {
    let store = FolderOutputStore::new(root);
    let line = LogLine::new(cicada::time::from_micros(0), LogStream::Out, "hello");
    store.append_logs(name, None, &LogPage::new(vec![line], "0:1".parse().unwrap())).await.unwrap();
    store.put_file(name, &CopyFile::new("/out/a.txt", "a")).await.unwrap();
    let time = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
    for file in ["logs.ndjson", "files.json"] {
        let path = store.folder(name).unwrap().join(file);
        std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
    }
}

/// What is older than the days to keep goes at the start, 30 by default; what is newer stays.
#[tokio::test]
async fn old_logs_and_files_of_containers_are_removed_at_the_start() {
    for (days, set) in [(30, None), (3, Some("3"))] {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("kept");
        store_old(&root, "cicada-old", days + 1).await;
        store_old(&root, "cicada-new", days - 1).await;
        let env = [("CICADA_OUTPUTS", "kept"), ("CICADA_OUTPUTS_KEEP_DAYS", set.unwrap_or_default())];
        let node = Node::start(folder.path(), &env, &["dev"]);
        let store = FolderOutputStore::new(&root);
        eventually("the old outputs are gone", &node, async || {
            (!store.folder("cicada-old").unwrap().exists()).then_some(())
        })
        .await;
        let line = format!("Removed old logs and files of containers removed=1 days={days}");
        eventually("the log says so", &node, async || node.output().contains(&line).then_some(())).await;
        assert_eq!(store.read_logs("cicada-new", 0, 10).await.unwrap().len(), 1);
        // The routes read the same folder.
        let files = node.get("/containers/cicada.container/new/files").await;
        assert_eq!(files["items"][0]["path"], "/out/a.txt", "{files}");
        assert_eq!(node.process.stop(), 0);
        assert_eq!(std::fs::read_dir(root.join("containers")).unwrap().count(), 1, "the check left nothing");
    }
}

/// A job can wait for longer than the days to keep, such as for a runner that is off.
#[tokio::test]
async fn the_old_logs_and_files_of_a_job_that_has_not_ended_stay() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("kept");
    let node = Node::start(folder.path(), &[], &["dev"]);
    let state = json!({"request": {"image": "alpine:3"}, "goal": "run", "name": "cicada-waits"});
    let (status, answer) = node.ask(Method::PUT, "/actors/cicada.container/waits", None, json!({"state": state})).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    eventually("the job is in the list", &node, async || {
        let jobs = node.get("/containers").await;
        (jobs["items"][0]["name"] == "cicada-waits").then_some(())
    })
    .await;
    assert_eq!(node.process.stop(), 0);

    store_old(&root, "cicada-old", 31).await;
    store_old(&root, "cicada-waits", 31).await;
    let node = Node::start(folder.path(), &[("CICADA_OUTPUTS", "kept")], &["dev"]);
    let line = "Removed old logs and files of containers removed=1 days=30";
    eventually("the other one is removed", &node, async || node.output().contains(line).then_some(())).await;
    assert!(FolderOutputStore::new(&root).folder("cicada-waits").unwrap().exists());
    assert_eq!(node.process.stop(), 0);
}

/// A worker over HTTP on the machine of the node writes to the folder that the user gives both, and leaves what is old
/// there to the node. The folder of the image is of one container, so a worker keeps nothing in it.
#[tokio::test]
async fn a_worker_over_http_shares_the_folder_of_the_user_and_removes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let node = Node::start(folder.path(), &[], &["serve", "--store", "a.db", "--no-auth", "--types", "none"]);
    store_old(&folder.path().join("kept"), "cicada-old", 31).await;
    let args = ["worker", "--server", &node.base];
    let mark = "The logs and files of containers are kept: ";
    let (worker, output, rest) = start_until(folder.path(), &catalog(folder.path()), &args, mark);
    assert!(rest.ends_with("/kept, which must be the same place in CICADA_OUTPUTS of the node"), "{rest}");
    let types = eventually("the runner registered its types", &node, async || {
        let types = types_of(&node).await;
        AGENT_TYPES.iter().all(|name| types.iter().any(|have| have == name)).then_some(types)
    })
    .await;
    assert_eq!(types.len(), 16, "{types:?}");
    assert_eq!(worker.stop(), 0);
    assert!(!output.lock().unwrap().contains("Removed old logs"), "the worker removes nothing");
    let old = FolderOutputStore::new(folder.path().join("kept")).folder("cicada-old").unwrap();
    assert!(old.exists());
    assert_eq!(node.process.stop(), 0);

    let env = [("CICADA_OUTPUTS", "kept")];
    let node = Node::start(folder.path(), &env, &["serve", "--store", "a.db", "--no-auth", "--types", "none"]);
    eventually("the node removes it", &node, async || (!old.exists()).then_some(())).await;
    let mark = "No logs and files of containers are kept";
    let (worker, ..) =
        start_until(folder.path(), &[("CICADA_IMAGE_OUTPUTS", "image")], &["worker", "--server", &node.base], mark);
    assert_eq!(worker.stop(), 0);
    assert!(!folder.path().join("image").exists());
    assert_eq!(node.process.stop(), 0);
}

/// The split of `docs/guide/server.md`: the runs are on a runner, and the node, which has no catalog, serves their
/// routes from the folder that both write to.
#[tokio::test]
async fn a_node_without_a_catalog_serves_the_agent_runs_of_a_runner() {
    let folder = tempfile::tempdir().unwrap();
    let args = ["serve", "--store", "a.db", "--no-auth", "--types", "none"];
    let node = Node::start(folder.path(), &[("CICADA_OUTPUTS", "kept")], &args);
    let run = "/agent-runs/cicada.agent-run/r1";
    let (status, problem) = node.ask(Method::POST, &format!("{run}/stop"), None, Value::Null).await;
    assert_eq!((status, &problem["type"]), (StatusCode::NOT_FOUND, &json!("urn:cicada:problem:no-such-instance")));

    let args = ["worker", "--server", &node.base];
    let mark = "Agent runs may use what is in the catalog";
    let mut env = catalog(folder.path()).to_vec();
    let catalog = std::fs::read_to_string(folder.path().join("agents.toml")).unwrap();
    let image = "\n[images.scanner]\nreference = \"scanner:1\"\npull = \"never\"\n";
    std::fs::write(folder.path().join("agents.toml"), catalog + image).unwrap();
    env.push(("RUST_LOG", "info"));
    let (runner, ..) = start_until(folder.path(), &env, &args, mark);
    let spec = json!({"harness": {"kind": "command", "argv": ["scan"]}, "image": "scanner", "prompt": ""});
    let input = json!({"input": {"author": {"id": "app"}, "spec": spec}});
    let flow = "/flows/cicada.agent-run/r1";
    eventually("the run starts", &node, async || {
        let (status, _) = node.ask(Method::PUT, flow, None, input.clone()).await;
        status.is_success().then_some(())
    })
    .await;
    // The runner has no Docker, so the run waits for its container. Its files are those that its container would leave.
    let key = eventually("the run asks for its container", &node, async || {
        let state = node.get("/actors/cicada.agent-run/r1").await;
        let journal = state["state"]["journal"].as_array().unwrap();
        let entry = |id: &str| journal.iter().find(|entry| entry["id"] == id);
        entry("start")?;
        Some(entry("setup")?["result"]["container"].as_str()?.to_owned())
    })
    .await;
    let store = FolderOutputStore::new(folder.path().join("kept"));
    let name = format!("cicada-agent-{key}");
    store.put_file(&name, &CopyFile::new("/out/report.json", "{}")).await.unwrap();
    let files = node.get(&format!("{run}/files")).await;
    assert_eq!(files["items"], json!([{"path": "report.json", "size": 2}]));
    assert_eq!(node.get(&format!("{run}/files/content?path=report.json")).await, json!({}));
    let (status, _) = node.ask(Method::POST, &format!("{run}/stop"), None, Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(runner.stop(), 0);
    assert_eq!(node.process.stop(), 0);
}

/// The requests that an S3 store got, and whether it keeps `If-None-Match`.
type Bucket = (Arc<Mutex<Vec<String>>>, bool);

async fn fake_s3(State((asked, keeps)): State<Bucket>, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    let mut asked = asked.lock().unwrap();
    let again = asked.contains(&format!("PUT {}", uri.path()));
    asked.push(format!("{method} {}", uri.path()));
    let signed = headers["authorization"].to_str().unwrap().contains("Credential=key-1/");
    match method {
        _ if !signed => StatusCode::FORBIDDEN.into_response(),
        Method::PUT if again && keeps && headers.contains_key("if-none-match") => {
            StatusCode::PRECONDITION_FAILED.into_response()
        }
        Method::PUT => [("etag", "\"1\"")].into_response(),
        Method::POST => "<DeleteResult><Deleted><Key>probe</Key></Deleted></DeleteResult>".into_response(),
        _ => "<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>".into_response(),
    }
}

/// A bucket that overwrites what must be created only once would lose lines of a log: the server does not start on it.
#[tokio::test(flavor = "multi_thread")]
async fn an_s3_address_is_checked_at_the_start() {
    for keeps in [true, false] {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let s3 = Router::new().fallback(fake_s3).with_state((asked.clone(), keeps));
        tokio::spawn(async move { axum::serve(listener, s3).await.unwrap() });
        let env = [
            ("CICADA_OUTPUTS", "s3://logs/cicada"),
            ("AWS_ENDPOINT_URL", &endpoint),
            ("AWS_ALLOW_HTTP", "true"),
            ("AWS_ACCESS_KEY_ID", "key-1"),
            ("AWS_SECRET_ACCESS_KEY", "s3cret"),
        ];
        let folder = tempfile::tempdir().unwrap();
        if keeps {
            let node = Node::start(folder.path(), &env, &["dev"]);
            assert_eq!(node.process.stop(), 0);
        } else {
            let (text, code) = run(folder.path(), &env, &["dev", "--listen", "127.0.0.1:0"]);
            assert!(code == 1 && text.contains("error: CICADA_OUTPUTS: s3://logs/cicada cannot be used"), "{text}");
            assert!(text.contains("overwrote an object") && !text.contains("s3cret"), "{text}");
            assert!(text.contains("set CICADA_OUTPUTS to another place or to none"), "{text}");
            // Agent runs need a place, so none is no way out.
            let env = [&env[..], &catalog(folder.path())[..1]].concat();
            let (text, code) = run(folder.path(), &env, &["dev", "--listen", "127.0.0.1:0"]);
            assert!(code == 1 && text.contains("set CICADA_OUTPUTS to another place: "), "{text}");
        }
        assert!(asked.lock().unwrap()[0].starts_with("PUT /logs/cicada/probes/"), "{asked:?}");
    }
}

/// Serves `router` on a free port of this machine and gives its address.
async fn serve_here(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    address
}

/// The client of S3 panics on more settings than can be listed here. Each is an error that says where to look, without
/// the text of the panic, which can hold a value.
#[tokio::test(flavor = "multi_thread")]
async fn a_panic_of_the_client_of_s3_at_the_start_is_an_error() {
    let s3 = serve_here(Router::new().fallback(fake_s3).with_state((Arc::default(), true))).await;
    let folder = tempfile::tempdir().unwrap();
    let token = folder.path().join("token");
    std::fs::write(&token, "s3cret\n").unwrap();
    let at = [("CICADA_OUTPUTS", "s3://logs"), ("AWS_ENDPOINT_URL", &s3), ("AWS_ALLOW_HTTP", "true")];
    let keys = [("AWS_ACCESS_KEY_ID", "key-1"), ("AWS_SECRET_ACCESS_KEY", "s3cret")];
    let from_file = [
        ("AWS_CONTAINER_CREDENTIALS_FULL_URI", s3.as_str()),
        ("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE", token.to_str().unwrap()),
    ];
    let cases: [&[(&str, &str)]; 3] = [
        &from_file,
        &[keys[0], keys[1], ("AWS_READ_TIMEOUT", "500000000000 years")],
        &[keys[0], keys[1], ("AWS_HTTP2_ONLY", "true"), ("AWS_HTTP2_MAX_FRAME_SIZE", "1")],
    ];
    for case in cases {
        let env = [&at[..], case].concat();
        let (text, code) = run(folder.path(), &env, &["dev", "--listen", "127.0.0.1:0"]);
        assert!(code == 1 || code == 2, "{case:?}: {code}: {text}");
        assert!(text.contains("error: ") && text.contains("AWS_"), "{case:?}: {text}");
        assert!(!text.contains("panicked at") && !text.contains("s3cret"), "{case:?}: {text}");
    }
}

/// The token of the machine's role changes while the server runs. One that makes the client of S3 panic fails the call
/// and not the server.
#[tokio::test(flavor = "multi_thread")]
async fn a_later_panic_of_the_client_of_s3_does_not_end_the_server() {
    let folder = tempfile::tempdir().unwrap();
    let token = folder.path().join("token");
    std::fs::write(&token, "good").unwrap();
    let broken = token.clone();
    // The delete of the probe ends the check at the start. The keys are read again for the next call.
    let s3 = Router::new()
        .route(
            "/keys",
            axum::routing::get(async || {
                let soon = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap() + Duration::from_secs(60);
                let soon = cicada::time::format_instant(cicada::time::from_micros(soon.as_micros() as i64));
                let keys =
                    [("AccessKeyId", "key-1"), ("SecretAccessKey", "s3cret"), ("Token", "t"), ("Expiration", &soon)];
                axum::Json(std::collections::BTreeMap::from(keys.map(|(name, value)| (name, value.to_owned()))))
            }),
        )
        .fallback(async move |state: State<Bucket>, method: Method, uri: Uri, headers: HeaderMap| {
            if method == Method::POST {
                std::fs::write(&broken, "s3cret\n").unwrap();
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            fake_s3(state, method, uri, headers).await
        })
        .with_state((Arc::default(), true));
    let s3 = serve_here(s3).await;
    let keys = format!("{s3}/keys");
    let env = [
        ("CICADA_OUTPUTS", "s3://logs"),
        ("AWS_ENDPOINT_URL", &s3),
        ("AWS_ALLOW_HTTP", "true"),
        ("AWS_CONTAINER_CREDENTIALS_FULL_URI", &keys),
        ("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE", token.to_str().unwrap()),
    ];
    let node = Node::start(folder.path(), &env, &["dev"]);
    let line = "Old logs and files of containers were not all removed";
    eventually("the removal failed", &node, async || node.output().contains(line).then_some(())).await;
    let job = "/containers/cicada.container/a/files";
    let (status, _) = node.ask(Method::GET, job, None, Value::Null).await;
    assert!(status.is_client_error() || status.is_server_error(), "{status}");
    node.get("/node").await;
    let output = node.output();
    assert!(!output.contains("panicked at") && !output.contains("s3cret"), "{output}");
    assert_eq!(node.process.stop(), 0);
}

/// The user did not choose the folder of the image. The volume can be read-only, or root's after a start with the
/// Docker socket, and a server that runs no containers must start all the same.
#[tokio::test]
async fn a_folder_of_the_image_that_cannot_be_written_is_a_warning() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("kept"), "a file").unwrap();
    let node = Node::start(folder.path(), &[("CICADA_IMAGE_OUTPUTS", "kept")], &["dev"]);
    assert!(node.output().contains("No logs and files of containers are kept: this server cannot write to /"));
    assert_eq!(node.process.stop(), 0);
}

#[test]
fn a_folder_that_cannot_be_written_stops_the_start() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("kept"), "a file").unwrap();
    let (text, code) = run(folder.path(), &[("CICADA_OUTPUTS", "kept")], &["dev", "--listen", "127.0.0.1:0"]);
    assert!(code == 2 && text.contains("error: CICADA_OUTPUTS: this server cannot write to /"), "{code}: {text}");
    let (text, code) = run(folder.path(), &[("CICADA_OUTPUTS", "ftp://kept")], &["dev"]);
    assert!(code == 2 && text.contains("CICADA_OUTPUTS: takes a folder, s3://bucket/prefix or none"), "{code}: {text}");
    let env = [("CICADA_OUTPUTS", "s3://logs"), ("AWS_ENDPOINT_URL", "minio:9000")];
    let (text, code) = run(folder.path(), &env, &["dev"]);
    assert!(code == 2 && text.contains("error: AWS_ENDPOINT_URL: takes an address"), "{code}: {text}");
}
