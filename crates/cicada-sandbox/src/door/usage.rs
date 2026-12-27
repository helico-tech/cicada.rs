//! What the door spent: [`DoorUsage`], the file `<out>/usage.json`, and the exact arithmetic of its cost.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[cfg(feature = "door")]
use super::Price;

/// The name of the door's usage in its output folder.
pub const USAGE_FILE: &str = "usage.json";

/// The decimal places of a price: it is read in micro-dollars.
pub const PRICE_PLACES: u32 = 6;

/// The decimal places of the budget: it is read in nano-dollars.
pub const BUDGET_PLACES: u32 = 9;

/// What one run's door sent and spent, as it writes it to `/out/usage.json`: before it is ready (empty), after each
/// message request that starts, each counted answer and each refusal, and at its end, each time whole, through a
/// temporary file and a rename.
///
/// A message request counts from its start: one input token per 4 bytes of its body without inline base64 data, at
/// most the model's `contextTokens`, at the input price; then the input its answer reports. When the answer ends, what
/// follows replaces it. A door that is killed leaves the requests under way counted so, below their bill, as their
/// output is not in it, and without [`complete`](DoorUsage::complete), which only the last write has.
///
/// An answer is counted to its end, whether its client stays or not, by its last `usage` (each counter's last value
/// in `message_start` and the `message_delta`s of a stream, or a JSON body's), with `usage.iterations` summed. A cache
/// write the usage does not split is priced at the 1-hour rate. Each counter's cost is its price times its tokens,
/// rounded up to the nano-dollar, so the cost is not lower than the bill while the run may use no server tool; with
/// one it is an estimate that can be low. Nothing is counted for token counting, an upstream the door cannot reach,
/// an answer whose status is not 2xx and an SSE `error` before `message_start`. Any other failure after the request
/// went out is a cut: it counts the request's `max_tokens` as output (at most the model's `contextTokens`) and the
/// last input counters it saw, or, when it saw none, the model's `contextTokens` as 1-hour cache writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DoorUsage {
    /// The file's format, [`DoorUsage::FORMAT`].
    pub format: u32,
    /// The requests sent upstream, those under way included, per endpoint (`/v1/messages`,
    /// `/v1/messages/count_tokens`).
    pub requests: BTreeMap<String, u64>,
    /// The answers the door made itself, per rule: `token`, `path`, `body`, each rule of what passes (such as `model`
    /// or `maxTokens`), `budget`, and `stopping` after SIGTERM; for its proxy `egressToken`, `egressHost`,
    /// `egressBusy`, `egressPrivate` and `egressPlainHttp`; for its MCP endpoint `mcpToken` and `mcpTool`, and `body`
    /// and `stopping` as above.
    pub refusals: BTreeMap<String, u64>,
    /// The tokens and cost of each model, by the model the request named.
    pub models: BTreeMap<String, ModelUsage>,
    /// The cost of every counted answer and of each request under way, in whole nano-dollars.
    pub cost_nano_usd: u64,
    /// Whether the door refused a request for the budget.
    pub budget_exceeded: bool,
    /// What the door's `CONNECT` proxy did: there once the config lists a host or a `CONNECT` came, else not written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress: Option<EgressUsage>,
    /// The tool calls of the door's MCP endpoint, per `<server>/<tool>` by the server's own names: there once the
    /// config lists an MCP server, else not written. A call outside the run's tools is counted only in
    /// [`refusals`](DoorUsage::refusals), as `mcpTool`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<BTreeMap<String, McpToolUsage>>,
    /// Whether this is the door's last write, with everything it counted: written only when true, so a file without it
    /// is one of a door that did not come to its end, or of a door that does not write it yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub complete: bool,
}

/// The calls of one tool of a remote MCP server through the door.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct McpToolUsage {
    /// The calls the door sent on, or began to: each one that passed its rules and found a place.
    pub calls: u64,
    /// The calls that ended in a tool error of the door's own: a time-out, an answer too large, a redirect, a server
    /// it cannot reach or whose answer it cannot read; and a call still under way when the door's stop grace ends. A
    /// server's own error, or its result with `isError`, is not counted here.
    pub errors: u64,
}

/// The most names [`EgressUsage::refused_hosts`] lists; a refusal of another name is counted under its rule only.
pub const REFUSED_HOSTS: usize = 32;

/// What the door's `CONNECT` proxy did: the tunnels it opened, and the names it refused. Tunnels are not priced and do
/// not count against the budget; their refusals are counted in [`DoorUsage::refusals`] by their rule.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct EgressUsage {
    /// The tunnels opened.
    pub tunnels: u64,
    /// How often each name, lowercase, or IP address was refused, by the rules `egressHost` and `egressPrivate`: at
    /// most [`REFUSED_HOSTS`] of them, and only a name that passes [`EgressHost::check`](super::EgressHost::check)'s
    /// name rule or an IP address, so the file stays small and shows which host a run's egress lacks.
    pub refused_hosts: BTreeMap<String, u64>,
}

impl EgressUsage {
    /// Counts a refusal of `host`, unless [`REFUSED_HOSTS`] other names are listed already.
    #[cfg(feature = "door")]
    pub(super) fn refuse(&mut self, host: &str) {
        if self.refused_hosts.len() >= REFUSED_HOSTS && !self.refused_hosts.contains_key(host) {
            return;
        }
        let count = self.refused_hosts.entry(host.to_owned()).or_default();
        *count = count.saturating_add(1);
    }
}

/// The tokens one model used and what they cost. Sums saturate at the largest number rather than wrap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ModelUsage {
    /// Input tokens not read from or written to the cache.
    pub input_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Tokens written to the cache for 5 minutes.
    pub cache_write_5m_tokens: u64,
    /// Tokens written to the cache for 1 hour, and those of a write the usage did not split.
    pub cache_write_1h_tokens: u64,
    /// Tokens read from the cache.
    pub cache_read_tokens: u64,
    /// Requests of server tools, such as web searches.
    pub server_tool_requests: u64,
    /// What they cost, in whole nano-dollars.
    pub cost_nano_usd: u64,
}

impl DoorUsage {
    /// The only format this version writes.
    pub const FORMAT: u32 = 1;

    /// Nothing sent and nothing spent.
    pub fn new() -> Self {
        DoorUsage {
            format: DoorUsage::FORMAT,
            requests: BTreeMap::new(),
            refusals: BTreeMap::new(),
            models: BTreeMap::new(),
            cost_nano_usd: 0,
            budget_exceeded: false,
            egress: None,
            mcp: None,
            complete: false,
        }
    }

    /// The proxy's usage, there from now on.
    #[cfg(feature = "door")]
    pub(super) fn egress_mut(&mut self) -> &mut EgressUsage {
        self.egress.get_or_insert_with(EgressUsage::default)
    }

    /// The MCP endpoint's calls per tool, there from now on.
    #[cfg(feature = "door")]
    pub(super) fn mcp_mut(&mut self) -> &mut BTreeMap<String, McpToolUsage> {
        self.mcp.get_or_insert_with(BTreeMap::new)
    }

    /// Counts a request sent to `endpoint`.
    #[cfg(feature = "door")]
    pub(super) fn sent(&mut self, endpoint: &str) {
        let sent = self.requests.entry(endpoint.to_owned()).or_default();
        *sent = sent.saturating_add(1);
    }

    /// Adds `usage`, its cost included, to its model's and to the total.
    #[cfg(feature = "door")]
    pub(super) fn add(&mut self, model: &str, usage: &ModelUsage) {
        self.models.entry(model.to_owned()).or_default().add(usage);
        self.cost_nano_usd = self.cost_nano_usd.saturating_add(usage.cost_nano_usd);
    }
}

impl Default for DoorUsage {
    fn default() -> Self {
        DoorUsage::new()
    }
}

impl ModelUsage {
    /// Adds each counter of `other` to this one's, saturating.
    pub fn add(&mut self, other: &ModelUsage) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.cache_write_5m_tokens = self.cache_write_5m_tokens.saturating_add(other.cache_write_5m_tokens);
        self.cache_write_1h_tokens = self.cache_write_1h_tokens.saturating_add(other.cache_write_1h_tokens);
        self.cache_read_tokens = self.cache_read_tokens.saturating_add(other.cache_read_tokens);
        self.server_tool_requests = self.server_tool_requests.saturating_add(other.server_tool_requests);
        self.cost_nano_usd = self.cost_nano_usd.saturating_add(other.cost_nano_usd);
    }
}

/// `value` as a whole number of its `places`-th decimal parts, read from its shortest decimal form: `Err` completing
/// "… which", when it is not a number (NaN or infinite), is negative, has more places or does not fit; `-0.0` is 0.
/// The door reads its prices with it at [`PRICE_PLACES`] and its budget at [`BUDGET_PLACES`]; the node reads its
/// catalog's amounts the same way.
///
/// ```
/// use cicada_sandbox::door::{PRICE_PLACES, decimal};
///
/// assert_eq!(decimal(6.25, PRICE_PLACES), Ok(6_250_000));
/// assert_eq!(decimal(0.000_000_1, PRICE_PLACES), Err("has more than 6 decimal places".to_owned()));
/// assert_eq!(decimal(-1.0, PRICE_PLACES), Err("is negative".to_owned()));
/// assert_eq!(decimal(f64::NAN, PRICE_PLACES), Err("is not a number".to_owned()));
/// ```
pub fn decimal(value: f64, places: u32) -> Result<u64, String> {
    if !value.is_finite() {
        return Err("is not a number".to_owned());
    }
    if value == 0.0 {
        return Ok(0);
    }
    if value < 0.0 {
        return Err("is negative".to_owned());
    }
    // Rust writes an f64 in its shortest form that reads back the same, and never with an exponent.
    let text = value.to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    if fraction.len() > places as usize {
        return Err(format!("has more than {places} decimal places"));
    }
    let digits = format!("{whole}{fraction:0<width$}", width = places as usize);
    digits.parse::<u64>().map_err(|_| "is too large".to_owned())
}

/// A model's token prices in micro-dollars per million tokens.
#[cfg(feature = "door")]
#[derive(Debug, Clone, Copy)]
struct TokenRates {
    input: u64,
    output: u64,
    cache_write_5m: u64,
    cache_write_1h: u64,
    cache_read: u64,
}

/// A model's price in micro-dollars: per million tokens, past a prompt size too, and per server-tool request.
#[cfg(feature = "door")]
#[derive(Debug, Clone, Copy)]
pub(super) struct Rates {
    tokens: TokenRates,
    /// The step: the prompt size and the token rates past it.
    above: Option<(u64, TokenRates)>,
    server_tool_request: u64,
    /// The tokens of the model's context window.
    pub(super) context_tokens: u64,
}

#[cfg(feature = "door")]
impl Rates {
    /// The rates of a checked `price`.
    pub(super) fn of(price: &Price) -> Result<Rates, String> {
        let micro = |rate: f64| decimal(rate, PRICE_PLACES);
        let above = match &price.above {
            Some(step) => Some((
                step.tokens,
                TokenRates {
                    input: micro(step.input)?,
                    output: micro(step.output)?,
                    cache_write_5m: micro(step.cache_write_5m)?,
                    cache_write_1h: micro(step.cache_write_1h)?,
                    cache_read: micro(step.cache_read)?,
                },
            )),
            None => None,
        };
        Ok(Rates {
            tokens: TokenRates {
                input: micro(price.input)?,
                output: micro(price.output)?,
                cache_write_5m: micro(price.cache_write_5m)?,
                cache_write_1h: micro(price.cache_write_1h)?,
                cache_read: micro(price.cache_read)?,
            },
            above,
            server_tool_request: micro(price.server_tool_request)?,
            context_tokens: price.context_tokens,
        })
    }

    /// What `usage` costs, in nano-dollars: each token counter's rate times its tokens divided by 1,000, rounded up,
    /// and each server-tool request's rate times 1,000; the sum saturates. The token rates are the step's when the
    /// prompt, the input, cache-write and cache-read tokens together, is above the step's size.
    pub(super) fn cost(&self, usage: &ModelUsage) -> u64 {
        let prompt = [usage.cache_write_5m_tokens, usage.cache_write_1h_tokens, usage.cache_read_tokens]
            .into_iter()
            .fold(usage.input_tokens, u64::saturating_add);
        let rates = match self.above {
            Some((size, above)) if prompt > size => above,
            _ => self.tokens,
        };
        let tokens = |rate: u64, tokens: u64| (u128::from(rate) * u128::from(tokens)).div_ceil(1_000);
        let total = tokens(rates.input, usage.input_tokens)
            + tokens(rates.output, usage.output_tokens)
            + tokens(rates.cache_write_5m, usage.cache_write_5m_tokens)
            + tokens(rates.cache_write_1h, usage.cache_write_1h_tokens)
            + tokens(rates.cache_read, usage.cache_read_tokens);
        let requests = u128::from(self.server_tool_request).saturating_mul(u128::from(usage.server_tool_requests));
        u64::try_from(total.saturating_add(requests.saturating_mul(1_000))).unwrap_or(u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_are_read_exactly_or_refused() {
        assert_eq!(decimal(0.0375, PRICE_PLACES), Ok(37_500));
        assert_eq!(decimal(6.25, PRICE_PLACES), Ok(6_250_000));
        assert_eq!(decimal(0.1, BUDGET_PLACES), Ok(100_000_000));
        assert_eq!(decimal(20.0, BUDGET_PLACES), Ok(20_000_000_000));
        assert_eq!(decimal(0.000_000_1, PRICE_PLACES), Err("has more than 6 decimal places".to_owned()));
        assert_eq!(decimal(0.000_000_000_1, BUDGET_PLACES), Err("has more than 9 decimal places".to_owned()));
        assert_eq!(decimal(1e30, PRICE_PLACES), Err("is too large".to_owned()));
        assert_eq!(decimal(-0.0, PRICE_PLACES), Ok(0));
    }

    #[test]
    fn a_value_that_is_not_a_number_or_is_negative_is_refused_by_name() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(decimal(value, PRICE_PLACES), Err("is not a number".to_owned()), "{value}");
        }
        assert_eq!(decimal(-1.5, PRICE_PLACES), Err("is negative".to_owned()));
        assert_eq!(decimal(-1e30, BUDGET_PLACES), Err("is negative".to_owned()), "not too large");
    }

    #[cfg(feature = "door")]
    fn rates(input: f64) -> Rates {
        let price = Price {
            input,
            output: 25.0,
            cache_write_5m: 6.25,
            cache_write_1h: 10.0,
            cache_read: 0.5,
            server_tool_request: 0.01,
            context_tokens: 200_000,
            above: None,
        };
        Rates::of(&price).unwrap()
    }

    /// Claude Haiku 5.5's prices: $0.10 and $0.50 up to 100,000 tokens of prompt, five times that past it.
    #[cfg(feature = "door")]
    fn haiku() -> Rates {
        let price = Price {
            input: 0.1,
            output: 0.5,
            cache_write_5m: 0.125,
            cache_write_1h: 0.2,
            cache_read: 0.01,
            server_tool_request: 0.01,
            context_tokens: 1_000_000,
            above: Some(super::super::Step {
                tokens: 100_000,
                input: 0.5,
                output: 2.5,
                cache_write_5m: 0.625,
                cache_write_1h: 1.0,
                cache_read: 0.05,
            }),
        };
        Rates::of(&price).unwrap()
    }

    #[cfg(feature = "door")]
    #[test]
    fn an_answer_is_counted_at_the_step_only_when_its_prompt_is_above_it() {
        let rates = haiku();
        // Scenario: A prompt within the size; 95,000 tokens of prompt at $0.10 and $0.01, 1,000 of output at $0.50.
        let within = ModelUsage {
            input_tokens: 90_000,
            cache_read_tokens: 5_000,
            output_tokens: 1_000,
            server_tool_requests: 1,
            ..ModelUsage::default()
        };
        assert_eq!(rates.cost(&within), 90_000 * 100 + 5_000 * 10 + 1_000 * 500 + 10_000_000);
        // At the size exactly: still the model's own.
        let at = ModelUsage { input_tokens: 100_000, ..ModelUsage::default() };
        assert_eq!(rates.cost(&at), 100_000 * 100);
        // Scenario: A prompt past the size; every token at the step's prices, the server tool at the model's.
        let past = ModelUsage {
            input_tokens: 2_000,
            cache_write_5m_tokens: 60_000,
            cache_read_tokens: 50_000,
            output_tokens: 1_000,
            server_tool_requests: 1,
            ..ModelUsage::default()
        };
        assert_eq!(rates.cost(&past), 2_000 * 500 + 60_000 * 625 + 50_000 * 50 + 1_000 * 2_500 + 10_000_000);
        // The 1-hour write counts toward the prompt too.
        let written = ModelUsage { cache_write_1h_tokens: 100_001, ..ModelUsage::default() };
        assert_eq!(rates.cost(&written), 100_001 * 1_000);
        // Output alone never makes a prompt.
        let output = ModelUsage { output_tokens: 200_000, ..ModelUsage::default() };
        assert_eq!(rates.cost(&output), 200_000 * 500);
    }

    #[cfg(feature = "door")]
    #[test]
    fn a_cost_at_a_fraction_of_a_nano_dollar_is_rounded_up() {
        // $0.0375 per million tokens is 37.5 nano-dollars a token: one token costs 38, two 75.
        let rates = rates(0.0375);
        let usage = |input_tokens| ModelUsage { input_tokens, ..ModelUsage::default() };
        assert_eq!(rates.cost(&usage(0)), 0);
        assert_eq!(rates.cost(&usage(1)), 38);
        assert_eq!(rates.cost(&usage(2)), 75);
        assert_eq!(rates.cost(&usage(3)), 113);
        assert_eq!(rates.cost(&usage(1_000_000)), 37_500_000);
        let all = ModelUsage {
            input_tokens: 1_000_000,
            output_tokens: 1_000_000,
            cache_write_5m_tokens: 1_000_000,
            cache_write_1h_tokens: 1_000_000,
            cache_read_tokens: 1_000_000,
            server_tool_requests: 2,
            cost_nano_usd: 0,
        };
        assert_eq!(
            rates.cost(&all),
            37_500_000 + 25_000_000_000 + 6_250_000_000 + 10_000_000_000 + 500_000_000 + 20_000_000
        );
    }

    #[cfg(feature = "door")]
    #[test]
    fn sums_and_costs_saturate() {
        let huge = ModelUsage {
            input_tokens: u64::MAX,
            output_tokens: u64::MAX,
            server_tool_requests: u64::MAX,
            cost_nano_usd: u64::MAX,
            ..ModelUsage::default()
        };
        assert_eq!(rates(5.0).cost(&huge), u64::MAX);
        let mut sum = huge;
        sum.add(&huge);
        assert_eq!((sum.input_tokens, sum.cost_nano_usd), (u64::MAX, u64::MAX));
        let mut usage = DoorUsage::new();
        usage.add("m", &huge);
        usage.add("m", &huge);
        assert_eq!((usage.cost_nano_usd, usage.models["m"].output_tokens), (u64::MAX, u64::MAX));
    }
}
