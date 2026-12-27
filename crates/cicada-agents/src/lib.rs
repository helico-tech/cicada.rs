//! The agent run of the agent sandbox (ADR 0097): its spec, the check of that spec, and the run itself, a flow that runs
//! one agent container on a network of its own, with no route out, and answers once. The only library crate that
//! depends on `cicada-containers`.
//!
//! - [`RunSpec`]: the fixed spec of one run, plain camelCase JSON an author writes: the harness, the image and mounts
//!   by their catalog names, the prompt, the instructions, skills and inputs as text, the Git checkout, the limits and
//!   the output schema. No secret, and no image reference, host, path or URL. [`RunSpec::check`] is its own check.
//! - [`RunPolicy`]: the host's check of a spec for its [`Author`]; it answers [`Resolved`], what the run needs, or a
//!   [`PolicyError`]: a [`Refusal`] that names its rule (the list is on [`Refusal`]), or `Unavailable`.
//! - [`Catalog`]: the ready-made policy from plain config ([`CatalogConfig`]): images, mounts, egress profiles
//!   ([`EgressProfile`]), MCP servers with the tools a run may use ([`McpServerConfig`]), the app's own tools
//!   ([`AppToolsConfig`]), limits per group of authors, the runs' door ([`DoorConfig`]), and the LLM of Claude Code
//!   runs ([`LlmConfig`]) with its server tools ([`ServerToolConfig`]); the last two reach the run checked as
//!   [`ResolvedLlm`]. It refuses a run whose parts bring private data, untrusted content and a way out together
//!   ([`Marks`], the trifecta rule).
//! - [`SecretStore`]: where the host keeps secrets by name, such as the LLM's real key; [`FolderSecrets`] reads
//!   Docker's and Kubernetes' secret folders.
//! - [`AgentRun`]: the run, a flow under the host's type name ([`Runs`]) whose input is a [`RunRequest`]: it checks
//!   the spec with the policy again, takes a permit and a place when the host gives pools, runs the agent container
//!   ([`AgentContainer`]) as its child on its own internal, isolated network ([`RunNetwork`]), and answers once with a
//!   [`RunEnd`]. [`AgentRuns`] gives a host both actor types, the archiver of their containers' logs, and a reader of
//!   a run's [`Transcript`] (ADR 0103).
//! - [`AgentRunRoutes`]: a run over HTTP (ADR 0149): its transcript as Server-Sent Events, its files and its stop.
//! - [`ToolProvider`]: the app's own tools ([`ToolDef`], [`ToolCall`], [`ToolError`]), which
//!   [`AgentRuns::tools_router`] serves as MCP over HTTP to the runs' doors, behind a secret. [`ActorTools`] is the
//!   ready-made one: each call is a message to an actor, whose [`ToolReply`] to the call's [`ToolInbox`] is the answer.
//!
//! ```
//! use cicada_agents::{Author, Catalog, CatalogConfig, RunSpec};
//! use serde_json::json;
//!
//! let catalog = Catalog::new(serde_json::from_value::<CatalogConfig>(json!({
//!     "images": {"node-agent": {"reference": "registry.example.com/agents/node:1"}},
//!     "limits": {
//!         "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
//!         "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}
//!     }
//! }))?)?;
//! let spec: RunSpec = serde_json::from_value(json!({
//!     "harness": {"kind": "claudeCode"}, "image": "node-agent", "prompt": "Fix the build",
//!     "limits": {"time": "PT3H"}
//! }))?;
//! let refusal = catalog.resolve(&spec, &Author::new("ann", ["writers"])).unwrap_err();
//! assert_eq!(refusal.rule, "limits.time");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod actor_tools;
mod catalog;
mod container;
mod door;
mod egress;
mod end;
mod inputs;
mod llm;
mod mcp;
mod policy;
mod route;
mod run;
mod secret;
mod spec;
mod tools;
mod transcript;
mod usage;

pub use actor_tools::{ActorTools, ToolInbox, ToolInboxActor, ToolInboxMsg, ToolInboxState, ToolReply};
pub use catalog::{Catalog, CatalogConfig, CatalogError, GroupConfig, ImageConfig, LimitsConfig, MountConfig};
pub use container::{AgentContainer, CONTAINER_MAX_TURN, ContainerRequest, PIDS_LIMIT, RUN_LABEL, RunNetwork};
pub use door::{DoorContainer, DoorRequest};
pub use egress::{EgressEntry, EgressProfile, Mark, Marks, ResolvedEgress};
pub use end::{EndReason, MAX_END_BYTES, MAX_RESULT_BYTES, PatchState, RunChanges, RunEnd, RunOutcome, Usage};
pub use llm::{
    DoorConfig, DoorLimits, KeyKind, LlmBudget, LlmConfig, LlmError, ModelPrices, PriceStep, ResolvedLlm,
    ServerToolConfig,
};
pub use mcp::{AppToolsConfig, McpServerConfig, McpToolConfig, ResolvedServer};
pub use policy::{
    Author, Limits, MountKind, PolicyError, Pull, Refusal, Resolved, ResolvedCheckout, ResolvedImage, ResolvedMount,
    RunPolicy,
};
pub use route::AgentRunRoutes;
pub use run::{AGENTS_VERSION, AgentRun, AgentRuns, END_ROOM, RunRequest, Runs};
pub use secret::{FolderSecrets, Secret, SecretError, SecretStore};
pub use spec::{Checkout, Effort, HarnessSpec, MAX_SPEC_BYTES, MAX_SPEC_DEPTH, PartialLimits, RunSpec, StoredInput};
pub use tools::{ToolCall, ToolDef, ToolError, ToolProvider};
pub use transcript::{MAX_FOLLOWS, MAX_TRANSCRIPT_BYTES, Transcript, TranscriptError, TranscriptLine};
pub use usage::{LlmModelUsage, LlmUsage, RunEgress, RunMcp, ToolCalls};
