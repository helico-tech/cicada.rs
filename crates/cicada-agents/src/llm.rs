//! The LLM of a Claude Code run and the door before it (ADR 0097, part 7): the catalog's sections, [`DoorConfig`] and
//! [`LlmConfig`], and what a run gets of them, [`ResolvedLlm`], checked by the rules of the run's door.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use cicada_sandbox::door::{DoorFile, KeyKind as DoorKeyKind, PRICE_PLACES, Price, Step, decimal, upstream_base};
use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

use crate::catalog::ImageConfig;
use crate::egress::Mark;
use crate::policy::ResolvedImage;
use crate::secret::check_secret_name;
use crate::spec::quoted;

/// The default CPU of a door's container, in thousandths of a core.
const DOOR_CPU_MILLIS: u64 = 500;
/// The default memory of a door's container: 512 MiB, room for the 32 MiB bodies of its 8 places and for the answers.
const DOOR_MEMORY_BYTES: u64 = 512 * 1024 * 1024;
/// The least CPU a door's container may get.
const MIN_DOOR_CPU_MILLIS: u64 = 100;
/// The least memory a door's container may get: 64 MiB.
const MIN_DOOR_MEMORY_BYTES: u64 = 64 * 1024 * 1024;
/// The token the door file of a check carries: the check needs one, and a run's door gets its own.
const CHECK_TOKEN: &str = "check";

/// The door section of a [`CatalogConfig`](crate::CatalogConfig): the image of the runs' doors, the network out they
/// join, and their CPU and memory. Every `claudeCode` run has a door, and so has a `command` run with an egress
/// profile. The catalog checks the section when it is made; it does not check that the egress network exists, as the
/// node does not reach Docker then.
///
/// A catalog whose runs with a door are all `command` runs needs this section and no `llm`:
///
/// ```
/// use cicada_agents::{Catalog, CatalogConfig};
///
/// let config: CatalogConfig = toml::from_str(r#"
///     [images.scanner]
///     reference = "registry.example.com/agents/scanner@sha256:4f2a9c1e"
///     [egress.osv]
///     hosts = [{ host = "api.osv.dev" }]
///     [limits]
///     default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
///     max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
///
///     [door]
///     image = { reference = "registry.example.com/agents/door@sha256:9b1d0c3a" }
///     egressNetwork = "agents-egress"
///     limits = { cpuMillis = 250 }   # memoryBytes stays 512 MiB
/// "#)?;
/// let catalog = Catalog::new(config)?;
/// let door = catalog.config().door.as_ref().unwrap();
/// assert_eq!((door.limits.cpu_millis, door.limits.memory_bytes), (250, 512 * 1024 * 1024));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct DoorConfig {
    /// The door's image, which a spec cannot name: its `reference` not empty, its `runtime` checked as an agent
    /// image's.
    pub image: ImageConfig,
    /// The operator's Docker network with a route out, which each door joins besides its run's network: a letter or
    /// a digit, then `A-Za-z0-9_.-`.
    pub egress_network: String,
    /// The door's container's CPU and memory.
    #[serde(default)]
    pub limits: DoorLimits,
}

impl DoorConfig {
    /// The section of the door `image`, out through `egress_network`, with the default limits.
    pub fn new(image: ImageConfig, egress_network: impl Into<String>) -> Self {
        DoorConfig { image, egress_network: egress_network.into(), limits: DoorLimits::default() }
    }
}

/// The LLM section of a [`CatalogConfig`](crate::CatalogConfig): what the door of a Claude Code run needs besides the
/// door section ([`DoorConfig`]): the LLM's upstream, the secret that holds the real key, the models with their prices,
/// the betas and the budget. The catalog checks it when it is made, by the door's own check of the `door.json` it
/// gives, so a catalog that loads gives doors that start. An LLM section needs a door section; a catalog that runs only
/// `command` specs needs no LLM section.
///
/// Amounts are JSON numbers in USD, read exactly to the micro-dollar (at most 6 decimal places, as the door reads
/// them), and kept in Rust as whole micro-dollars. Give each model its prices, and a step (`above`, [`PriceStep`])
/// where its price rises past a prompt size; without a step, its highest tier, long context included, so that the cost
/// the door counts is not lower than the bill. Name models by their full IDs, as the API does (`claude-opus-5-5`),
/// never by an alias such as `opus`, which the door refuses.
///
/// A server tool a run asks for ([`server_tools`](Self::server_tools)) has no cap of its own: the door counts each
/// request at the model's `serverToolRequest` price against the run's budget, an estimate that can be lower than the
/// bill.
///
/// The pinned Claude Code runs the model a spec names, else `defaultModel`, and so do its subagents, unless the spec
/// names more models for them ([`models`](crate::HarnessSpec::ClaudeCode::models)). It sends the ten betas below, and
/// every request asks `max_tokens` 128,000: an answer cut short costs up to that output and the model's whole context
/// as input, at the 1-hour cache write's price, so one cut on `claude-opus-5-5` below counts up to about $10.56, which
/// the budget must leave room for; one on `claude-haiku-5-5`, whose context is above its step, counts at the step's
/// prices, about $1.32.
///
/// The prices below are Anthropic's of 2026-12-13: Claude Haiku 5.5 costs five times as much past 100,000 tokens of
/// prompt, its step.
///
/// ```
/// use cicada_agents::{Catalog, CatalogConfig};
///
/// let config: CatalogConfig = toml::from_str(r#"
///     [images.node-agent]
///     reference = "registry.example.com/agents/node@sha256:4f2a9c1e"
///     [limits]
///     default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
///     max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
///
///     [door]
///     image = { reference = "registry.example.com/agents/door@sha256:9b1d0c3a" }
///     egressNetwork = "agents-egress"
///     [llm]
///     upstream = "https://api.anthropic.com"
///     keySecret = "anthropic-key"
///     defaultModel = "claude-opus-5-5"
///     betas = [
///         "claude-code-20250219", "interleaved-thinking-2025-05-14", "context-management-2025-06-27",
///         "per-turn-control-2026-07-01", "mid-conversation-tool-changes-2026-07-01",
///         "thinking-token-count-2026-05-13", "effort-2025-11-24", "thinking-display-updates-2026-08-18",
///         "advanced-tool-use-2025-11-20", "fallback-credit-2026-06-01",
///     ]
///     budget = { default = 20 }
///     [llm.models.claude-opus-5-5]
///     input = 4
///     output = 20
///     cacheWrite5m = 5
///     cacheWrite1h = 8
///     cacheRead = 0.2
///     serverToolRequest = 0.01
///     contextTokens = 1000000
///     [llm.models.claude-haiku-5-5]
///     input = 0.1
///     output = 0.5
///     cacheWrite5m = 0.125
///     cacheWrite1h = 0.2
///     cacheRead = 0.01
///     serverToolRequest = 0.01
///     contextTokens = 1000000
///     above = { tokens = 100000, input = 0.5, output = 2.5, cacheWrite5m = 0.625, cacheWrite1h = 1, cacheRead = 0.05 }
///     [llm.serverTools.web_search]   # Claude Code's WebSearch; marks untrusted and exit by default
/// "#)?;
/// let catalog = Catalog::new(config)?;
/// let llm = catalog.config().llm.as_ref().unwrap();
/// assert_eq!(llm.models["claude-opus-5-5"].cache_write_5m, 5_000_000, "micro-dollars");
/// assert_eq!(llm.models["claude-haiku-5-5"].above.unwrap().tokens, 100_000);
/// assert_eq!(llm.budget.default, 20_000_000);
/// assert!(llm.server_tools.contains_key("web_search"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct LlmConfig {
    /// The LLM's base URL: `https`, or `http` only to a loopback address, with no user, query or fragment
    /// ([`upstream_base`](cicada_sandbox::door::upstream_base)).
    pub upstream: String,
    /// The name of the secret that holds the real key in the host's
    /// [`SecretStore`](crate::SecretStore): one or more of `A-Za-z0-9._-`, not `.` or `..`.
    pub key_secret: String,
    /// What the secret `key_secret` holds: an API key, the default, or a subscription's OAuth token (ADR 0107), which
    /// the door sends as `Authorization: Bearer`; opt-in, for a developer's own runs on their own machine.
    #[serde(default, skip_serializing_if = "KeyKind::is_api_key")]
    pub key_kind: KeyKind,
    /// The price of each model a spec may name, by its full model ID. A run's door lets through only those of these
    /// that the run named: its `model`, else `default_model`, and its `models`.
    #[serde(default)]
    pub models: BTreeMap<String, ModelPrices>,
    /// The model a spec that names none runs; one of `models`.
    pub default_model: String,
    /// The `anthropic-beta` names a run may send.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub betas: Vec<String>,
    /// What a run may spend.
    pub budget: LlmBudget,
    /// The API's server tools a `claudeCode` spec may ask for by name
    /// ([`server_tools`](crate::HarnessSpec::ClaudeCode::server_tools)), each keyed by the type prefix the door lets
    /// through, such as `web_search` for Claude Code's WebSearch (`web_search_20250305`): lowercase letters, digits and
    /// `_`, and no key the start of another (`web` and `web_search`), as the door would let the longer one through
    /// under the shorter one's marks. Claude Code's WebFetch is no server tool: it fetches through the run's egress
    /// profile.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub server_tools: BTreeMap<String, ServerToolConfig>,
    /// Whether the thoughts of Claude Code are kept, as they are by default. With `false` its runs keep none: not in
    /// the log, the transcript or the copy of the session (ADR 0150). It says nothing about files that the agent writes
    /// itself. An agent image older than 0.43.0 refuses such a run, which then ends `badInput`.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub keep_thoughts: bool,
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// Reads the catalog's `llm`, and says of a key that moved to the door section where it went. It finds one by the text
/// of serde's error for an unknown key of the section: a field that reads those keys would put them in the hint of
/// every other unknown key.
pub(crate) fn read_section<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<LlmConfig>, D::Error> {
    Option::deserialize(deserializer).map_err(|error: D::Error| {
        let text = error.to_string();
        let moved = |key| text.contains(&format!("unknown field `{key}`, expected one of `upstream`"));
        if !["image", "egressNetwork", "doorLimits"].into_iter().any(moved) {
            return error;
        }
        D::Error::custom(
            "`image`, `egressNetwork` and `doorLimits` moved from `llm` to the catalog's `door` section, where \
             `doorLimits` is `limits`",
        )
    })
}

impl LlmConfig {
    /// The section of the LLM at `upstream`, with the key in the secret `key_secret`, running `default_model` within
    /// `budget`; add `default_model`'s price to [`models`](Self::models), and the betas.
    pub fn new(
        upstream: impl Into<String>,
        key_secret: impl Into<String>,
        default_model: impl Into<String>,
        budget: LlmBudget,
    ) -> Self {
        LlmConfig {
            upstream: upstream.into(),
            key_secret: key_secret.into(),
            key_kind: KeyKind::ApiKey,
            models: BTreeMap::new(),
            default_model: default_model.into(),
            betas: Vec::new(),
            budget,
            server_tools: BTreeMap::new(),
            keep_thoughts: true,
        }
    }
}

/// What the secret of an LLM section holds (ADR 0107): `apiKey`, the default, an API key or a gateway's key, which the
/// door sends upstream as `x-api-key`; or `oauthToken`, a subscription's OAuth token, such as `claude setup-token`
/// gives, which the door sends as `Authorization: Bearer` with the beta `oauth-2025-04-20`. Either never enters the
/// agent's container. The door counts a subscription's runs at the section's prices: there the budget is a cap on use,
/// not a bill. Use `oauthToken` for a developer's own runs on their own machine, not on a node that runs other
/// people's specs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum KeyKind {
    /// An API key or a gateway's key.
    #[default]
    ApiKey,
    /// A subscription's OAuth token.
    OauthToken,
}

impl KeyKind {
    /// Whether it is [`KeyKind::ApiKey`], the default, which is not written.
    fn is_api_key(&self) -> bool {
        *self == KeyKind::ApiKey
    }

    /// The door file's kind of key.
    fn door(self) -> DoorKeyKind {
        match self {
            KeyKind::ApiKey => DoorKeyKind::ApiKey,
            KeyKind::OauthToken => DoorKeyKind::OauthToken,
        }
    }
}

/// A server tool of an [`LlmConfig`]: its trifecta marks.
///
/// Its marks are [`Mark::Untrusted`] and [`Mark::Exit`] by default, as a search reads the world and its query goes
/// out. It counts as an `exit` whatever its `marks` say, as an egress profile does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct ServerToolConfig {
    /// The marks; `["untrusted", "exit"]` by default.
    #[serde(default = "untrusted_exit", skip_serializing_if = "is_untrusted_exit")]
    pub marks: BTreeSet<Mark>,
}

impl ServerToolConfig {
    /// A server tool with the default marks.
    pub fn new() -> Self {
        ServerToolConfig { marks: untrusted_exit() }
    }

    /// The marks it counts with: its own, and always [`Mark::Exit`].
    pub fn counted_marks(&self) -> BTreeSet<Mark> {
        let mut marks = self.marks.clone();
        marks.insert(Mark::Exit);
        marks
    }
}

impl Default for ServerToolConfig {
    fn default() -> Self {
        ServerToolConfig::new()
    }
}

/// A server tool's default marks.
fn untrusted_exit() -> BTreeSet<Mark> {
    [Mark::Untrusted, Mark::Exit].into()
}

fn is_untrusted_exit(marks: &BTreeSet<Mark>) -> bool {
    *marks == untrusted_exit()
}

/// The key rule of a server tool: lowercase letters, digits and `_`, not empty.
pub(crate) fn check_server_tool_name(name: &str) -> Result<(), String> {
    if !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        Ok(())
    } else {
        Err(format!("{}: not a server tool's type prefix, lowercase letters, digits and _", quoted(name)))
    }
}

/// What a model costs in USD per million tokens and per server-tool request, at most 6 decimal places in JSON and
/// whole micro-dollars in Rust, how many tokens its context holds, and its step past a prompt size, if any; as the
/// door's [`Price`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct ModelPrices {
    /// Per million input tokens.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub input: u64,
    /// Per million output tokens.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub output: u64,
    /// Per million tokens written to the cache for 5 minutes.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub cache_write_5m: u64,
    /// Per million tokens written to the cache for 1 hour.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub cache_write_1h: u64,
    /// Per million tokens read from the cache.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub cache_read: u64,
    /// Per request of a server tool.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub server_tool_request: u64,
    /// The tokens of the model's context window; above 0.
    pub context_tokens: u64,
    /// The prices past a prompt size, or none when the model has one price at every size; not written when none, and
    /// none in a run saved before 0.40.0. Set by [`ModelPrices::above`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<PriceStep>,
}

impl ModelPrices {
    /// The prices, each in micro-dollars, and the context window of `context_tokens`, with no step.
    pub fn new(
        input: u64,
        output: u64,
        cache_write_5m: u64,
        cache_write_1h: u64,
        cache_read: u64,
        server_tool_request: u64,
        context_tokens: u64,
    ) -> Self {
        ModelPrices {
            input,
            output,
            cache_write_5m,
            cache_write_1h,
            cache_read,
            server_tool_request,
            context_tokens,
            above: None,
        }
    }

    /// The same with the prices `step` past its prompt size.
    pub fn above(mut self, step: PriceStep) -> Self {
        self.above = Some(step);
        self
    }

    /// The door's price of these, in USD.
    fn price(&self) -> Price {
        Price {
            input: dollars(self.input),
            output: dollars(self.output),
            cache_write_5m: dollars(self.cache_write_5m),
            cache_write_1h: dollars(self.cache_write_1h),
            cache_read: dollars(self.cache_read),
            server_tool_request: dollars(self.server_tool_request),
            context_tokens: self.context_tokens,
            above: self.above.map(|step| Step {
                tokens: step.tokens,
                input: dollars(step.input),
                output: dollars(step.output),
                cache_write_5m: dollars(step.cache_write_5m),
                cache_write_1h: dollars(step.cache_write_1h),
                cache_read: dollars(step.cache_read),
            }),
        }
    }
}

/// A model's token prices past a prompt size ([`ModelPrices::above`]), in USD per million tokens: at most 6 decimal
/// places in JSON and whole micro-dollars in Rust; as the door's [`Step`]. The door counts an answer whose prompt, its
/// input, cache-write and cache-read tokens together, is above `tokens` wholly at these prices; a server tool's request
/// price and the context window stay the model's own. The catalog refuses, by the door's own check, a step whose
/// `tokens` is 0 or not below the model's `contextTokens`, or whose price of a kind is lower than the model's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct PriceStep {
    /// The prompt size in tokens: an answer whose prompt has more is counted at these prices.
    pub tokens: u64,
    /// Per million input tokens.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub input: u64,
    /// Per million output tokens.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub output: u64,
    /// Per million tokens written to the cache for 5 minutes.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub cache_write_5m: u64,
    /// Per million tokens written to the cache for 1 hour.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub cache_write_1h: u64,
    /// Per million tokens read from the cache.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub cache_read: u64,
}

impl PriceStep {
    /// The prices past `tokens` of prompt, each in micro-dollars.
    pub fn new(
        tokens: u64,
        input: u64,
        output: u64,
        cache_write_5m: u64,
        cache_write_1h: u64,
        cache_read: u64,
    ) -> Self {
        PriceStep { tokens, input, output, cache_write_5m, cache_write_1h, cache_read }
    }
}

/// What a run may spend, in USD: at most 6 decimal places in JSON, whole micro-dollars in Rust. A `claudeCode` spec
/// may ask a [`budget`](crate::HarnessSpec::ClaudeCode::budget) of its own, above 0 and at most `max`, or at most
/// `default` when there is no `max`; a spec that asks none gets `default`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct LlmBudget {
    /// What each run that asks no budget of its own may spend; above 0.
    #[serde(with = "usd")]
    pub default: u64,
    /// The most a spec may ask; not below `default`, or the catalog fails to load. Without it a spec may ask at most
    /// `default`.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "usd::option")]
    pub max: Option<u64>,
}

impl LlmBudget {
    /// The budget of `default` micro-dollars a run, with no `max`.
    pub fn new(default: u64) -> Self {
        LlmBudget { default, max: None }
    }

    /// The budget of a run whose spec asks `asked` micro-dollars, or none: `asked`, or `default`; else why not: it
    /// asks 0, more than `max`, or more than `default` without a `max`.
    pub(crate) fn of(&self, asked: Option<u64>) -> Result<u64, String> {
        let Some(asked) = asked else { return Ok(self.default) };
        if asked == 0 {
            return Err("budget 0: a run's budget is above 0".to_owned());
        }
        let (cap, named) = match self.max {
            Some(max) => (max, "max"),
            None => (self.default, "default, as it has no max"),
        };
        if asked > cap {
            return Err(format!("budget {}: over the LLM budget's {named}, {}", dollars(asked), dollars(cap)));
        }
        Ok(asked)
    }
}

/// The CPU and memory of a door's container: 500 thousandths of a core and 512 MiB by default, at least 100 and
/// 64 MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[non_exhaustive]
pub struct DoorLimits {
    /// CPU in thousandths of a core.
    pub cpu_millis: u64,
    /// Memory in bytes.
    pub memory_bytes: u64,
}

impl DoorLimits {
    /// The limits of `cpu_millis` and `memory_bytes`.
    pub fn new(cpu_millis: u64, memory_bytes: u64) -> Self {
        DoorLimits { cpu_millis, memory_bytes }
    }
}

impl Default for DoorLimits {
    fn default() -> Self {
        DoorLimits { cpu_millis: DOOR_CPU_MILLIS, memory_bytes: DOOR_MEMORY_BYTES }
    }
}

/// What a run with a door gets of the catalog's door and LLM sections: the door's image, the upstream, the key's secret
/// and its kind, the egress network, the prices of the models that the run named (the door lets through only these),
/// the betas, the budget, the door's limits, `model`, the model the agent runs, the server tools the door lets through,
/// and whether the run keeps thoughts. Carried in [`Resolved::llm`](crate::Resolved::llm) and saved in the run's
/// journal, so a run keeps the sections it started with.
///
/// Built checked by [`ResolvedLlm::new`], or by [`ResolvedLlm::door_only`] for a `command` run without an LLM, which
/// leaves every field of the LLM empty; a run checks it again ([`ResolvedLlm::check`]) whatever the policy, as a host's
/// policy may read one from elsewhere.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResolvedLlm {
    /// The door's image.
    pub image: ResolvedImage,
    /// The LLM's base URL; empty with the door's settings alone ([`ResolvedLlm::door_only`]).
    pub upstream: String,
    /// The name of the secret that holds the real key.
    pub key_secret: String,
    /// What that secret holds: an API key, the default, also in a run saved before 0.39.0.
    #[serde(default, skip_serializing_if = "KeyKind::is_api_key")]
    pub key_kind: KeyKind,
    /// The Docker network with a route out that the door joins.
    pub egress_network: String,
    /// The price of each model the run may use: `model` and those the spec's
    /// [`models`](crate::HarnessSpec::ClaudeCode::models) name. In a run checked before 0.43.0, every model of the
    /// section.
    pub models: BTreeMap<String, ModelPrices>,
    /// The `anthropic-beta` names the run may send.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub betas: Vec<String>,
    /// What the run may spend, in USD: at most 6 decimal places in JSON, whole micro-dollars in Rust.
    #[serde(with = "usd")]
    #[schemars(with = "f64")]
    pub budget: u64,
    /// The door's container's CPU and memory.
    pub door_limits: DoorLimits,
    /// The model the agent runs, one of `models`: the spec's, or the section's default.
    pub model: String,
    /// The type prefixes of the server tools the door lets through, each one of the section's
    /// [`server_tools`](LlmConfig::server_tools); none by default, and in a run saved before 0.37.0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub server_tools: Vec<String>,
    /// Whether the run keeps the thoughts of Claude Code; true in a run checked before 0.43.0.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub keep_thoughts: bool,
}

impl ResolvedLlm {
    /// What a run of `model` gets of `door` and `config`: the door's settings, its budget and the prices of `model`,
    /// the section checked as [`check`](Self::check) does. Its budget is `budget`, the spec's own in micro-dollars, or
    /// the section's `default` without one; a `budget` of 0, over the section's `max`, or over its `default` when it
    /// has no `max`, is refused, as the catalog refuses it (`llm.budget`). A host's own [`RunPolicy`](crate::RunPolicy)
    /// builds one with it for a `claudeCode` spec, as the catalog does, from the spec's
    /// [`budget`](crate::HarnessSpec::ClaudeCode::budget), and adds the spec's other models with
    /// [`models`](Self::models).
    pub fn new(
        door: &DoorConfig,
        config: &LlmConfig,
        model: &str,
        budget: Option<u64>,
    ) -> Result<ResolvedLlm, LlmError> {
        let budget = config.budget.of(budget).map_err(LlmError::new)?;
        let mut llm = ResolvedLlm {
            upstream: config.upstream.clone(),
            key_secret: config.key_secret.clone(),
            key_kind: config.key_kind,
            models: config.models.clone(),
            betas: config.betas.clone(),
            budget,
            model: model.to_owned(),
            keep_thoughts: config.keep_thoughts,
            ..ResolvedLlm::door_only(door)?
        };
        // The whole section is checked, so a bad price is found before a run names its model.
        llm.check()?;
        llm.models.retain(|name, _| name == model);
        Ok(llm)
    }

    /// The settings of `door` alone, checked, for a `command` run with an egress profile under a policy without an LLM:
    /// the fields of the LLM are empty, and [`check`](Self::check), a Claude Code run's rule, refuses it.
    pub fn door_only(door: &DoorConfig) -> Result<ResolvedLlm, LlmError> {
        let mut image = ResolvedImage::new(&door.image.reference, door.image.pull);
        image.runtime.clone_from(&door.image.runtime);
        let settings = ResolvedLlm {
            image,
            upstream: String::new(),
            key_secret: String::new(),
            key_kind: KeyKind::default(),
            egress_network: door.egress_network.clone(),
            models: BTreeMap::new(),
            betas: Vec::new(),
            budget: 0,
            door_limits: door.limits,
            model: String::new(),
            server_tools: Vec::new(),
            keep_thoughts: true,
        };
        settings.check_door()?;
        Ok(settings)
    }

    /// The same with the models `names` of `config` too, as a spec's
    /// [`models`](crate::HarnessSpec::ClaudeCode::models) asks them: the run's door lets them through, for its
    /// subagents. It refuses a name that `config` does not price, as the catalog refuses it (`llm.model`). A host's own
    /// [`RunPolicy`](crate::RunPolicy) gives a spec's models with it, as the catalog does: without it the run has its
    /// own model only.
    pub fn models<S: AsRef<str>>(
        mut self,
        config: &LlmConfig,
        names: impl IntoIterator<Item = S>,
    ) -> Result<ResolvedLlm, LlmError> {
        for name in names {
            let name = name.as_ref();
            let Some(prices) = config.models.get(name) else {
                return Err(LlmError::new(format!("model {}: not one of the priced models", quoted(name))));
            };
            self.models.insert(name.to_owned(), *prices);
        }
        self.check()?;
        Ok(self)
    }

    /// The same with the server tools `names` of `config`, as a spec's
    /// [`server_tools`](crate::HarnessSpec::ClaudeCode::server_tools) asks them; a name given twice is used once. It
    /// refuses a name `config` does not hold, as the catalog refuses it (`llm.serverTool`), and checks the result as
    /// [`check`](Self::check) does. A host's own [`RunPolicy`](crate::RunPolicy) gives a spec's server tools with it,
    /// as the catalog does, and adds their marks to [`Resolved::marks`](crate::Resolved::marks) itself, with
    /// [`ServerToolConfig::counted_marks`] and [`Marks::check`](crate::Marks::check): this setter adds none, and the
    /// run checks only the marks the policy gives.
    pub fn server_tools<S: AsRef<str>>(
        mut self,
        config: &LlmConfig,
        names: impl IntoIterator<Item = S>,
    ) -> Result<ResolvedLlm, LlmError> {
        let mut tools: Vec<String> = Vec::new();
        for name in names {
            let name = name.as_ref();
            if !config.server_tools.contains_key(name) {
                return Err(LlmError::new(format!("server tool {}: not one of the section's", quoted(name))));
            }
            if !tools.iter().any(|tool| tool == name) {
                tools.push(name.to_owned());
            }
        }
        self.server_tools = tools;
        self.check()?;
        Ok(self)
    }

    /// Checks it: the image's `reference` not empty and its `runtime` well formed, the key's secret and the egress
    /// network well named, the door's limits at their floors or above, each server tool lowercase letters, digits and
    /// `_`; then the door's own check of the `door.json` it gives (a budget above 0, at least one model, each with a
    /// `contextTokens` above 0 and a step that the door takes, no empty beta) and of its upstream's URL; and `model`
    /// one of the priced models.
    pub fn check(&self) -> Result<(), LlmError> {
        self.check_door()?;
        check_secret_name(&self.key_secret)
            .map_err(|why| LlmError::new(format!("keySecret {}: {why}", quoted(&self.key_secret))))?;
        for name in &self.server_tools {
            check_server_tool_name(name).map_err(|why| LlmError::new(format!("serverTools: {why}")))?;
        }
        self.door_file(CHECK_TOKEN, &self.key_secret)
            .check()
            .map_err(|why| LlmError::new(format!("the door would refuse it: {why}")))?;
        upstream_base(&self.upstream).map_err(|why| LlmError::new(format!("the door would refuse it: {why}")))?;
        if !self.models.contains_key(&self.model) {
            return Err(LlmError::new(format!("model {}: not one of the priced models", quoted(&self.model))));
        }
        Ok(())
    }

    /// [`check`](Self::check) as a `command` run's door needs it: all of it, or the door's settings alone when it names
    /// no LLM ([`ResolvedLlm::door_only`]).
    pub(crate) fn check_for_command(&self) -> Result<(), LlmError> {
        if self.upstream.is_empty() { self.check_door() } else { self.check() }
    }

    /// Checks the door's own settings: the image, the egress network and the limits.
    fn check_door(&self) -> Result<(), LlmError> {
        if self.image.reference.is_empty() {
            return Err(LlmError::door("image: the door's image has an empty reference"));
        }
        if let Some(runtime) = &self.image.runtime {
            cicada_containers::check_runtime_name(runtime)
                .map_err(|error| LlmError::door(format!("image: {}", error.message)))?;
        }
        check_network_name(&self.egress_network).map_err(|why| LlmError::door(format!("egressNetwork {why}")))?;
        let limits = &self.door_limits;
        if limits.cpu_millis < MIN_DOOR_CPU_MILLIS {
            let why =
                format!("the door's limits: cpuMillis {} under the least, {MIN_DOOR_CPU_MILLIS}", limits.cpu_millis);
            return Err(LlmError::door(why));
        }
        if limits.memory_bytes < MIN_DOOR_MEMORY_BYTES {
            let why = format!(
                "the door's limits: memoryBytes {} under the least, {MIN_DOOR_MEMORY_BYTES}",
                limits.memory_bytes
            );
            return Err(LlmError::door(why));
        }
        Ok(())
    }

    /// The door's file this gives, with the run token `token` and the key in `key_file`, relative to the door's input
    /// folder; its `keyKind` only for a subscription's token.
    pub(crate) fn door_file(&self, token: &str, key_file: &str) -> DoorFile {
        let mut file =
            DoorFile::new(token, &self.upstream, key_file, dollars(self.budget)).key_kind(self.key_kind.door());
        for (model, prices) in &self.models {
            file = file.price(model, prices.price());
        }
        for beta in &self.betas {
            file = file.beta(beta);
        }
        for tool in &self.server_tools {
            file = file.server_tool(tool);
        }
        file
    }
}

/// Why an LLM or a door section is refused: what is wrong, naming its field. Its text names the section too.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LlmError {
    /// What is wrong, such as `keySecret "anthropic/key": …`.
    pub message: String,
    /// The section at fault, for the text.
    section: &'static str,
}

impl LlmError {
    fn new(message: impl Into<String>) -> Self {
        LlmError { message: message.into(), section: "LLM" }
    }

    fn door(message: impl Into<String>) -> Self {
        LlmError { message: message.into(), section: "door" }
    }
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the {} section: {}", self.section, self.message)
    }
}

impl std::error::Error for LlmError {}

/// Docker's rule of a network's name: a letter or a digit, then `A-Za-z0-9_.-`.
fn check_network_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if valid {
        Ok(())
    } else {
        Err(format!("{}: not a Docker network's name, a letter or a digit, then only A-Za-z0-9_.-", quoted(name)))
    }
}

/// `micros` in USD: divided by 1e6, never multiplied by 1e-6, which gives extra places that the door refuses.
pub(crate) fn dollars(micros: u64) -> f64 {
    micros as f64 / 1e6
}

/// An amount in micro-dollars, as a USD number of at most 6 decimal places, read by the door's own rule.
pub(crate) mod usd {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    use super::{PRICE_PLACES, decimal, dollars};

    pub(super) fn serialize<S: Serializer>(micros: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(dollars(*micros))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let usd = f64::deserialize(deserializer)?;
        decimal(usd, PRICE_PLACES).map_err(|why| D::Error::custom(format!("the amount {usd} {why}")))
    }

    /// An optional amount: none is left out, or `null`.
    pub(crate) mod option {
        use serde::{Deserialize, Deserializer, Serializer};

        pub(crate) fn serialize<S: Serializer>(micros: &Option<u64>, serializer: S) -> Result<S::Ok, S::Error> {
            match micros {
                Some(micros) => super::serialize(micros, serializer),
                None => serializer.serialize_none(),
            }
        }

        pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
            /// One amount, read as the plain field is.
            #[derive(Deserialize)]
            struct Amount(#[serde(deserialize_with = "super::deserialize")] u64);
            Ok(Option::<Amount>::deserialize(deserializer)?.map(|amount| amount.0))
        }
    }
}
