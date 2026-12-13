//! The route of the app's tools (`specs/agent-run`, "A node serves the app's tools"), called in-process with a test
//! provider and a `FolderSecrets` in a temporary folder. Each test logs into a subscriber of its own: tracing caches
//! whether a log line is wanted per call site, so a test without one could hide a line from another.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use cicada::ActorRef;
use cicada_actors::FlowRun;
use cicada_agents::{
    AgentRun, AgentRuns, Catalog, FolderSecrets, Runs, Secret, SecretError, SecretStore, ToolCall, ToolDef, ToolError,
    ToolProvider,
};
use cicada_containers::{ContainerSettings, FakeRuntime, MemoryOutputStore};
use serde_json::{Value, json};
use tower::ServiceExt;

const MIB: u64 = 1024 * 1024;
/// The route's secret, 64 hex digits as `openssl rand -hex 32` makes.
const SECRET: &str = "4f1c2a9b8d7e6f50a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718";
const NAME: &str = "app-tools";

struct TestRuns;

impl Runs for TestRuns {
    const TYPE: &'static str = "test.agent-run";
    const CONTAINER_TYPE: &'static str = "test.agent-container";
}

/// The test provider: `lookup` answers an object, `echo` a string, `count` a number, and `fail` an error; it keeps
/// every call.
#[derive(Default)]
struct Provider {
    calls: Mutex<Vec<ToolCall>>,
}

#[async_trait]
impl ToolProvider for Provider {
    fn tools(&self) -> Vec<ToolDef> {
        ["lookup", "echo", "count", "fail"]
            .into_iter()
            .map(|name| ToolDef::new(name, format!("The {name} tool"), json!({"type": "object"})).unwrap())
            .collect()
    }

    async fn call(&self, call: ToolCall) -> Result<Value, ToolError> {
        self.calls.lock().unwrap().push(call.clone());
        match call.tool.as_str() {
            "lookup" => Ok(json!({"id": call.input["id"], "state": "shipped"})),
            "echo" => Ok(Value::String(call.input["text"].as_str().unwrap_or_default().to_owned())),
            "count" => Ok(json!(3)),
            _ => Err(ToolError::new("the order system is down")),
        }
    }
}

/// What the subscriber wrote.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

/// A host: the route, its provider, the secret folder and the log.
struct Host {
    router: axum::Router,
    provider: Arc<Provider>,
    log: Log,
    _logging: tracing::subscriber::DefaultGuard,
    _folder: Option<tempfile::TempDir>,
}

fn runs() -> AgentRuns<TestRuns> {
    let config = json!({"limits": {
        "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4096 * MIB, "outputBytes": 100 * MIB},
        "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8192 * MIB, "outputBytes": 1024 * MIB}
    }});
    AgentRuns::new(
        Arc::new(Catalog::new(serde_json::from_value(config).unwrap()).unwrap()),
        Arc::new(FakeRuntime::new()),
        ContainerSettings::new("agent-").unwrap(),
        Arc::new(MemoryOutputStore::new()),
    )
}

/// The log of this thread, which the route's handler runs on in a current-thread test.
fn logging() -> (Log, tracing::subscriber::DefaultGuard) {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    (log, tracing::subscriber::set_default(subscriber))
}

/// A host whose secret file holds `secret`, or none.
fn host_with(secret: Option<&str>) -> Host {
    let (log, guard) = logging();
    let folder = tempfile::tempdir().unwrap();
    if let Some(secret) = secret {
        std::fs::write(folder.path().join(NAME), secret).unwrap();
    }
    let provider = Arc::new(Provider::default());
    let runs = runs().with_secrets(Arc::new(FolderSecrets::new(folder.path())));
    let router = runs.tools_router(provider.clone(), NAME);
    Host { router, provider, log, _logging: guard, _folder: Some(folder) }
}

/// A host whose secret file ends in a newline, as `FolderSecrets` files do.
fn host() -> Host {
    host_with(Some(&format!("{SECRET}\n")))
}

const PATH: &str = "/agent-runs/test.agent-run/r1/mcp";

fn post(path: &str, bearer: Option<&str>, body: impl Into<Body>) -> Request<Body> {
    let mut request = Request::post(path).header(header::CONTENT_TYPE, "application/json");
    if let Some(bearer) = bearer {
        request = request.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    request.body(body.into()).unwrap()
}

fn rpc(method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params}).to_string()
}

async fn send(host: &Host, request: Request<Body>) -> (StatusCode, Value) {
    let response = host.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() };
    (status, body)
}

/// The answer to the JSON-RPC request `method` with `params` on the route of the run `r1`, with the right bearer.
async fn ask(host: &Host, method: &str, params: Value) -> Value {
    let (status, body) = send(host, post(PATH, Some(SECRET), rpc(method, params))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], 7, "{body}");
    body
}

fn run(key: &str) -> cicada::ActorAddress {
    FlowRun::<AgentRun<TestRuns>>::named(key).address().unwrap()
}

#[test]
fn a_bad_tool_name_is_refused() {
    for name in ["", "look up", "lookup.v2", "naïve", &"t".repeat(65)] {
        let error = ToolDef::new(name, "", json!({"type": "object"})).unwrap_err();
        assert!(error.contains("1 to 64 of A-Z a-z 0-9 _ -"), "{name:?}: {error}");
    }
    let tool = ToolDef::new("T".repeat(64), "longest", json!({"type": "object"})).unwrap();
    assert_eq!(tool.name().len(), 64);
    assert!(ToolDef::new("under_score-dash9", "", json!({})).is_ok());
}

#[tokio::test]
async fn initialize_answers_the_version_asked_or_its_own() {
    let host = host();
    for (asked, answered) in [("2025-03-26", "2025-03-26"), ("2025-06-18", "2025-06-18"), ("2024-11-05", "2025-06-18")]
    {
        let params = json!({"protocolVersion": asked, "capabilities": {}, "clientInfo": {"name": "door"}});
        let body = ask(&host, "initialize", params).await;
        assert_eq!(body["result"]["protocolVersion"], answered);
        assert_eq!(body["result"]["capabilities"], json!({"tools": {"listChanged": false}}));
    }
    let (status, body) = send(
        &host,
        post(PATH, Some(SECRET), json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string()),
    )
    .await;
    assert_eq!((status, body), (StatusCode::ACCEPTED, Value::Null));
    assert_eq!(ask(&host, "ping", json!({})).await["result"], json!({}));
}

#[tokio::test]
async fn tools_list_gives_all_of_the_providers_tools() {
    let host = host();
    let body = ask(&host, "tools/list", json!({})).await;
    let tools = body["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["lookup", "echo", "count", "fail"]);
    assert_eq!(
        tools[0],
        json!({"name": "lookup", "description": "The lookup tool", "inputSchema": {"type": "object"}})
    );
}

/// Scenario: A call. The run comes from the path, a key with a percent-encoded `/` decoded once.
#[tokio::test]
async fn a_call_reaches_the_provider_with_the_run_from_the_path() {
    let host = host();
    let body = ask(&host, "tools/call", json!({"name": "lookup", "arguments": {"id": "o-42"}})).await;
    let value = json!({"id": "o-42", "state": "shipped"});
    assert_eq!(
        body["result"],
        json!({"content": [{"type": "text", "text": value.to_string()}], "structuredContent": value})
    );

    let path = "/agent-runs/test.agent-run/team%2Fr2/mcp";
    let (status, body) =
        send(&host, post(path, Some(SECRET), rpc("tools/call", json!({"name": "echo", "arguments": {"text": "hi"}}))))
            .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["result"], json!({"content": [{"type": "text", "text": "hi"}]}), "a string as it is");

    let body = ask(&host, "tools/call", json!({"name": "count"})).await;
    assert_eq!(body["result"], json!({"content": [{"type": "text", "text": "3"}]}), "a number as JSON, not structured");

    let calls = host.provider.calls.lock().unwrap().clone();
    assert_eq!(calls[0], ToolCall::new(run("r1"), "lookup", json!({"id": "o-42"})));
    assert_eq!(calls[1].run, run("team/r2"));
    assert_eq!(calls[2].input, json!({}), "no arguments is {{}}");
}

/// Scenario: A provider's error.
#[tokio::test]
async fn a_providers_error_is_a_tool_error() {
    let host = host();
    let body = ask(&host, "tools/call", json!({"name": "fail", "arguments": {}})).await;
    assert_eq!(
        body["result"],
        json!({"content": [{"type": "text", "text": "the order system is down"}], "isError": true})
    );
}

#[tokio::test]
async fn an_unknown_tool_and_another_method_are_json_rpc_errors() {
    let host = host();
    let body = ask(&host, "tools/call", json!({"name": "drop_orders", "arguments": {}})).await;
    assert_eq!(body["error"]["code"], -32602, "{body}");
    let body = ask(&host, "tools/call", json!({})).await;
    assert_eq!(body["error"]["code"], -32602, "no name: {body}");
    assert!(host.provider.calls.lock().unwrap().is_empty(), "nothing called");
    let body = ask(&host, "resources/list", json!({})).await;
    assert_eq!(body["error"]["code"], -32601, "{body}");
}

#[tokio::test]
async fn a_get_a_big_body_and_bad_requests_are_refused() {
    let host = host();
    let get = Request::get(PATH).header(header::AUTHORIZATION, format!("Bearer {SECRET}")).body(Body::empty()).unwrap();
    let response = host.router.clone().oneshot(get).await.unwrap();
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.headers()[header::ALLOW], "POST");

    let big =
        format!(r#"{{"jsonrpc": "2.0", "id": 1, "method": "ping", "params": {{"pad": "{}"}}}}"#, "x".repeat(4 << 20));
    assert_eq!(send(&host, post(PATH, Some(SECRET), big)).await.0, StatusCode::PAYLOAD_TOO_LARGE);

    let (status, body) = send(&host, post(PATH, Some(SECRET), "{not json")).await;
    assert_eq!((status, body["error"]["code"].clone()), (StatusCode::BAD_REQUEST, json!(-32700)));
    let (status, body) = send(&host, post(PATH, Some(SECRET), "[]")).await;
    assert_eq!((status, body["error"]["code"].clone()), (StatusCode::BAD_REQUEST, json!(-32600)));

    // A version the route does not speak is answered by the method, as if absent: the pinned Claude Code's first
    // request, `server/discover` asking `2025-11-25`, is `-32601`, and a ping is answered.
    let mut versioned = post(PATH, Some(SECRET), rpc("server/discover", json!({})));
    versioned.headers_mut().insert("mcp-protocol-version", "2025-11-25".parse().unwrap());
    let (status, body) = send(&host, versioned).await;
    assert_eq!((status, body["error"]["code"].clone()), (StatusCode::OK, json!(-32601)));
    let mut versioned = post(PATH, Some(SECRET), rpc("ping", json!({})));
    versioned.headers_mut().insert("mcp-protocol-version", "2024-11-05".parse().unwrap());
    let (status, body) = send(&host, versioned).await;
    assert_eq!((status, body["result"].clone()), (StatusCode::OK, json!({})));
    let mut versioned = post(PATH, Some(SECRET), rpc("ping", json!({})));
    versioned.headers_mut().insert("mcp-protocol-version", "2025-03-26".parse().unwrap());
    assert_eq!(send(&host, versioned).await.0, StatusCode::OK);

    for refused in ["/agent-runs/test.agent-run/%FF/mcp", "/agent-runs/test.agent-run/%2E/mcp"] {
        let (status, body) = send(&host, post(refused, Some(SECRET), rpc("ping", json!({})))).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
        assert_eq!(body["error"]["message"], "the key is not one the run type test.agent-run takes", "{refused}");
    }
}

/// Scenario: A wrong bearer.
#[tokio::test]
async fn a_wrong_or_missing_bearer_is_401_and_calls_nothing() {
    let host = host();
    let call = || rpc("tools/call", json!({"name": "lookup", "arguments": {"id": "o-1"}}));
    let other = SECRET.replace('4', "5");
    for bearer in [None, Some(&SECRET[1..]), Some("x"), Some(other.as_str()), Some(&*format!("{SECRET} "))] {
        let (status, body) = send(&host, post(PATH, bearer, call())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{bearer:?}: {body}");
    }
    let mut basic = post(PATH, None, call());
    basic.headers_mut().insert(header::AUTHORIZATION, format!("Basic {SECRET}").parse().unwrap());
    assert_eq!(send(&host, basic).await.0, StatusCode::UNAUTHORIZED);
    let mut two = post(PATH, Some(SECRET), call());
    two.headers_mut().append(header::AUTHORIZATION, "Bearer other".parse().unwrap());
    assert_eq!(send(&host, two).await.0, StatusCode::UNAUTHORIZED, "every Authorization header must hold it");
    assert!(host.provider.calls.lock().unwrap().is_empty());
    assert_eq!(send(&host, post(PATH, Some(SECRET), call())).await.0, StatusCode::OK, "the trimmed secret passes");
}

/// A store that cannot read its secrets.
struct Failing;

impl SecretStore for Failing {
    fn get(&self, name: &str) -> Result<Option<Secret>, SecretError> {
        Err(SecretError::Read { name: name.to_owned(), source: io::Error::other("the vault is sealed") })
    }
}

/// Scenario: No usable secret. The cause is logged, the value never.
#[tokio::test]
async fn no_usable_secret_is_503_logged_without_the_value() {
    let short = "s3cr3t-but-only-31-characters-x";
    assert_eq!(short.len(), 31);
    for (secret, cause) in [
        (None, r#"has no secret "app-tools""#),
        (Some(format!("{short}\n")), "under 32 characters"),
        (Some(format!("  {short}  \n")), "under 32 characters"),
        (Some(String::new()), "under 32 characters"),
        (Some(" \n".to_owned()), "under 32 characters"),
    ] {
        let host = host_with(secret.as_deref());
        let call = rpc("tools/call", json!({"name": "lookup", "arguments": {"id": "o-1"}}));
        for bearer in [None, Some(short), Some(""), Some(SECRET)] {
            let (status, body) = send(&host, post(PATH, bearer, call.clone())).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{secret:?} {bearer:?}: {body}");
        }
        assert!(host.provider.calls.lock().unwrap().is_empty());
        let log = host.log.text();
        assert!(log.contains("ERROR") && log.contains(cause), "{secret:?}: {log}");
        assert!(!log.contains(short), "{log}");
    }

    let (log, _guard) = logging();
    let provider = Arc::new(Provider::default());
    let router = runs().with_secrets(Arc::new(Failing)).tools_router(provider.clone(), NAME);
    let response = router.oneshot(post(PATH, Some(SECRET), rpc("ping", json!({})))).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let log = log.text();
    assert!(log.contains("the vault is sealed"), "{log}");
}

/// An unusable secret is logged once for many requests within a minute, and again after it.
#[tokio::test(start_paused = true)]
async fn an_unusable_secret_is_logged_at_most_once_a_minute() {
    let host = host_with(None);
    let errors = |log: &Log| log.text().matches("the route's secret is not usable").count();
    for _ in 0..20 {
        assert_eq!(send(&host, post(PATH, None, rpc("ping", json!({})))).await.0, StatusCode::SERVICE_UNAVAILABLE);
    }
    assert_eq!(errors(&host.log), 1, "{}", host.log.text());
    tokio::time::advance(std::time::Duration::from_secs(59)).await;
    send(&host, post(PATH, None, rpc("ping", json!({})))).await;
    assert_eq!(errors(&host.log), 1, "within the minute");
    tokio::time::advance(std::time::Duration::from_secs(2)).await;
    send(&host, post(PATH, None, rpc("ping", json!({})))).await;
    assert_eq!(errors(&host.log), 2, "past the minute");
}

/// A secret's name that `FolderSecrets` would refuse is logged when the router is built.
#[tokio::test]
async fn a_bad_secret_name_is_logged_when_built() {
    for name in ["../app-tools", "", "app tools"] {
        let (log, _guard) = logging();
        let folder = tempfile::tempdir().unwrap();
        let router = runs()
            .with_secrets(Arc::new(FolderSecrets::new(folder.path())))
            .tools_router(Arc::new(Provider::default()), name);
        let built = log.text();
        assert!(built.contains("ERROR") && built.contains("not a secret's name"), "{name:?}: {built}");
        let response = router.oneshot(post(PATH, Some(SECRET), rpc("ping", json!({})))).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
    let (log, _guard) = logging();
    let _router = runs()
        .with_secrets(Arc::new(FolderSecrets::new("/run/secrets")))
        .tools_router(Arc::new(Provider::default()), NAME);
    assert_eq!(log.text(), "", "a good name logs nothing when built");
}

#[tokio::test]
async fn without_a_secret_store_every_request_is_503_logged_when_built() {
    let (log, _guard) = logging();
    let provider = Arc::new(Provider::default());
    let router = runs().tools_router(provider.clone(), NAME);
    let built = log.text();
    assert!(built.contains("ERROR") && built.contains("with_secrets"), "{built}");
    for request in [post(PATH, Some(SECRET), rpc("tools/list", json!({}))), post(PATH, None, rpc("ping", json!({})))] {
        assert_eq!(router.clone().oneshot(request).await.unwrap().status(), StatusCode::SERVICE_UNAVAILABLE);
    }
    assert!(provider.calls.lock().unwrap().is_empty());
}
