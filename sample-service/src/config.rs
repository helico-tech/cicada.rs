//! The variables the sample node reads itself; the store, the address, the types and the settings of the node are those
//! of `cicada-app` (`CICADA_…`).

use std::fmt;

use cicada::store::NodeId;
use cicada_app::Env;

/// An invalid environment variable; the message names it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ConfigError(pub String);

/// The variables the sample service read before 0.13.0, and those of `cicada-app` that took their place.
pub const OLD_VARIABLES: [(&str, &str); 13] = [
    ("PORT", "CICADA_LISTEN"),
    ("NODE_ID", "CICADA_NODE_ID"),
    ("HOSTED_TYPES", "CICADA_TYPES"),
    ("DATABASE_URL", "CICADA_STORE"),
    ("DATABASE_SCHEMA", "CICADA_STORE_SCHEMA"),
    ("DATABASE_POOL_SIZE", "CICADA_STORE_POOL_SIZE"),
    ("SQLITE_PATH", "CICADA_STORE"),
    ("LEASE_TTL", "CICADA_LEASE_TTL"),
    ("HEARTBEAT_INTERVAL", "CICADA_HEARTBEAT_INTERVAL"),
    ("POLL_INTERVAL", "CICADA_POLL_INTERVAL"),
    ("SHUTDOWN_GRACE_PERIOD", "CICADA_SHUTDOWN_GRACE_PERIOD"),
    ("MAX_TURN", "CICADA_MAX_TURN"),
    ("CONCURRENCY", "CICADA_CONCURRENCY"),
];

/// Refuses a variable of [`OLD_VARIABLES`] that is set: a deployment that still sets `DATABASE_URL` and
/// `HOSTED_TYPES=none` would otherwise start without a word, on the SQLite file of the image, hosting every type. The
/// error names the variable that took its place. For this release only.
pub fn refuse_old_variables(env: &Env) -> Result<(), ConfigError> {
    let set: Vec<String> = OLD_VARIABLES
        .iter()
        .filter(|(old, _)| value(env, old).is_some())
        .map(|(old, new)| format!("{old} (use {new})"))
        .collect();
    if set.is_empty() {
        return Ok(());
    }
    Err(ConfigError(format!(
        "the sample service no longer reads {}; it reads the variables of cicada-app since 0.13.0",
        set.join(", ")
    )))
}

/// The variables of the sample node besides those of `cicada-app`.
///
/// | Variable | Meaning | Default |
/// | --- | --- | --- |
/// | `API_TOKEN` | when set, the HTTP API requires `Authorization: Bearer <token>` (`App::host_auth`) | — |
/// | `SAMPLE_TOKENS` | when set, the scoped tokens of `serve`: lines `<scopes> sha256:<hex> [name]` (`App::tokens`, ADR 0087) | — |
/// | `OTEL_EXPORTER_OTLP_ENDPOINT` | when set, a node exports traces and metrics there over OTLP/HTTP (`ActorTelemetry`); see [`crate::telemetry`] | — |
///
/// `serve` needs one of `API_TOKEN` and `SAMPLE_TOKENS`, or the operator's `CICADA_NO_AUTH=true` (ADR 0090); both
/// together are an error, as two bearer checks on one header cannot both pass. `Debug` leaves out the API token.
#[derive(Clone, Default, PartialEq)]
pub struct SampleConfig {
    /// When set, the HTTP API requires `Authorization: Bearer <token>`.
    pub api_token: Option<String>,
    /// When set, the lines of the scoped tokens that `serve` checks.
    pub tokens: Option<String>,
    /// Whether a node exports traces and metrics over OTLP.
    pub telemetry: bool,
}

impl SampleConfig {
    /// Reads the configuration from `env`. Blank values count as unset; `API_TOKEN` with `SAMPLE_TOKENS` is an error.
    pub fn from_vars(env: &Env) -> Result<Self, ConfigError> {
        let config = Self {
            api_token: value(env, "API_TOKEN").map(str::to_owned),
            tokens: value(env, "SAMPLE_TOKENS").map(str::to_owned),
            telemetry: value(env, "OTEL_EXPORTER_OTLP_ENDPOINT").is_some(),
        };
        if config.api_token.is_some() && config.tokens.is_some() {
            return Err(ConfigError(
                "API_TOKEN and SAMPLE_TOKENS are both set: set API_TOKEN for one bearer token, or SAMPLE_TOKENS for \
                 scoped tokens"
                    .to_owned(),
            ));
        }
        Ok(config)
    }
}

impl fmt::Debug for SampleConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SampleConfig")
            .field("auth", &self.api_token.is_some())
            .field("tokens", &self.tokens.is_some())
            .field("telemetry", &self.telemetry)
            .finish()
    }
}

/// `CICADA_NODE_ID`, which `cicada-app` reads too, else a random one. A value that is no node id gives a random one
/// here and an error of `cicada-app` that names the variable. Kept for callers; the sample itself no longer uses it:
/// `App` picks the node id (`--node-id`, else `CICADA_NODE_ID`), and the sample's actors record the claim owner of
/// each turn.
pub fn node_id(env: &Env) -> NodeId {
    value(env, "CICADA_NODE_ID").and_then(|v| NodeId::new(v).ok()).unwrap_or_else(NodeId::random)
}

/// The value of variable `name`, trimmed; `None` when it is unset or blank.
fn value<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    env.get(name).map(|v| v.trim()).filter(|v| !v.is_empty())
}
