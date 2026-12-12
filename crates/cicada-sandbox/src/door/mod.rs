//! `cicada-sandbox door`: the LLM half of a run's door (ADR 0097, part 7), the agent's only route to the LLM. It
//! reads its config, [`DoorFile`], from `<in>/door.json` and the real key from a file beside it, and serves the
//! Anthropic messages and token-counting endpoints behind the run token: it swaps in the key and passes the answer
//! through as it streams.
//!
//! It lets through only what the run may use, and answers the rest as the API answers its errors: 401 without the
//! run token; 404 on another endpoint; 413 for a body over [`MAX_BODY`] and 400 for one that is not a JSON object;
//! 403 `permission_error`, naming the rule, for a query other than `beta=true`, another `anthropic-version`, a beta
//! the config does not list, a model without a price, a top-level field, message key, role, content block type or
//! block key it does not know, a tool of a server type the config does not name, a server tool's blocks, a `source`
//! that is not inline and a `file_id` in a block or its source. Content blocks are walked at every depth: `system`,
//! each message's `content`, and the `content` of a `tool_result`, of a `document`'s source and of a `search_result`.
//! It forwards the body it checked, encoded again, so a key that occurs twice reaches the upstream as checked.
//!
//! The server is behind the feature `door` ([`Door`], [`serve`]); `DoorFile` is always built, for the node that
//! writes it.
//!
//! ```
//! use cicada_sandbox::door::{DoorFile, Price};
//!
//! let file = DoorFile::parse(r#"{"format": 1, "token": "run-token", "upstream": "https://api.anthropic.com",
//!     "keyFile": "anthropic.key", "betas": ["claude-code-20250219"], "prices": {"claude-opus-5-5": {"input": 5,
//!     "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5, "serverToolRequest": 0.01,
//!     "contextTokens": 200000}}}"#).unwrap();
//! assert_eq!(file.prices["claude-opus-5-5"].context_tokens, 200_000);
//!
//! let error = DoorFile::parse(r#"{"format": 1, "token": "", "upstream": "https://api.anthropic.com",
//!     "keyFile": "anthropic.key", "prices": {}}"#).unwrap_err();
//! assert!(error.contains("token"), "{error}");
//! ```

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(feature = "door")]
mod rules;
#[cfg(feature = "door")]
mod server;

#[cfg(feature = "door")]
pub use server::{Door, serve};

/// The name of the door's config in its input folder.
pub const DOOR_FILE: &str = "door.json";

/// The most bytes of a request's body, as the API takes them: 32 MiB.
pub const MAX_BODY: usize = 32 << 20;

/// The config of one run's door, as the node writes it to `/in/door.json`: the run token, the LLM upstream, the file
/// of the real key, and what the run may use. Paths are those of the door's container.
///
/// The door refuses another `format` and a field it does not know, and checks the rest when it starts: a token, at
/// least one model, every price's rates finite and not negative with a `contextTokens` above 0, a `keyFile` relative
/// to the input folder and below it, and no empty server-tool prefix or beta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct DoorFile {
    /// The file's format, [`DoorFile::FORMAT`].
    pub format: u32,
    /// The run token the agent sends as its key, `x-api-key` or `Authorization: Bearer`.
    pub token: String,
    /// The LLM's base URL: `https`, or `http` only to a loopback address, for tests. A path in it is kept, and the
    /// request's path appended to it.
    pub upstream: String,
    /// The file of the real key, relative to the input folder; its trailing whitespace is trimmed.
    pub key_file: PathBuf,
    /// The type prefixes of the server tools the run may use, such as `web_search`; none by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub server_tools: Vec<String>,
    /// The `anthropic-beta` names the run may send; none by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub betas: Vec<String>,
    /// The price of each model the run may use; its keys are the models the door lets through.
    pub prices: BTreeMap<String, Price>,
}

/// What a model costs, in USD per million tokens, per server-tool request, and how many tokens its context holds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Price {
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
    /// Per request of a server tool, such as one web search.
    pub server_tool_request: f64,
    /// The tokens of the model's context window.
    pub context_tokens: u64,
}

impl DoorFile {
    /// The only format this version reads and writes.
    pub const FORMAT: u32 = 1;

    /// A door for `token` before `upstream`, with the key in `key_file`, with no model, server tool or beta yet.
    pub fn new(token: impl Into<String>, upstream: impl Into<String>, key_file: impl Into<PathBuf>) -> Self {
        DoorFile {
            format: DoorFile::FORMAT,
            token: token.into(),
            upstream: upstream.into(),
            key_file: key_file.into(),
            server_tools: Vec::new(),
            betas: Vec::new(),
            prices: BTreeMap::new(),
        }
    }

    /// Lets `model` through at `price`.
    pub fn price(mut self, model: impl Into<String>, price: Price) -> Self {
        self.prices.insert(model.into(), price);
        self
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

    /// Reads a door's file: `Err` with why, when it is not JSON, has another `format`, has a field this version does
    /// not know or of the wrong type, or fails [`DoorFile::check`].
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

    /// Checks what the types do not: a token, at least one model, every price's rates finite and not negative with
    /// a `contextTokens` above 0, a `keyFile` below the input folder, and no empty server-tool prefix or beta. The
    /// upstream's URL is checked by the door when it starts.
    pub fn check(&self) -> Result<(), String> {
        if self.token.is_empty() {
            return Err("door.json has an empty token".to_owned());
        }
        if self.upstream.is_empty() {
            return Err("door.json has an empty upstream".to_owned());
        }
        let below = !self.key_file.as_os_str().is_empty()
            && self.key_file.components().all(|component| matches!(component, Component::Normal(_)));
        if !below {
            return Err(format!(
                "door.json's keyFile {} is not a path below the input folder",
                self.key_file.display()
            ));
        }
        if self.prices.is_empty() {
            return Err("door.json's prices name no model".to_owned());
        }
        for (model, price) in &self.prices {
            let rates = [
                ("input", price.input),
                ("output", price.output),
                ("cacheWrite5m", price.cache_write_5m),
                ("cacheWrite1h", price.cache_write_1h),
                ("cacheRead", price.cache_read),
                ("serverToolRequest", price.server_tool_request),
            ];
            if let Some((name, rate)) = rates.iter().find(|(_, rate)| !rate.is_finite() || *rate < 0.0) {
                return Err(format!("door.json's price of {model} has {name} {rate}, which is negative"));
            }
            if price.context_tokens == 0 {
                return Err(format!("door.json's price of {model} has contextTokens 0"));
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
        Ok(())
    }

    /// The path of the key file in the input folder `input`.
    pub fn key_path(&self, input: &Path) -> PathBuf {
        input.join(&self.key_file)
    }
}
