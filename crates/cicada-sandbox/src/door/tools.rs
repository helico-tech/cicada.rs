//! The door's MCP endpoint (ADR 0097, part 7): MCP over streamable HTTP at `/mcp` behind the run token. It lists the
//! run's tools of the remote servers its config names, each as `<server>__<tool>` with the server's own definition,
//! and sends each call to its server with the server's credential, which the agent never sees.
//!
//! It answers JSON only, and sends nothing unasked: no `GET` stream and no session of its own, as it serves one run.
//! Toward each server it keeps one MCP session for the run, opened on first use, and opened again once per request
//! when the server answers `404` to it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{ACCEPT, ALLOW, AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use http_body_util::{BodyExt, LengthLimitError, Limited};
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;
use tokio::task::JoinSet;

use super::McpServer;
use super::count::Sse;
use super::server::{Run, logged, take_place_in};

/// The path of the door's MCP endpoint.
pub(super) const PATH: &str = "/mcp";

/// The MCP versions the door speaks, its own first: it answers a client's `initialize` in the one the client asks,
/// when it is one of these, else in its own, and refuses a server that answers another.
const VERSIONS: [&str; 2] = ["2025-06-18", "2025-03-26"];

/// The most bytes of a request to the endpoint and of a server's answer: 4 MiB.
const MAX_MESSAGE: usize = 4 << 20;

/// How long a tool call may take, its server's session opened again included.
pub(super) const CALL_TIME: Duration = Duration::from_secs(120);

/// How long the servers whose tools the door does not hold yet have to list them, all at once.
pub(super) const LIST_TIME: Duration = Duration::from_secs(30);

/// The most pages of a server's `tools/list` the door reads.
const LIST_PAGES: usize = 10;

/// The header of an MCP session's id.
const SESSION_ID: HeaderName = HeaderName::from_static("mcp-session-id");

/// The header of the MCP version of a session.
const PROTOCOL_VERSION: HeaderName = HeaderName::from_static("mcp-protocol-version");

/// The methods the log line shows as they are.
const METHODS: [&str; 5] = ["initialize", "notifications/initialized", "ping", "tools/list", "tools/call"];

/// JSON-RPC's error codes the door answers with.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const NO_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// One remote MCP server of the run: its name, URL and credential, the tools the run may call, its session, and the
/// run's tools it listed.
pub(super) struct Remote {
    name: String,
    url: String,
    /// `Bearer` and the credential, marked sensitive; none for a server without a credential file.
    credential: Option<HeaderValue>,
    tools: Vec<String>,
    session: Mutex<Option<Session>>,
    /// The sessions opened, which numbers each.
    sessions: AtomicU64,
    /// The ids of the door's requests to the server.
    ids: AtomicU64,
    /// The run's tools as the server defined them, under the door's names, once it listed them; kept for the run.
    listed: Mutex<Option<Vec<Value>>>,
}

/// An MCP session with a server: its id, none when the server keeps none, its version, and its number.
#[derive(Clone)]
struct Session {
    id: Option<HeaderValue>,
    version: HeaderValue,
    number: u64,
}

/// A server's answer to a request: its result, or its JSON-RPC error, as they came.
enum Reply {
    Result(Value),
    Error(Value),
}

/// Why a request to a server failed: it answered `404` to the session, or another cause.
enum Failure {
    Gone,
    Other(String),
}

impl Remote {
    /// The checked `server`, with its credential read from the input folder `input` when it has a file: `Err` with
    /// why, when the file cannot be read, is empty once trimmed, or does not fit a header.
    pub(super) fn open(server: &McpServer, input: &Path) -> Result<Remote, String> {
        let credential = server.credential_path(input).map(|path| credential(&path)).transpose()?;
        Ok(Remote {
            name: server.name.clone(),
            url: server.url.clone(),
            credential,
            tools: server.tools.clone(),
            session: Mutex::new(None),
            sessions: AtomicU64::new(0),
            ids: AtomicU64::new(0),
            listed: Mutex::new(None),
        })
    }

    /// The request ids to the server, from 1.
    fn next_id(&self) -> u64 {
        self.ids.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// The session, opened when there is none; the requests that need it meanwhile wait for it.
    async fn session(&self, client: &reqwest::Client) -> Result<Session, String> {
        let mut current = self.session.lock().await;
        if let Some(session) = &*current {
            return Ok(session.clone());
        }
        let opened = self.initialize(client).await?;
        *current = Some(opened.clone());
        Ok(opened)
    }

    /// Drops `gone` as the session, unless another replaced it already.
    async fn forget(&self, gone: &Session) {
        let mut current = self.session.lock().await;
        if current.as_ref().is_some_and(|session| session.number == gone.number) {
            *current = None;
        }
    }

    /// Opens a session: `initialize`, then `notifications/initialized`.
    async fn initialize(&self, client: &reqwest::Client) -> Result<Session, String> {
        let id = self.next_id();
        let client_info = json!({"name": "cicada-door", "version": env!("CARGO_PKG_VERSION")});
        let params = json!({"protocolVersion": VERSIONS[0], "capabilities": {}, "clientInfo": client_info});
        let body = json!({"jsonrpc": "2.0", "id": id, "method": "initialize", "params": params});
        let response = self.send(client, None, &body).await.map_err(Failure::why)?;
        let session_id = response.headers().get(SESSION_ID).cloned();
        let result = match read_reply(response, id).await? {
            Reply::Result(result) => result,
            Reply::Error(error) => return Err(format!("the server refused initialize: {}", brief(&error))),
        };
        let asked = result.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
        let Some(version) = VERSIONS.iter().find(|version| **version == asked) else {
            return Err(format!("the server speaks MCP {}, which the door does not", logged(asked, false)));
        };
        let number = self.sessions.fetch_add(1, Ordering::Relaxed) + 1;
        let session = Session { id: session_id, version: HeaderValue::from_static(version), number };
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        self.send(client, Some(&session), &initialized).await.map_err(Failure::why)?;
        Ok(session)
    }

    /// Posts `body` to the server with its credential, in `session`: the answer once its status is 2xx; `Gone` for a
    /// `404` to a session's id, as the server ran nothing; a redirect is not followed.
    async fn send(
        &self,
        client: &reqwest::Client,
        session: Option<&Session>,
        body: &Value,
    ) -> Result<reqwest::Response, Failure> {
        let mut request = client
            .post(&self.url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(body.to_string());
        if let Some(credential) = &self.credential {
            request = request.header(AUTHORIZATION, credential.clone());
        }
        if let Some(session) = session {
            request = request.header(PROTOCOL_VERSION, session.version.clone());
            if let Some(id) = &session.id {
                request = request.header(SESSION_ID, id.clone());
            }
        }
        let response = request
            .send()
            .await
            .map_err(|why| Failure::Other(format!("the door cannot reach the server: {}", cause(why))))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND && session.is_some_and(|session| session.id.is_some()) {
            return Err(Failure::Gone);
        }
        if status.is_redirection() {
            return Err(Failure::Other(format!(
                "the server answered a redirect, {status}, which the door does not follow"
            )));
        }
        if !status.is_success() {
            return Err(Failure::Other(format!("the server answered {status}")));
        }
        Ok(response)
    }

    /// Sends the request `method` with `params` in the session, and opens a new session and sends it again, once, when
    /// the server answers `404` to the session.
    async fn request(&self, client: &reqwest::Client, method: &str, params: Value) -> Result<Reply, String> {
        let mut again = true;
        loop {
            let session = self.session(client).await?;
            let id = self.next_id();
            let body = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
            match self.send(client, Some(&session), &body).await {
                Ok(response) => return read_reply(response, id).await,
                Err(Failure::Gone) if again => {
                    again = false;
                    eprintln!(
                        "cicada-sandbox door: the MCP server {} forgot its session; the door opens a new one",
                        self.name
                    );
                    self.forget(&session).await;
                }
                Err(failure) => return Err(failure.why()),
            }
        }
    }

    /// The run's tools of this server under the door's names, with the server's own definitions: listed once, at most
    /// [`LIST_PAGES`] pages, and kept for the run. A tool of the run the server does not offer is left out, logged.
    async fn list(&self, client: &reqwest::Client) -> Result<Vec<Value>, String> {
        let mut listed = self.listed.lock().await;
        if let Some(tools) = &*listed {
            return Ok(tools.clone());
        }
        let mut offered = Vec::new();
        let mut cursor: Option<Value> = None;
        for _ in 0..LIST_PAGES {
            let params = cursor.take().map_or_else(|| json!({}), |cursor| json!({"cursor": cursor}));
            let result = match self.request(client, "tools/list", params).await? {
                Reply::Result(result) => result,
                Reply::Error(error) => return Err(format!("the server refused tools/list: {}", brief(&error))),
            };
            if let Some(tools) = result.get("tools").and_then(Value::as_array) {
                offered.extend(tools.iter().cloned());
            }
            cursor = result.get("nextCursor").filter(|cursor| cursor.is_string()).cloned();
            if cursor.is_none() {
                break;
            }
        }
        let mut tools = Vec::new();
        for tool in &self.tools {
            match offered.iter().find(|offer| offer.get("name").and_then(Value::as_str) == Some(tool.as_str())) {
                Some(Value::Object(definition)) => {
                    let mut definition = definition.clone();
                    definition.insert("name".to_owned(), Value::String(format!("{}__{tool}", self.name)));
                    tools.push(Value::Object(definition));
                }
                _ => eprintln!(
                    "cicada-sandbox door: the MCP server {} offers no tool {tool}; it is left out of the run's tools",
                    self.name
                ),
            }
        }
        *listed = Some(tools.clone());
        Ok(tools)
    }
}

/// The credential of the file `path` as `Authorization: Bearer`, its trailing whitespace trimmed, marked sensitive.
fn credential(path: &Path) -> Result<HeaderValue, String> {
    let credential = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read the credential file {}: {error}", path.display()))?;
    let credential = credential.trim_end();
    if credential.is_empty() {
        return Err(format!("the credential file {} is empty", path.display()));
    }
    let mut value = HeaderValue::from_str(&format!("Bearer {credential}"))
        .map_err(|_| format!("the credential in {} does not fit a header", path.display()))?;
    value.set_sensitive(true);
    Ok(value)
}

impl Failure {
    fn why(self) -> String {
        match self {
            Failure::Gone => "the server answered 404 to its session".to_owned(),
            Failure::Other(why) => why,
        }
    }
}

/// Reads a server's answer, JSON or an SSE stream read until the response with `id`, at most [`MAX_MESSAGE`] bytes;
/// the stream's other messages are dropped.
async fn read_reply(mut response: reqwest::Response, id: u64) -> Result<Reply, String> {
    let stream = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
    let mut read = 0;
    let mut sse = Sse::default();
    let mut body = Vec::new();
    while let Some(bytes) =
        response.chunk().await.map_err(|why| format!("the server's answer broke off: {}", cause(why)))?
    {
        read += bytes.len();
        if read > MAX_MESSAGE {
            return Err(format!("the server's answer is over {} MiB", MAX_MESSAGE >> 20));
        }
        if stream {
            for data in sse.feed(&bytes) {
                if let Some(reply) = serde_json::from_str(&data).ok().and_then(|message| reply_of(message, id)) {
                    return Ok(reply);
                }
            }
        } else {
            body.extend_from_slice(&bytes);
        }
    }
    if stream {
        return Err("the server's stream ended without its answer".to_owned());
    }
    let message = serde_json::from_slice(&body).map_err(|why| format!("the server's answer is not JSON: {why}"))?;
    reply_of(message, id).ok_or_else(|| "the server's answer is not a response to the door's request".to_owned())
}

/// `message` as the response to the request `id`, or none when it is not.
fn reply_of(message: Value, id: u64) -> Option<Reply> {
    let Value::Object(mut message) = message else { return None };
    if message.get("id") != Some(&json!(id)) {
        return None;
    }
    if let Some(error) = message.remove("error") {
        return Some(Reply::Error(error));
    }
    message.remove("result").map(Reply::Result)
}

/// A server's JSON-RPC error, short and escaped, for a log line or a message: its code as it is when it is a whole
/// number, else escaped and cut as its message is.
fn brief(error: &Value) -> String {
    let code = match error.get("code") {
        Some(Value::Number(code)) if code.is_i64() => code.to_string(),
        Some(code) => logged(&code.to_string(), false),
        None => "-".to_owned(),
    };
    let message = error.get("message").and_then(Value::as_str).unwrap_or_default();
    format!("{code} {}", logged(message, false))
}

/// A reqwest error without its URL, whose path may hold a key, and with its causes, for a log line or a tool error.
fn cause(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut text = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(why) = source {
        text.push_str(": ");
        text.push_str(&why.to_string());
        source = why.source();
    }
    text
}

/// A request to `/mcp`, with one line on stderr: the method, what it asked, the status and, for a call that failed,
/// why.
pub(super) async fn handle(run: &Arc<Run>, request: Request) -> Response {
    let method = request.method().clone();
    let known = [Method::POST, Method::GET, Method::DELETE].contains(&method);
    let shown = logged(method.as_str(), known);
    let (response, asked, note) = answer(run, request).await;
    eprintln!("cicada-sandbox door: {shown} {PATH}{asked} {}{note}", response.status().as_u16());
    response
}

/// The answer to a request to `/mcp`, what it asked for the log, and a note on how a call ended.
async fn answer(run: &Arc<Run>, request: Request) -> (Response, String, String) {
    let plain = |response| (response, String::new(), String::new());
    if !authorised(&run.door.file().token, request.headers()) {
        run.account(|ledger| ledger.refuse("mcpToken"));
        let message = "the run token is missing or wrong; the door's MCP endpoint takes it as Authorization: Bearer";
        return plain(failed(StatusCode::UNAUTHORIZED, INVALID_REQUEST, message));
    }
    if request.method() != Method::POST {
        let mut response =
            failed(StatusCode::METHOD_NOT_ALLOWED, INVALID_REQUEST, "the door's MCP endpoint takes POST");
        response.headers_mut().insert(ALLOW, HeaderValue::from_static("POST"));
        return plain(response);
    }
    if let Some(version) = request.headers().get(PROTOCOL_VERSION)
        && !VERSIONS.iter().any(|known| version.as_bytes() == known.as_bytes())
    {
        let message = format!(
            "the door speaks MCP {}, not the version of the MCP-Protocol-Version header",
            VERSIONS.join(" and ")
        );
        return plain(failed(StatusCode::BAD_REQUEST, INVALID_REQUEST, &message));
    }
    let bytes = match Limited::new(request.into_body(), MAX_MESSAGE).collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(why) => {
            run.account(|ledger| ledger.refuse("body"));
            let response = if why.downcast_ref::<LengthLimitError>().is_some() {
                let message = format!("the body is over {MAX_MESSAGE} bytes");
                failed(StatusCode::PAYLOAD_TOO_LARGE, INVALID_REQUEST, &message)
            } else {
                failed(StatusCode::BAD_REQUEST, INVALID_REQUEST, &format!("the body cannot be read: {why}"))
            };
            return plain(response);
        }
    };
    let message = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(message)) => message,
        Ok(_) => {
            run.account(|ledger| ledger.refuse("body"));
            let message = "the body is not one JSON-RPC message; the door takes no batch";
            return plain(failed(StatusCode::BAD_REQUEST, INVALID_REQUEST, message));
        }
        Err(why) => {
            run.account(|ledger| ledger.refuse("body"));
            let message = format!("the body is not JSON: {why}");
            return plain(failed(StatusCode::BAD_REQUEST, PARSE_ERROR, &message));
        }
    };
    let rpc_method = message.get("method").and_then(Value::as_str).unwrap_or_default();
    let asked = if rpc_method.is_empty() {
        String::new()
    } else {
        format!(" {}", logged(rpc_method, METHODS.contains(&rpc_method)))
    };
    // A notification, or a response to a request the door never sent: accepted, with nothing to answer.
    let Some(id) = message.get("id").cloned().filter(|_| !rpc_method.is_empty()) else {
        return (StatusCode::ACCEPTED.into_response(), asked, String::new());
    };
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let response = match rpc_method {
        "initialize" => result(&id, initialized(&params)),
        "ping" => result(&id, json!({})),
        "tools/list" => result(&id, json!({"tools": list(run).await})),
        "tools/call" => return call(run, id, &params, asked).await,
        _ => rpc_error(&id, json!({"code": NO_METHOD, "message": "the door serves no such method"})),
    };
    (response, asked, String::new())
}

/// Whether `headers` carry the run token as `Authorization: Bearer`, on every such header they have; compared in
/// constant time.
fn authorised(token: &str, headers: &HeaderMap) -> bool {
    let mut seen = false;
    for value in headers.get_all(AUTHORIZATION) {
        seen = true;
        let Some(bearer) = value.as_bytes().strip_prefix(b"Bearer ") else { return false };
        if !bool::from(bearer.ct_eq(token.as_bytes())) {
            return false;
        }
    }
    seen
}

/// The result of `initialize`: the version the client asked when the door speaks it, else the door's own, and the
/// tools as its only capability.
fn initialized(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = VERSIONS.iter().find(|version| Some(**version) == asked).unwrap_or(&VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": "cicada-door", "version": env!("CARGO_PKG_VERSION")},
    })
}

/// The run's tools of every server, in the config's order: the servers whose tools the door does not hold yet are
/// asked all at once, within [`LIST_TIME`]; one that fails is left out, logged, and asked again at the next list.
async fn list(run: &Run) -> Vec<Value> {
    let list_time = run.door.mcp_times().0;
    let deadline = tokio::time::Instant::now() + list_time;
    let count = run.door.remotes().len();
    let mut tasks = JoinSet::new();
    let mut servers = HashMap::new();
    for at in 0..count {
        let door = run.door.clone();
        let task = tasks.spawn(async move {
            let remote = &door.remotes()[at];
            (at, tokio::time::timeout_at(deadline, remote.list(door.client())).await)
        });
        servers.insert(task.id(), at);
    }
    let mut lists = vec![Vec::new(); count];
    while let Some(joined) = tasks.join_next().await {
        let (at, listed) = match joined {
            Ok(joined) => joined,
            Err(failed) => {
                let name = servers.get(&failed.id()).map_or("?", |at| run.door.remotes()[*at].name.as_str());
                eprintln!(
                    "cicada-sandbox door: warning: the list of the MCP server {name} failed: {failed}; it is left out"
                );
                continue;
            }
        };
        let why = match listed {
            Ok(Ok(tools)) => {
                lists[at] = tools;
                continue;
            }
            Ok(Err(why)) => why,
            Err(_) => format!("it did not list its tools within {} seconds", list_time.as_secs_f64()),
        };
        let name = &run.door.remotes()[at].name;
        eprintln!(
            "cicada-sandbox door: the MCP server {name} is left out of tools/list: {why}; asked again at the next"
        );
    }
    lists.concat()
}

/// A `tools/call`: a tool of the run's, a place, and the call sent to its server under the server's own name, within
/// [`CALL_TIME`]; the server's result or error as it came, or a tool error of the door's own naming the cause.
async fn call(run: &Arc<Run>, id: Value, params: &Value, asked: String) -> (Response, String, String) {
    let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
    let found = name.split_once("__").and_then(|(server, tool)| {
        let remote = run.door.remotes().iter().find(|remote| remote.name == server)?;
        remote.tools.iter().any(|known| known == tool).then_some((remote, tool))
    });
    let Some((remote, tool)) = found else {
        run.account(|ledger| ledger.refuse("mcpTool"));
        let message = format!("the run may not call the tool {}", logged(name, false));
        let response = rpc_error(&id, json!({"code": INVALID_PARAMS, "message": message}));
        return (response, format!("{asked} {}", logged(name, false)), String::new());
    };
    let asked = format!("{asked} {name}");
    let Some(place) = take_place_in(run, &run.mcp_places, run.door.mcp_waiting_count()).await else {
        run.account(|ledger| ledger.refuse("stopping"));
        return (
            failed(StatusCode::SERVICE_UNAVAILABLE, INVALID_REQUEST, "the door is stopping"),
            asked,
            String::new(),
        );
    };
    let key = format!("{}/{tool}", remote.name);
    let underway = Underway { run, id: run.account(|ledger| ledger.start_call(&key)) };
    let mut forwarded = Map::new();
    forwarded.insert("name".to_owned(), Value::String(tool.to_owned()));
    if let Some(arguments) = params.get("arguments") {
        forwarded.insert("arguments".to_owned(), arguments.clone());
    }
    let call_time = run.door.mcp_times().1;
    let called =
        tokio::time::timeout(call_time, remote.request(run.door.client(), "tools/call", forwarded.into())).await;
    drop(place);
    let why = match called {
        Ok(Ok(Reply::Result(answer))) => {
            underway.end(false);
            return (result(&id, answer), asked, String::new());
        }
        Ok(Ok(Reply::Error(error))) => {
            underway.end(false);
            let note = format!(" the server's error {}", brief(&error));
            return (rpc_error(&id, error), asked, note);
        }
        Ok(Err(why)) => why,
        Err(_) => format!("the server did not answer within {} seconds", call_time.as_secs_f64()),
    };
    underway.end(true);
    let text = format!("the door could not call {name}: {why}");
    let answer = json!({"content": [{"type": "text", "text": text}], "isError": true});
    (result(&id, answer), asked, format!(" error: {why}"))
}

/// A tool call under way in the ledger, until it ends; dropped with its client, it ends without an error. One still
/// under way when the door's stop grace ends is counted as an error there.
struct Underway<'a> {
    run: &'a Run,
    id: u64,
}

impl Underway<'_> {
    /// Ends the call, counted among its tool's errors when `error`.
    fn end(self, error: bool) {
        self.run.account(|ledger| ledger.end_call(self.id, error));
        std::mem::forget(self);
    }
}

impl Drop for Underway<'_> {
    fn drop(&mut self) {
        self.run.account(|ledger| ledger.end_call(self.id, false));
    }
}

/// A JSON-RPC response with `result`.
fn result(id: &Value, result: Value) -> Response {
    message(StatusCode::OK, json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// A JSON-RPC response with `error`.
fn rpc_error(id: &Value, error: Value) -> Response {
    message(StatusCode::OK, json!({"jsonrpc": "2.0", "id": id, "error": error}))
}

/// A refusal before the request was read as one: `status`, with a JSON-RPC error of `code` and no id.
fn failed(status: StatusCode, code: i64, text: &str) -> Response {
    message(status, json!({"jsonrpc": "2.0", "id": null, "error": {"code": code, "message": text}}))
}

fn message(status: StatusCode, body: Value) -> Response {
    (status, [(CONTENT_TYPE, "application/json")], Body::from(body.to_string())).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limits_are_30_seconds_for_the_list_and_120_for_a_call() {
        assert_eq!((LIST_TIME, CALL_TIME), (Duration::from_secs(30), Duration::from_secs(120)));
        assert_eq!(format!("{}", CALL_TIME.as_secs_f64()), "120", "the tool error says 120 seconds");
    }

    #[test]
    fn a_servers_error_is_cut_for_the_log_and_the_tool_error() {
        assert_eq!(brief(&json!({"code": -32000, "message": "no such repo"})), "-32000 \"no such repo\"");
        let long = "x".repeat(10_000);
        let cut = brief(&json!({"code": long, "message": long}));
        assert!(cut.len() < 200, "{} bytes", cut.len());
        assert!(!cut.contains('\n'));
        let lines = brief(&json!({"code": {"a": "b\nc"}, "message": "one\ntwo"}));
        assert!(!lines.contains('\n'), "{lines}");
        assert_eq!(brief(&json!({})), "- \"\"");
    }
}
