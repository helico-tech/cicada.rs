//! The JSON bodies of the routes of an agent run (`/agent-runs`, ADR 0149), which `cicada-agents` serves.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Response of `GET /agent-runs/{type}/{key}/files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentRunFileListView {
    /// The files, by path.
    pub items: Vec<AgentRunFileView>,
    /// False while the run has not ended: its files are stored when its agent ends, so the list can still grow.
    pub complete: bool,
}

/// A file that an agent run left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentRunFileView {
    /// Its path below `/out` of the run, e.g. `report.json` for `/out/report.json`; the `path` of the download.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
}
