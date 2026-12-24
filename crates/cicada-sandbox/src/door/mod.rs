//! `cicada-sandbox door`: the LLM half of a run's door (ADR 0097, part 7), the agent's only route to the LLM. It
//! reads its config, [`DoorFile`], from `<in>/door.json` and the real key from a file beside it, and serves the
//! Anthropic messages and token-counting endpoints behind the run token: it swaps in the key and passes the answer
//! through as it streams. The key is an API key, sent as `x-api-key`, unless the file's [`KeyKind`] says it is a
//! subscription's OAuth token, sent as `Authorization: Bearer` with the beta [`OAUTH_BETA`] (ADR 0107).
//!
//! It lets through only what the run may use, and answers the rest as the API answers its errors: 401 without the
//! run token; 404 on another endpoint; 413 for a body over [`MAX_BODY`] and 400 for one that is not a JSON object;
//! 403 `permission_error`, naming the rule, for a query other than `beta=true`, another `anthropic-version`, a beta
//! the config does not list, a model without a price, a top-level field, message key, role, content block type or
//! block key it does not know, an `output_config` that holds more than a string `effort`, a tool of a server type the
//! config does not name, a server tool's blocks, a `source` that is not inline, a `file_id` in a block or its source,
//! and a message request without a positive `max_tokens`.
//! Content blocks are walked at every depth: `system`, each message's `content`, and the `content` of a
//! `tool_result`, of a `document`'s source and of a `search_result`. It forwards the body it checked, encoded again,
//! so a key that occurs twice reaches the upstream as checked.
//!
//! It counts what each answer costs by the config's prices and keeps the run to its `budget`: at most [`PLACES`]
//! requests at once, a message request refused with 403 once the cost reaches the budget, and the usage written to
//! `<out>/usage.json` ([`DoorUsage`], which says what is counted and how).
//!
//! On the same listener it serves an HTTP `CONNECT` proxy for the hosts [`DoorFile::egress`] lists, by name and port,
//! without breaking TLS: the run token is the password of `Proxy-Authorization: Basic` (407 without it or with
//! another). It refuses with 403, naming the rule, an IP address or a name and port no entry matches (`egressHost`),
//! a name none of whose addresses is allowed (`egressPrivate`: only global addresses, and with the entry's `private`
//! also RFC 1918, `100.64.0.0/10` and `fc00::/7`), and plain HTTP, a request in absolute form (`egressPlainHttp`);
//! with 503 a tunnel past [`TUNNELS`] (`egressBusy`). It resolves each name itself and connects only to the addresses
//! it checked; a name that does not resolve is 502, and none of its first 3 allowed addresses answering, each within 10
//! seconds, 504. It counts the tunnels it opened and the names it refused in [`DoorUsage::egress`]; tunnels are not
//! priced.
//!
//! It serves MCP over streamable HTTP at `/mcp` for the remote servers [`DoorFile::mcp`] lists ([`McpServer`]; the
//! one named `app`, the app's own node, may be plain HTTP to any host), behind the run token as `Authorization:
//! Bearer` only (401 without it, counted `mcpToken`): `initialize`, `ping`, `tools/list` with only the run's tools,
//! each named `<server>__<tool>` with the server's own definition, and `tools/call`, sent to its server under the
//! server's own name with the server's credential, which the agent never sees, and the server's result or error
//! answered as it came. It answers JSON only: `GET` is 405, another method JSON-RPC `-32601`, a body over 4 MiB 413
//! (`body`), and a tool outside the run's list JSON-RPC `-32602` (`mcpTool`). A request whose `MCP-Protocol-Version`
//! it does not speak is answered by its method, as if the header were absent.
//! It lists the servers whose tools it does not hold yet all at once, within 30 seconds, and keeps each list it got for
//! the run; a server that fails is left out and asked again at the next list. It keeps one MCP session per server for
//! the run, opened again once per request when the server answers `404` to it. At most [`MCP_PLACES`] calls run at
//! once; a call whose server cannot be reached, redirects, answers more than 4 MiB or takes more than 120 seconds is
//! answered as a tool error naming the cause (`isError`). It counts each tool's calls and errors in
//! [`DoorUsage::mcp`].
//!
//! A config without the LLM part, as a `command` run's door has, serves only `/ready`, the proxy and the MCP endpoint:
//! it reads no key, answers the LLM endpoints with 404 as any other path, and counts no request.
//!
//! The server is behind the feature `door` ([`Door`], [`serve`]); `DoorFile` and `DoorUsage` are always built, for
//! the node that writes the one and reads the other, and so are the rules the node checks its catalog by:
//! [`upstream_base`], [`decimal`], [`EgressHost::check`] and [`McpServer::check`].
//!
//! ```
//! use cicada_sandbox::door::{DoorFile, KeyKind, Price};
//!
//! let file = DoorFile::parse(r#"{"format": 1, "token": "run-token", "upstream": "https://api.anthropic.com",
//!     "keyFile": "anthropic.key", "budget": 20, "betas": ["claude-code-20250219"], "prices": {"claude-opus-5-5":
//!     {"input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
//!     "serverToolRequest": 0.01, "contextTokens": 200000}}}"#).unwrap();
//! assert!(file.has_llm() && file.has_model("claude-opus-5-5"));
//!
//! // A step: past 100,000 tokens of prompt, each answer is counted at five times the price.
//! let file = DoorFile::parse(r#"{"format": 1, "token": "run-token", "upstream": "https://api.anthropic.com",
//!     "keyFile": "anthropic.key", "budget": 20, "prices": {"claude-haiku-5-5": {"input": 0.1, "output": 0.5,
//!     "cacheWrite5m": 0.125, "cacheWrite1h": 0.2, "cacheRead": 0.01, "serverToolRequest": 0.01,
//!     "contextTokens": 1000000, "above": {"tokens": 100000, "input": 0.5, "output": 2.5, "cacheWrite5m": 0.625,
//!     "cacheWrite1h": 1, "cacheRead": 0.05}}}}"#).unwrap();
//! let price: Price = file.prices.unwrap()["claude-haiku-5-5"];
//! assert_eq!(price.above.unwrap().tokens, 100_000);
//!
//! // A subscription's token: `keyKind` is written for it only, and not for an API key.
//! let file = DoorFile::new("run-token", "https://api.anthropic.com", "anthropic.key", 20.0);
//! assert!(!serde_json::to_string(&file.clone().key_kind(KeyKind::ApiKey)).unwrap().contains("keyKind"));
//! let file = file.key_kind(KeyKind::OauthToken);
//! assert!(serde_json::to_string(&file).unwrap().contains(r#""keyKind":"oauthToken""#));
//!
//! // A door without the LLM part: only its proxy.
//! let file = DoorFile::parse(r#"{"format": 1, "token": "run-token", "egress": [{"host": "api.osv.dev"}]}"#).unwrap();
//! assert!(!file.has_llm());
//!
//! let error = DoorFile::parse(r#"{"format": 1, "token": "run-token", "upstream": "https://api.anthropic.com"}"#)
//!     .unwrap_err();
//! assert!(error.contains("keyFile"), "{error}");
//!
//! let error = DoorFile::parse(r#"{"format": 1, "token": "", "upstream": "https://api.anthropic.com",
//!     "keyFile": "anthropic.key", "budget": 20, "prices": {}}"#).unwrap_err();
//! assert!(error.contains("token"), "{error}");
//!
//! let error = DoorFile::parse(r#"{"format": 1, "token": "run-token", "upstream": "https://api.anthropic.com",
//!     "keyFile": "anthropic.key", "budget": 0, "prices": {}}"#).unwrap_err();
//! assert!(error.contains("budget"), "{error}");
//! ```

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

#[cfg(feature = "door")]
mod count;
mod egress;
mod mcp;
#[cfg(feature = "door")]
mod proxy;
#[cfg(feature = "door")]
mod rules;
#[cfg(feature = "door")]
mod server;
#[cfg(feature = "door")]
mod tools;
mod usage;

pub use egress::{EGRESS_PORT, EgressHost};
pub use mcp::McpServer;
#[cfg(feature = "door")]
pub use server::{Door, ServeError, serve, serve_all};
pub use usage::{
    BUDGET_PLACES, DoorUsage, EgressUsage, McpToolUsage, ModelUsage, PRICE_PLACES, REFUSED_HOSTS, USAGE_FILE, decimal,
};

/// The name of the door's config in its input folder.
pub const DOOR_FILE: &str = "door.json";

/// The most bytes of a request's body, as the API takes them: 32 MiB.
pub const MAX_BODY: usize = 32 << 20;

/// The most requests the door has under way at once, token counting included; more wait for a place, their bodies
/// unread.
pub const PLACES: usize = 8;

/// The most tunnels the door's `CONNECT` proxy has open at once; another `CONNECT` is answered 503.
pub const TUNNELS: usize = 64;

/// The most tool calls the door's MCP endpoint has under way at once; more wait for a place.
pub const MCP_PLACES: usize = 8;

/// The beta the API needs with a subscription's OAuth token: a door of [`KeyKind::OauthToken`] adds it to the betas
/// a request sends, once, and lets a request name it though the file's `betas` do not list it.
pub const OAUTH_BETA: &str = "oauth-2025-04-20";

/// What the secret in a door's key file is (ADR 0107): an API key, the default, or a subscription's OAuth token.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum KeyKind {
    /// An API key or a gateway's key, sent upstream as `x-api-key`.
    #[default]
    ApiKey,
    /// A subscription's OAuth token, such as `claude setup-token` gives, sent upstream as `Authorization: Bearer`
    /// with the beta [`OAUTH_BETA`].
    OauthToken,
}

/// The config of one run's door, as the node writes it to `/in/door.json`: the run token, the LLM part (the LLM
/// upstream, the file of the real key, the budget and the prices), and what the run may use. Paths are those of the
/// door's container.
///
/// The LLM part's four fields `upstream`, `keyFile`, `budget` and `prices` are given all together or not at all, and
/// `keyKind`, `serverTools` and `betas` only with them. A door without the LLM part ([`DoorFile::without_llm`]) serves
/// `/ready`, its proxy and its MCP endpoint, answers the LLM endpoints with 404 as any other path, reads no key, and
/// counts no request.
///
/// The door refuses another `format` and a field it does not know, and checks the rest when it starts: a token, a
/// `budget` above 0 of at most 9 decimal places, at least one model, every price's rates finite, not negative and of
/// at most 6 decimal places, with a `contextTokens` above 0 and a step that keeps the rule of [`Step`], a `keyFile`
/// relative to the input folder and below it, no empty server-tool prefix or beta, egress hosts that pass
/// [`EgressHost::check`], and MCP servers that pass [`McpServer::check`], each named once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct DoorFile {
    /// The file's format, [`DoorFile::FORMAT`].
    pub format: u32,
    /// The run token the agent sends as its key, `x-api-key` or `Authorization: Bearer`.
    pub token: String,
    /// The LLM's base URL: `https`, or `http` only to a loopback address, for tests. A path in it is kept, and the
    /// request's path appended to it. Of the LLM part: none in a door without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// The file of the real key, relative to the input folder; its trailing whitespace is trimmed. Of the LLM part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<PathBuf>,
    /// What the key file holds: an API key without it. Only with the LLM part; [`DoorFile::key_kind`] writes it only
    /// for [`KeyKind::OauthToken`], so that a door older than 0.39.0 still reads every file of an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_kind: Option<KeyKind>,
    /// What the run may spend, in USD, read exactly to the nano-dollar: once the cost reaches it, the door refuses
    /// the next message request. Above 0; of the LLM part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<f64>,
    /// The type prefixes of the server tools the run may use, such as `web_search`; none by default, and only with
    /// the LLM part. With one, the cost is an estimate that can be lower than the bill ([`DoorUsage`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub server_tools: Vec<String>,
    /// The `anthropic-beta` names the run may send; none by default, and only with the LLM part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub betas: Vec<String>,
    /// The price of each model the run may use; its keys are the models the door lets through. Of the LLM part: a
    /// door without it lets no model through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prices: Option<BTreeMap<String, Price>>,
    /// The hosts besides the LLM the agent may reach through the door's `CONNECT` proxy; none by default, and not
    /// written when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub egress: Vec<EgressHost>,
    /// The remote MCP servers whose tools the agent may call through the door's MCP endpoint; none by default, and
    /// not written when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp: Vec<McpServer>,
}

/// What a model costs, in USD per million tokens, per server-tool request, and how many tokens its context holds.
/// Each rate is read exactly, to the micro-dollar. Give the model its prices, and a step ([`Price::above`]) where its
/// price rises past a prompt size; without a step, its highest tier, so that the cost the door counts is not lower than
/// the bill.
///
/// The door counts each answer by its own prompt, its input, cache-write and cache-read tokens together: above the
/// step's [`tokens`](Step::tokens), all its tokens at the step's prices, else at the model's own. A server tool's
/// request price and the context window stay the model's own. A cut answer that saw no input counts `contextTokens`
/// as 1-hour cache writes, so at the step's price when the context window is above the step.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Price {
    /// Per million input tokens.
    pub input: f64,
    /// Per million output tokens.
    pub output: f64,
    /// Per million tokens written to the cache for 5 minutes.
    pub cache_write_5m: f64,
    /// Per million tokens written to the cache for 1 hour; also the price of a cache write the usage does not split,
    /// and of a cut answer's estimated input.
    pub cache_write_1h: f64,
    /// Per million tokens read from the cache.
    pub cache_read: f64,
    /// Per request of a server tool, such as one web search.
    pub server_tool_request: f64,
    /// The tokens of the model's context window: a cut answer's input when it saw none, and the most output it counts.
    pub context_tokens: u64,
    /// The prices past a prompt size, or none when the model has one price at every size. Not written when none, so
    /// that a door older than 0.40.0 still reads the file of a model without a step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<Step>,
}

/// The token prices of a model past a prompt size, in USD per million tokens: [`Price::above`]. Each is of at most 6
/// decimal places and not lower than the model's own, and `tokens` is above 0 and below the model's `contextTokens`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Step {
    /// The prompt size: an answer whose prompt has more tokens than this is counted at these prices.
    pub tokens: u64,
    /// Per million input tokens.
    pub input: f64,
    /// Per million output tokens.
    pub output: f64,
    /// Per million tokens written to the cache for 5 minutes.
    pub cache_write_5m: f64,
    /// Per million tokens written to the cache for 1 hour.
    pub cache_write_1h: f64,
    /// Per million tokens read from the cache.
    pub cache_read: f64,
}

impl DoorFile {
    /// The only format this version reads and writes.
    pub const FORMAT: u32 = 1;

    /// A door for `token` before `upstream`, with the key in `key_file` and `budget` USD to spend, with no model,
    /// server tool or beta yet.
    pub fn new(
        token: impl Into<String>,
        upstream: impl Into<String>,
        key_file: impl Into<PathBuf>,
        budget: f64,
    ) -> Self {
        DoorFile {
            upstream: Some(upstream.into()),
            key_file: Some(key_file.into()),
            budget: Some(budget),
            prices: Some(BTreeMap::new()),
            ..DoorFile::without_llm(token)
        }
    }

    /// A door for `token` without the LLM part: its proxy and its MCP endpoint only, with no host or server yet.
    pub fn without_llm(token: impl Into<String>) -> Self {
        DoorFile {
            format: DoorFile::FORMAT,
            token: token.into(),
            upstream: None,
            key_file: None,
            key_kind: None,
            budget: None,
            server_tools: Vec::new(),
            betas: Vec::new(),
            prices: None,
            egress: Vec::new(),
            mcp: Vec::new(),
        }
    }

    /// Whether the file has the LLM part, which [`DoorFile::check`] keeps whole.
    pub fn has_llm(&self) -> bool {
        self.upstream.is_some()
    }

    /// Lets `model` through at `price`; the first price of a door without the LLM part gives it its `prices`.
    pub fn price(mut self, model: impl Into<String>, price: Price) -> Self {
        self.prices.get_or_insert_with(BTreeMap::new).insert(model.into(), price);
        self
    }

    /// Whether the door lets `model` through: one with a price.
    pub fn has_model(&self, model: &str) -> bool {
        self.prices.as_ref().is_some_and(|prices| prices.contains_key(model))
    }

    /// Sets what the key file holds: `keyKind` is written only for [`KeyKind::OauthToken`], and left out for an API
    /// key, the default.
    pub fn key_kind(mut self, kind: KeyKind) -> Self {
        self.key_kind = (kind != KeyKind::ApiKey).then_some(kind);
        self
    }

    /// What the key file holds: [`KeyKind::ApiKey`] when the file names no `keyKind`.
    pub fn kind_of_key(&self) -> KeyKind {
        self.key_kind.unwrap_or_default()
    }

    /// Lets through the server tools whose type starts with `prefix`.
    pub fn server_tool(mut self, prefix: impl Into<String>) -> Self {
        self.server_tools.push(prefix.into());
        self
    }

    /// Lets through the beta `name`.
    pub fn beta(mut self, name: impl Into<String>) -> Self {
        self.betas.push(name.into());
        self
    }

    /// Lets the agent reach `host` through the door's `CONNECT` proxy.
    pub fn egress(mut self, host: EgressHost) -> Self {
        self.egress.push(host);
        self
    }

    /// Lets the agent call the tools of `server` through the door's MCP endpoint.
    pub fn mcp(mut self, server: McpServer) -> Self {
        self.mcp.push(server);
        self
    }

    /// Reads a door's file: `Err` with why, when it is not JSON, has another `format`, has a field this version does
    /// not know, lacks one or has one of the wrong type, or fails [`DoorFile::check`].
    pub fn parse(text: &str) -> Result<DoorFile, String> {
        let value: Value = serde_json::from_str(text).map_err(|error| format!("door.json is not JSON: {error}"))?;
        match value.get("format") {
            Some(Value::Number(format)) if format.as_u64() == Some(u64::from(DoorFile::FORMAT)) => {}
            Some(format) => {
                return Err(format!("door.json has format {format}; this door reads format {}", DoorFile::FORMAT));
            }
            None => return Err("door.json has no format".to_owned()),
        }
        let file: DoorFile =
            serde_json::from_value(value).map_err(|error| format!("door.json does not match format 1: {error}"))?;
        file.check()?;
        Ok(file)
    }

    /// Checks what the types do not: a token; the LLM part whole or absent, and with it a budget above 0 of at most 9
    /// decimal places, at least one model, every price's rates finite, not negative and of at most 6 decimal places,
    /// with a `contextTokens` above 0 and a step that keeps the rule of [`Step`], and a `keyFile` below the input
    /// folder; no `keyKind`, `serverTools` or `betas` without it, no empty server-tool prefix or beta, every egress
    /// host by [`EgressHost::check`], and every MCP server by [`McpServer::check`], no name given twice. The
    /// upstream's URL is checked by the door when it starts.
    pub fn check(&self) -> Result<(), String> {
        if self.token.is_empty() {
            return Err("door.json has an empty token".to_owned());
        }
        match (&self.upstream, &self.key_file, self.budget, &self.prices) {
            (Some(upstream), Some(key_file), Some(budget), Some(prices)) => {
                check_llm(upstream, key_file, budget, prices)?;
            }
            (None, None, None, None) => {
                let fields = [
                    ("keyKind", self.key_kind.is_none()),
                    ("serverTools", self.server_tools.is_empty()),
                    ("betas", self.betas.is_empty()),
                ];
                if let Some(field) = fields.into_iter().find_map(|(field, empty)| (!empty).then_some(field)) {
                    return Err(format!(
                        "door.json has {field} without the LLM part: upstream, keyFile, budget and prices"
                    ));
                }
            }
            (upstream, key_file, budget, prices) => {
                let given = [upstream.is_some(), key_file.is_some(), budget.is_some(), prices.is_some()].into_iter();
                let missing: Vec<&str> = ["upstream", "keyFile", "budget", "prices"]
                    .into_iter()
                    .zip(given)
                    .filter_map(|(field, given)| (!given).then_some(field))
                    .collect();
                return Err(format!(
                    "door.json has only part of the LLM part, without {}: upstream, keyFile, budget and prices come \
                     all together or not at all",
                    missing.join(", ")
                ));
            }
        }
        if self.server_tools.iter().any(String::is_empty) {
            return Err(
                "door.json's serverTools holds an empty prefix, which would let every server tool through".into()
            );
        }
        if let Some(beta) = self.betas.iter().find(|beta| beta.is_empty() || beta.contains([',', ' '])) {
            return Err(format!("door.json's betas holds {beta:?}, which is not one beta's name"));
        }
        self.egress.iter().try_for_each(EgressHost::check)?;
        for (at, server) in self.mcp.iter().enumerate() {
            server.check()?;
            if self.mcp[..at].iter().any(|other| other.name == server.name) {
                return Err(format!("door.json names the mcp server {:?} twice", server.name));
            }
        }
        Ok(())
    }

    /// The path of the key file in the input folder `input`; none in a door without the LLM part.
    pub fn key_path(&self, input: &Path) -> Option<PathBuf> {
        self.key_file.as_ref().map(|key_file| input.join(key_file))
    }
}

/// Checks the LLM part of a door's file, as [`DoorFile::check`] says.
fn check_llm(upstream: &str, key_file: &Path, budget: f64, prices: &BTreeMap<String, Price>) -> Result<(), String> {
    if upstream.is_empty() {
        return Err("door.json has an empty upstream".to_owned());
    }
    if !below_input(key_file) {
        return Err(format!("door.json's keyFile {} is not a path below the input folder", key_file.display()));
    }
    if !budget.is_finite() || budget <= 0.0 {
        return Err(format!("door.json's budget {budget} is not above 0"));
    }
    usage::decimal(budget, usage::BUDGET_PLACES).map_err(|why| format!("door.json's budget {budget} {why}"))?;
    if prices.is_empty() {
        return Err("door.json's prices name no model".to_owned());
    }
    for (model, price) in prices {
        let rates = [
            ("input", price.input),
            ("output", price.output),
            ("cacheWrite5m", price.cache_write_5m),
            ("cacheWrite1h", price.cache_write_1h),
            ("cacheRead", price.cache_read),
            ("serverToolRequest", price.server_tool_request),
        ];
        for (name, rate) in rates {
            usage::decimal(rate, usage::PRICE_PLACES)
                .map_err(|why| format!("door.json's price of {model} has {name} {rate}, which {why}"))?;
        }
        if price.context_tokens == 0 {
            return Err(format!("door.json's price of {model} has contextTokens 0"));
        }
        if let Some(step) = &price.above {
            check_step(model, price, step)?;
        }
    }
    Ok(())
}

/// Checks the step of `model`'s checked `price`: its `tokens` above 0 and below `contextTokens`, and each price of at
/// most 6 decimal places and not lower than the model's own.
fn check_step(model: &str, price: &Price, step: &Step) -> Result<(), String> {
    if step.tokens == 0 || step.tokens >= price.context_tokens {
        return Err(format!(
            "door.json's price of {model} has above.tokens {}, which is not above 0 and below its contextTokens {}",
            step.tokens, price.context_tokens
        ));
    }
    let rates = [
        ("input", step.input, price.input),
        ("output", step.output, price.output),
        ("cacheWrite5m", step.cache_write_5m, price.cache_write_5m),
        ("cacheWrite1h", step.cache_write_1h, price.cache_write_1h),
        ("cacheRead", step.cache_read, price.cache_read),
    ];
    for (name, rate, own) in rates {
        let micros = usage::decimal(rate, usage::PRICE_PLACES)
            .map_err(|why| format!("door.json's price of {model} has above.{name} {rate}, which {why}"))?;
        // The model's own rate passed the same rule just before.
        if micros < usage::decimal(own, usage::PRICE_PLACES).unwrap_or(0) {
            return Err(format!(
                "door.json's price of {model} has above.{name} {rate}, lower than its own {own}: a step only raises \
                 the price"
            ));
        }
    }
    Ok(())
}

/// The upstream's URL without a trailing `/`, as the door appends a request's path to it: `Err` with why, unless it is
/// `https`, or `http` to a loopback address, with a host and no user, query or fragment. The door checks its
/// [`DoorFile::upstream`] with it when it starts; the node checks its catalog's upstream with it when the catalog
/// loads.
///
/// ```
/// use cicada_sandbox::door::upstream_base;
///
/// assert_eq!(upstream_base("https://api.anthropic.com/").unwrap(), "https://api.anthropic.com");
/// assert_eq!(upstream_base("http://127.0.0.1:8080/v0").unwrap(), "http://127.0.0.1:8080/v0");
/// assert!(upstream_base("http://api.anthropic.com").is_err());
/// assert!(upstream_base("https://user@api.anthropic.com").is_err());
/// ```
pub fn upstream_base(upstream: &str) -> Result<String, String> {
    let url = url_rule("upstream", upstream, false)?;
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// `url` parsed, unless it breaks [`upstream_base`]'s rule, or with `any_http` the same rule with `http` to any host:
/// `Err` with why, naming it as door.json's `what`.
fn url_rule(what: &str, url: &str, any_http: bool) -> Result<Url, String> {
    let parsed = Url::parse(url).map_err(|error| format!("door.json's {what} {url:?} is no URL: {error}"))?;
    let host = parsed.host_str().unwrap_or_default();
    let loopback = host == "localhost"
        || host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    match parsed.scheme() {
        "https" => {}
        "http" if loopback || any_http => {}
        _ => return Err(format!("door.json's {what} {url:?} is not https, nor http to a loopback address")),
    }
    if host.is_empty() || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!("door.json's {what} {url:?} has no host, or has a user"));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(format!("door.json's {what} {url:?} has a query or a fragment"));
    }
    Ok(parsed)
}

/// Whether `path` is a path below the input folder: not empty, and only names, no root, `.` or `..`.
fn below_input(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|component| matches!(component, Component::Normal(_)))
}
