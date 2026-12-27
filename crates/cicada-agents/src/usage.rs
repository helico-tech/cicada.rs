//! What a run's door counted, [`LlmUsage`], [`RunEgress`] and [`RunMcp`]: read from the door's `/out/usage.json` in
//! the output store after the door's end, into [`RunEnd::llm`](crate::RunEnd::llm),
//! [`RunEnd::egress`](crate::RunEnd::egress) and [`RunEnd::mcp`](crate::RunEnd::mcp).

use std::collections::BTreeMap;

use cicada::prelude::JsonSchema;
use cicada_containers::{OutputError, OutputStore};
use cicada_sandbox::door::{DoorUsage, EgressUsage, McpToolUsage, ModelUsage};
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
    /// The cost of every counted answer, in whole nano-dollars; of a door that was killed, also what each request then
    /// under way counted so far.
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

/// What a run's door's proxy did (ADR 0097, part 7): the tunnels it opened to the hosts of the run's egress profile,
/// and the names it refused, which show an author the hosts the run asked for and its profile lacks. Its refusals by
/// rule, `egressHost` and `egressPrivate` among them, are in [`LlmUsage::refusals`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunEgress {
    /// The tunnels the door opened.
    pub tunnels: u64,
    /// How often each name, lowercase, or IP address was refused: at most
    /// [`REFUSED_HOSTS`](cicada_sandbox::door::REFUSED_HOSTS) of them, as the door counts them.
    pub refused_hosts: BTreeMap<String, u64>,
}

impl From<&EgressUsage> for RunEgress {
    fn from(egress: &EgressUsage) -> Self {
        let refused_hosts = egress.refused_hosts.iter().map(|(host, n)| (clean(host), *n)).collect();
        RunEgress { tunnels: egress.tunnels, refused_hosts }
    }
}

/// The calls of a run's tools of remote MCP servers through its door (ADR 0097, part 7), as the door counted them.
/// Calls the door refused, of a tool outside the run's or without the run token, are in [`LlmUsage::refusals`], as
/// `mcpTool` and `mcpToken`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunMcp {
    /// The calls of each tool, by `<server>/<tool>` with the server's own names.
    pub tools: BTreeMap<String, ToolCalls>,
}

/// The calls of one tool of a remote MCP server through a run's door.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ToolCalls {
    /// The calls the door sent on, or began to.
    pub calls: u64,
    /// The calls that ended in a tool error of the door's own: a time-out, an answer too large, a server it cannot
    /// reach or whose answer it cannot read, or a call cut at its stop. A server's own error is not one of them.
    pub errors: u64,
}

impl From<&BTreeMap<String, McpToolUsage>> for RunMcp {
    fn from(tools: &BTreeMap<String, McpToolUsage>) -> Self {
        let call = |used: &McpToolUsage| ToolCalls { calls: used.calls, errors: used.errors };
        RunMcp { tools: tools.iter().map(|(tool, used)| (clean(tool), call(used))).collect() }
    }
}

/// What a run read of its door's usage file: the usage, what its proxy did, and its MCP calls.
#[derive(Debug)]
pub(crate) struct DoorCounts {
    pub(crate) usage: LlmUsage,
    pub(crate) egress: Option<RunEgress>,
    pub(crate) mcp: Option<RunMcp>,
    /// Whether they are the door's last, with everything it counted.
    pub(crate) complete: bool,
}

/// The saved result of the `doorRead` step: the door's usage, or why it could not be read.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum DoorRead {
    /// The usage, as the file holds it, what its proxy did and its MCP calls; `egress` none when the door wrote none,
    /// or the step was saved before 0.37.0, and `mcp` so too. `complete` is false when the door did not say that they
    /// are its last, as it does not in a step saved before 0.43.0.
    Read {
        usage: LlmUsage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        egress: Option<RunEgress>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mcp: Option<RunMcp>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        complete: bool,
    },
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
            Ok(usage) => {
                let egress = usage.egress.as_ref().map(RunEgress::from);
                let mcp = usage.mcp.as_ref().map(RunMcp::from);
                return DoorRead::Read { usage: LlmUsage::from(&usage), egress, mcp, complete: usage.complete };
            }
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
            "costNanoUsd": 500, "budgetExceeded": true,
            "egress": {"tunnels": 1, "refusedHosts": {"evil.example.com": 2}}})
    }

    #[test]
    fn a_door_usage_is_read_whole() {
        let DoorRead::Read { usage, egress, .. } = decide(Stored::Read(usage().to_string().into_bytes())) else {
            panic!()
        };
        assert_eq!(usage.requests["/v1/messages"], 2);
        assert_eq!((usage.refusals["budget"], usage.refusals["token"]), (1, 1));
        let opus = usage.models["claude-opus-5-5"];
        assert_eq!(
            (opus.input_tokens, opus.output_tokens, opus.cache_write_5m_tokens, opus.cache_write_1h_tokens),
            (10, 20, 1, 2)
        );
        assert_eq!((opus.cache_read_tokens, opus.server_tool_requests, opus.cost_nano_usd), (3, 4, 500));
        assert_eq!((usage.cost_nano_usd, usage.budget_exceeded), (500, true));
        let egress = egress.unwrap();
        assert_eq!((egress.tunnels, egress.refused_hosts["evil.example.com"]), (1, 2));
    }

    /// A `usage.json` of a newer door, with fields this node does not know at the top, in a model and in `egress`, is
    /// still read.
    #[test]
    fn a_newer_doors_unknown_fields_pass() {
        let mut newer = usage();
        newer["newerField"] = json!({"any": 1});
        newer["models"]["claude-opus-5-5"]["newerTokens"] = json!(9);
        newer["egress"]["newerCount"] = json!(4);
        let DoorRead::Read { usage, egress, .. } = decide(Stored::Read(newer.to_string().into_bytes())) else {
            panic!()
        };
        assert_eq!((usage.cost_nano_usd, usage.models["claude-opus-5-5"].output_tokens), (500, 20));
        assert_eq!(egress.unwrap().tunnels, 1);
    }

    /// Scenario: An old journal without `egress`. A `doorRead` saved before 0.37.0 reads as no egress; a usage without
    /// `egress` reads so too.
    #[test]
    fn a_read_without_egress_has_none() {
        let saved = json!({"kind": "read", "usage": {"requests": {}, "refusals": {}, "models": {}, "costNanoUsd": 0,
            "budgetExceeded": false}});
        let DoorRead::Read { egress, .. } = serde_json::from_value(saved).unwrap() else { panic!() };
        assert_eq!(egress, None);
        let mut without = usage();
        without.as_object_mut().unwrap().remove("egress");
        let DoorRead::Read { egress, .. } = decide(Stored::Read(without.to_string().into_bytes())) else { panic!() };
        assert_eq!(egress, None);
    }

    /// Scenario: The end reports the calls. A usage with `mcp` reads as its calls and errors per tool; a usage without
    /// it, and a `doorRead` saved before it, as none.
    #[test]
    fn a_doors_mcp_calls_are_read_per_tool() {
        let mut with = usage();
        with["mcp"] = json!({"github/create_issue": {"calls": 2, "errors": 1}, "docs/search": {"calls": 1}});
        let DoorRead::Read { mcp, .. } = decide(Stored::Read(with.to_string().into_bytes())) else { panic!() };
        let tools = mcp.unwrap().tools;
        assert_eq!(
            serde_json::to_value(&tools).unwrap(),
            json!({"docs/search": {"calls": 1, "errors": 0},
            "github/create_issue": {"calls": 2, "errors": 1}})
        );
        let DoorRead::Read { mcp, .. } = decide(Stored::Read(usage().to_string().into_bytes())) else { panic!() };
        assert_eq!(mcp, None);
        let saved = json!({"kind": "read", "usage": {"requests": {}, "refusals": {}, "models": {}, "costNanoUsd": 0,
            "budgetExceeded": false}, "egress": {"tunnels": 0, "refusedHosts": {}}});
        let DoorRead::Read { mcp, .. } = serde_json::from_value(saved).unwrap() else { panic!() };
        assert_eq!(mcp, None);
    }

    /// Scenario: Counts that are not the last. Only a usage that says `complete` is; one of an older door, and a
    /// `doorRead` saved before the field, are not.
    #[test]
    fn only_a_usage_that_says_so_is_complete() {
        let complete = |usage: Value| match decide(Stored::Read(usage.to_string().into_bytes())) {
            DoorRead::Read { complete, .. } => complete,
            DoorRead::Unread { why } => panic!("{why}"),
        };
        assert!(!complete(usage()));
        let mut last = usage();
        last["complete"] = json!(true);
        assert!(complete(last));
        let saved = json!({"kind": "read", "usage": {"requests": {}, "refusals": {}, "models": {}, "costNanoUsd": 0,
            "budgetExceeded": false}});
        let DoorRead::Read { complete, .. } = serde_json::from_value(saved).unwrap() else { panic!() };
        assert!(!complete);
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
                DoorRead::Read { usage, .. } => panic!("{why}: read {usage:?}"),
            }
        }
    }
}
