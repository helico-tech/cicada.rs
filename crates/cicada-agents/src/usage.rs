//! What a run's door counted, [`LlmUsage`]: read from the door's `/out/usage.json` in the output store after the door's
//! end, into [`RunEnd::llm`](crate::RunEnd::llm).

use std::collections::BTreeMap;

use cicada::prelude::JsonSchema;
use cicada_containers::{OutputError, OutputStore};
use cicada_sandbox::door::{DoorUsage, ModelUsage};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::end::{READ_PAUSE, READS, Stored, clean, read_capped};
use crate::spec::one_line;

/// The most bytes of a door's `/out/usage.json` the run reads: 1 MiB.
pub(crate) const MAX_USAGE_BYTES: usize = 1024 * 1024;

/// The door's usage file in its container.
const USAGE_FILE: &str = "/out/usage.json";

/// What a run's door sent and spent, as it counted it against the run's budget (ADR 0097, part 7): read from its
/// `/out/usage.json` once it ended. Claude Code's own report is [`RunEnd::usage`](crate::RunEnd::usage); this one is
/// the door's, and the one the budget bounds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LlmUsage {
    /// The requests the door sent upstream, per endpoint (`/v1/messages`, `/v1/messages/count_tokens`).
    pub requests: BTreeMap<String, u64>,
    /// The answers the door made itself, per rule: `token`, `path`, `body`, each rule of what passes (such as `model`
    /// or `maxTokens`), `budget`, and `stopping` after its stop.
    pub refusals: BTreeMap<String, u64>,
    /// The tokens and cost of each model, by the model the request named.
    pub models: BTreeMap<String, LlmModelUsage>,
    /// The cost of every counted answer, in whole nano-dollars.
    pub cost_nano_usd: u64,
    /// Whether the door refused a request for the budget.
    pub budget_exceeded: bool,
}

/// The tokens one model used through a run's door, and what they cost.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LlmModelUsage {
    /// Input tokens not read from or written to the cache.
    pub input_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Tokens written to the cache for 5 minutes.
    pub cache_write_5m_tokens: u64,
    /// Tokens written to the cache for 1 hour, and those of a write the answer did not split.
    pub cache_write_1h_tokens: u64,
    /// Tokens read from the cache.
    pub cache_read_tokens: u64,
    /// Requests of server tools, such as web searches.
    pub server_tool_requests: u64,
    /// What they cost, in whole nano-dollars.
    pub cost_nano_usd: u64,
}

impl From<&ModelUsage> for LlmModelUsage {
    fn from(usage: &ModelUsage) -> Self {
        LlmModelUsage {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_write_5m_tokens: usage.cache_write_5m_tokens,
            cache_write_1h_tokens: usage.cache_write_1h_tokens,
            cache_read_tokens: usage.cache_read_tokens,
            server_tool_requests: usage.server_tool_requests,
            cost_nano_usd: usage.cost_nano_usd,
        }
    }
}

impl From<&DoorUsage> for LlmUsage {
    fn from(usage: &DoorUsage) -> Self {
        let keep = |counts: &BTreeMap<String, u64>| counts.iter().map(|(name, n)| (clean(name), *n)).collect();
        LlmUsage {
            requests: keep(&usage.requests),
            refusals: keep(&usage.refusals),
            models: usage.models.iter().map(|(model, used)| (clean(model), LlmModelUsage::from(used))).collect(),
            cost_nano_usd: usage.cost_nano_usd,
            budget_exceeded: usage.budget_exceeded,
        }
    }
}

/// The saved result of the `doorRead` step: the door's usage, or why it could not be read.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum DoorRead {
    /// The usage, as the file holds it.
    Read { usage: LlmUsage },
    /// Why there is none: no file, one too large, not a door's usage, or the store's last error.
    Unread { why: String },
}

/// Reads the door's usage from `store` under its container `outputs`, a store error tried three times, a second
/// apart.
pub(crate) async fn read_usage(store: &dyn OutputStore, outputs: &str) -> DoorRead {
    let mut last = String::new();
    for read in 0..READS {
        if read > 0 {
            tokio::time::sleep(READ_PAUSE).await;
        }
        match read_once(store, outputs).await {
            Ok(stored) => return decide(stored),
            Err(error) => last = error.to_string(),
        }
    }
    DoorRead::Unread { why: clean(&format!("the outputs could not be read: {last}")) }
}

/// One read: the store's listing first, so a file over its cap is never read.
async fn read_once(store: &dyn OutputStore, outputs: &str) -> Result<Stored, OutputError> {
    let listed = store.files(outputs).await?;
    read_capped(store, outputs, &listed, USAGE_FILE, MAX_USAGE_BYTES).await
}

/// The usage of the file `stored`: of format 1, else why not.
fn decide(stored: Stored) -> DoorRead {
    let why = match stored {
        Stored::Missing => format!("{USAGE_FILE} is missing from the door's outputs"),
        Stored::TooLarge(size) => format!("{USAGE_FILE} is {size} bytes, over {MAX_USAGE_BYTES}"),
        Stored::Read(bytes) => match parse(&bytes) {
            Ok(usage) => return DoorRead::Read { usage: LlmUsage::from(&usage) },
            Err(why) => why,
        },
    };
    DoorRead::Unread { why: clean(&why) }
}

/// The door's usage in `bytes`, whose `format` is checked before the rest is read.
fn parse(bytes: &[u8]) -> Result<DoorUsage, String> {
    let not_usage = |e: serde_json::Error| format!("{USAGE_FILE} is not a door's usage: {}", one_line(&e.to_string()));
    let json: Value = serde_json::from_slice(bytes).map_err(not_usage)?;
    match json.get("format") {
        Some(format) if format.as_u64() == Some(u64::from(DoorUsage::FORMAT)) => {}
        format => {
            let format = format.map_or_else(|| "none".to_owned(), Value::to_string);
            return Err(format!("{USAGE_FILE} has the format {format}, not {}", DoorUsage::FORMAT));
        }
    }
    serde_json::from_value(json).map_err(not_usage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn usage() -> Value {
        json!({"format": 1, "requests": {"/v1/messages": 2}, "refusals": {"budget": 1, "token": 1},
            "models": {"claude-opus-5-5": {"inputTokens": 10, "outputTokens": 20, "cacheWrite5mTokens": 1,
                "cacheWrite1hTokens": 2, "cacheReadTokens": 3, "serverToolRequests": 4, "costNanoUsd": 500}},
            "costNanoUsd": 500, "budgetExceeded": true, "egress": {"api.github.com": 3}})
    }

    #[test]
    fn a_door_usage_is_read_whole_and_unknown_fields_pass() {
        let DoorRead::Read { usage } = decide(Stored::Read(usage().to_string().into_bytes())) else { panic!() };
        assert_eq!(usage.requests["/v1/messages"], 2);
        assert_eq!((usage.refusals["budget"], usage.refusals["token"]), (1, 1));
        let opus = usage.models["claude-opus-5-5"];
        assert_eq!(
            (opus.input_tokens, opus.output_tokens, opus.cache_write_5m_tokens, opus.cache_write_1h_tokens),
            (10, 20, 1, 2)
        );
        assert_eq!((opus.cache_read_tokens, opus.server_tool_requests, opus.cost_nano_usd), (3, 4, 500));
        assert_eq!((usage.cost_nano_usd, usage.budget_exceeded), (500, true));
    }

    #[test]
    fn a_missing_large_bad_or_other_format_file_says_why() {
        let mut other = usage();
        other["format"] = json!(2);
        let mut none = usage();
        none.as_object_mut().unwrap().remove("format");
        let cases = [
            (Stored::Missing, "/out/usage.json is missing from the door's outputs"),
            (Stored::TooLarge(2 << 20), "/out/usage.json is 2097152 bytes, over 1048576"),
            (Stored::Read(b"{".to_vec()), "/out/usage.json is not a door's usage: EOF"),
            (Stored::Read(json!({"format": 1}).to_string().into_bytes()), "missing field"),
            (Stored::Read(other.to_string().into_bytes()), "/out/usage.json has the format 2, not 1"),
            (Stored::Read(none.to_string().into_bytes()), "/out/usage.json has the format none, not 1"),
        ];
        for (stored, why) in cases {
            match decide(stored) {
                DoorRead::Unread { why: said } => assert!(said.contains(why), "{said:?} has {why:?}"),
                DoorRead::Read { usage } => panic!("{why}: read {usage:?}"),
            }
        }
    }
}
