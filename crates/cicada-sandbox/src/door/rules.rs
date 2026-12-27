//! What passes the door: the query, the headers and the body of a request to an endpoint it serves. Each check
//! answers `Err` with the rule it breaks, which the door names in its 403 and counts in its usage.

use axum::http::HeaderMap;
use serde_json::{Map, Value};

use super::{DoorFile, KeyKind, OAUTH_BETA};

/// A refusal: the rule broken, by the name the usage counts it under, and why, which the 403 says.
#[derive(Debug)]
pub(super) struct Refused {
    pub(super) rule: &'static str,
    pub(super) message: String,
}

/// A refusal of `rule`, saying `message`.
pub(super) fn refused(rule: &'static str, message: impl Into<String>) -> Refused {
    Refused { rule, message: message.into() }
}

/// The `anthropic-version` the door lets through, the one the pinned Claude Code sends.
pub(super) const ANTHROPIC_VERSION: &str = "2023-06-01";

/// The top-level fields of a request's body; any other, such as `thread`, `fallbacks`, `mcp_servers` or
/// `container`, is refused by name. `output_config` holds only a string `effort` ([`check_output_config`]).
const FIELDS: [&str; 15] = [
    "model",
    "messages",
    "system",
    "max_tokens",
    "metadata",
    "stop_sequences",
    "stream",
    "temperature",
    "top_k",
    "top_p",
    "tools",
    "tool_choice",
    "thinking",
    "context_management",
    "output_config",
];

/// The roles of a message.
const ROLES: [&str; 3] = ["user", "assistant", "system"];

/// The keys of a message: a beta can add a field to a message that brings a tool or a source. A `system` message
/// may also hold `output_config` ([`check_output_config`]).
const MESSAGE_KEYS: [&str; 2] = ["role", "content"];

/// The keys each content block type allows, from the API reference with the betas the catalog lists, the keys the
/// API puts in its own answers included, as Claude Code sends the assistant's blocks back as it got them. A type
/// not here is refused: the server tools' blocks (`server_tool_use`, `web_fetch_tool_result` and the rest), whose
/// results can hold a document by `url` or `file_id`, and `container_upload`. `file_id` is no block's key.
fn block_keys(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "text" => &["type", "text", "cache_control", "citations"],
        "image" => &["type", "source", "cache_control"],
        "document" => &["type", "source", "cache_control", "citations", "context", "title"],
        "search_result" => &["type", "source", "title", "content", "cache_control", "citations"],
        "tool_use" => &["type", "id", "name", "input", "cache_control", "caller"],
        "tool_result" => &["type", "tool_use_id", "content", "is_error", "cache_control"],
        "thinking" => &["type", "thinking", "signature"],
        "redacted_thinking" => &["type", "data"],
        // What `ToolSearch` returns for a deferred tool; not checked against `tools`, as a tool may leave them
        // mid-conversation.
        "tool_reference" => &["type", "tool_name"],
        _ => return None,
    })
}

/// The keys each inline source type of an `image` or a `document` allows; a `url` or `file` source is refused.
fn source_keys(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "base64" | "text" => &["type", "media_type", "data"],
        "content" => &["type", "content"],
        _ => return None,
    })
}

/// The query: none, or `beta=true`, which is sent on as it came.
pub(super) fn check_query(query: Option<&str>) -> Result<(), Refused> {
    match query {
        None | Some("beta=true") => Ok(()),
        Some(query) => Err(refused("query", format!("the query {query:?} is not allowed"))),
    }
}

/// The headers: `anthropic-version` [`ANTHROPIC_VERSION`] on every line, and every beta of every `anthropic-beta`
/// line in the config's list, or [`OAUTH_BETA`] with a subscription's token. Answers the betas, in their order and each
/// once, for the one header sent on.
pub(super) fn check_headers(headers: &HeaderMap, file: &DoorFile) -> Result<Vec<String>, Refused> {
    let oauth = file.kind_of_key() == KeyKind::OauthToken;
    let versions: Vec<_> = headers.get_all("anthropic-version").iter().collect();
    if versions.is_empty() {
        let message = format!("the header anthropic-version is missing; the door lets through {ANTHROPIC_VERSION}");
        return Err(refused("anthropicVersion", message));
    }
    for version in versions {
        if version.as_bytes() != ANTHROPIC_VERSION.as_bytes() {
            let message =
                format!("the anthropic-version {version:?} is not allowed; the door lets through {ANTHROPIC_VERSION}");
            return Err(refused("anthropicVersion", message));
        }
    }
    let mut betas: Vec<String> = Vec::new();
    for line in headers.get_all("anthropic-beta") {
        let line = line.to_str().map_err(|_| refused("beta", "an anthropic-beta header is not text"))?;
        for name in line.split(',').map(str::trim).filter(|name| !name.is_empty()) {
            if !file.betas.iter().any(|beta| beta == name) && !(oauth && name == OAUTH_BETA) {
                return Err(refused("beta", format!("the beta {name:?} is not allowed")));
            }
            if !betas.iter().any(|beta| beta == name) {
                betas.push(name.to_owned());
            }
        }
    }
    Ok(betas)
}

/// The body: its top-level fields, the model, `output_config`, `context_management`'s edits, the tools, and the
/// content blocks of `system` and of each message, walked at every depth.
pub(super) fn check_body(body: &Map<String, Value>, file: &DoorFile) -> Result<(), Refused> {
    if let Some(field) = body.keys().find(|key| !FIELDS.contains(&key.as_str())) {
        return Err(refused("field", format!("the top-level field {field:?} is not allowed")));
    }
    match body.get("model") {
        Some(Value::String(model)) if file.has_model(model) => {}
        Some(Value::String(model)) => return Err(refused("model", format!("the model {model:?} is not allowed"))),
        Some(_) => return Err(refused("model", "the model is not a string")),
        None => return Err(refused("model", "the request names no model")),
    }
    if let Some(config) = body.get("output_config") {
        check_output_config(config, "the request's").map_err(|message| refused("field", message))?;
    }
    if let Some(management) = body.get("context_management") {
        check_context_management(management).map_err(|message| refused("contextManagement", message))?;
    }
    if let Some(tools) = body.get("tools") {
        let tools = tools.as_array().ok_or_else(|| refused("tool", "tools is not a list"))?;
        for tool in tools {
            check_tool(tool, file)?;
        }
    }
    if let Some(system) = body.get("system") {
        check_content(system, "system").map_err(|message| refused("content", message))?;
    }
    if let Some(messages) = body.get("messages") {
        let messages = messages.as_array().ok_or_else(|| refused("message", "messages is not a list"))?;
        for message in messages {
            check_message(message)?;
        }
    }
    Ok(())
}

/// The `max_tokens` of a message request, a positive integer: a cut answer counts it as output.
pub(super) fn check_max_tokens(body: &Map<String, Value>) -> Result<u64, Refused> {
    match body.get("max_tokens").and_then(Value::as_u64) {
        Some(tokens) if tokens > 0 => Ok(tokens),
        _ => Err(refused("maxTokens", "max_tokens is missing or not a positive integer")),
    }
}

/// An edit of `context_management` clears (`clear_thinking_20251015`, `clear_tool_uses_…`); a compaction edit,
/// which bills past what the door can count, is refused.
fn check_context_management(management: &Value) -> Result<(), String> {
    let management = management.as_object().ok_or("context_management is not an object")?;
    let Some(edits) = management.get("edits") else { return Ok(()) };
    for edit in edits.as_array().ok_or("context_management.edits is not a list")? {
        match edit.get("type") {
            Some(Value::String(kind)) if kind.starts_with("clear_") => {}
            Some(Value::String(kind)) => return Err(format!("the context_management edit {kind:?} is not allowed")),
            _ => return Err("a context_management edit has no type".to_owned()),
        }
    }
    Ok(())
}

/// A tool is the client's own (no `type`, or `custom`), or a server tool whose type starts with a prefix the config
/// lists; the API runs such a tool and answers its results in the same response. One that asks a model of its own, as
/// the `advisor` does, names one of the run's.
fn check_tool(tool: &Value, file: &DoorFile) -> Result<(), Refused> {
    let tool = tool.as_object().ok_or_else(|| refused("tool", "a tool is not an object"))?;
    let kind = match tool.get("type") {
        None => return Ok(()),
        Some(Value::String(kind)) if kind == "custom" => return Ok(()),
        Some(Value::String(kind)) => kind,
        Some(_) => return Err(refused("tool", "a tool's type is not a string")),
    };
    if !file.server_tools.iter().any(|prefix| kind.starts_with(prefix.as_str())) {
        return Err(refused("tool", format!("the tool type {kind:?} is not allowed")));
    }
    match tool.get("model") {
        None => Ok(()),
        Some(Value::String(model)) if file.has_model(model) => Ok(()),
        Some(Value::String(model)) => {
            Err(refused("model", format!("the model {model:?} of the tool {kind:?} is not allowed")))
        }
        Some(_) => Err(refused("model", format!("the model of the tool {kind:?} is not a string"))),
    }
}

/// A message holds only `role`, one of [`ROLES`], and `content`; a `system` message may also hold `output_config`
/// ([`check_output_config`]).
fn check_message(message: &Value) -> Result<(), Refused> {
    let message = message.as_object().ok_or_else(|| refused("message", "a message is not an object"))?;
    let role = message.get("role");
    for (key, value) in message.iter().filter(|(key, _)| !MESSAGE_KEYS.contains(&key.as_str())) {
        match (key.as_str(), role) {
            ("output_config", Some(Value::String(role))) if role == "system" => {
                check_output_config(value, "a system message's").map_err(|message| refused("message", message))?;
            }
            ("output_config", _) => {
                let message = "the message key \"output_config\" is allowed only on a system message";
                return Err(refused("message", message));
            }
            _ => return Err(refused("message", format!("the message key {key:?} is not allowed"))),
        }
    }
    match role {
        Some(Value::String(role)) if ROLES.contains(&role.as_str()) => {}
        Some(Value::String(role)) => {
            return Err(refused("message", format!("the message role {role:?} is not allowed")));
        }
        _ => return Err(refused("message", "a message has no role")),
    }
    match message.get("content") {
        Some(content) => check_content(content, "a message's content").map_err(|message| refused("content", message)),
        None => Ok(()),
    }
}

/// An `output_config`, the request's or a `system` message's, `of` naming whose: an object whose only key is
/// `effort`, a string, or empty (`{}`). Claude Code sends the effort at the top level and on a `system` message, to
/// change it mid-conversation. Effort changes how many tokens a turn uses, which the door counts and `max_tokens`
/// caps, not what a token costs; its level is not checked against a list, as the API checks it and a later level
/// must not end runs. Another key, such as `format` or `task_budget`, could change what a run does or costs, and is
/// refused.
fn check_output_config(config: &Value, of: &str) -> Result<(), String> {
    let config = config.as_object().ok_or_else(|| format!("{of} \"output_config\" is not an object"))?;
    for (key, value) in config {
        match (key.as_str(), value) {
            ("effort", Value::String(_)) => {}
            ("effort", _) => return Err(format!("the \"effort\" of {of} \"output_config\" is not a string")),
            _ => return Err(format!("the key {key:?} of {of} \"output_config\" is not allowed")),
        }
    }
    Ok(())
}

/// Content is text, or a list of blocks, each checked.
fn check_content(content: &Value, of: &str) -> Result<(), String> {
    match content {
        Value::String(_) => Ok(()),
        Value::Array(blocks) => blocks.iter().try_for_each(check_block),
        _ => Err(format!("{of} is neither text nor a list of blocks")),
    }
}

/// A block of a known type with only its type's keys; the content inside a `tool_result`, a `search_result` and a
/// `document`'s source walked again; an `image`'s and a `document`'s source inline.
fn check_block(block: &Value) -> Result<(), String> {
    let block = block.as_object().ok_or("a content block is not an object")?;
    let kind = match block.get("type") {
        Some(Value::String(kind)) => kind.as_str(),
        _ => return Err("a content block has no type".to_owned()),
    };
    let keys = block_keys(kind).ok_or_else(|| format!("the content block type {kind:?} is not allowed"))?;
    if let Some(key) = block.keys().find(|key| !keys.contains(&key.as_str())) {
        return Err(format!("the key {key:?} of a {kind:?} block is not allowed"));
    }
    match kind {
        "tool_result" | "search_result" => match block.get("content") {
            Some(content) => check_content(content, &format!("a {kind:?} block's content")),
            None => Ok(()),
        },
        "image" | "document" => check_source(block.get("source"), kind),
        _ => Ok(()),
    }
}

/// An inline source: `base64`, `text` or `content`, with only its type's keys, and a `content` source's blocks
/// walked again.
fn check_source(source: Option<&Value>, of: &str) -> Result<(), String> {
    let source = source.and_then(Value::as_object).ok_or_else(|| format!("a {of:?} block has no source object"))?;
    let kind = match source.get("type") {
        Some(Value::String(kind)) => kind.as_str(),
        _ => return Err(format!("the source of a {of:?} block has no type")),
    };
    let keys = source_keys(kind).ok_or_else(|| format!("the source type {kind:?} of a {of:?} block is not allowed"))?;
    if let Some(key) = source.keys().find(|key| !keys.contains(&key.as_str())) {
        return Err(format!("the key {key:?} of a {of:?} block's source is not allowed"));
    }
    match source.get("content") {
        Some(content) => check_content(content, &format!("a {of:?} block's source content")),
        None => Ok(()),
    }
}
