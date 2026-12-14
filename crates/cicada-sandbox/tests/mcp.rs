//! The door's MCP endpoint, in-process with `door::serve` on a loopback port before fake MCP servers on loopback that
//! record what they get.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use cicada_sandbox::door::{Door, DoorUsage, MCP_PLACES, McpToolUsage, ServeError};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Notify, Semaphore};

const TOKEN: &str = "run-token-7f3a";

/// The credential of the fake GitHub server.
const GITHUB_TOKEN: &str = "ghp-real-credential";

/// How a fake server answers `tools/call`.
#[derive(Debug, Clone, PartialEq)]
enum Calls {
    /// A JSON result naming the tool and its arguments.
    Json,
    /// An SSE stream: a notification, then the result.
    Sse,
    /// Never.
    Hang,
    /// A redirect to this URL.
    Redirect(String),
    /// A result of 5 MiB.
    Large,
    /// A JSON result once a permit of the gate is free; each call takes one for good.
    Gated,
    /// A JSON-RPC error of its own.
    Error,
    /// `404` to every session.
    Forgets,
}

/// How a fake server answers `tools/list`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lists {
    /// With its pages.
    Answer,
    /// Never.
    Hang,
    /// With a JSON-RPC error.
    Error,
}

/// One request a fake server got.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    session: Option<String>,
    authorization: Option<String>,
    version: Option<String>,
    body: Value,
}

struct State {
    seen: Vec<Seen>,
    /// The sessions opened.
    sessions: u32,
    /// The session the server knows; another is answered `404`.
    valid: Option<String>,
    lists: Lists,
    calls: Calls,
    pages: Vec<Vec<Value>>,
}

/// A fake MCP server on a loopback port.
#[derive(Clone)]
struct Fake {
    url: String,
    state: Arc<Mutex<State>>,
    gated_call: Arc<Notify>,
    gate: Arc<Semaphore>,
}

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get(name).map(|value| value.to_str().unwrap().to_owned())
}

fn json_response(body: &Value) -> Response {
    Response::builder().header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()
}

impl Fake {
    async fn start(pages: Vec<Vec<Value>>) -> Fake {
        let state =
            State { seen: Vec::new(), sessions: 0, valid: None, lists: Lists::Answer, calls: Calls::Json, pages };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fake = Fake {
            url: format!("http://{}/mcp", listener.local_addr().unwrap()),
            state: Arc::new(Mutex::new(state)),
            gated_call: Arc::new(Notify::new()),
            gate: Arc::new(Semaphore::new(0)),
        };
        let serving = fake.clone();
        let router = Router::new().fallback(move |headers: HeaderMap, body: Bytes| {
            let fake = serving.clone();
            async move { fake.answer(headers, body).await }
        });
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        fake
    }

    /// The fake GitHub: `create_issue` and `list_repos` on the first page, `close_issue` on the second.
    async fn github() -> Fake {
        Fake::start(vec![
            vec![
                tool("create_issue", "Creates an issue", json!({"type": "object", "properties": {"title": {}}})),
                tool("list_repos", "Lists repositories", json!({"type": "object"})),
            ],
            vec![tool("close_issue", "Closes an issue", json!({"type": "object", "required": ["number"]}))],
        ])
        .await
    }

    /// The fake docs server: `search`.
    async fn docs() -> Fake {
        Fake::start(vec![vec![tool("search", "Searches the docs", json!({"type": "object"}))]]).await
    }

    async fn answer(&self, headers: HeaderMap, body: Bytes) -> Response {
        let body: Value = serde_json::from_slice(&body).unwrap();
        let method = body["method"].as_str().unwrap_or_default().to_owned();
        let session = header(&headers, "mcp-session-id");
        let (calls, lists, pages) = {
            let mut state = self.state.lock().unwrap();
            state.seen.push(Seen {
                method: method.clone(),
                session: session.clone(),
                authorization: header(&headers, "authorization"),
                version: header(&headers, "mcp-protocol-version"),
                body: body.clone(),
            });
            if method == "initialize" {
                state.sessions += 1;
                let id = format!("s{}", state.sessions);
                state.valid = Some(id.clone());
                let result = json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                    "serverInfo": {"name": "fake", "version": "1"}});
                let mut response = json_response(&json!({"jsonrpc": "2.0", "id": body["id"], "result": result}));
                response.headers_mut().insert("mcp-session-id", id.parse().unwrap());
                return response;
            }
            let forgets = state.calls == Calls::Forgets && method == "tools/call";
            if session != state.valid || forgets {
                return Response::builder().status(404).body(Body::empty()).unwrap();
            }
            (state.calls.clone(), state.lists, state.pages.clone())
        };
        let id = body["id"].clone();
        if id.is_null() {
            return Response::builder().status(202).body(Body::empty()).unwrap();
        }
        let result = |result: Value| json_response(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
        let params = &body["params"];
        match method.as_str() {
            "tools/list" => {
                match lists {
                    Lists::Answer => {}
                    Lists::Hang => std::future::pending::<()>().await,
                    Lists::Error => {
                        let error = json!({"code": -32603, "message": "listing is down"});
                        return json_response(&json!({"jsonrpc": "2.0", "id": id, "error": error}));
                    }
                }
                let page: usize = params["cursor"].as_str().map_or(0, |cursor| cursor[1..].parse().unwrap());
                let mut answer = json!({"tools": pages[page]});
                if page + 1 < pages.len() {
                    answer["nextCursor"] = json!(format!("p{}", page + 1));
                }
                result(answer)
            }
            "tools/call" => {
                let text = format!("{} {}", params["name"].as_str().unwrap(), params["arguments"]);
                let answer = json!({"content": [{"type": "text", "text": text}]});
                match calls {
                    Calls::Json | Calls::Forgets => result(answer),
                    Calls::Sse => {
                        let progress = json!({"jsonrpc": "2.0", "method": "notifications/progress",
                            "params": {"progressToken": 1, "progress": 1}});
                        let response = json!({"jsonrpc": "2.0", "id": id, "result": answer});
                        let stream =
                            format!("event: message\ndata: {progress}\n\nevent: message\ndata: {response}\n\n");
                        Response::builder()
                            .header("content-type", "text/event-stream")
                            .body(Body::from(stream))
                            .unwrap()
                    }
                    Calls::Hang => std::future::pending().await,
                    Calls::Redirect(location) => {
                        Response::builder().status(307).header("location", location).body(Body::empty()).unwrap()
                    }
                    Calls::Large => result(json!({"content": [{"type": "text", "text": "x".repeat(5 << 20)}]})),
                    Calls::Gated => {
                        self.gated_call.notify_one();
                        self.gate.acquire().await.unwrap().forget();
                        result(answer)
                    }
                    Calls::Error => json_response(
                        &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "no such repo"}}),
                    ),
                }
            }
            _ => json_response(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "no"}})),
        }
    }

    fn seen(&self) -> Vec<Seen> {
        self.state.lock().unwrap().seen.clone()
    }

    fn methods(&self) -> Vec<String> {
        self.seen().into_iter().map(|seen| seen.method).collect()
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().unwrap());
    }
}

fn tool(name: &str, description: &str, schema: Value) -> Value {
    json!({"name": name, "description": description, "inputSchema": schema, "annotations": {"readOnlyHint": false}})
}

/// A door config with the MCP servers `mcp`.
fn config(mcp: Value) -> Value {
    let price = json!({"input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
        "serverToolRequest": 0.01, "contextTokens": 200000});
    json!({"format": 1, "token": TOKEN, "upstream": "https://api.anthropic.com", "keyFile": "anthropic.key",
        "budget": 10, "prices": {"claude-opus-5-5": price}, "mcp": mcp})
}

/// The entry of the fake GitHub, its credential in `github.token`, with `tools`.
fn github_entry(fake: &Fake, tools: &[&str]) -> Value {
    json!({"name": "github", "url": fake.url, "credentialFile": "mcp/github.token", "tools": tools})
}

/// The entry of the fake docs server, without a credential.
fn docs_entry(fake: &Fake) -> Value {
    json!({"name": "docs", "url": fake.url, "tools": ["search"]})
}

/// A door served in-process, and the test's client of it, which keeps its connections between a test's requests.
struct Served {
    url: String,
    client: reqwest::Client,
    door: Door,
    _input: tempfile::TempDir,
    out: tempfile::TempDir,
    stop: tokio::sync::oneshot::Sender<()>,
    served: tokio::task::JoinHandle<Result<DoorUsage, ServeError>>,
}

impl Served {
    async fn end(self) -> DoorUsage {
        let _ = self.stop.send(());
        self.served.await.unwrap().unwrap()
    }

    /// Waits until `count` calls wait for a place, within 5 seconds.
    async fn waiting_reaches(&self, count: usize) {
        for _ in 0..500 {
            if self.door.mcp_waiting() == count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{} calls wait, not {count}", self.door.mcp_waiting());
    }
}

async fn serve(config: Value) -> Served {
    serve_timed(config, |door| door).await
}

/// [`serve`] with the door `timed` gives: with shorter MCP limits, for the tests of a time-out.
async fn serve_timed(config: Value, timed: impl FnOnce(Door) -> Door) -> Served {
    let input = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    std::fs::write(input.path().join("door.json"), config.to_string()).unwrap();
    std::fs::write(input.path().join("anthropic.key"), "sk-ant-real-key\n").unwrap();
    std::fs::create_dir(input.path().join("mcp")).unwrap();
    std::fs::write(input.path().join("mcp/github.token"), format!("{GITHUB_TOKEN}\n")).unwrap();
    let door = timed(Door::open(input.path()).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let shutdown = async move {
        let _ = stopped.await;
    };
    let served = tokio::spawn(cicada_sandbox::door::serve(door.clone(), listener, out.path().to_owned(), shutdown));
    Served { url, client: reqwest::Client::new(), door, _input: input, out, stop, served }
}

/// Posts `body` to the door's `/mcp` with the run token: the status and the body, as JSON when there is one.
async fn post(client: &reqwest::Client, url: &str, body: &Value) -> (StatusCode, Value) {
    let response = client
        .post(format!("{url}/mcp"))
        .bearer_auth(TOKEN)
        .header("accept", "application/json, text/event-stream")
        .json(body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    (status, if text.is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap() })
}

async fn rpc(door: &Served, method: &str, params: Value) -> Value {
    let (status, body) =
        post(&door.client, &door.url, &json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], 7);
    body
}

async fn call(door: &Served, name: &str, arguments: Value) -> Value {
    rpc(door, "tools/call", json!({"name": name, "arguments": arguments})).await
}

/// The text of a call's tool error.
fn tool_error(answer: &Value) -> String {
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    answer["result"]["content"][0]["text"].as_str().unwrap().to_owned()
}

fn names(listed: &Value) -> Vec<String> {
    listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().into()).collect()
}

fn tool_usage(usage: &DoorUsage, key: &str) -> (u64, u64) {
    let McpToolUsage { calls, errors, .. } = usage.mcp.as_ref().unwrap().get(key).copied().unwrap_or_default();
    (calls, errors)
}

#[tokio::test]
async fn the_runs_tools_are_listed_under_the_doors_names_across_two_pages() {
    let github = Fake::github().await;
    let door = serve(config(json!([github_entry(&github, &["create_issue", "close_issue", "not_offered"])]))).await;
    let initialized = rpc(
        &door,
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "claude-code", "version": "2"}}),
    )
    .await;
    assert_eq!(initialized["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(initialized["result"]["capabilities"], json!({"tools": {"listChanged": false}}));
    let (status, body) =
        post(&door.client, &door.url, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    assert_eq!((status, body), (StatusCode::ACCEPTED, Value::Null));
    assert!(github.seen().is_empty(), "the door asks a server only for a list or a call");

    let listed = rpc(&door, "tools/list", json!({})).await;
    assert_eq!(names(&listed), ["github__create_issue", "github__close_issue"]);
    let tools = listed["result"]["tools"].as_array().unwrap();
    let mut expected = tool("close_issue", "Closes an issue", json!({"type": "object", "required": ["number"]}));
    expected["name"] = json!("github__close_issue");
    assert_eq!(tools[1], expected, "the server's own definition");
    assert_eq!(github.methods(), ["initialize", "notifications/initialized", "tools/list", "tools/list"]);
    let seen = github.seen();
    assert_eq!(seen[3].body["params"]["cursor"], "p1");
    for seen in &seen {
        assert_eq!(seen.authorization.as_deref(), Some(format!("Bearer {GITHUB_TOKEN}").as_str()));
    }
    assert_eq!((seen[0].session.as_deref(), seen[0].version.as_deref()), (None, None));
    for seen in &seen[1..] {
        assert_eq!((seen.session.as_deref(), seen.version.as_deref()), (Some("s1"), Some("2025-06-18")));
    }

    assert_eq!(rpc(&door, "tools/list", json!({})).await, listed);
    assert_eq!(github.seen().len(), 4, "the list is kept for the run");
    let usage = door.end().await;
    assert_eq!(usage.mcp, Some(BTreeMap::new()));
    assert!(usage.refusals.is_empty(), "{:?}", usage.refusals);
}

#[tokio::test]
async fn initialize_answers_the_version_asked_when_the_door_speaks_it() {
    let door = serve(config(json!([docs_entry(&Fake::docs().await)]))).await;
    for (asked, answered) in [("2025-03-26", "2025-03-26"), ("2024-11-05", "2025-06-18"), ("", "2025-06-18")] {
        let initialized = rpc(&door, "initialize", json!({"protocolVersion": asked})).await;
        assert_eq!(initialized["result"]["protocolVersion"], answered, "{asked}");
    }
    assert_eq!(rpc(&door, "ping", Value::Null).await["result"], json!({}));
    door.end().await;
}

/// The limits of the tests of a time-out, for the list and a call, in real time: a paused clock would also jump to the
/// time-outs of the connections the test opens, and end a call by the connect's.
const LIST_TIME: Duration = Duration::from_millis(300);
const CALL_TIME: Duration = Duration::from_millis(400);

#[tokio::test]
async fn a_server_that_fails_its_list_is_left_out_and_asked_again() {
    let github = Fake::github().await;
    let docs = Fake::docs().await;
    docs.set(|state| state.lists = Lists::Hang);
    let config = config(json!([github_entry(&github, &["create_issue"]), docs_entry(&docs)]));
    let door = serve_timed(config, |door| door.with_mcp_times(LIST_TIME, CALL_TIME)).await;
    // Both are asked at once, under one limit: the one that does not answer in time is left out.
    let start = std::time::Instant::now();
    assert_eq!(names(&rpc(&door, "tools/list", json!({})).await), ["github__create_issue"]);
    assert!(start.elapsed() >= LIST_TIME, "{:?}", start.elapsed());
    let github_asked = github.seen().len();

    // One that answers its list with an error is left out too.
    docs.set(|state| state.lists = Lists::Error);
    assert_eq!(names(&rpc(&door, "tools/list", json!({})).await), ["github__create_issue"]);

    docs.set(|state| state.lists = Lists::Answer);
    assert_eq!(names(&rpc(&door, "tools/list", json!({})).await), ["github__create_issue", "docs__search"]);
    assert_eq!(github.seen().len(), github_asked, "a server that listed is not asked again");
    let lists = docs.methods().iter().filter(|method| *method == "tools/list").count();
    assert_eq!(lists, 3, "asked again at each list");
    assert_eq!(rpc(&door, "tools/list", json!({})).await["result"]["tools"].as_array().unwrap().len(), 2);
    assert_eq!(docs.methods().iter().filter(|method| *method == "tools/list").count(), 3, "then kept");
    door.end().await;
}

#[tokio::test]
async fn a_call_reaches_its_server_under_its_own_name_with_the_credential() {
    let github = Fake::github().await;
    let door = serve(config(json!([github_entry(&github, &["create_issue"])]))).await;
    let answer = call(&door, "github__create_issue", json!({"title": "Broken"})).await;
    assert_eq!(answer["result"], json!({"content": [{"type": "text", "text": "create_issue {\"title\":\"Broken\"}"}]}));
    let seen = github.seen();
    assert_eq!(github.methods(), ["initialize", "notifications/initialized", "tools/call"]);
    assert_eq!(seen[2].body["params"], json!({"name": "create_issue", "arguments": {"title": "Broken"}}));
    assert_eq!(seen[2].authorization.as_deref(), Some(format!("Bearer {GITHUB_TOKEN}").as_str()));
    assert_eq!(seen[2].session.as_deref(), Some("s1"));

    // A second call uses the same session; a server's own error comes back as it came, and is not the door's.
    github.set(|state| state.calls = Calls::Error);
    let answer = call(&door, "github__create_issue", json!({})).await;
    assert_eq!(answer["error"], json!({"code": -32000, "message": "no such repo"}));
    assert_eq!(github.methods().len(), 4, "no new session");
    let usage = door.end().await;
    assert_eq!(tool_usage(&usage, "github/create_issue"), (2, 0));
}

#[tokio::test]
async fn an_sse_answer_is_read_to_its_response() {
    let github = Fake::github().await;
    github.set(|state| state.calls = Calls::Sse);
    let door = serve(config(json!([github_entry(&github, &["create_issue"])]))).await;
    let answer = call(&door, "github__create_issue", json!({"title": "x"})).await;
    assert_eq!(answer["result"]["content"][0]["text"], "create_issue {\"title\":\"x\"}");
    assert!(answer.get("method").is_none(), "the notification is dropped: {answer}");
    door.end().await;
}

#[tokio::test]
async fn a_server_without_a_credential_is_called_without_authorization() {
    let docs = Fake::docs().await;
    let door = serve(config(json!([docs_entry(&docs)]))).await;
    assert_eq!(names(&rpc(&door, "tools/list", json!({})).await), ["docs__search"]);
    call(&door, "docs__search", json!({"q": "door"})).await;
    let seen = docs.seen();
    assert_eq!(seen.len(), 4);
    assert!(seen.iter().all(|seen| seen.authorization.is_none()), "{seen:?}");
    door.end().await;
}

#[tokio::test]
async fn a_tool_outside_the_list_is_refused_and_counted() {
    let github = Fake::github().await;
    let door = serve(config(json!([github_entry(&github, &["create_issue"])]))).await;
    for name in ["github__list_repos", "create_issue", "other__create_issue", "github_create_issue", ""] {
        let answer = call(&door, name, json!({})).await;
        assert_eq!(answer["error"]["code"], -32602, "{name}: {answer}");
    }
    let answer = rpc(&door, "tools/call", json!({})).await;
    assert_eq!(answer["error"]["code"], -32602, "no name: {answer}");
    assert!(github.seen().is_empty());
    let usage = door.end().await;
    assert_eq!(usage.refusals, BTreeMap::from([("mcpTool".to_owned(), 6)]));
    assert_eq!(usage.mcp, Some(BTreeMap::new()));
}

#[tokio::test]
async fn no_token_is_401_and_the_endpoint_is_mcp_only() {
    let door = serve(config(json!([docs_entry(&Fake::docs().await)]))).await;
    let client = reqwest::Client::new();
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    let mcp = format!("{}/mcp", door.url);
    for request in [
        client.post(&mcp).json(&ping),
        client.post(&mcp).bearer_auth("another").json(&ping),
        client.post(&mcp).header("x-api-key", TOKEN).json(&ping),
    ] {
        assert_eq!(request.send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }
    let get = client.get(&mcp).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(get.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(get.headers()["allow"], "POST");
    let unknown = rpc(&door, "resources/list", json!({})).await;
    assert_eq!(unknown["error"]["code"], -32601);
    let large = client.post(&mcp).bearer_auth(TOKEN).body(vec![b' '; (4 << 20) + 1]).send().await.unwrap();
    assert_eq!(large.status(), StatusCode::PAYLOAD_TOO_LARGE);
    // A version the door does not speak is answered by the method, as if absent: the pinned Claude Code's first
    // request, `server/discover` asking `2025-11-25`, is `-32601`, and a ping is answered.
    let discover = json!({"jsonrpc": "2.0", "id": 2, "method": "server/discover", "params": {}});
    let version = client.post(&mcp).bearer_auth(TOKEN).header("mcp-protocol-version", "2025-11-25").json(&discover);
    let answer = version.send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.json::<Value>().await.unwrap()["error"]["code"], -32601);
    let version = client.post(&mcp).bearer_auth(TOKEN).header("mcp-protocol-version", "2024-11-05").json(&ping);
    let answer = version.send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.json::<Value>().await.unwrap()["result"], json!({}));
    let other = client.post(format!("{}/v1/files", door.url)).header("x-api-key", TOKEN).json(&ping);
    assert_eq!(other.send().await.unwrap().status(), StatusCode::NOT_FOUND, "another path is still 404");
    let usage = door.end().await;
    let expected = BTreeMap::from([("mcpToken".to_owned(), 3), ("body".to_owned(), 1), ("path".to_owned(), 1)]);
    assert_eq!(usage.refusals, expected, "405, -32601 and the version counted nowhere");
}

#[tokio::test]
async fn a_session_the_server_forgot_is_opened_again_once() {
    let github = Fake::github().await;
    let door = serve(config(json!([github_entry(&github, &["create_issue"])]))).await;
    call(&door, "github__create_issue", json!({})).await;
    github.set(|state| state.valid = None);
    let answer = call(&door, "github__create_issue", json!({"n": 2})).await;
    assert_eq!(answer["result"]["content"][0]["text"], "create_issue {\"n\":2}");
    let seen = github.seen();
    let tail: Vec<_> = seen[3..].iter().map(|seen| (seen.method.as_str(), seen.session.as_deref())).collect();
    assert_eq!(
        tail,
        [
            ("tools/call", Some("s1")),
            ("initialize", None),
            ("notifications/initialized", Some("s2")),
            ("tools/call", Some("s2"))
        ]
    );

    // A server that forgets every session gets the call twice, then the door gives up.
    github.set(|state| state.calls = Calls::Forgets);
    let before = github.seen().len();
    let why = tool_error(&call(&door, "github__create_issue", json!({})).await);
    assert!(why.contains("404"), "{why}");
    let methods = github.methods()[before..].to_vec();
    assert_eq!(methods, ["tools/call", "initialize", "notifications/initialized", "tools/call"]);
    let usage = door.end().await;
    assert_eq!(tool_usage(&usage, "github/create_issue"), (3, 1));
}

#[tokio::test]
async fn a_slow_server_ends_the_call_as_a_tool_error_at_the_limit() {
    let github = Fake::github().await;
    github.set(|state| state.calls = Calls::Hang);
    let config = config(json!([github_entry(&github, &["create_issue"])]));
    let door = serve_timed(config, |door| door.with_mcp_times(LIST_TIME, CALL_TIME)).await;
    let start = std::time::Instant::now();
    let why = tool_error(&call(&door, "github__create_issue", json!({})).await);
    assert!(start.elapsed() >= CALL_TIME, "{:?}", start.elapsed());
    assert!(why.contains("did not answer within 0.4 seconds"), "{why}");
    let usage = door.end().await;
    assert_eq!(tool_usage(&usage, "github/create_issue"), (1, 1));
}

#[tokio::test]
async fn a_redirect_or_a_large_answer_is_a_tool_error() {
    let github = Fake::github().await;
    let elsewhere = Fake::github().await;
    github.set(|state| state.calls = Calls::Redirect(elsewhere.url.clone()));
    let door = serve(config(json!([github_entry(&github, &["create_issue"])]))).await;
    let why = tool_error(&call(&door, "github__create_issue", json!({})).await);
    assert!(why.contains("redirect"), "{why}");
    assert!(elsewhere.seen().is_empty(), "the credential went to another URL");
    github.set(|state| state.calls = Calls::Large);
    let why = tool_error(&call(&door, "github__create_issue", json!({})).await);
    assert!(why.contains("over 4 MiB"), "{why}");
    let usage = door.end().await;
    assert_eq!(tool_usage(&usage, "github/create_issue"), (2, 2));
}

#[tokio::test]
async fn an_unreachable_server_is_a_tool_error() {
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    // Some providers put a key in the URL's path: the tool error holds no part of it.
    let url = format!("http://{}/mcp/sk-secret-one", closed.local_addr().unwrap());
    drop(closed);
    let servers = json!([{"name": "closed", "url": url, "tools": ["search"]},
        {"name": "nowhere", "url": "https://nowhere.invalid/mcp/sk-secret-two", "tools": ["search"]}]);
    let door = serve(config(servers)).await;
    for name in ["closed__search", "nowhere__search"] {
        let why = tool_error(&call(&door, name, json!({})).await);
        assert!(why.contains("cannot reach the server: "), "{name}: {why}");
        assert!(!why.contains("sk-secret") && !why.contains("/mcp/"), "{name}: {why}");
    }
    let usage = door.end().await;
    assert_eq!(tool_usage(&usage, "closed/search"), (1, 1));
    assert_eq!(tool_usage(&usage, "nowhere/search"), (1, 1));
}

#[tokio::test]
async fn the_ninth_call_waits_for_a_place() {
    let github = Fake::github().await;
    github.set(|state| state.calls = Calls::Gated);
    let door = serve(config(json!([github_entry(&github, &["create_issue"])]))).await;
    let calls: Vec<_> = (0..=MCP_PLACES)
        .map(|n| {
            let (client, url) = (door.client.clone(), door.url.clone());
            tokio::spawn(async move {
                let body = json!({"jsonrpc": "2.0", "id": n, "method": "tools/call",
                    "params": {"name": "github__create_issue", "arguments": {"n": n}}});
                post(&client, &url, &body).await
            })
        })
        .collect();
    // A call can be waiting at the door before the admitted calls reach GitHub.
    let sent = || github.methods().iter().filter(|method| *method == "tools/call").count();
    tokio::time::timeout(Duration::from_secs(5), async {
        door.waiting_reaches(1).await;
        while sent() < MCP_PLACES {
            github.gated_call.notified().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{} calls reached GitHub, {} wait at the door", sent(), door.door.mcp_waiting()));
    assert_eq!(sent(), MCP_PLACES);
    assert_eq!(door.door.mcp_waiting(), 1);
    github.gate.add_permits(MCP_PLACES + 1);
    for call in calls {
        let (status, answer) = call.await.unwrap();
        assert_eq!(status, StatusCode::OK);
        assert!(answer["result"]["content"].is_array(), "{answer}");
    }
    let usage = door.end().await;
    assert_eq!(tool_usage(&usage, "github/create_issue"), (MCP_PLACES as u64 + 1, 0));
}

#[tokio::test]
async fn at_the_stop_no_call_starts_and_one_under_way_ends() {
    let github = Fake::github().await;
    github.set(|state| state.calls = Calls::Gated);
    let door = serve(config(json!([github_entry(&github, &["create_issue"])]))).await;
    let calls: Vec<_> = (0..=MCP_PLACES)
        .map(|n| {
            let (client, url) = (door.client.clone(), door.url.clone());
            tokio::spawn(async move {
                let body = json!({"jsonrpc": "2.0", "id": n, "method": "tools/call",
                    "params": {"name": "github__create_issue"}});
                post(&client, &url, &body).await
            })
        })
        .collect();
    door.waiting_reaches(1).await;
    let Served { stop, served, out, .. } = door;
    let _ = stop.send(());
    let mut statuses = Vec::new();
    // The one that waits answers 503 at once; the gates open within the grace, so those under way end.
    for _ in 0..50 {
        if github.methods().iter().filter(|method| *method == "tools/call").count() == MCP_PLACES {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    github.gate.add_permits(MCP_PLACES);
    for call in calls {
        statuses.push(call.await.unwrap().0);
    }
    statuses.sort();
    let mut expected = vec![StatusCode::OK; MCP_PLACES];
    expected.push(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(statuses, expected);
    let usage = served.await.unwrap().unwrap();
    assert_eq!(usage.refusals["stopping"], 1);
    assert_eq!(tool_usage(&usage, "github/create_issue"), (MCP_PLACES as u64, 0));
    drop(out);
}

#[tokio::test]
async fn the_usage_has_mcp_before_ready_and_none_without_a_server() {
    let door = serve(config(json!([docs_entry(&Fake::docs().await)]))).await;
    let path = door.out.path().join("usage.json");
    let mut written = None;
    for _ in 0..500 {
        written = std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        if written.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(written.unwrap()["mcp"], json!({}));
    door.end().await;
    let without = serve(config(json!([]))).await;
    assert_eq!(without.end().await.mcp, None);
}

#[tokio::test]
async fn a_call_still_under_way_after_the_stop_grace_is_counted_as_an_error() {
    let github = Fake::github().await;
    github.set(|state| state.calls = Calls::Hang);
    let door = serve(config(json!([github_entry(&github, &["create_issue"])]))).await;
    let (client, url) = (door.client.clone(), door.url.clone());
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "github__create_issue"}});
    let _hanging = tokio::spawn(async move { post(&client, &url, &body).await });
    for _ in 0..500 {
        if github.methods().contains(&"tools/call".to_owned()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let start = std::time::Instant::now();
    let usage = door.end().await;
    assert!(start.elapsed() >= Duration::from_secs(5), "the grace: {:?}", start.elapsed());
    assert_eq!(tool_usage(&usage, "github/create_issue"), (1, 1));
}

#[tokio::test]
async fn a_call_whose_client_goes_away_is_no_error() {
    let github = Fake::github().await;
    github.set(|state| state.calls = Calls::Gated);
    let door = serve(config(json!([github_entry(&github, &["create_issue"])]))).await;
    let (client, url) = (door.client.clone(), door.url.clone());
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "github__create_issue"}});
    let gone = tokio::spawn(async move { post(&client, &url, &body).await });
    for _ in 0..500 {
        if github.methods().contains(&"tools/call".to_owned()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    gone.abort();
    let _ = gone.await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let usage = door.end().await;
    assert_eq!(tool_usage(&usage, "github/create_issue"), (1, 0));
}
