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
use cicada_sandbox::door::Door;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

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
                answer()
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Upstream { url, seen }
    }

    /// Answers JSON with `content-type`, `request-id`, `retry-after`, `x-should-retry` and another header.
    async fn json() -> Upstream {
        Upstream::start(|| {
            Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .header("request-id", "req_011")
                .header("retry-after", "3")
                .header("x-should-retry", "false")
                .header("x-other", "kept upstream")
                .body(Body::from(r#"{"type":"message","content":[]}"#))
                .unwrap()
        })
        .await
    }

    /// Streams the pieces sent on the answer's channel, and ends when it closes.
    async fn streaming() -> (Upstream, mpsc::UnboundedSender<&'static str>) {
        let (pieces, receiver) = mpsc::unbounded_channel::<&'static str>();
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

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

fn price() -> Value {
    json!({"input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
        "serverToolRequest": 0.01, "contextTokens": 200000})
}

fn config(upstream: &str) -> Value {
    json!({"format": 1, "token": TOKEN, "upstream": upstream, "keyFile": "anthropic.key", "betas": BETAS,
        "prices": {OPUS: price(), "claude-haiku-5-5": price()}})
}

/// Writes `door.json` and the key file (with a trailing newline, trimmed by the door) into `folder`.
fn write_inputs(folder: &Path, config: &Value) {
    std::fs::write(folder.join("door.json"), config.to_string()).unwrap();
    std::fs::write(folder.join("anthropic.key"), format!("{KEY}\n")).unwrap();
}

/// A door served in-process on a loopback port.
struct Served {
    url: String,
    _input: tempfile::TempDir,
}

async fn serve(config: Value) -> Served {
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config);
    let door = Door::open(input.path()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(cicada_sandbox::door::serve(door, listener, std::future::pending()));
    Served { url, _input: input }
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

/// A main turn as recording.md shows the pinned Claude Code's.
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
            {"role": "system", "content": "Deferred tools: mcp__cicada__submit_result"},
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
    assert_eq!(answer.body, r#"{"type":"message","content":[]}"#);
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
        pieces.send(piece).unwrap();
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

// ---- The binary: start and stop ----

fn free_address() -> SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap()
}

fn start_door(input: &Path, listen: &str) -> Child {
    start_door_with(input, listen, |_| {})
}

fn start_door_with(input: &Path, listen: &str, configure: impl FnOnce(&mut std::process::Command)) -> Child {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_cicada-sandbox"));
    command
        .args(["door", "--in"])
        .arg(input)
        .args(["--out"])
        .arg(input)
        .args(["--listen", listen])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    configure(&mut command);
    command.spawn().unwrap()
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
    let address = free_address();
    let child = start_door_with(input.path(), &address.to_string(), |command| {
        for name in ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
            command.env(name, &proxy.url);
        }
        command.env_remove("NO_PROXY").env_remove("no_proxy");
    });
    wait_ready(address).await;
    assert_eq!(post_model(address, OPUS).await, StatusCode::OK);
    sigterm(&child);
    let (code, stderr) = tokio::task::spawn_blocking(move || wait_end(child, Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(upstream.seen().len(), 1);
    assert!(proxy.seen().is_empty(), "the request went through the proxy");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_without_a_price_is_logged_escaped_and_cut() {
    let upstream = Upstream::json().await;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config(&upstream.url));
    let address = free_address();
    let child = start_door(input.path(), &address.to_string());
    wait_ready(address).await;
    let model = format!("evil\ncicada-sandbox door: POST /v1/messages forged 200\n{}", "x".repeat(100_000));
    assert_eq!(post_model(address, &model).await, StatusCode::FORBIDDEN);
    assert_eq!(post_model(address, OPUS).await, StatusCode::OK);
    sigterm(&child);
    let (code, stderr) = tokio::task::spawn_blocking(move || wait_end(child, Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert!(lines.iter().all(|line| line.len() < 200), "{stderr}");
    assert!(!lines.iter().any(|line| line.starts_with("cicada-sandbox door: POST /v1/messages forged")), "{stderr}");
    assert!(stderr.contains(r#"POST /v1/messages "evil\ncicada-sandbox door: POST"#), "{stderr}");
    assert!(stderr.contains(&format!("POST /v1/messages {OPUS} 200")), "{stderr}");
}

/// Waits for `child` to end within `limit`: its exit code and stderr.
fn wait_end(mut child: Child, limit: Duration) -> (Option<i32>, String) {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            let mut stderr = String::new();
            child.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
            return (status.code(), stderr);
        }
        if start.elapsed() > limit {
            child.kill().unwrap();
            panic!("the door did not end within {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

async fn wait_ready(address: SocketAddr) {
    let start = Instant::now();
    loop {
        if let Ok(response) = reqwest::get(format!("http://{address}/ready")).await
            && response.status() == StatusCode::NO_CONTENT
        {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "the door never became ready");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[test]
fn a_bad_config_exits_2_before_it_listens() {
    let without_context = {
        let mut config = config("https://api.anthropic.com");
        config["prices"][OPUS].as_object_mut().unwrap().remove("contextTokens");
        config
    };
    let cases: Vec<(&str, Value)> = vec![
        ("budget", {
            let mut config = config("https://api.anthropic.com");
            config["budget"] = json!(10);
            config
        }),
        ("no model", {
            let mut config = config("https://api.anthropic.com");
            config["prices"] = json!({});
            config
        }),
        ("contextTokens", without_context),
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
    ];
    for (needle, config) in cases {
        let input = tempfile::tempdir().unwrap();
        write_inputs(input.path(), &config);
        let address = free_address();
        let (code, stderr) = wait_end(start_door(input.path(), &address.to_string()), Duration::from_secs(10));
        assert_eq!(code, Some(2), "{needle}: {stderr}");
        assert!(stderr.contains(needle), "{needle}: {stderr}");
        assert!(std::net::TcpStream::connect(address).is_err(), "{needle}: something listens");
    }
    // An empty key, and a missing door.json.
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    std::fs::write(input.path().join("anthropic.key"), " \n").unwrap();
    let (code, stderr) = wait_end(start_door(input.path(), "127.0.0.1:0"), Duration::from_secs(10));
    assert_eq!((code, stderr.contains("empty")), (Some(2), true), "{stderr}");
    let empty = tempfile::tempdir().unwrap();
    let (code, stderr) = wait_end(start_door(empty.path(), "127.0.0.1:0"), Duration::from_secs(10));
    assert_eq!((code, stderr.contains("door.json")), (Some(2), true), "{stderr}");
}

#[test]
fn a_port_in_use_exits_2() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config("https://api.anthropic.com"));
    let address = taken.local_addr().unwrap().to_string();
    let (code, stderr) = wait_end(start_door(input.path(), &address), Duration::from_secs(10));
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("cannot listen"), "{stderr}");
}

fn sigterm(child: &Child) {
    let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap());
    nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sigterm_waits_for_the_response_under_way_and_exits_0() {
    let (upstream, pieces) = Upstream::streaming().await;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config(&upstream.url));
    let address = free_address();
    let child = start_door(input.path(), &address.to_string());
    wait_ready(address).await;
    let mut response = reqwest::Client::new()
        .post(format!("http://{address}/v1/messages"))
        .header("x-api-key", TOKEN)
        .header("anthropic-version", "2023-06-01")
        .body(request().to_string())
        .send()
        .await
        .unwrap();
    pieces.send("event: message_start\n\n").unwrap();
    assert_eq!(response.chunk().await.unwrap().unwrap(), "event: message_start\n\n");
    sigterm(&child);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut child = child;
    assert!(child.try_wait().unwrap().is_none(), "the door ended with a response under way");
    assert!(reqwest::get(format!("http://{address}/ready")).await.is_err(), "the door still accepts");
    pieces.send("event: message_stop\n\n").unwrap();
    drop(pieces);
    assert_eq!(response.chunk().await.unwrap().unwrap(), "event: message_stop\n\n");
    assert!(response.chunk().await.unwrap().is_none());
    let (code, stderr) = tokio::task::spawn_blocking(move || wait_end(child, Duration::from_secs(5))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains("POST /v1/messages claude-opus-5-5 200"), "{stderr}");
    assert!(!stderr.contains(KEY) && !stderr.contains(TOKEN), "{stderr}");
}

#[tokio::test(flavor = "multi_thread")]
async fn sigterm_waits_at_most_5_seconds() {
    let (upstream, pieces) = Upstream::streaming().await;
    let input = tempfile::tempdir().unwrap();
    write_inputs(input.path(), &config(&upstream.url));
    let address = free_address();
    let child = start_door(input.path(), &address.to_string());
    wait_ready(address).await;
    let mut response = reqwest::Client::new()
        .post(format!("http://{address}/v1/messages"))
        .header("x-api-key", TOKEN)
        .header("anthropic-version", "2023-06-01")
        .body(request().to_string())
        .send()
        .await
        .unwrap();
    pieces.send("event: message_start\n\n").unwrap();
    assert!(response.chunk().await.unwrap().is_some());
    let started = Instant::now();
    sigterm(&child);
    let (code, stderr) = tokio::task::spawn_blocking(move || wait_end(child, Duration::from_secs(10))).await.unwrap();
    assert_eq!(code, Some(0), "{stderr}");
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(4500) && waited < Duration::from_secs(8), "{waited:?}");
    drop(pieces);
}
