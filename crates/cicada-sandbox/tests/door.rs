//! `cicada-sandbox door`: in-process with `door::serve` on a loopback port before a fake upstream that records what
//! it gets, and as a child process for its start and stop.
#![cfg(unix)]

use std::io::Read;
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use cicada_sandbox::door::{Door, DoorFile, DoorUsage, ModelUsage, ServeError};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, mpsc};

const TOKEN: &str = "run-token-7f3a";
const KEY: &str = "sk-ant-real-key";
const OPUS: &str = "claude-opus-5-5";
const ENDPOINTS: [&str; 2] = ["/v1/messages", "/v1/messages/count_tokens"];

/// The betas the pinned Claude Code sends (recording.md).
const BETAS: [&str; 10] = [
    "claude-code-20250219",
    "interleaved-thinking-2025-05-14",
    "context-management-2025-06-27",
    "per-turn-control-2026-07-01",
    "mid-conversation-tool-changes-2026-07-01",
    "thinking-token-count-2026-05-13",
    "effort-2025-11-24",
    "thinking-display-updates-2026-08-18",
    "advanced-tool-use-2025-11-20",
    "fallback-credit-2026-06-01",
];

/// How long a test waits for what comes soon or never: so long that a busy machine does not fail the test.
const PATIENCE: Duration = Duration::from_secs(60);

/// One request the fake upstream got.
#[derive(Debug, Clone)]
struct Seen {
    uri: String,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Seen {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

/// A fake LLM upstream on a loopback port that records each request and answers with `answer`.
struct Upstream {
    url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Upstream {
    async fn start(answer: impl Fn() -> Response + Clone + Send + Sync + 'static) -> Upstream {
        Upstream::start_async(move || {
            let response = answer();
            async move { response }
        })
        .await
    }

    /// Records each request before it awaits its answer.
    async fn start_async<F, A>(answer: F) -> Upstream
    where
        F: Fn() -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Response> + Send + 'static,
    {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let router = Router::new().fallback(move |request: Request| {
            let record = record.clone();
            let answer = answer.clone();
            async move {
                let uri = request.uri().to_string();
                let headers = request.headers().clone();
                let body = axum::body::to_bytes(request.into_body(), usize::MAX).await.unwrap().to_vec();
                record.lock().unwrap().push(Seen { uri, headers, body });
                answer().await
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Upstream { url, seen }
    }

    /// Answers JSON with `content-type`, `request-id`, `retry-after`, `x-should-retry` and another header, and a
    /// usage of [`JSON_USAGE`].
    async fn json() -> Upstream {
        Upstream::start(|| {
            Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .header("request-id", "req_011")
                .header("retry-after", "3")
                .header("x-should-retry", "false")
                .header("x-other", "kept upstream")
                .body(Body::from(JSON_ANSWER))
                .unwrap()
        })
        .await
    }

    /// Answers `status` with `body` as JSON.
    async fn answering(status: u16, body: &'static str) -> Upstream {
        Upstream::start(move || {
            Response::builder()
                .status(status)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap()
        })
        .await
    }

    /// Answers [`JSON_ANSWER`] once a permit of its gate is free: each request takes one for good.
    async fn gated() -> (Upstream, Arc<Semaphore>) {
        let gate = Arc::new(Semaphore::new(0));
        let permits = gate.clone();
        let upstream = Upstream::start_async(move || {
            let permits = permits.clone();
            async move {
                permits.acquire().await.unwrap().forget();
                Response::builder().header("content-type", "application/json").body(Body::from(JSON_ANSWER)).unwrap()
            }
        })
        .await;
        (upstream, gate)
    }

    /// Streams the pieces sent on the answer's channel, and ends when it closes.
    async fn streaming() -> (Upstream, mpsc::UnboundedSender<String>) {
        let (pieces, receiver) = mpsc::unbounded_channel::<String>();
        let receiver = Arc::new(Mutex::new(Some(receiver)));
        let upstream = Upstream::start(move || {
            let receiver = receiver.lock().unwrap().take().expect("one streamed answer");
            let stream = futures::stream::unfold(receiver, |mut receiver| async move {
                let piece = receiver.recv().await?;
                Some((Ok::<_, std::io::Error>(piece), receiver))
            });
            Response::builder().header("content-type", "text/event-stream").body(Body::from_stream(stream)).unwrap()
        })
        .await;
        (upstream, pieces)
    }

    /// Reads each request whole and closes the connection without an answer.
    async fn resetting() -> Upstream {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0u8; 65536];
                loop {
                    let read = socket.read(&mut buffer).await.unwrap_or(0);
                    request.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request);
                    let whole = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase().strip_prefix("content-length: ").map(str::to_owned)
                            })
                            .and_then(|length| length.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        body.len() >= length
                    });
                    if read == 0 || whole {
                        break;
                    }
                }
                record.lock().unwrap().push(Seen { uri: String::new(), headers: HeaderMap::new(), body: request });
                drop(socket);
            }
        });
        Upstream { url, seen }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

fn price() -> Value {
    json!({"input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
        "serverToolRequest": 0.01, "contextTokens": 200000})
}

fn config(upstream: &str) -> Value {
    json!({"format": 1, "token": TOKEN, "upstream": upstream, "keyFile": "anthropic.key", "budget": 1000,
        "betas": BETAS, "prices": {OPUS: price(), "claude-haiku-5-5": price()}})
}

/// `config` with a budget of `usd`.
fn with_budget(upstream: &str, usd: f64) -> Value {
    let mut config = config(upstream);
    config["budget"] = json!(usd);
    config
}

/// The answer of [`Upstream::json`]: 10 input and 5 output tokens, which cost 175,000 nano-dollars.
const JSON_ANSWER: &str = r#"{"type":"message","content":[],"usage":{"input_tokens":10,"output_tokens":5}}"#;

/// What [`JSON_ANSWER`] costs at [`price`]: 10 × 5,000 + 5 × 25,000 nano-dollars.
const JSON_COST: u64 = 175_000;

/// Writes `door.json` and the key file (with a trailing newline, trimmed by the door) into `folder`.
fn write_inputs(folder: &Path, config: &Value) {
    std::fs::write(folder.join("door.json"), config.to_string()).unwrap();
    std::fs::write(folder.join("anthropic.key"), format!("{KEY}\n")).unwrap();
}

/// A door served in-process on a loopback port, its usage in its own output folder.
struct Served {
    url: String,
    door: Door,
    _input: tempfile::TempDir,
    out: tempfile::TempDir,
    stop: tokio::sync::oneshot::Sender<()>,
    served: tokio::task::JoinHandle<Result<DoorUsage, ServeError>>,
}

impl Served {
    /// The usage file once `ready` holds for it, within [`PATIENCE`].
    async fn usage_when(&self, ready: impl Fn(&DoorUsage) -> bool) -> DoorUsage {
        usage_when(self.out.path(), ready).await
    }

    /// Waits until `count` requests wait for a place, within [`PATIENCE`].
    async fn waiting_reaches(&self, count: usize) {
        let start = Instant::now();
        while self.door.waiting() != count {
            assert!(start.elapsed() < PATIENCE, "{} requests wait, not {count}", self.door.waiting());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Stops the door, which waits for its exchanges: the usage it wrote last, which the file holds.
    async fn end(self) -> DoorUsage {
        let _ = self.stop.send(());
        let usage = self.served.await.unwrap().unwrap();
        assert_eq!(usage_when(self.out.path(), |_| true).await, usage);
        assert!(usage.complete, "the last write says so");
        usage
    }
}

/// The usage file in `out` once `ready` holds for it, within [`PATIENCE`].
async fn usage_when(out: &Path, ready: impl Fn(&DoorUsage) -> bool) -> DoorUsage {
    let start = Instant::now();
    loop {
        let usage = std::fs::read(out.join("usage.json")).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        if let Some(usage) = usage.filter(&ready) {
            return usage;
        }
        assert!(start.elapsed() < PATIENCE, "{:?}", std::fs::read_to_string(out.join("usage.json")));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn serve(config: Value) -> Served {
    let input = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config);
    let door = Door::open(input.path()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let shutdown = async move {
        let _ = stopped.await;
    };
    let served = tokio::spawn(cicada_sandbox::door::serve(door.clone(), listener, out.path().to_owned(), shutdown));
    Served { url, door, _input: input, out, stop, served }
}

/// What the door answered.
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    fn error_type(&self) -> String {
        let body: Value = serde_json::from_str(&self.body).unwrap();
        body["error"]["type"].as_str().unwrap().to_owned()
    }
}

/// Posts `body` to `path` with the run token and `anthropic-version`, and `extra` headers after them.
async fn post_raw(door: &Served, path: &str, extra: &[(&str, &str)], body: Vec<u8>) -> Answer {
    let mut request = reqwest::Client::new()
        .post(format!("{}{path}", door.url))
        .header("x-api-key", TOKEN)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json");
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    let response = request.body(body).send().await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.text().await.unwrap();
    Answer { status, headers, body }
}

async fn post(door: &Served, path: &str, body: &Value) -> Answer {
    post_raw(door, path, &[], body.to_string().into_bytes()).await
}

/// A small request: one user message.
fn request() -> Value {
    json!({"model": OPUS, "max_tokens": 1024, "messages": [{"role": "user", "content": "Hello"}]})
}

/// `request()` with `blocks` as the user message's content.
fn with_blocks(blocks: Value) -> Value {
    let mut body = request();
    body["messages"][0]["content"] = blocks;
    body
}

/// `blocks` inside a tool result of the second user message, after the assistant's tool call.
fn in_tool_result(blocks: Value) -> Value {
    let mut body = request();
    body["messages"] = json!([
        {"role": "user", "content": "Look"},
        {"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_1", "name": "Read", "input": {}}]},
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": blocks}]},
    ]);
    body
}

/// Each endpoint answers `body` 403 naming `needle`, and the upstream gets nothing.
async fn refused_with(config_of: impl Fn(&str) -> Value, body: &Value, needle: &str) {
    for path in ENDPOINTS {
        let upstream = Upstream::json().await;
        let door = serve(config_of(&upstream.url)).await;
        let answer = post(&door, path, body).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{path}: {}", answer.body);
        assert_eq!(answer.error_type(), "permission_error");
        assert!(answer.body.contains(needle), "{path}: {} does not name {needle}", answer.body);
        assert!(upstream.seen().is_empty(), "{path}: the upstream got a refused request");
    }
}

async fn refused(body: &Value, needle: &str) {
    refused_with(config, body, needle).await;
}

/// Each endpoint forwards `body`; answers what the upstream got on the last one.
async fn passes(body: &Value) -> Seen {
    let mut last = None;
    for path in ENDPOINTS {
        let upstream = Upstream::json().await;
        let door = serve(config(&upstream.url)).await;
        let answer = post(&door, path, body).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.body);
        let seen = upstream.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].uri, path);
        assert_eq!(&seen[0].json(), body);
        last = Some(seen[0].clone());
    }
    last.unwrap()
}

/// A main turn as recording.md shows the pinned Claude Code's, its `system` message with the `output_config` that
/// Claude Code 2.1.346 adds to every one.
fn claude_code_request() -> Value {
    json!({
        "model": OPUS,
        "max_tokens": 128000,
        "stream": true,
        "metadata": {"user_id": "{\"device_id\":\"d\",\"session_id\":\"s\"}"},
        "thinking": {"type": "adaptive", "display": "updates"},
        "context_management": {"edits": [{"type": "clear_thinking_20251015", "keep": "all"}]},
        "output_config": {"effort": "medium"},
        "system": [
            {"type": "text", "text": "You are Claude Code."},
            {"type": "text", "text": "Environment", "cache_control": {"type": "ephemeral"}},
            {"type": "text", "text": "Instructions", "cache_control": {"type": "ephemeral"}},
        ],
        "tools": [
            {"name": "Bash", "description": "Runs a command", "input_schema": {"type": "object"}},
            {"name": "mcp__cicada__submit_result", "description": "Submits", "input_schema": {"type": "object"},
                "defer_loading": true},
        ],
        "messages": [
            {"role": "system", "content": "Deferred tools: mcp__cicada__submit_result",
                "output_config": {"effort": "medium"}},
            {"role": "user", "content": [{"type": "text", "text": "Fix the test"}]},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "Load the tool.", "signature": "sig"},
                {"type": "text", "text": "Loading.", "citations": null},
                {"type": "tool_use", "id": "toolu_1", "name": "ToolSearch", "input": {"query": "submit"}},
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_1",
                    "content": [{"type": "tool_reference", "tool_name": "mcp__cicada__submit_result"}]},
                {"type": "text", "text": "Go on", "cache_control": {"type": "ephemeral"}},
            ]},
        ],
    })
}

// ---- The token, the key and the headers ----

#[tokio::test]
async fn ready_answers_without_a_token() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    let response = reqwest::get(format!("{}/ready", door.url)).await.unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn the_key_is_swapped_and_the_token_never_sent_on() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    assert_eq!(post(&door, "/v1/messages", &request()).await.status, StatusCode::OK);
    let bearer = reqwest::Client::new()
        .post(format!("{}/v1/messages", door.url))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("anthropic-version", "2023-06-01")
        .body(request().to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(bearer.status(), StatusCode::OK);
    let plain = post_raw(&door, "/v1/messages", &[("content-type", "text/plain")], request().to_string().into()).await;
    assert_eq!(plain.status, StatusCode::OK);
    let seen = upstream.seen();
    assert_eq!(seen.len(), 3);
    for seen in seen {
        assert_eq!(seen.headers["x-api-key"], KEY);
        // The door encodes the body itself, whatever the client called it: the bearer request had no content-type,
        // the last one a second line of text/plain.
        let types: Vec<_> = seen.headers.get_all("content-type").iter().collect();
        assert_eq!(types, ["application/json"]);
        assert!(seen.headers.get("authorization").is_none());
        for (name, value) in &seen.headers {
            assert!(!value.as_bytes().windows(TOKEN.len()).any(|part| part == TOKEN.as_bytes()), "{name}");
        }
        assert!(!String::from_utf8_lossy(&seen.body).contains(TOKEN));
    }
}

/// `config` whose key file holds a subscription's OAuth token, with the beta `prompt-caching-scope-2026-01-05` listed.
fn oauth_config(upstream: &str) -> Value {
    let mut config = config(upstream);
    config["keyKind"] = json!("oauthToken");
    config["betas"].as_array_mut().unwrap().push(json!("prompt-caching-scope-2026-01-05"));
    config
}

/// Scenario: A subscription's token is swapped in. Whether the agent sends the run token as `x-api-key` or as
/// `Authorization: Bearer`, the upstream gets the token as `Authorization: Bearer`, no `x-api-key` and no run token,
/// and the request's betas with `oauth-2025-04-20` once, also when the request named it though `betas` does not list
/// it.
#[tokio::test]
async fn a_subscriptions_token_is_swapped_in_with_its_beta() {
    for path in ENDPOINTS {
        let upstream = Upstream::json().await;
        let door = serve(oauth_config(&upstream.url)).await;
        let beta = [("anthropic-beta", "prompt-caching-scope-2026-01-05")];
        assert_eq!(post_raw(&door, path, &beta, request().to_string().into()).await.status, StatusCode::OK);
        let named = [("anthropic-beta", "oauth-2025-04-20, prompt-caching-scope-2026-01-05")];
        assert_eq!(post_raw(&door, path, &named, request().to_string().into()).await.status, StatusCode::OK);
        let bearer = reqwest::Client::new()
            .post(format!("{}{path}", door.url))
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("anthropic-version", "2023-06-01")
            .body(request().to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(bearer.status(), StatusCode::OK);
        let seen = upstream.seen();
        assert_eq!(seen.len(), 3);
        let betas: Vec<Vec<_>> =
            seen.iter().map(|seen| seen.headers.get_all("anthropic-beta").iter().collect()).collect();
        assert_eq!(
            betas,
            [
                vec!["prompt-caching-scope-2026-01-05,oauth-2025-04-20"],
                vec!["oauth-2025-04-20,prompt-caching-scope-2026-01-05"],
                vec!["oauth-2025-04-20"],
            ],
            "{path}"
        );
        for seen in seen {
            let authorizations: Vec<_> = seen.headers.get_all("authorization").iter().collect();
            assert_eq!(authorizations, [format!("Bearer {KEY}").as_str()], "{path}");
            assert!(seen.headers.get("x-api-key").is_none(), "{path}");
            for (name, value) in &seen.headers {
                assert!(!value.as_bytes().windows(TOKEN.len()).any(|part| part == TOKEN.as_bytes()), "{name}");
            }
            assert!(!String::from_utf8_lossy(&seen.body).contains(TOKEN));
        }
    }
}

/// With a subscription's token the run token is still the only key the door takes, and the beta
/// `oauth-2025-04-20` is not let through for an API key.
#[tokio::test]
async fn a_subscriptions_door_takes_only_the_run_token_and_a_keys_door_not_its_beta() {
    let upstream = Upstream::json().await;
    let door = serve(oauth_config(&upstream.url)).await;
    for headers in [vec![("x-api-key", "another")], vec![("authorization", "Bearer another")], vec![]] {
        let mut request =
            reqwest::Client::new().post(format!("{}/v1/messages", door.url)).header("anthropic-version", "2023-06-01");
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let response = request.body(self::request().to_string()).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let key = format!("Bearer {KEY}");
    let answer = post_raw(&door, "/v1/messages", &[("authorization", &key)], request().to_string().into()).await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "the real token is no run token");
    assert!(upstream.seen().is_empty());

    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    let beta = [("anthropic-beta", "oauth-2025-04-20")];
    let answer = post_raw(&door, "/v1/messages", &beta, request().to_string().into()).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    assert!(answer.body.contains("oauth-2025-04-20"), "{}", answer.body);
    assert!(upstream.seen().is_empty());
}

#[tokio::test]
async fn another_token_or_none_is_401_and_sends_nothing() {
    for path in ENDPOINTS {
        let upstream = Upstream::json().await;
        let door = serve(config(&upstream.url)).await;
        for headers in [vec![("x-api-key", "another")], vec![("authorization", "Bearer another")], vec![]] {
            let mut request =
                reqwest::Client::new().post(format!("{}{path}", door.url)).header("anthropic-version", "2023-06-01");
            for (name, value) in headers {
                request = request.header(name, value);
            }
            let response = request.body(self::request().to_string()).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
            let body: Value = response.json().await.unwrap();
            assert_eq!(body["error"]["type"], "authentication_error");
        }
        // The token right on one credential header and wrong on another.
        let answer = post_raw(&door, path, &[("authorization", "Bearer another")], request().to_string().into()).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{path}");
        assert!(upstream.seen().is_empty(), "{path}");
    }
}

#[tokio::test]
async fn a_request_as_claude_code_sends_it_passes_whole() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    let body = claude_code_request();
    let answer = post_raw(
        &door,
        "/v1/messages?beta=true",
        &[
            ("accept", "application/json"),
            ("anthropic-beta", "claude-code-20250219,interleaved-thinking-2025-05-14"),
            ("anthropic-beta", "context-management-2025-06-27, advanced-tool-use-2025-11-20"),
            ("user-agent", "claude-cli/2.1.346 (external, sdk-cli)"),
            ("x-app", "cli"),
            ("anthropic-dangerous-direct-browser-access", "true"),
            ("x-claude-code-session-id", "session-1"),
            ("x-stainless-lang", "js"),
            ("accept-encoding", "gzip, deflate, br"),
        ],
        body.to_string().into_bytes(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let seen = upstream.seen();
    assert_eq!(seen.len(), 1);
    let seen = &seen[0];
    assert_eq!(seen.uri, "/v1/messages?beta=true");
    assert_eq!(seen.json(), body);
    assert_eq!(seen.headers["user-agent"], "claude-cli/2.1.346 (external, sdk-cli)");
    assert_eq!(seen.headers["x-app"], "cli");
    assert_eq!(seen.headers["anthropic-version"], "2023-06-01");
    assert_eq!(seen.headers["content-type"], "application/json");
    assert_eq!(seen.headers["accept"], "application/json");
    let betas: Vec<_> = seen.headers.get_all("anthropic-beta").iter().collect();
    assert_eq!(
        betas,
        [
            "claude-code-20250219,interleaved-thinking-2025-05-14,context-management-2025-06-27,advanced-tool-use-2025-11-20"
        ]
    );
    for dropped in ["anthropic-dangerous-direct-browser-access", "x-claude-code-session-id", "x-stainless-lang"] {
        assert!(seen.headers.get(dropped).is_none(), "{dropped} was sent on");
    }
    assert!(seen.headers.get("accept-encoding").is_none_or(|value| value != "gzip, deflate, br"));
}

#[tokio::test]
async fn an_unlisted_beta_on_a_second_line_is_refused() {
    for path in ENDPOINTS {
        let upstream = Upstream::json().await;
        let door = serve(config(&upstream.url)).await;
        let headers = [("anthropic-beta", "claude-code-20250219"), ("anthropic-beta", "files-api-2025-04-14")];
        let answer = post_raw(&door, path, &headers, request().to_string().into_bytes()).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN);
        assert!(answer.body.contains("files-api-2025-04-14"), "{}", answer.body);
        assert!(upstream.seen().is_empty());
    }
}

#[tokio::test]
async fn another_anthropic_version_or_none_is_refused() {
    for path in ENDPOINTS {
        let upstream = Upstream::json().await;
        let door = serve(config(&upstream.url)).await;
        // A second line with another version.
        let answer = post_raw(&door, path, &[("anthropic-version", "2024-01-01")], request().to_string().into()).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{path}: {}", answer.body);
        assert!(answer.body.contains("2024-01-01"));
        let without = reqwest::Client::new()
            .post(format!("{}{path}", door.url))
            .header("x-api-key", TOKEN)
            .body(request().to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(without.status(), StatusCode::FORBIDDEN, "{path}");
        assert!(without.text().await.unwrap().contains("anthropic-version"));
        assert!(upstream.seen().is_empty(), "{path}");
    }
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    for path in ENDPOINTS {
        let elsewhere = Upstream::json().await;
        let location = format!("{}{path}", elsewhere.url);
        let upstream = Upstream::start(move || {
            Response::builder().status(307).header("location", location.clone()).body(Body::empty()).unwrap()
        })
        .await;
        let door = serve(config(&upstream.url)).await;
        let answer = post(&door, path, &request()).await;
        assert_eq!(answer.status, StatusCode::TEMPORARY_REDIRECT, "{path}");
        assert!(answer.headers.get("location").is_none());
        assert_eq!(upstream.seen().len(), 1);
        assert!(elsewhere.seen().is_empty(), "{path}: the key went to another host");
    }
}

// ---- What passes ----

#[tokio::test]
async fn another_endpoint_is_404_with_the_token_and_401_without() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    assert_eq!(post(&door, "/v1/files", &request()).await.status, StatusCode::NOT_FOUND);
    assert_eq!(post(&door, "/v1/messages/batches", &request()).await.status, StatusCode::NOT_FOUND);
    let get = reqwest::Client::new().get(format!("{}/v1/messages", door.url)).header("x-api-key", TOKEN);
    assert_eq!(get.send().await.unwrap().status(), StatusCode::NOT_FOUND);
    let without = reqwest::Client::new().post(format!("{}/v1/files", door.url)).send().await.unwrap();
    assert_eq!(without.status(), StatusCode::UNAUTHORIZED);
    assert!(upstream.seen().is_empty());
}

#[tokio::test]
async fn another_query_is_refused() {
    for path in ENDPOINTS {
        let upstream = Upstream::json().await;
        let door = serve(config(&upstream.url)).await;
        let answer = post(&door, &format!("{path}?beta=true&x=1"), &request()).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{}", answer.body);
        assert!(upstream.seen().is_empty());
    }
}

#[tokio::test]
async fn a_model_without_a_price_is_refused() {
    let mut body = request();
    body["model"] = json!("claude-fable-5");
    refused(&body, "claude-fable-5").await;
    let mut body = request();
    body.as_object_mut().unwrap().remove("model");
    refused(&body, "model").await;
}

#[tokio::test]
async fn a_server_tool_is_refused_unless_listed() {
    let mut body = request();
    body["tools"] = json!([{"type": "web_search_20250305", "name": "web_search", "max_uses": 8}]);
    refused(&body, "web_search_20250305").await;
    let mut body = request();
    body["tools"] = json!([{"type": "mcp_toolset", "mcp_server_name": "x"}]);
    refused(&body, "mcp_toolset").await;

    let upstream = Upstream::json().await;
    let mut listed = config(&upstream.url);
    listed["serverTools"] = json!(["web_search"]);
    let door = serve(listed).await;
    let mut body = request();
    body["tools"] = json!([{"type": "web_search_20250305", "name": "web_search"}, {"type": "custom", "name": "A",
        "input_schema": {"type": "object"}}]);
    assert_eq!(post(&door, "/v1/messages", &body).await.status, StatusCode::OK);
}

/// Scenario: A server tool that asks a model of its own, as the `advisor` does. The door lets it through with a model
/// of the run, and refuses another as it refuses one of a request, by the rule `model`; the kind must be listed too.
#[tokio::test]
async fn a_server_tools_own_model_is_one_of_the_runs() {
    let advisor = |model: Value| {
        let mut body = request();
        body["tools"] = json!([{"type": "advisor_20260301", "name": "advisor", "model": model}]);
        body
    };
    let listed = |upstream: &str| {
        let mut config = config(upstream);
        config["serverTools"] = json!(["advisor"]);
        config
    };
    refused(&advisor(json!(OPUS)), "advisor_20260301").await;
    refused_with(listed, &advisor(json!("claude-fable-5")), "claude-fable-5").await;
    refused_with(listed, &advisor(json!(["claude-haiku-5-5"])), "not a string").await;

    let upstream = Upstream::json().await;
    let door = serve(listed(&upstream.url)).await;
    for (model, status) in [("claude-haiku-5-5", StatusCode::OK), ("claude-fable-5", StatusCode::FORBIDDEN)] {
        assert_eq!(post(&door, "/v1/messages", &advisor(json!(model))).await.status, status, "{model}");
    }
    assert_eq!(door.end().await.refusals, [("model".to_owned(), 1)].into());
}

#[tokio::test]
async fn top_level_fields_outside_the_list_are_refused_by_name() {
    for (field, value) in [
        ("thread", json!({"id": "thread_of_another_run"})),
        ("fallbacks", json!([{"model": "claude-haiku-5-5"}])),
        ("mcp_servers", json!([{"type": "url", "url": "https://mcp.example", "name": "x"}])),
        ("container", json!("container_1")),
    ] {
        let mut body = request();
        body[field] = value;
        refused(&body, field).await;
    }
}

#[tokio::test]
async fn a_tool_brought_in_a_message_is_refused() {
    refused(&with_blocks(json!([{"type": "tool_addition", "tool": {"type": "web_fetch_20250910"}}])), "tool_addition")
        .await;
}

#[tokio::test]
async fn a_message_with_another_key_or_role_is_refused() {
    let mut body = request();
    body["messages"][0]["tools"] = json!([{"type": "web_fetch_20250910", "name": "web_fetch"}]);
    refused(&body, "\\\"tools\\\"").await;
    let mut body = request();
    body["messages"][0]["role"] = json!("tool");
    refused(&body, "tool").await;
}

/// `request()` with a message of `role` holding `output_config` before the user's.
fn with_message_output_config(role: &str, config: Value) -> Value {
    let mut body = request();
    let user = body["messages"][0].clone();
    body["messages"] = json!([{"role": role, "content": "Environment", "output_config": config}, user]);
    body
}

#[tokio::test]
async fn a_system_messages_effort_or_empty_output_config_passes() {
    for config in [json!({"effort": "medium"}), json!({"effort": "max"}), json!({})] {
        passes(&with_message_output_config("system", config)).await;
    }
}

#[tokio::test]
async fn another_output_config_on_a_message_is_refused_naming_it() {
    for (role, config) in [
        ("system", json!({"effort": "medium", "format": {"type": "json_schema"}})),
        ("system", json!({"task_budget": {"type": "tokens", "total": 1000}})),
        ("system", json!({"effort": 3})),
        ("system", json!({"effort": null})),
        ("system", json!("medium")),
        ("system", json!(null)),
        ("user", json!({"effort": "medium"})),
        ("assistant", json!({"effort": "medium"})),
    ] {
        refused(&with_message_output_config(role, config), "output_config").await;
    }
}

/// `request()` with the top-level `output_config` `config`.
fn with_output_config(config: Value) -> Value {
    let mut body = request();
    body["output_config"] = config;
    body
}

#[tokio::test]
async fn a_requests_effort_or_empty_output_config_passes() {
    for config in [json!({"effort": "high"}), json!({"effort": "max"}), json!({})] {
        passes(&with_output_config(config)).await;
    }
}

#[tokio::test]
async fn another_top_level_output_config_is_refused_naming_it() {
    for config in [
        json!({"effort": "high", "format": {"type": "json_schema", "schema": {"type": "object"}}}),
        json!({"task_budget": {"type": "tokens", "total": 1000}}),
        json!({"effort": 3}),
        json!({"effort": null}),
        json!("high"),
        json!(null),
    ] {
        refused(&with_output_config(config), "output_config").await;
    }
}

#[tokio::test]
async fn a_compaction_edit_is_refused() {
    let mut body = request();
    body["context_management"] = json!({"edits": [{"type": "clear_thinking_20251015"}, {"type": "compact_20260112"}]});
    refused(&body, "compact_20260112").await;
}

#[tokio::test]
async fn a_block_key_outside_its_type_list_is_refused() {
    refused(&with_blocks(json!([{"type": "text", "text": "Hi", "url": "https://example.com"}])), "url").await;
    refused(
        &with_blocks(json!([{"type": "document", "source": {"type": "base64", "media_type": "application/pdf",
        "data": "JVBE"}, "file_id": "file_1"}])),
        "file_id",
    )
    .await;
}

#[tokio::test]
async fn sources_that_are_not_inline_are_refused() {
    // A URL source in a tool result.
    refused(
        &in_tool_result(json!([{"type": "image", "source": {"type": "url", "url": "https://example.com/a.png"}}])),
        "url",
    )
    .await;
    // A file source, and a file_id in an inline source.
    refused(&with_blocks(json!([{"type": "document", "source": {"type": "file", "file_id": "file_1"}}])), "file").await;
    refused(
        &with_blocks(json!([{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iV",
        "file_id": "file_1"}}])),
        "file_id",
    )
    .await;
    refused(&with_blocks(json!([{"type": "container_upload", "file_id": "file_1"}])), "container_upload").await;
}

#[tokio::test]
async fn a_url_nested_in_a_document_or_a_search_result_is_refused() {
    let image = json!({"type": "image", "source": {"type": "url", "url": "https://example.com/a.png"}});
    refused(&with_blocks(json!([{"type": "document", "source": {"type": "content", "content": [image]}}])), "url")
        .await;
    refused(
        &in_tool_result(json!([{"type": "search_result", "source": "https://example.com", "title": "T",
        "content": [image]}])),
        "url",
    )
    .await;
}

#[tokio::test]
async fn a_server_tools_blocks_are_refused_even_when_listed() {
    let web_fetch = |upstream: &str| {
        let mut config = config(upstream);
        config["serverTools"] = json!(["web_fetch"]);
        config
    };
    let mut body = request();
    body["messages"] = json!([
        {"role": "user", "content": "Fetch it"},
        {"role": "assistant", "content": [
            {"type": "server_tool_use", "id": "srvtoolu_1", "name": "web_fetch", "input": {"url": "https://a.example"}},
            {"type": "web_fetch_tool_result", "tool_use_id": "srvtoolu_1", "content": {"type": "web_fetch_result",
                "url": "https://a.example", "content": {"type": "document", "source": {"type": "file",
                "file_id": "file_1"}}}},
        ]},
    ]);
    refused_with(web_fetch, &body, "server_tool_use").await;
    body["messages"][1]["content"].as_array_mut().unwrap().remove(0);
    refused_with(web_fetch, &body, "web_fetch_tool_result").await;
}

#[tokio::test]
async fn a_file_id_in_a_tool_calls_input_and_a_schema_property_source_pass() {
    let mut body = in_tool_result(json!("done"));
    body["messages"][1]["content"][0]["input"] = json!({"file_id": "file_1", "source": {"type": "url", "url": "x"}});
    body["tools"] = json!([{"name": "Upload", "input_schema": {"type": "object", "properties": {
        "source": {"type": "object", "properties": {"type": {"type": "string"}, "url": {"type": "string"}}}}}}]);
    passes(&body).await;
}

#[tokio::test]
async fn inline_sources_and_nested_blocks_pass() {
    passes(&in_tool_result(json!([
        {"type": "text", "text": "Found"},
        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0"}},
        {"type": "document", "title": "D", "source": {"type": "content", "content": [{"type": "text", "text": "x"}]}},
        {"type": "document", "source": {"type": "text", "media_type": "text/plain", "data": "plain"}},
        {"type": "search_result", "source": "https://example.com", "title": "T",
            "content": [{"type": "text", "text": "x"}]},
    ])))
    .await;
}

#[tokio::test]
async fn a_duplicate_key_reaches_the_upstream_as_checked() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    let raw = format!(r#"{{"model": "claude-fable-5", "max_tokens": 10, "messages": [], "model": "{OPUS}"}}"#);
    let answer = post_raw(&door, "/v1/messages", &[], raw.into_bytes()).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let seen = &upstream.seen()[0];
    let text = String::from_utf8(seen.body.clone()).unwrap();
    assert_eq!(text.matches("\"model\"").count(), 1, "{text}");
    assert_eq!(seen.json()["model"], OPUS);
}

#[tokio::test]
async fn bodies_over_the_limit_or_not_json_are_refused_and_3_mib_passes() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    let large = with_blocks(json!([{"type": "text", "text": "a".repeat(3 << 20)}]));
    assert_eq!(post(&door, "/v1/messages", &large).await.status, StatusCode::OK);
    let over = with_blocks(json!([{"type": "text", "text": "a".repeat(32 << 20)}]));
    let answer = post(&door, "/v1/messages", &over).await;
    assert_eq!(answer.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(answer.error_type(), "request_too_large");
    for not_json in [&b"model=claude"[..], b"[1, 2]"] {
        let answer = post_raw(&door, "/v1/messages", &[], not_json.to_vec()).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert_eq!(answer.error_type(), "invalid_request_error");
    }
    assert_eq!(upstream.seen().len(), 1);
}

// ---- Passing the answer ----

#[tokio::test]
async fn a_json_answer_keeps_its_named_headers_only() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    let answer = post(&door, "/v1/messages", &request()).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.body, JSON_ANSWER);
    assert_eq!(answer.headers["content-type"], "application/json");
    assert_eq!(answer.headers["request-id"], "req_011");
    assert_eq!(answer.headers["retry-after"], "3");
    assert_eq!(answer.headers["x-should-retry"], "false");
    assert!(answer.headers.get("x-other").is_none());
}

#[tokio::test]
async fn a_streamed_response_passes_in_pieces_as_they_come() {
    let (upstream, pieces) = Upstream::streaming().await;
    let door = serve(config(&upstream.url)).await;
    let mut body = request();
    body["stream"] = json!(true);
    let mut response = reqwest::Client::new()
        .post(format!("{}/v1/messages", door.url))
        .header("x-api-key", TOKEN)
        .header("anthropic-version", "2023-06-01")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    const PIECES: [&str; 10] = [
        "event: message_start\n\n",
        "event: content_block_start\n\n",
        "event: ping\n\n",
        "event: content_block_delta 1\n\n",
        "event: content_block_delta 2\n\n",
        "event: content_block_delta 3\n\n",
        "event: content_block_stop\n\n",
        "event: message_delta\n\n",
        "event: message_stop\n\n",
        "event: end\n\n",
    ];
    for piece in PIECES {
        pieces.send(piece.to_owned()).unwrap();
        // The next piece is sent only once this one came: a door that held the answer back would time out here.
        let chunk = tokio::time::timeout(Duration::from_secs(5), response.chunk()).await.unwrap().unwrap().unwrap();
        assert_eq!(chunk, piece);
    }
    drop(pieces);
    assert!(response.chunk().await.unwrap().is_none());
}

#[tokio::test]
async fn an_upstream_that_cannot_be_reached_is_502() {
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let door = serve(config(&format!("http://{address}"))).await;
    let answer = post(&door, "/v1/messages", &request()).await;
    assert_eq!(answer.status, StatusCode::BAD_GATEWAY);
    assert_eq!(answer.error_type(), "api_error");
    assert!(!answer.body.contains(KEY));
}

#[tokio::test]
async fn the_upstreams_path_is_kept() {
    let upstream = Upstream::json().await;
    let door = serve(config(&format!("{}/anthropic/", upstream.url))).await;
    assert_eq!(post(&door, "/v1/messages?beta=true", &request()).await.status, StatusCode::OK);
    assert_eq!(upstream.seen()[0].uri, "/anthropic/v1/messages?beta=true");
}

// ---- What it costs ----

/// One SSE event of `data`, named by its type.
fn event(data: Value) -> String {
    format!("event: {}\ndata: {data}\n\n", data["type"].as_str().unwrap())
}

fn message_start(usage: Value) -> String {
    event(json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant",
        "model": "claude-opus-5-5-20261201", "content": [], "usage": usage}}))
}

fn message_delta(usage: Value) -> String {
    event(json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": usage}))
}

fn message_stop() -> String {
    event(json!({"type": "message_stop"}))
}

fn overloaded() -> String {
    event(json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}))
}

/// `request()` with `stream: true`.
fn streamed() -> Value {
    let mut body = request();
    body["stream"] = json!(true);
    body
}

/// Posts `body` to the door's messages: the response, its body still to read.
async fn open(url: &str, body: &Value) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{url}/v1/messages"))
        .header("x-api-key", TOKEN)
        .header("anthropic-version", "2023-06-01")
        .body(body.to_string())
        .send()
        .await
        .unwrap()
}

/// Posts `body` to the door's messages in a task of its own: its status and body, unless it is aborted.
fn spawn_post(url: &str, body: Value) -> tokio::task::JoinHandle<(StatusCode, String)> {
    let url = url.to_owned();
    tokio::spawn(async move {
        let response = open(&url, &body).await;
        (response.status(), response.text().await.unwrap())
    })
}

/// Waits until the upstream got `count` requests, within [`PATIENCE`].
async fn seen_reaches(upstream: &Upstream, count: usize) {
    let start = Instant::now();
    while upstream.seen().len() < count {
        assert!(start.elapsed() < PATIENCE, "the upstream got {} requests", upstream.seen().len());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The usage of Opus, or none.
fn opus(usage: &DoorUsage) -> ModelUsage {
    usage.models.get(OPUS).copied().unwrap_or_default()
}

/// The usage `input`, `output`, `cache_write_1h` and `cost` of Opus.
fn opus_counts(usage: &DoorUsage) -> (u64, u64, u64, u64) {
    let opus = opus(usage);
    (opus.input_tokens, opus.output_tokens, opus.cache_write_1h_tokens, opus.cost_nano_usd)
}

#[tokio::test]
async fn a_streamed_response_in_ten_pieces_is_counted() {
    let (upstream, pieces) = Upstream::streaming().await;
    let door = serve(config(&upstream.url)).await;
    let response = open(&door.url, &streamed()).await;
    let whole = [
        message_start(json!({"input_tokens": 100, "output_tokens": 1})),
        event(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})),
        event(json!({"type": "ping"})),
        event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hi"}})),
        event(json!({"type": "content_block_stop", "index": 0})),
        message_delta(json!({"output_tokens": 50})),
        message_stop(),
    ]
    .concat();
    // Ten pieces, cut anywhere, mid-line too.
    for piece in whole.as_bytes().chunks(whole.len().div_ceil(10)) {
        pieces.send(String::from_utf8(piece.to_vec()).unwrap()).unwrap();
    }
    drop(pieces);
    assert_eq!(response.text().await.unwrap(), whole);
    let usage = door.end().await;
    assert_eq!(usage.requests["/v1/messages"], 1);
    assert_eq!(opus_counts(&usage), (100, 50, 0, 100 * 5_000 + 50 * 25_000));
    assert_eq!(usage.cost_nano_usd, 1_750_000);
}

#[tokio::test]
async fn input_grown_in_the_last_delta_and_both_cache_writes_are_counted() {
    let (upstream, pieces) = Upstream::streaming().await;
    let door = serve(config(&upstream.url)).await;
    let response = open(&door.url, &streamed()).await;
    pieces
        .send(message_start(json!({"input_tokens": 10, "output_tokens": 1, "cache_read_input_tokens": 1000,
            "cache_creation_input_tokens": 300,
            "cache_creation": {"ephemeral_5m_input_tokens": 100, "ephemeral_1h_input_tokens": 200}})))
        .unwrap();
    pieces.send(message_delta(json!({"input_tokens": 20, "output_tokens": 7}))).unwrap();
    pieces.send(message_stop()).unwrap();
    drop(pieces);
    response.text().await.unwrap();
    let opus = opus(&door.end().await);
    assert_eq!(
        (opus.input_tokens, opus.output_tokens, opus.cache_write_5m_tokens, opus.cache_write_1h_tokens),
        (20, 7, 100, 200)
    );
    assert_eq!(opus.cache_read_tokens, 1000);
    // 20 × 5,000 + 7 × 25,000 + 100 × 6,250 + 200 × 10,000 + 1,000 × 500 nano-dollars.
    assert_eq!(opus.cost_nano_usd, 3_400_000);
}

#[tokio::test]
async fn a_json_answer_is_counted_with_its_iterations_summed() {
    let upstream = Upstream::answering(
        200,
        r#"{"type":"message","usage":{"input_tokens":1,"output_tokens":1,"server_tool_use":{"web_search_requests":2},
            "iterations":[{"input_tokens":100,"output_tokens":10},
            {"input_tokens":200,"output_tokens":20,"cache_read_input_tokens":50}]}}"#,
    )
    .await;
    let door = serve(config(&upstream.url)).await;
    assert_eq!(post(&door, "/v1/messages", &request()).await.status, StatusCode::OK);
    let opus = opus(&door.end().await);
    assert_eq!((opus.input_tokens, opus.output_tokens, opus.cache_read_tokens), (300, 30, 50));
    assert_eq!(opus.server_tool_requests, 2);
    assert_eq!(opus.cost_nano_usd, 300 * 5_000 + 30 * 25_000 + 50 * 500 + 2 * 10_000_000);
}

#[tokio::test]
async fn a_client_that_goes_away_mid_stream_is_counted_to_the_end() {
    let (upstream, pieces) = Upstream::streaming().await;
    let door = serve(config(&upstream.url)).await;
    let mut response = open(&door.url, &streamed()).await;
    pieces.send(message_start(json!({"input_tokens": 100, "output_tokens": 1}))).unwrap();
    assert!(response.chunk().await.unwrap().is_some());
    drop(response);
    tokio::time::sleep(Duration::from_millis(100)).await;
    pieces.send(message_delta(json!({"output_tokens": 50}))).unwrap();
    pieces.send(message_stop()).unwrap();
    drop(pieces);
    let usage = door.end().await;
    assert_eq!(opus_counts(&usage), (100, 50, 0, 1_750_000), "counted whole, not cut");
}

#[tokio::test]
async fn a_client_that_hangs_up_before_the_headers_is_counted_and_holds_its_place() {
    let (upstream, gate) = Upstream::gated().await;
    let door = serve(config(&upstream.url)).await;
    let clients: Vec<_> = (0..8).map(|_| spawn_post(&door.url, request())).collect();
    seen_reaches(&upstream, 8).await;
    // Every client hangs up before its answer's headers.
    for client in &clients {
        client.abort();
    }
    let ninth = spawn_post(&door.url, request());
    door.waiting_reaches(1).await;
    assert_eq!(upstream.seen().len(), 8, "a 9th request went out while 8 answers were under way");
    gate.add_permits(1);
    // The one that ended counts its answer, and the 8 under way, the 9th among them, what they start at.
    let usage = door.usage_when(|usage| opus(usage).output_tokens == 5 && usage.requests["/v1/messages"] == 9).await;
    assert_eq!(usage.cost_nano_usd, JSON_COST + 8 * start_cost());
    seen_reaches(&upstream, 9).await;
    gate.add_permits(8);
    assert_eq!(ninth.await.unwrap().0, StatusCode::OK);
    let usage = door.end().await;
    assert_eq!(usage.requests["/v1/messages"], 9);
    assert_eq!(opus_counts(&usage), (90, 45, 0, 9 * JSON_COST));
}

#[tokio::test]
async fn a_client_that_hangs_up_while_it_waits_is_never_sent() {
    let (upstream, gate) = Upstream::gated().await;
    let door = serve(config(&upstream.url)).await;
    let clients: Vec<_> = (0..8).map(|_| spawn_post(&door.url, request())).collect();
    seen_reaches(&upstream, 8).await;
    let ninth = spawn_post(&door.url, request());
    door.waiting_reaches(1).await;
    ninth.abort();
    // The handler is dropped with its client: it waits no more.
    door.waiting_reaches(0).await;
    gate.add_permits(8);
    for client in clients {
        assert_eq!(client.await.unwrap().0, StatusCode::OK);
    }
    let usage = door.end().await;
    assert_eq!(upstream.seen().len(), 8, "the 9th went out after its client hung up");
    assert_eq!(usage.requests["/v1/messages"], 8);
}

/// A request whose body is `megabytes` MiB of text.
fn large(megabytes: usize) -> Value {
    with_blocks(json!([{"type": "text", "text": "a".repeat(megabytes << 20)}]))
}

/// Opens a connection to the door and writes the head of a message request with `body`, to be written by the caller.
async fn half_open(door: &Served, body: &str) -> tokio::net::TcpStream {
    let mut socket = tokio::net::TcpStream::connect(door.url.trim_start_matches("http://")).await.unwrap();
    let head = format!(
        "POST /v1/messages HTTP/1.1\r\nhost: door\r\nx-api-key: {TOKEN}\r\nanthropic-version: 2023-06-01\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(head.as_bytes()).await.unwrap();
    socket
}

#[tokio::test]
async fn a_large_body_is_not_read_before_its_request_has_a_place() {
    let (upstream, gate) = Upstream::gated().await;
    let door = serve(config(&upstream.url)).await;
    let clients: Vec<_> = (0..8).map(|_| spawn_post(&door.url, request())).collect();
    seen_reaches(&upstream, 8).await;
    let body = large(31).to_string();
    let mut socket = half_open(&door, &body).await;
    let written = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = written.clone();
    let length = body.len();
    let ninth = tokio::spawn(async move {
        for piece in body.as_bytes().chunks(64 << 10) {
            socket.write_all(piece).await.unwrap();
            count.fetch_add(piece.len(), std::sync::atomic::Ordering::SeqCst);
        }
        let mut answer = String::new();
        socket.read_to_string(&mut answer).await.unwrap();
        answer
    });
    door.waiting_reaches(1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // What went out is in the sockets' buffers: the door read no body of a request without a place.
    let sent = written.load(std::sync::atomic::Ordering::SeqCst);
    assert!(sent < length / 2, "the door took {sent} of {length} bytes while every place was taken");
    assert_eq!(door.door.waiting(), 1);
    gate.add_permits(9);
    let answer = ninth.await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    for client in clients {
        assert_eq!(client.await.unwrap().0, StatusCode::OK);
    }
    assert_eq!(upstream.seen().len(), 9);
    assert_eq!(door.end().await.requests["/v1/messages"], 9);
}

#[tokio::test]
async fn a_client_that_hangs_up_with_a_large_body_while_it_waits_is_never_sent() {
    let (upstream, gate) = Upstream::gated().await;
    let door = serve(config(&upstream.url)).await;
    let clients: Vec<_> = (0..8).map(|_| spawn_post(&door.url, request())).collect();
    seen_reaches(&upstream, 8).await;
    // One body the sockets' buffers hold whole, and one they do not.
    let small = with_blocks(json!([{"type": "text", "text": "a".repeat(100 << 10)}]));
    let gone: Vec<_> = [small, large(31)].into_iter().map(|body| spawn_post(&door.url, body)).collect();
    door.waiting_reaches(2).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    for client in gone {
        client.abort();
        let _ = client.await;
    }
    gate.add_permits(10);
    for client in clients {
        assert_eq!(client.await.unwrap().0, StatusCode::OK);
    }
    door.waiting_reaches(0).await;
    let usage = door.end().await;
    assert_eq!(upstream.seen().len(), 8, "a request went out after its client hung up");
    assert_eq!(usage.requests["/v1/messages"], 8);
}

#[tokio::test]
async fn a_body_that_ends_after_the_stop_is_not_sent() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    let body = request().to_string();
    let mut socket = half_open(&door, &body).await;
    socket.write_all(&body.as_bytes()[..10]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let url = door.url.clone();
    let ended = tokio::spawn(door.end());
    while reqwest::get(format!("{url}/ready")).await.is_ok() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    socket.write_all(&body.as_bytes()[10..]).await.unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
    assert_eq!(ended.await.unwrap().refusals["stopping"], 1);
    assert!(upstream.seen().is_empty());
}

/// The input tokens `body` starts at: one per 4 bytes.
fn start_tokens(body: &Value) -> u64 {
    body.to_string().len().div_ceil(4) as u64
}

/// What [`request`] starts at, at [`price`].
fn start_cost() -> u64 {
    start_tokens(&request()) * 5_000
}

#[tokio::test]
async fn a_request_counts_from_its_start_and_then_what_its_answer_reported() {
    let (upstream, gate) = Upstream::gated().await;
    let door = serve(config(&upstream.url)).await;
    let client = spawn_post(&door.url, request());
    let usage = door.usage_when(|usage| usage.cost_nano_usd > 0).await;
    assert_eq!(opus_counts(&usage), (start_tokens(&request()), 0, 0, start_cost()));
    assert_eq!((usage.cost_nano_usd, usage.requests["/v1/messages"]), (start_cost(), 1));
    gate.add_permits(1);
    assert_eq!(client.await.unwrap().0, StatusCode::OK);
    let usage = door.end().await;
    assert_eq!(opus_counts(&usage), (10, 5, 0, JSON_COST), "the answer's usage alone");
    assert_eq!((usage.cost_nano_usd, usage.requests["/v1/messages"]), (JSON_COST, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_door_that_is_killed_leaves_the_start_value_of_a_request_under_way() {
    let (upstream, _gate) = Upstream::gated().await;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config(&upstream.url));
    let mut door = ChildDoor::start(input.path());
    let address = door.ready().await;
    let client = spawn_post(&format!("http://{address}"), request());
    seen_reaches(&upstream, 1).await;
    usage_when(input.path(), |usage| usage.cost_nano_usd > 0).await;
    // As when its container runs out of memory: nothing settles the request.
    door.child.kill().unwrap();
    door.child.wait().unwrap();
    assert!(client.await.is_err(), "the request has no answer");
    let usage = usage_when(input.path(), |_| true).await;
    assert_eq!(opus_counts(&usage), (start_tokens(&request()), 0, 0, start_cost()));
    assert_eq!((usage.cost_nano_usd, usage.requests["/v1/messages"]), (start_cost(), 1));
    assert!(!usage.complete, "not the door's last write");
}

#[tokio::test]
async fn inline_data_is_left_out_of_the_start_value_and_the_context_window_bounds_it() {
    let image = with_blocks(json!([
        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "A".repeat(400_000)}},
    ]));
    let without = with_blocks(json!([
        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": ""}},
    ]));
    for (body, tokens) in [(image, start_tokens(&without)), (large(1), 200_000)] {
        let (upstream, gate) = Upstream::gated().await;
        let door = serve(config(&upstream.url)).await;
        let client = spawn_post(&door.url, body);
        let usage = door.usage_when(|usage| usage.cost_nano_usd > 0).await;
        assert_eq!(opus_counts(&usage), (tokens, 0, 0, tokens * 5_000));
        gate.add_permits(1);
        assert_eq!(client.await.unwrap().0, StatusCode::OK);
        assert_eq!(door.end().await.cost_nano_usd, JSON_COST);
    }
}

#[tokio::test]
async fn a_started_request_counts_for_the_budget_before_its_answer() {
    let (upstream, gate) = Upstream::gated().await;
    // The budget is what one request starts at.
    let door = serve(with_budget(&upstream.url, start_cost() as f64 / 1e9)).await;
    let first = spawn_post(&door.url, request());
    seen_reaches(&upstream, 1).await;
    let second = tokio::time::timeout(Duration::from_secs(5), open(&door.url, &request())).await;
    let second = second.expect("the door refuses the second at once");
    assert_eq!(second.status(), StatusCode::FORBIDDEN);
    assert!(second.text().await.unwrap().contains("the run's budget is spent"));
    gate.add_permits(1);
    assert_eq!(first.await.unwrap().0, StatusCode::OK);
    let usage = door.end().await;
    assert_eq!((usage.cost_nano_usd, usage.refusals["budget"], upstream.seen().len()), (JSON_COST, 1, 1));
}

#[tokio::test]
async fn a_cut_stream_counts_max_tokens_and_its_last_input() {
    for after in [Some(overloaded()), None] {
        let (upstream, pieces) = Upstream::streaming().await;
        let door = serve(config(&upstream.url)).await;
        let response = open(&door.url, &streamed()).await;
        pieces.send(message_start(json!({"input_tokens": 1000, "output_tokens": 1}))).unwrap();
        if let Some(error) = &after {
            pieces.send(error.clone()).unwrap();
        }
        // The stream ends without message_stop.
        drop(pieces);
        response.text().await.unwrap();
        let usage = door.end().await;
        assert_eq!(opus_counts(&usage), (1000, 1024, 0, 1000 * 5_000 + 1024 * 25_000), "{after:?}");
    }
}

#[tokio::test]
async fn a_reset_after_the_request_went_out_is_a_cut_at_the_context_window() {
    let upstream = Upstream::resetting().await;
    let door = serve(config(&upstream.url)).await;
    for body in [request(), streamed()] {
        let answer = post(&door, "/v1/messages", &body).await;
        assert_eq!(answer.status, StatusCode::BAD_GATEWAY, "{}", answer.body);
        assert_eq!(answer.error_type(), "api_error");
    }
    let usage = door.end().await;
    assert_eq!(upstream.seen().len(), 2);
    assert_eq!(usage.requests["/v1/messages"], 2);
    // Each cut: 200,000 tokens of the context window at the 1-hour cache write's $10, and 1,024 of output at $25.
    assert_eq!(opus_counts(&usage), (0, 2048, 400_000, 2 * (200_000 * 10_000 + 1024 * 25_000)));
}

#[tokio::test]
async fn failures_that_cost_nothing() {
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let door = serve(config(&format!("http://{address}"))).await;
    assert_eq!(post(&door, "/v1/messages", &request()).await.status, StatusCode::BAD_GATEWAY);
    let usage = door.end().await;
    assert_eq!((usage.requests.len(), usage.models.len(), usage.cost_nano_usd), (0, 0, 0));

    let body = r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
    let upstream = Upstream::answering(529, body).await;
    let door = serve(config(&upstream.url)).await;
    let answer = post(&door, "/v1/messages", &request()).await;
    assert_eq!((answer.status.as_u16(), answer.body.as_str()), (529, body));
    let usage = door.end().await;
    assert_eq!((usage.requests["/v1/messages"], usage.models.len(), usage.cost_nano_usd), (1, 0, 0));

    let (upstream, pieces) = Upstream::streaming().await;
    let door = serve(config(&upstream.url)).await;
    let response = open(&door.url, &streamed()).await;
    pieces.send(overloaded()).unwrap();
    drop(pieces);
    assert_eq!(response.text().await.unwrap(), overloaded());
    let usage = door.end().await;
    assert_eq!((usage.requests["/v1/messages"], usage.models.len(), usage.cost_nano_usd), (1, 0, 0));
}

#[tokio::test]
async fn token_counting_is_free() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    let mut body = request();
    body.as_object_mut().unwrap().remove("max_tokens");
    assert_eq!(post(&door, "/v1/messages/count_tokens", &body).await.status, StatusCode::OK);
    let usage = door.end().await;
    assert_eq!((usage.requests["/v1/messages/count_tokens"], usage.models.len()), (1, 0));
}

#[tokio::test]
async fn a_message_request_without_a_positive_max_tokens_is_refused() {
    for max_tokens in [None, Some(json!(0)), Some(json!(-1)), Some(json!(1.5)), Some(json!("1024"))] {
        let mut body = request();
        match max_tokens {
            Some(max_tokens) => body["max_tokens"] = max_tokens,
            None => drop(body.as_object_mut().unwrap().remove("max_tokens")),
        }
        let upstream = Upstream::json().await;
        let door = serve(config(&upstream.url)).await;
        let answer = post(&door, "/v1/messages", &body).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(answer.error_type(), "permission_error");
        assert!(answer.body.contains("max_tokens"), "{}", answer.body);
        assert!(upstream.seen().is_empty());
        assert_eq!(door.end().await.refusals["maxTokens"], 1);
    }
}

#[tokio::test]
async fn a_huge_max_tokens_is_counted_at_the_context_window() {
    let upstream = Upstream::resetting().await;
    let door = serve(config(&upstream.url)).await;
    let mut body = request();
    body["max_tokens"] = json!(1_000_000_000_000u64);
    assert_eq!(post(&door, "/v1/messages", &body).await.status, StatusCode::BAD_GATEWAY);
    assert_eq!(opus(&door.end().await).output_tokens, 200_000);
}

// ---- A step past a prompt size ----

const HAIKU: &str = "claude-haiku-5-5";

/// Claude Haiku 5.5's price (Anthropic's price page, 2026-12-13): $0.10 input and $0.50 output up to 100,000 tokens
/// of prompt, five times that past it.
fn haiku_price() -> Value {
    json!({"input": 0.1, "output": 0.5, "cacheWrite5m": 0.125, "cacheWrite1h": 0.2, "cacheRead": 0.01,
        "serverToolRequest": 0.01, "contextTokens": 1000000, "above": {"tokens": 100000, "input": 0.5, "output": 2.5,
        "cacheWrite5m": 0.625, "cacheWrite1h": 1, "cacheRead": 0.05}})
}

/// `config` with Haiku at [`haiku_price`].
fn stepped(upstream: &str) -> Value {
    let mut config = config(upstream);
    config["prices"][HAIKU] = haiku_price();
    config
}

/// `request()` of Haiku.
fn haiku_request() -> Value {
    let mut body = request();
    body["model"] = json!(HAIKU);
    body
}

/// The usage of Haiku, or none.
fn haiku(usage: &DoorUsage) -> ModelUsage {
    usage.models.get(HAIKU).copied().unwrap_or_default()
}

#[test]
fn a_price_reads_and_writes_its_step_only_when_it_has_one() {
    let file = DoorFile::parse(&stepped("https://api.anthropic.com").to_string()).unwrap();
    let prices = file.prices.as_ref().unwrap();
    let step = prices[HAIKU].above.unwrap();
    assert_eq!((step.tokens, step.input, step.cache_read), (100_000, 0.5, 0.05));
    assert_eq!(prices[OPUS].above, None);
    let written = serde_json::to_value(&file).unwrap();
    assert_eq!(written["prices"][HAIKU]["above"]["tokens"], 100_000, "{written}");
    assert_eq!(DoorFile::parse(&written.to_string()).unwrap(), file);
    assert!(written["prices"][OPUS].get("above").is_none(), "not written without a step: {written}");
    // Scenario: No step; a file without one reads as before 0.40.0.
    let file = DoorFile::parse(&config("https://api.anthropic.com").to_string()).unwrap();
    assert!(file.prices.unwrap().values().all(|price| price.above.is_none()));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_is_counted_at_the_step_only_past_its_size_and_logged_so() {
    // 95,000 tokens of prompt: within; then 112,000: past.
    const WITHIN: &str = r#"{"type":"message","content":[],"usage":{"input_tokens":90000,
        "cache_read_input_tokens":5000,"output_tokens":1000}}"#;
    const PAST: &str = r#"{"type":"message","content":[],"usage":{"input_tokens":2000,
        "cache_creation_input_tokens":60000,"cache_creation":{"ephemeral_5m_input_tokens":60000,
        "ephemeral_1h_input_tokens":0},"cache_read_input_tokens":50000,"output_tokens":1000}}"#;
    let answered = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let upstream = Upstream::start(move || {
        let body = match answered.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => WITHIN,
            _ => PAST,
        };
        Response::builder().status(200).header("content-type", "application/json").body(Body::from(body)).unwrap()
    })
    .await;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &stepped(&upstream.url));
    let mut door = ChildDoor::start(input.path());
    let address = door.ready().await;
    assert_eq!(post_model(address, HAIKU).await, StatusCode::OK);
    assert_eq!(post_model(address, HAIKU).await, StatusCode::OK);
    door.sigterm();
    let (code, stderr) = tokio::task::spawn_blocking(move || door.wait_end(Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
    // Scenario: A prompt within the size: 90,000 × 100 + 5,000 × 10 + 1,000 × 500 nano-dollars.
    let within = 90_000 * 100 + 5_000 * 10 + 1_000 * 500;
    assert!(
        stderr.contains(&format!(
            "POST /v1/messages {HAIKU} 200 in=90000 out=1000 cw5m=0 cw1h=0 cr=5000 tools=0 nanoUsd={within}\n"
        )),
        "{stderr}"
    );
    // Scenario: A prompt past the size: every token at the step's prices.
    let past = 2_000 * 500 + 60_000 * 625 + 50_000 * 50 + 1_000 * 2_500;
    assert!(
        stderr.contains(&format!(
            "POST /v1/messages {HAIKU} 200 in=2000 out=1000 cw5m=60000 cw1h=0 cr=50000 tools=0 nanoUsd={past}\n"
        )),
        "{stderr}"
    );
    let usage = usage_when(input.path(), |_| true).await;
    assert_eq!((haiku(&usage).cost_nano_usd, usage.cost_nano_usd), (within + past, within + past));
}

#[tokio::test]
async fn a_cut_answer_is_counted_by_its_own_prompt() {
    // Scenario: A cut answer that saw no input: the context window, 1,000,000 tokens, as 1-hour cache writes at the
    // step's $1, and 1,024 of output at its $2.50.
    let upstream = Upstream::resetting().await;
    let door = serve(stepped(&upstream.url)).await;
    assert_eq!(post(&door, "/v1/messages", &haiku_request()).await.status, StatusCode::BAD_GATEWAY);
    let usage = haiku(&door.end().await);
    assert_eq!((usage.cache_write_1h_tokens, usage.output_tokens), (1_000_000, 1024));
    assert_eq!(usage.cost_nano_usd, 1_000_000 * 1_000 + 1024 * 2_500);
    // A cut stream with its last input: within the size at the model's own prices, past it at the step's.
    for (input, cost) in [(1_000u64, 1_000 * 100 + 1024 * 500), (150_000, 150_000 * 500 + 1024 * 2_500)] {
        let (upstream, pieces) = Upstream::streaming().await;
        let door = serve(stepped(&upstream.url)).await;
        let mut body = haiku_request();
        body["stream"] = json!(true);
        let response = open(&door.url, &body).await;
        pieces.send(message_start(json!({"input_tokens": input, "output_tokens": 1}))).unwrap();
        drop(pieces);
        response.text().await.unwrap();
        let usage = haiku(&door.end().await);
        assert_eq!((usage.input_tokens, usage.output_tokens, usage.cost_nano_usd), (input, 1024, cost), "{input}");
    }
}

#[tokio::test]
async fn an_answer_under_way_past_the_step_counts_its_input_at_the_step_for_the_budget() {
    // 150,000 tokens of input under way: $0.015 at Haiku's own price, $0.075 at the step's; the budget, $0.05, sits
    // between, so only the step's price spends it.
    let (upstream, pieces) = Upstream::streaming().await;
    let mut config = stepped(&upstream.url);
    config["budget"] = json!(0.05);
    let door = serve(config).await;
    let mut body = haiku_request();
    body["stream"] = json!(true);
    let mut response = open(&door.url, &body).await;
    pieces.send(message_start(json!({"input_tokens": 150_000, "output_tokens": 1}))).unwrap();
    assert!(response.chunk().await.unwrap().is_some());
    assert_eq!(post(&door, "/v1/messages", &haiku_request()).await.status, StatusCode::FORBIDDEN);
    pieces.send(message_stop()).unwrap();
    drop(pieces);
    while response.chunk().await.unwrap().is_some() {}
    let usage = door.end().await;
    assert_eq!((usage.refusals["budget"], usage.requests["/v1/messages"]), (1, 1));
    assert_eq!(haiku(&usage).cost_nano_usd, 150_000 * 500 + 2_500);
}

#[tokio::test]
async fn the_budget_is_spent_and_the_next_request_refused_but_token_counting() {
    let upstream = Upstream::json().await;
    // The budget is one answer's cost.
    let door = serve(with_budget(&upstream.url, 0.000_175)).await;
    assert_eq!(post(&door, "/v1/messages", &request()).await.status, StatusCode::OK);
    let usage = door.usage_when(|usage| usage.cost_nano_usd == JSON_COST).await;
    assert!(!usage.budget_exceeded, "the budget is reached, but nothing was refused yet");
    let answer = post(&door, "/v1/messages", &request()).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    assert_eq!(answer.error_type(), "permission_error");
    assert!(answer.body.contains("the run's budget is spent"), "{}", answer.body);
    assert_eq!(upstream.seen().len(), 1);
    let usage = door.usage_when(|usage| usage.budget_exceeded).await;
    assert_eq!(usage.refusals["budget"], 1);
    assert_eq!(post(&door, "/v1/messages/count_tokens", &request()).await.status, StatusCode::OK);
    assert_eq!(upstream.seen().len(), 2);
    let usage = door.end().await;
    assert_eq!((usage.cost_nano_usd, usage.requests["/v1/messages/count_tokens"]), (JSON_COST, 1));
}

#[tokio::test]
async fn a_response_under_way_at_the_budget_ends_whole() {
    let (upstream, pieces) = Upstream::streaming().await;
    let door = serve(with_budget(&upstream.url, 0.000_175)).await;
    let response = open(&door.url, &streamed()).await;
    let whole = [
        message_start(json!({"input_tokens": 10, "output_tokens": 1})),
        message_delta(json!({"output_tokens": 1000})),
        message_stop(),
    ];
    for piece in &whole {
        pieces.send(piece.clone()).unwrap();
    }
    drop(pieces);
    assert_eq!(response.text().await.unwrap(), whole.concat());
    let usage = door.usage_when(|usage| opus(usage).output_tokens > 0).await;
    assert_eq!(usage.cost_nano_usd, 10 * 5_000 + 1000 * 25_000);
    assert!(!usage.budget_exceeded);
    assert_eq!(post(&door, "/v1/messages", &request()).await.status, StatusCode::FORBIDDEN);
    assert!(door.end().await.budget_exceeded);
}

#[tokio::test]
async fn an_answer_under_way_counts_its_input_for_the_budget() {
    let (upstream, pieces) = Upstream::streaming().await;
    // The budget is 10 input tokens.
    let door = serve(with_budget(&upstream.url, 0.000_05)).await;
    let mut response = open(&door.url, &streamed()).await;
    pieces.send(message_start(json!({"input_tokens": 10, "output_tokens": 1}))).unwrap();
    assert!(response.chunk().await.unwrap().is_some());
    assert_eq!(post(&door, "/v1/messages", &request()).await.status, StatusCode::FORBIDDEN);
    pieces.send(message_stop()).unwrap();
    drop(pieces);
    while response.chunk().await.unwrap().is_some() {}
    let usage = door.end().await;
    assert_eq!((opus(&usage).input_tokens, usage.requests["/v1/messages"], usage.budget_exceeded), (10, 1, true));
}

#[tokio::test]
async fn a_request_that_waited_for_a_place_is_refused_once_the_budget_is_spent() {
    let (upstream, gate) = Upstream::gated().await;
    // Room for 8 requests at what they start at, and spent once one of them counts its answer.
    let budget = JSON_COST + 7 * start_cost();
    let door = serve(with_budget(&upstream.url, budget as f64 / 1e9)).await;
    let clients: Vec<_> = (0..8).map(|_| spawn_post(&door.url, request())).collect();
    seen_reaches(&upstream, 8).await;
    let ninth = spawn_post(&door.url, request());
    door.waiting_reaches(1).await;
    // One answer spends the budget and frees the place the 9th takes.
    gate.add_permits(1);
    let (status, body) = ninth.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("budget"), "{body}");
    gate.add_permits(7);
    for client in clients {
        assert_eq!(client.await.unwrap().0, StatusCode::OK);
    }
    let usage = door.end().await;
    assert_eq!(upstream.seen().len(), 8);
    assert_eq!((usage.cost_nano_usd, usage.refusals["budget"]), (8 * JSON_COST, 1));
}

#[tokio::test]
async fn the_usage_is_written_empty_before_ready_and_after_each_refusal() {
    let upstream = Upstream::json().await;
    let door = serve(config(&upstream.url)).await;
    let response = reqwest::get(format!("{}/ready", door.url)).await.unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let written: Value = serde_json::from_slice(&std::fs::read(door.out.path().join("usage.json")).unwrap()).unwrap();
    assert_eq!(
        written,
        json!({"format": 1, "requests": {}, "refusals": {}, "models": {}, "costNanoUsd": 0, "budgetExceeded": false})
    );
    let without_token = reqwest::Client::new().post(format!("{}/v1/messages", door.url)).send().await.unwrap();
    assert_eq!(without_token.status(), StatusCode::UNAUTHORIZED);
    door.usage_when(|usage| usage.refusals.get("token") == Some(&1)).await;
    assert_eq!(post(&door, "/v1/files", &request()).await.status, StatusCode::NOT_FOUND);
    let mut body = request();
    body["model"] = json!("claude-unpriced");
    assert_eq!(post(&door, "/v1/messages", &body).await.status, StatusCode::FORBIDDEN);
    let usage = door.usage_when(|usage| usage.refusals.len() == 3).await;
    assert_eq!((usage.refusals["path"], usage.refusals["model"]), (1, 1));
    assert!(usage.requests.is_empty());
    assert_eq!(post(&door, "/v1/messages", &request()).await.status, StatusCode::OK);
    let written: Value = serde_json::from_slice(&std::fs::read(door.out.path().join("usage.json")).unwrap()).unwrap();
    let usage = door.end().await;
    assert_eq!(usage.requests["/v1/messages"], 1);
    assert!(written["refusals"]["token"] == 1, "{written}");
    assert_eq!(
        serde_json::to_value(usage.models[OPUS]).unwrap(),
        json!({"inputTokens": 10, "outputTokens": 5, "cacheWrite5mTokens": 0, "cacheWrite1hTokens": 0,
            "cacheReadTokens": 0, "serverToolRequests": 0, "costNanoUsd": 175_000})
    );
}

// ---- The binary: start and stop ----

/// Listens on a free port that the system gives the door, so no other test can take it in between.
const ANY_PORT: &str = "127.0.0.1:0";

/// The start of the line that says where a door listens.
const LISTENING: &str = "cicada-sandbox door: listening on ";

/// A door as a child process, and what it wrote to stderr so far.
struct ChildDoor {
    child: Child,
    stderr: Arc<Mutex<String>>,
    reader: std::thread::JoinHandle<()>,
}

impl ChildDoor {
    /// Starts the door on [`ANY_PORT`] with `input` as its input and output folder.
    fn start(input: &Path) -> Self {
        Self::start_on(input, ANY_PORT)
    }

    fn start_on(input: &Path, listen: &str) -> Self {
        Self::start_with(input, input, listen, |_| {})
    }

    fn start_with(input: &Path, out: &Path, listen: &str, configure: impl FnOnce(&mut std::process::Command)) -> Self {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_cicada-sandbox"));
        command
            .args(["door", "--in"])
            .arg(input)
            .args(["--out"])
            .arg(out)
            .args(["--listen", listen])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        configure(&mut command);
        let mut child = command.spawn().unwrap();
        let stderr = Arc::new(Mutex::new(String::new()));
        let (mut pipe, into) = (child.stderr.take().unwrap(), stderr.clone());
        let reader = std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read @ 1..) = pipe.read(&mut buffer) {
                into.lock().unwrap().push_str(&String::from_utf8_lossy(&buffer[..read]));
            }
        });
        Self { child, stderr, reader }
    }

    fn log(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }

    /// The addresses the door says it listens on, once that line is whole.
    fn addresses(&self) -> Option<Vec<SocketAddr>> {
        let log = self.log();
        let (whole, _) = log.rsplit_once('\n')?;
        let addresses = whole.lines().find_map(|line| line.strip_prefix(LISTENING))?;
        Some(addresses.split(", ").map(|address| address.parse().unwrap()).collect())
    }

    /// Waits until the door is ready: its address.
    async fn ready(&mut self) -> SocketAddr {
        self.all_ready().await[0]
    }

    /// Waits until the door is ready: every address it listens on, each of which answered `GET /ready`. Panics with
    /// the door's exit code and stderr once the door has ended, also when it ends before it answers, or after
    /// [`PATIENCE`].
    async fn all_ready(&mut self) -> Vec<SocketAddr> {
        let start = Instant::now();
        let addresses = loop {
            self.still_runs().await;
            if let Some(addresses) = self.addresses() {
                break addresses;
            }
            if start.elapsed() > PATIENCE {
                self.child.kill().unwrap();
                panic!("the door still ran and was not ready after {PATIENCE:?}: {}", self.log());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        for address in &addresses {
            let ready = reqwest::Client::new().get(format!("http://{address}/ready")).timeout(PATIENCE);
            match ready.send().await {
                Ok(response) => assert_eq!(response.status(), StatusCode::NO_CONTENT, "{address}: {}", self.log()),
                Err(error) => {
                    // A door that ends closes its connections a moment before it can be reaped.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    self.still_runs().await;
                    panic!("no answer on {address}: {error:?}: {}", self.log())
                }
            }
        }
        addresses
    }

    /// Panics with the door's exit code and stderr when it has ended.
    async fn still_runs(&mut self) {
        let Some(status) = self.child.try_wait().unwrap() else { return };
        // The reader ends with the door: then the text is whole.
        while !self.reader.is_finished() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("the door ended before it was ready, with exit code {:?}: {}", status.code(), self.log());
    }

    /// Waits until the door's stderr holds `needle`, within [`PATIENCE`].
    async fn shows(&self, needle: &str) {
        let start = Instant::now();
        while !self.log().contains(needle) {
            assert!(start.elapsed() < PATIENCE, "no {needle:?} in {}", self.log());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn sigterm(&self) {
        let pid = nix::unistd::Pid::from_raw(i32::try_from(self.child.id()).unwrap());
        nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
    }

    /// Waits for the door to end within `limit`: its exit code and stderr.
    fn wait_end(mut self, limit: Duration) -> (Option<i32>, String) {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                self.reader.join().unwrap();
                return (status.code(), self.stderr.lock().unwrap().clone());
            }
            if start.elapsed() > limit {
                self.child.kill().unwrap();
                panic!("the door did not end within {limit:?}: {}", self.log());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Posts a small request with `model` to the door at `address`: its status.
async fn post_model(address: SocketAddr, model: &str) -> StatusCode {
    let mut body = request();
    body["model"] = json!(model);
    let response = reqwest::Client::new()
        .post(format!("http://{address}/v1/messages"))
        .header("x-api-key", TOKEN)
        .header("anthropic-version", "2023-06-01")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    response.status()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proxy_in_the_environment_is_ignored() {
    let upstream = Upstream::json().await;
    let proxy = Upstream::json().await;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config(&upstream.url));
    let mut door = ChildDoor::start_with(input.path(), input.path(), ANY_PORT, |command| {
        for name in ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
            command.env(name, &proxy.url);
        }
        command.env_remove("NO_PROXY").env_remove("no_proxy");
    });
    let address = door.ready().await;
    assert_eq!(post_model(address, OPUS).await, StatusCode::OK);
    door.sigterm();
    let (code, stderr) = tokio::task::spawn_blocking(move || door.wait_end(Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(upstream.seen().len(), 1);
    assert!(proxy.seen().is_empty(), "the request went through the proxy");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_without_a_price_is_logged_escaped_and_cut() {
    let upstream = Upstream::json().await;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config(&upstream.url));
    let mut door = ChildDoor::start(input.path());
    let address = door.ready().await;
    let model = format!("evil\ncicada-sandbox door: POST /v1/messages forged 200\n{}", "x".repeat(100_000));
    assert_eq!(post_model(address, &model).await, StatusCode::FORBIDDEN);
    assert_eq!(post_model(address, OPUS).await, StatusCode::OK);
    // A long path and a method of the client's own are cut and escaped as the model is.
    let long = reqwest::Client::new()
        .post(format!("http://{address}/v1/{}", "p".repeat(65_000)))
        .header("x-api-key", TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(long.status(), StatusCode::NOT_FOUND);
    let method = reqwest::Method::from_bytes("M".repeat(1000).as_bytes()).unwrap();
    let odd = reqwest::Client::new().request(method, format!("http://{address}/v1/messages")).send().await.unwrap();
    assert_eq!(odd.status(), StatusCode::UNAUTHORIZED);
    door.sigterm();
    let (code, stderr) = tokio::task::spawn_blocking(move || door.wait_end(Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert!(lines.iter().all(|line| line.len() < 200), "{stderr}");
    assert!(!lines.iter().any(|line| line.starts_with("cicada-sandbox door: POST /v1/messages forged")), "{stderr}");
    assert!(stderr.contains(r#"POST /v1/messages "evil\ncicada-sandbox door: POST"#), "{stderr}");
    assert!(stderr.contains(&format!("POST /v1/messages {OPUS} 200 in=10 out=5 ")), "{stderr}");
    assert!(stderr.contains(&format!(r#"POST "/v1/{}" - 404"#, "p".repeat(60))), "{stderr}");
    assert!(stderr.contains(&format!(r#""{}" /v1/messages - 401"#, "M".repeat(64))), "{stderr}");
}

/// `config` with the MCP servers `mcp`.
fn with_mcp(mcp: Value) -> Value {
    let mut config = config("https://api.anthropic.com");
    config["mcp"] = mcp;
    config
}

/// An MCP server `name` with one tool and no credential.
fn mcp_server(name: &str) -> Value {
    json!({"name": name, "url": "https://example.com/mcp", "tools": ["search"]})
}

#[test]
fn a_bad_config_exits_2_before_it_listens() {
    let without_context = {
        let mut config = config("https://api.anthropic.com");
        config["prices"][OPUS].as_object_mut().unwrap().remove("contextTokens");
        config
    };
    let without = |fields: &[&str]| {
        let mut config = config("https://api.anthropic.com");
        for field in fields {
            config.as_object_mut().unwrap().remove(*field);
        }
        config
    };
    let cases: Vec<(&str, Value)> = vec![
        ("only part of the LLM part, without budget:", without(&["budget"])),
        // Scenario: Part of the LLM.
        ("only part of the LLM part, without keyFile:", without(&["keyFile"])),
        ("only part of the LLM part, without keyFile, budget, prices:", without(&["keyFile", "budget", "prices"])),
        ("has betas without the LLM part", without(&["upstream", "keyFile", "budget", "prices"])),
        ("has serverTools without the LLM part", {
            let mut config = without(&["upstream", "keyFile", "budget", "prices", "betas"]);
            config["serverTools"] = json!(["web_search"]);
            config
        }),
        // Scenario: A kind without the LLM part.
        ("has keyKind without the LLM part", {
            let mut config = without(&["upstream", "keyFile", "budget", "prices", "betas"]);
            config["keyKind"] = json!("oauthToken");
            config
        }),
        ("unknown variant `password`, expected `apiKey` or `oauthToken`", {
            let mut config = config("https://api.anthropic.com");
            config["keyKind"] = json!("password");
            config
        }),
        ("budget 0 is not above 0", with_budget("https://api.anthropic.com", 0.0)),
        ("budget -1 is not above 0", with_budget("https://api.anthropic.com", -1.0)),
        ("more than 9 decimal places", with_budget("https://api.anthropic.com", 0.000_000_000_1)),
        ("more than 6 decimal places", {
            let mut config = config("https://api.anthropic.com");
            config["prices"][OPUS]["input"] = json!(0.000_000_1);
            config
        }),
        ("no model", {
            let mut config = config("https://api.anthropic.com");
            config["prices"] = json!({});
            config
        }),
        ("contextTokens", without_context),
        // Scenario: A bad step.
        ("has above.tokens 0, which is not above 0 and below its contextTokens 1000000", {
            let mut config = stepped("https://api.anthropic.com");
            config["prices"][HAIKU]["above"]["tokens"] = json!(0);
            config
        }),
        ("has above.tokens 1000000, which is not above 0 and below its contextTokens 1000000", {
            let mut config = stepped("https://api.anthropic.com");
            config["prices"][HAIKU]["above"]["tokens"] = json!(1_000_000);
            config
        }),
        ("has above.input 0.05, lower than its own 0.1", {
            let mut config = stepped("https://api.anthropic.com");
            config["prices"][HAIKU]["above"]["input"] = json!(0.05);
            config
        }),
        ("has above.cacheRead 0.0500001, which has more than 6 decimal places", {
            let mut config = stepped("https://api.anthropic.com");
            config["prices"][HAIKU]["above"]["cacheRead"] = json!(0.050_000_1);
            config
        }),
        ("unknown field `serverToolRequest`", {
            let mut config = stepped("https://api.anthropic.com");
            config["prices"][HAIKU]["above"]["serverToolRequest"] = json!(0.01);
            config
        }),
        ("empty token", {
            let mut config = config("https://api.anthropic.com");
            config["token"] = json!("");
            config
        }),
        ("negative", {
            let mut config = config("https://api.anthropic.com");
            config["prices"][OPUS]["output"] = json!(-1);
            config
        }),
        ("loopback", config("http://api.anthropic.com")),
        ("no URL", config("not a url")),
        ("empty prefix", {
            let mut config = config("https://api.anthropic.com");
            config["serverTools"] = json!([""]);
            config
        }),
        ("below the input folder", {
            let mut config = config("https://api.anthropic.com");
            config["keyFile"] = json!("../anthropic.key");
            config
        }),
        ("is a wildcard with private", {
            let mut config = config("https://api.anthropic.com");
            config["egress"] = json!([{"host": "*.example.com", "private": true}]);
            config
        }),
        ("is not named by 1 to 32", with_mcp(json!([mcp_server("git_hub")]))),
        ("names the mcp server \"github\" twice", with_mcp(json!([mcp_server("github"), mcp_server("github")]))),
        ("has no tools", with_mcp(json!([{"name": "github", "url": "https://example.com/mcp", "tools": []}]))),
        ("is not https", with_mcp(json!([{"name": "github", "url": "http://example.com/mcp", "tools": ["a"]}]))),
        (
            "cannot read the credential file",
            with_mcp(json!([{"name": "github", "url": "https://example.com/mcp", "credentialFile": "none.token",
                "tools": ["a"]}])),
        ),
    ];
    for (needle, config) in cases {
        let input = tempfile::tempdir().unwrap();
        write_inputs(input.path(), &config);
        let (code, stderr) = ChildDoor::start(input.path()).wait_end(Duration::from_secs(10));
        assert_eq!(code, Some(2), "{needle}: {stderr}");
        assert!(stderr.contains(needle), "{needle}: {stderr}");
        assert!(!stderr.contains(LISTENING), "{needle}: {stderr}");
    }
    // An empty key, and a missing door.json.
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    std::fs::write(input.path().join("anthropic.key"), " \n").unwrap();
    let (code, stderr) = ChildDoor::start(input.path()).wait_end(Duration::from_secs(10));
    assert_eq!((code, stderr.contains("empty")), (Some(2), true), "{stderr}");
    let empty = tempfile::tempdir().unwrap();
    let (code, stderr) = ChildDoor::start(empty.path()).wait_end(Duration::from_secs(10));
    assert_eq!((code, stderr.contains("door.json")), (Some(2), true), "{stderr}");
}

#[test]
fn a_port_in_use_exits_2() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    let address = taken.local_addr().unwrap().to_string();
    let (code, stderr) = ChildDoor::start_on(input.path(), &address).wait_end(Duration::from_secs(10));
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("cannot listen"), "{stderr}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_binds_every_address_it_gives() {
    use std::collections::BTreeSet;
    use std::net::ToSocketAddrs;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    let mut door = ChildDoor::start_on(input.path(), "localhost:0");
    let answered: BTreeSet<_> = door.all_ready().await.iter().map(SocketAddr::ip).collect();
    let given: BTreeSet<_> = ("localhost", 0).to_socket_addrs().unwrap().map(|address| address.ip()).collect();
    assert_eq!(answered, given);
    door.sigterm();
    let (code, stderr) = tokio::task::spawn_blocking(move || door.wait_end(Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(0), "{answered:?}: {stderr}");
}

/// A test whose door does not start says why, with the door's exit code and stderr.
#[tokio::test]
#[should_panic(
    expected = "the door ended before it was ready, with exit code Some(2): cicada-sandbox: cannot listen on"
)]
async fn the_wait_for_a_door_that_ended_says_why() {
    let taken = std::net::TcpListener::bind(ANY_PORT).unwrap();
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    ChildDoor::start_on(input.path(), &taken.local_addr().unwrap().to_string()).ready().await;
}

#[test]
fn a_name_it_cannot_use_exits_2() {
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    // `.invalid` never resolves (RFC 6761); 192.0.2.1 (TEST-NET-1) is no address of this host.
    for listen in ["door.invalid:8080", "192.0.2.1:8080"] {
        let (code, stderr) = ChildDoor::start_on(input.path(), listen).wait_end(Duration::from_secs(30));
        assert_eq!(code, Some(2), "{listen}: {stderr}");
        assert!(stderr.contains(&format!("cannot listen on {listen}: ")), "{listen}: {stderr}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sigterm_waits_for_the_response_under_way_and_exits_0() {
    let (upstream, pieces) = Upstream::streaming().await;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config(&upstream.url));
    let mut door = ChildDoor::start(input.path());
    let address = door.ready().await;
    let mut response = reqwest::Client::new()
        .post(format!("http://{address}/v1/messages"))
        .header("x-api-key", TOKEN)
        .header("anthropic-version", "2023-06-01")
        .body(request().to_string())
        .send()
        .await
        .unwrap();
    let start = message_start(json!({"input_tokens": 100, "output_tokens": 1}));
    pieces.send(start.clone()).unwrap();
    assert_eq!(response.chunk().await.unwrap().unwrap(), start);
    door.sigterm();
    // Once the door took SIGTERM, it accepts no more, and waits for the response under way.
    let start = Instant::now();
    while reqwest::get(format!("http://{address}/ready")).await.is_ok() {
        assert!(start.elapsed() < Duration::from_secs(5), "the door still accepts");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(door.child.try_wait().unwrap().is_none(), "the door ended with a response under way");
    pieces.send(message_stop()).unwrap();
    drop(pieces);
    assert_eq!(response.chunk().await.unwrap().unwrap(), message_stop());
    assert!(response.chunk().await.unwrap().is_none());
    let (code, stderr) = tokio::task::spawn_blocking(move || door.wait_end(Duration::from_secs(5))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains("POST /v1/messages claude-opus-5-5 200 in=100 out=1 "), "{stderr}");
    assert!(!stderr.contains(KEY) && !stderr.contains(TOKEN), "{stderr}");
    let usage = usage_when(input.path(), |_| true).await;
    assert_eq!(opus_counts(&usage), (100, 1, 0, 100 * 5_000 + 25_000), "counted whole");
}

#[tokio::test(flavor = "multi_thread")]
async fn at_the_stop_a_waiting_request_answers_503_and_what_does_not_end_in_5_seconds_is_cut() {
    let (upstream, _gate) = Upstream::gated().await;
    let door = serve(config(&upstream.url)).await;
    let clients: Vec<_> = (0..8).map(|_| spawn_post(&door.url, request())).collect();
    seen_reaches(&upstream, 8).await;
    let ninth = spawn_post(&door.url, request());
    door.waiting_reaches(1).await;
    let started = Instant::now();
    let ended = tokio::spawn(door.end());
    let (status, body) = ninth.await.unwrap();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(body.contains("api_error") && body.contains("the door is stopping"), "{body}");
    let usage = ended.await.unwrap();
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(4500) && waited < Duration::from_secs(8), "{waited:?}");
    // In this process the cut exchanges' tasks outlive the door, so their clients never end; the binary exits.
    for client in clients {
        client.abort();
    }
    assert_eq!(upstream.seen().len(), 8, "the waiting request went out");
    assert_eq!((usage.requests["/v1/messages"], usage.refusals["stopping"]), (8, 1));
    // Eight cuts, none of which saw its input: the context window and max_tokens each.
    assert_eq!(opus_counts(&usage), (0, 8 * 1024, 8 * 200_000, 8 * (200_000 * 10_000 + 1024 * 25_000)));
}

#[tokio::test(flavor = "multi_thread")]
async fn sigterm_with_an_answer_that_does_not_end_counts_it_cut_and_exits_0() {
    let (upstream, _gate) = Upstream::gated().await;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config(&upstream.url));
    let mut door = ChildDoor::start(input.path());
    let address = door.ready().await;
    let client = spawn_post(&format!("http://{address}"), request());
    seen_reaches(&upstream, 1).await;
    let started = Instant::now();
    door.sigterm();
    let (code, stderr) = tokio::task::spawn_blocking(move || door.wait_end(Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(4500) && waited < Duration::from_secs(8), "{waited:?}");
    let _ = client.await;
    let usage = usage_when(input.path(), |_| true).await;
    assert_eq!(opus_counts(&usage), (0, 1024, 200_000, 200_000 * 10_000 + 1024 * 25_000));
    assert!(usage.complete, "a cut answer is counted, so nothing is missing");
    assert_eq!(stderr.matches(" cut at the stop").count(), 1, "{stderr}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_output_folder_that_cannot_be_written_exits_2_before_ready() {
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    let missing = input.path().join("missing");
    let door = ChildDoor::start_with(input.path(), &missing, ANY_PORT, |_| {});
    let (code, stderr) = tokio::task::spawn_blocking(move || door.wait_end(Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("usage.json"), "{stderr}");
    assert!(!stderr.contains(LISTENING), "{stderr}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_later_write_that_fails_is_logged_and_the_next_writes_it_all() {
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    let mut door = ChildDoor::start(input.path());
    let address = door.ready().await;
    // A folder where the temporary file goes fails each write until it is gone.
    let blocker = input.path().join(".usage.json.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let refuse = || reqwest::Client::new().post(format!("http://{address}/v1/messages")).send();
    assert_eq!(refuse().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    door.shows("the next write tries again").await;
    std::fs::remove_dir(&blocker).unwrap();
    assert_eq!(refuse().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    usage_when(input.path(), |usage| usage.refusals.get("token") == Some(&2)).await;
    door.sigterm();
    let (code, stderr) = tokio::task::spawn_blocking(move || door.wait_end(Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_final_write_that_fails_exits_1() {
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    let mut door = ChildDoor::start(input.path());
    door.ready().await;
    std::fs::create_dir(input.path().join(".usage.json.tmp")).unwrap();
    door.sigterm();
    let (code, stderr) = tokio::task::spawn_blocking(move || door.wait_end(Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("at the end"), "{stderr}");
}

/// Posts the JSON-RPC message `body` to the door's MCP endpoint at `address` with the run token: its answer.
async fn post_mcp(address: SocketAddr, body: Value) -> Value {
    let response = reqwest::Client::new()
        .post(format!("http://{address}/mcp"))
        .bearer_auth(TOKEN)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_servers_url_path_reaches_neither_the_agent_nor_the_log() {
    // Nothing listens on port 1; some providers put a key in the path.
    let url = "http://127.0.0.1:1/mcp/sk-secret-in-the-path";
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &with_mcp(json!([{"name": "closed", "url": url, "tools": ["search"]}])));
    let mut door = ChildDoor::start(input.path());
    let address = door.ready().await;
    let listed = post_mcp(address, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
    assert_eq!(listed["result"]["tools"], json!([]), "{listed}");
    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "closed__search"}});
    let called = post_mcp(address, call).await;
    let text = called["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("the door cannot reach the server: "), "{text}");
    assert!(!called.to_string().contains("sk-secret"), "{called}");
    door.shows("tools/call closed__search 200").await;
    door.sigterm();
    let (code, log) = door.wait_end(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{log}");
    assert!(log.contains("is left out of tools/list: the door cannot reach the server"), "{log}");
    assert!(!log.contains("sk-secret"), "{log}");
}
