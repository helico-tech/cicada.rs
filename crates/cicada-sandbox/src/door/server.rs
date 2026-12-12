//! The door's server: the run token, the checks of [`super::rules`], the request sent on with the real key, and the
//! answer passed through.

use std::fmt;
use std::future::Future;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER, USER_AGENT};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use http_body_util::{BodyExt, LengthLimitError, Limited};
use reqwest::Url;
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;

use super::{DOOR_FILE, DoorFile, MAX_BODY, rules};

/// The endpoints the door serves, both with `POST`.
const ENDPOINTS: [&str; 2] = ["/v1/messages", "/v1/messages/count_tokens"];

/// The request headers sent on as they came; `content-type` is `application/json`, as the door encodes the body
/// itself, `anthropic-beta` is sent as one header of the betas checked, and `x-api-key` is the real key.
const REQUEST_HEADERS: [HeaderName; 4] =
    [ACCEPT, HeaderName::from_static("anthropic-version"), USER_AGENT, HeaderName::from_static("x-app")];

/// The most characters of a model without a price in the log line, which shows it escaped.
const LOGGED_MODEL_CHARS: usize = 64;

/// The answer's headers sent back: the SDK reads a body by its `content-type`, and Claude Code's retries read the
/// last two. Hop-by-hop headers and `content-length` stay behind, as the door frames the body itself.
const RESPONSE_HEADERS: [HeaderName; 4] =
    [CONTENT_TYPE, HeaderName::from_static("request-id"), RETRY_AFTER, HeaderName::from_static("x-should-retry")];

/// How long the door waits to reach the upstream; an answer has no limit, as the run's time limit ends it.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The TCP keep-alive of the connections to the upstream.
const KEEP_ALIVE: Duration = Duration::from_secs(30);

/// How long the door waits for the requests under way after its shutdown starts.
const GRACE: Duration = Duration::from_secs(5);

/// A door ready to serve: its config, the real key, the upstream's base and the client that reaches it.
#[derive(Clone)]
pub struct Door {
    inner: Arc<Inner>,
}

struct Inner {
    file: DoorFile,
    /// The upstream's URL without a trailing `/`, to which the request's path is appended.
    base: String,
    key: HeaderValue,
    client: reqwest::Client,
}

impl fmt::Debug for Door {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Neither the token nor the key.
        formatter.debug_struct("Door").field("upstream", &self.inner.base).finish_non_exhaustive()
    }
}

impl Door {
    /// Reads `<input>/door.json` and its key file, and checks both: `Err` with why, for bad input. The upstream is
    /// `https`, or `http` to a loopback address, with no user, query or fragment; the key, its trailing whitespace
    /// trimmed, is not empty and fits a header.
    pub fn open(input: &Path) -> Result<Door, String> {
        let path = input.join(DOOR_FILE);
        let text =
            std::fs::read_to_string(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let file = DoorFile::parse(&text)?;
        let base = upstream_base(&file.upstream)?;
        let key_path = file.key_path(input);
        let key = std::fs::read_to_string(&key_path)
            .map_err(|error| format!("cannot read the key file {}: {error}", key_path.display()))?;
        let key = key.trim_end();
        if key.is_empty() {
            return Err(format!("the key file {} is empty", key_path.display()));
        }
        let mut key = HeaderValue::from_str(key)
            .map_err(|_| format!("the key in {} does not fit a header", key_path.display()))?;
        key.set_sensitive(true);
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            // No proxy from the environment: the key goes to the upstream's host only.
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT)
            .tcp_keepalive(KEEP_ALIVE)
            .build()
            .map_err(|error| format!("cannot build the upstream's client: {error}"))?;
        Ok(Door { inner: Arc::new(Inner { file, base, key, client }) })
    }

    /// The door's config.
    pub fn file(&self) -> &DoorFile {
        &self.inner.file
    }

    /// Whether `headers` carry the run token, as `x-api-key` or `Authorization: Bearer`, on every credential header
    /// they have; compared in constant time.
    fn authorised(&self, headers: &HeaderMap) -> bool {
        let token = self.inner.file.token.as_bytes();
        let mut seen = false;
        for value in headers.get_all("x-api-key") {
            seen = true;
            if !bool::from(value.as_bytes().ct_eq(token)) {
                return false;
            }
        }
        for value in headers.get_all(AUTHORIZATION) {
            seen = true;
            let Some(bearer) = value.as_bytes().strip_prefix(b"Bearer ") else { return false };
            if !bool::from(bearer.ct_eq(token)) {
                return false;
            }
        }
        seen
    }
}

/// The upstream's URL without a trailing `/`: `https`, or `http` to a loopback address; no user, query or fragment.
fn upstream_base(upstream: &str) -> Result<String, String> {
    let url = Url::parse(upstream).map_err(|error| format!("door.json's upstream {upstream:?} is no URL: {error}"))?;
    let host = url.host_str().unwrap_or_default();
    let loopback = host == "localhost"
        || host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    match url.scheme() {
        "https" => {}
        "http" if loopback => {}
        _ => return Err(format!("door.json's upstream {upstream:?} is not https, nor http to a loopback address")),
    }
    if host.is_empty() || !url.username().is_empty() || url.password().is_some() {
        return Err(format!("door.json's upstream {upstream:?} has no host, or has a user"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(format!("door.json's upstream {upstream:?} has a query or a fragment"));
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// Serves `door` on `listener` until `shutdown` resolves; then it stops accepting and waits up to 5 seconds for the
/// requests under way. `GET /ready` answers 204 without a token.
pub async fn serve(
    door: Door,
    listener: TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let router = Router::new().fallback(handle).with_state(door);
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = axum::serve(listener, router).with_graceful_shutdown(async move {
        let _ = stopped.await;
    });
    let mut server = std::pin::pin!(server.into_future());
    tokio::select! {
        result = &mut server => return result,
        () = shutdown => {}
    }
    let _ = stop.send(());
    tokio::time::timeout(GRACE, server).await.unwrap_or(Ok(()))
}

/// One request: `/ready`, then the token (401), the endpoint (404), the body (413, 400), the rules (403), and the
/// upstream's answer, or 502. One line on stderr per request.
async fn handle(State(door): State<Door>, request: Request) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    if method == Method::GET && path == "/ready" {
        return StatusCode::NO_CONTENT.into_response();
    }
    let (response, model) = answer(&door, request).await;
    let model = match model {
        // A model the client chose freely is escaped and cut, so it cannot write lines or bulk into the log.
        Some(model) if door.inner.file.prices.contains_key(&model) => model,
        Some(model) => format!("{:?}", model.chars().take(LOGGED_MODEL_CHARS).collect::<String>()),
        None => "-".to_owned(),
    };
    eprintln!("cicada-sandbox door: {method} {path} {model} {}", response.status().as_u16());
    response
}

/// The answer to a request other than `/ready`, and its model when the body names one.
async fn answer(door: &Door, request: Request) -> (Response, Option<String>) {
    if !door.authorised(request.headers()) {
        return (error(StatusCode::UNAUTHORIZED, "authentication_error", "the run token is missing or wrong"), None);
    }
    let path = request.uri().path().to_owned();
    if request.method() != Method::POST || !ENDPOINTS.contains(&path.as_str()) {
        let message = format!("the door serves only POST {}", ENDPOINTS.join(" and POST "));
        return (error(StatusCode::NOT_FOUND, "not_found_error", &message), None);
    }
    let query = request.uri().query().map(str::to_owned);
    let (parts, body) = request.into_parts();
    let bytes = match Limited::new(body, MAX_BODY).collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(why) if why.downcast_ref::<LengthLimitError>().is_some() => {
            let message = format!("the body is over {MAX_BODY} bytes");
            return (error(StatusCode::PAYLOAD_TOO_LARGE, "request_too_large", &message), None);
        }
        Err(why) => {
            let message = format!("the body cannot be read: {why}");
            return (error(StatusCode::BAD_REQUEST, "invalid_request_error", &message), None);
        }
    };
    let body: Map<String, Value> = match serde_json::from_slice(&bytes) {
        Ok(body) => body,
        Err(why) => {
            let message = format!("the body is not a JSON object: {why}");
            return (error(StatusCode::BAD_REQUEST, "invalid_request_error", &message), None);
        }
    };
    let model = body.get("model").and_then(Value::as_str).map(str::to_owned);
    let checked = rules::check_query(query.as_deref())
        .and_then(|()| rules::check_headers(&parts.headers, &door.inner.file))
        .and_then(|betas| rules::check_body(&body, &door.inner.file).map(|()| betas));
    let betas = match checked {
        Ok(betas) => betas,
        Err(rule) => {
            return (error(StatusCode::FORBIDDEN, "permission_error", &format!("the door refuses: {rule}")), model);
        }
    };
    (forward(door, &path, query.as_deref(), &parts.headers, &betas, &body).await, model)
}

/// Sends the checked request to the upstream with the real key, and passes its answer through as it streams.
async fn forward(
    door: &Door,
    path: &str,
    query: Option<&str>,
    received: &HeaderMap,
    betas: &[String],
    body: &Map<String, Value>,
) -> Response {
    let mut url = format!("{}{path}", door.inner.base);
    if let Some(query) = query {
        url.push('?');
        url.push_str(query);
    }
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    for name in &REQUEST_HEADERS {
        for value in received.get_all(name) {
            headers.append(name, value.clone());
        }
    }
    if !betas.is_empty() {
        // Each name was checked to be one of the config's, which are header text.
        if let Ok(value) = HeaderValue::from_str(&betas.join(",")) {
            headers.insert("anthropic-beta", value);
        }
    }
    headers.insert("x-api-key", door.inner.key.clone());
    // The body as checked, encoded again: a key that occurred twice is sent once, with the value checked.
    let body = match serde_json::to_vec(body) {
        Ok(body) => body,
        Err(why) => return error(StatusCode::INTERNAL_SERVER_ERROR, "api_error", &format!("cannot encode: {why}")),
    };
    let upstream = match door.inner.client.post(url).headers(headers).body(body).send().await {
        Ok(upstream) => upstream,
        Err(why) => {
            // The error names the URL, never a header.
            eprintln!("cicada-sandbox door: the upstream failed before its answer: {why}");
            return error(StatusCode::BAD_GATEWAY, "api_error", "the door cannot reach the LLM upstream");
        }
    };
    let mut response = Response::builder().status(upstream.status());
    for name in &RESPONSE_HEADERS {
        for value in upstream.headers().get_all(name) {
            response = response.header(name, value);
        }
    }
    response.body(Body::from_stream(upstream.bytes_stream())).unwrap_or_else(|why| {
        error(StatusCode::BAD_GATEWAY, "api_error", &format!("the upstream's answer cannot be passed: {why}"))
    })
}

/// An error as the API answers one: `{"type": "error", "error": {"type", "message"}}`.
fn error(status: StatusCode, kind: &str, message: &str) -> Response {
    let body = json!({"type": "error", "error": {"type": kind, "message": message}});
    (status, [(CONTENT_TYPE, "application/json")], body.to_string()).into_response()
}
