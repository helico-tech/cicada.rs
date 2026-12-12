//! The agent run of the agent sandbox (ADR 0097), starting with its spec and the check of that spec. Pure code: no
//! actor, no container and no flow contract yet.
//!
//! - [`RunSpec`]: the fixed spec of one run, plain camelCase JSON an author writes: the harness, the image and mounts
//!   by their catalog names, the prompt, the instructions, skills and inputs as text, the Git checkout, the limits and
//!   the output schema. No secret, and no image reference, host, path or URL. [`RunSpec::check`] is its own check.
//! - [`RunPolicy`]: the host's check of a spec for its [`Author`]; it answers [`Resolved`], what the run needs, or a
//!   [`PolicyError`]: a [`Refusal`] that names its rule (the list is on [`Refusal`]), or `Unavailable`.
//! - [`Catalog`]: the ready-made policy from plain config ([`CatalogConfig`]): images, mounts, and limits per group of
//!   authors.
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

mod catalog;
mod policy;
mod spec;

pub use catalog::{Catalog, CatalogConfig, CatalogError, GroupConfig, ImageConfig, LimitsConfig, MountConfig};
pub use policy::{
    Author, Limits, MountKind, PolicyError, Pull, Refusal, Resolved, ResolvedCheckout, ResolvedImage, ResolvedMount,
    RunPolicy,
};
pub use spec::{Checkout, HarnessSpec, MAX_SPEC_BYTES, MAX_SPEC_DEPTH, PartialLimits, RunSpec};
