//! The app's own tools (ADR 0097, parts 7 and 9): a [`ToolProvider`] on the app's node, and the route of
//! [`AgentRuns::tools_router`](crate::AgentRuns::tools_router), `POST /agent-runs/{type}/{key}/mcp`, which serves its
//! tools as MCP over streamable HTTP to a run's door, behind a secret.

use std::fmt;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, Request, State};
use axum::http::header::{ALLOW, AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use cicada::{ActorAddress, ActorRef};
use cicada_actors::FlowRun;
use http_body_util::{BodyExt, LengthLimitError, Limited};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq;

use crate::run::{AgentRun, Runs};
use crate::secret::{SecretStore, check_secret_name, read_secret};

/// The most characters of a tool's name, as the catalog's.
const MAX_TOOL_CHARS: usize = 64;

/// The fewest characters of the route's secret once trimmed, as ADR 0087's tokens.
const MIN_SECRET_CHARS: usize = 32;

/// The MCP versions the route speaks, its own first, as the door's.
const VERSIONS: [&str; 2] = ["2025-06-18", "2025-03-26"];

/// How often the route logs that its secret is not usable, at most: once a minute, so requests cannot flood the log.
const UNUSABLE_LOG_EVERY: Duration = Duration::from_secs(60);

/// The most bytes of a request: 4 MiB, as the door's.
const MAX_MESSAGE: usize = 4 << 20;

/// JSON-RPC's error codes the route answers with.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const NO_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// The app's own tools, which its agents call through their doors (ADR 0097, parts 7 and 9): the host implements it
/// and serves it with [`AgentRuns::tools_router`](crate::AgentRuns::tools_router). It runs on the app's node, so a
/// tool may reach whatever the node reaches; the agent sees only the tool's definition and its answers.
///
/// **A call may arrive twice.** The door gives a call a time limit; an agent whose call ran past it may ask again,
/// while the first still runs. Keep each tool safe to repeat: a tool that changes something names the change by the
/// run and its own input, so a second call finds it done.
///
/// **The actors.** A provider that needs the actor system gets it when the host builds the provider inside
/// `App::http`'s closure, which hands the closure the system; a host without an `App` builds it after its
/// [`ActorSystem`](cicada::runtime::ActorSystem).
///
/// ```
/// use async_trait::async_trait;
/// use cicada_agents::{ToolCall, ToolDef, ToolError, ToolProvider};
/// use serde_json::{Value, json};
///
/// /// Looks up an order of the app's.
/// struct Orders;
///
/// #[async_trait]
/// impl ToolProvider for Orders {
///     fn tools(&self) -> Vec<ToolDef> {
///         let schema = json!({"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]});
///         vec![ToolDef::new("lookup", "The order of an id", schema).expect("a good name")]
///     }
///
///     async fn call(&self, call: ToolCall) -> Result<Value, ToolError> {
///         match call.input.get("id").and_then(Value::as_str) {
///             Some(id) => Ok(json!({"id": id, "state": "shipped", "askedBy": call.run.to_string()})),
///             None => Err(ToolError::new("lookup needs an id")),
///         }
///     }
/// }
///
/// assert!(ToolDef::new("look up", "", json!({"type": "object"})).is_err(), "a space is not in a name");
/// # let _ = Orders;
/// ```
#[async_trait]
pub trait ToolProvider: Send + Sync + 'static {
    /// The tools, each by its name, description and input schema. The route lists all of them; the door lists only
    /// those the run may call.
    fn tools(&self) -> Vec<ToolDef>;

    /// Runs `call`, a call of one of [`tools`](Self::tools): its value is the tool's answer, and an error is answered
    /// to the agent as the tool's error, with its text.
    async fn call(&self, call: ToolCall) -> Result<Value, ToolError>;
}

/// A tool of a [`ToolProvider`]: its name, its description and the JSON Schema of its input, as MCP's `tools/list`
/// gives them.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolDef {
    name: String,
    description: String,
    input_schema: Value,
}

impl ToolDef {
    /// The tool `name`, described by `description`, whose input `input_schema` describes: the JSON Schema of an
    /// object, as MCP asks. `Err` with why, unless the name is 1 to 64 of `A-Z a-z 0-9 _ -`, as the catalog's tool
    /// names.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: Value,
    ) -> Result<ToolDef, String> {
        let name = name.into();
        let fits = !name.is_empty()
            && name.len() <= MAX_TOOL_CHARS
            && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
        if !fits {
            return Err(format!("the tool {name:?} is not named by 1 to {MAX_TOOL_CHARS} of A-Z a-z 0-9 _ -"));
        }
        Ok(ToolDef { name, description: description.into(), input_schema })
    }

    /// The tool's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The tool's description.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The JSON Schema of the tool's input.
    pub fn input_schema(&self) -> &Value {
        &self.input_schema
    }
}

/// A call of a tool of a [`ToolProvider`]: the run that calls it, the tool's name, and its input.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ToolCall {
    /// The run's address, taken from the route's path: the door of that run, or whoever holds the route's secret.
    pub run: ActorAddress,
    /// The tool's name, one of the provider's.
    pub tool: String,
    /// The call's `arguments` as the agent gave them, unchecked against the tool's schema; `{}` without them.
    pub input: Value,
}

impl ToolCall {
    /// The call of `tool` by the run `run` with `input`, as the route makes it; for a provider's tests.
    pub fn new(run: ActorAddress, tool: impl Into<String>, input: Value) -> Self {
        ToolCall { run, tool: tool.into(), input }
    }
}

/// A tool's error: its text goes to the agent as the tool's answer, with `isError`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolError {
    message: String,
}

impl ToolError {
    /// The error `message`, which the agent reads: it names what went wrong, never a secret.
    pub fn new(message: impl Into<String>) -> Self {
        ToolError { message: message.into() }
    }

    /// Its text.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ToolError {}

/// What the route shares between its requests.
struct Route<R> {
    provider: Arc<dyn ToolProvider>,
    /// The secret's name in `secrets`.
    secret: String,
    secrets: Option<Arc<dyn SecretStore>>,
    /// When the route last logged that its secret is not usable.
    unusable_logged: Mutex<Option<tokio::time::Instant>>,
    runs: PhantomData<fn() -> R>,
}

impl<R> Route<R> {
    /// Whether to log now that the secret is not usable: the first time, then at most once per
    /// [`UNUSABLE_LOG_EVERY`].
    fn log_unusable(&self) -> bool {
        let now = tokio::time::Instant::now();
        let mut last = self.unusable_logged.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.is_some_and(|last| now.duration_since(last) < UNUSABLE_LOG_EVERY) {
            return false;
        }
        *last = Some(now);
        true
    }
}

/// The path's parameter, by name, so that a host may nest the router under a path with parameters of its own.
#[derive(Deserialize)]
struct KeyPath {
    key: String,
}

/// The router of `provider`'s tools for the runs `R`, behind the secret `secret` of `secrets`; without a store, it
/// answers `503` and logs an error now, as it does for a secret's name that `FolderSecrets` would refuse.
pub(crate) fn router<R: Runs>(
    provider: Arc<dyn ToolProvider>,
    secret: String,
    secrets: Option<Arc<dyn SecretStore>>,
) -> Router {
    if secrets.is_none() {
        tracing::error!(
            runs = R::TYPE,
            secret = %secret,
            "the app's tools answer every request 503: AgentRuns has no secret store (with_secrets) to read the \
             route's secret from"
        );
    }
    if let Err(why) = check_secret_name(&secret) {
        tracing::error!(runs = R::TYPE, secret = %secret, "the app's tools answer every request 503: the route's secret is {why}");
    }
    let route =
        Arc::new(Route::<R> { provider, secret, secrets, unusable_logged: Mutex::new(None), runs: PhantomData });
    Router::new().route(&format!("/agent-runs/{}/{{key}}/mcp", R::TYPE), any(handle::<R>)).with_state(route)
}

/// A request: the secret and the bearer, the method, the run, the body, then the JSON-RPC message.
async fn handle<R: Runs>(
    State(route): State<Arc<Route<R>>>,
    key: Result<Path<KeyPath>, PathRejection>,
    request: Request,
) -> Response {
    let secret = match usable_secret(route.secrets.as_deref(), &route.secret) {
        Ok(secret) => secret,
        Err(None) => return unavailable(),
        Err(Some(cause)) => {
            if route.log_unusable() {
                tracing::error!(
                    runs = R::TYPE,
                    %cause,
                    "the app's tools answer 503: the route's secret is not usable; logged at most once a minute"
                );
            }
            return unavailable();
        }
    };
    if !authorised(&secret, request.headers()) {
        let text = "the route's secret is missing or wrong; it takes it as Authorization: Bearer";
        return failed(StatusCode::UNAUTHORIZED, INVALID_REQUEST, text);
    }
    if request.method() != Method::POST {
        let mut response = failed(StatusCode::METHOD_NOT_ALLOWED, INVALID_REQUEST, "the app's tools take POST");
        response.headers_mut().insert(ALLOW, HeaderValue::from_static("POST"));
        return response;
    }
    // An `MCP-Protocol-Version` the route does not speak is answered by its method, as if absent, as the door does.
    // Decoded once by axum, as the transcript's key; one that does not decode, or that the run type refuses, is no run.
    let run = match key.ok().and_then(|Path(KeyPath { key })| FlowRun::<AgentRun<R>>::named(key).address().ok()) {
        Some(run) => run,
        None => {
            let text = format!("the key is not one the run type {} takes", R::TYPE);
            return failed(StatusCode::NOT_FOUND, INVALID_REQUEST, &text);
        }
    };
    let bytes = match Limited::new(request.into_body(), MAX_MESSAGE).collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(why) if why.downcast_ref::<LengthLimitError>().is_some() => {
            let text = format!("the body is over {MAX_MESSAGE} bytes");
            return failed(StatusCode::PAYLOAD_TOO_LARGE, INVALID_REQUEST, &text);
        }
        Err(why) => {
            return failed(StatusCode::BAD_REQUEST, INVALID_REQUEST, &format!("the body cannot be read: {why}"));
        }
    };
    let message = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(message)) => message,
        Ok(_) => {
            let text = "the body is not one JSON-RPC message; the app's tools take no batch";
            return failed(StatusCode::BAD_REQUEST, INVALID_REQUEST, text);
        }
        Err(why) => return failed(StatusCode::BAD_REQUEST, PARSE_ERROR, &format!("the body is not JSON: {why}")),
    };
    answer(route.provider.as_ref(), run, &message).await
}

/// The secret, trimmed at both ends: `Err(None)` without a store, which the router logged when built; `Err` with the
/// cause, never the value, when the store fails, has no such secret, or holds one under 32 characters.
fn usable_secret(store: Option<&dyn SecretStore>, name: &str) -> Result<Vec<u8>, Option<String>> {
    if store.is_none() {
        return Err(None);
    }
    let secret = read_secret(store, name).map_err(Some)?;
    let trimmed = secret.expose().trim_ascii();
    if String::from_utf8_lossy(trimmed).chars().count() < MIN_SECRET_CHARS {
        return Err(Some(format!("the secret {name:?} is under {MIN_SECRET_CHARS} characters once trimmed")));
    }
    Ok(trimmed.to_vec())
}

/// Whether `headers` carry `secret` as `Authorization: Bearer`, on every such header they have; compared in constant
/// time, as the door's run token.
fn authorised(secret: &[u8], headers: &HeaderMap) -> bool {
    let mut seen = false;
    for value in headers.get_all(AUTHORIZATION) {
        seen = true;
        let Some(bearer) = value.as_bytes().strip_prefix(b"Bearer ") else { return false };
        if !bool::from(bearer.ct_eq(secret)) {
            return false;
        }
    }
    seen
}

/// The answer to the JSON-RPC `message` of the run `run`.
async fn answer(provider: &dyn ToolProvider, run: ActorAddress, message: &Map<String, Value>) -> Response {
    let method = message.get("method").and_then(Value::as_str).unwrap_or_default();
    // A notification, `notifications/initialized` included, or a response to a request the route never sent:
    // accepted, with nothing to answer.
    let Some(id) = message.get("id").cloned().filter(|_| !method.is_empty()) else {
        return StatusCode::ACCEPTED.into_response();
    };
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "initialize" => result(&id, initialized(&params)),
        "ping" => result(&id, json!({})),
        "tools/list" => result(&id, json!({"tools": provider.tools().iter().map(listed).collect::<Vec<_>>()})),
        "tools/call" => call(provider, run, &id, &params).await,
        _ => rpc_error(&id, NO_METHOD, "the app's tools serve no such method"),
    }
}

/// The result of `initialize`: the version the client asked when the route speaks it, else its own, and the tools as
/// its only capability.
fn initialized(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = VERSIONS.iter().find(|version| Some(**version) == asked).unwrap_or(&VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": "cicada-app-tools", "version": env!("CARGO_PKG_VERSION")},
    })
}

/// A tool as `tools/list` gives it.
fn listed(tool: &ToolDef) -> Value {
    json!({"name": tool.name, "description": tool.description, "inputSchema": tool.input_schema})
}

/// A `tools/call`: a tool the provider has, called with the run; its value as a text content, and as
/// `structuredContent` when it is an object; its error as a tool error.
async fn call(provider: &dyn ToolProvider, run: ActorAddress, id: &Value, params: &Value) -> Response {
    let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
    if !provider.tools().iter().any(|tool| tool.name == name) {
        return rpc_error(id, INVALID_PARAMS, &format!("the app has no tool {name:?}"));
    }
    let input = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    match provider.call(ToolCall::new(run, name, input)).await {
        Ok(value) => {
            let text = match &value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let mut answer = json!({"content": [{"type": "text", "text": text}]});
            if value.is_object() {
                answer["structuredContent"] = value;
            }
            result(id, answer)
        }
        Err(error) => result(id, json!({"content": [{"type": "text", "text": error.message}], "isError": true})),
    }
}

/// A `503`: the route has no usable secret.
fn unavailable() -> Response {
    failed(
        StatusCode::SERVICE_UNAVAILABLE,
        INVALID_REQUEST,
        "the app's tools have no usable secret; see the node's log",
    )
}

/// A JSON-RPC response with `result`.
fn result(id: &Value, result: Value) -> Response {
    message(StatusCode::OK, json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// A JSON-RPC response with the error `code` and `text`.
fn rpc_error(id: &Value, code: i64, text: &str) -> Response {
    message(StatusCode::OK, json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}}))
}

/// A refusal before the request was read as one: `status`, with a JSON-RPC error of `code` and no id.
fn failed(status: StatusCode, code: i64, text: &str) -> Response {
    message(status, json!({"jsonrpc": "2.0", "id": null, "error": {"code": code, "message": text}}))
}

fn message(status: StatusCode, body: Value) -> Response {
    (status, [(CONTENT_TYPE, "application/json")], Body::from(body.to_string())).into_response()
}
