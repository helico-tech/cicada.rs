//! The bodies of the flow routes, `/flows/{type}/{key}` (ADR 0122), with which a caller starts, reads, signals, cancels
//! and retries a flow run without knowing the state of a flow. `cicada-actors` serves them behind its feature `http`;
//! they are here because `cicada-client` and `cicada-app` speak them and do not depend on that crate.
//!
//! Request bodies decode strictly, as those of the other routes. In a response only [`FlowRunView::output`] and
//! [`FlowRunView::not_retryable`] can be absent; every other absent value is `null`.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::address::ActorAddress;
use crate::store::MessageId;
use crate::time::{Timestamp, serde_instant};

/// The longest `wait` of `GET /flows/{type}/{key}`; a longer one is a `400`. A caller that waits longer asks again.
pub const MAX_FLOW_RUN_WAIT: Duration = Duration::from_secs(60);

/// The problem type of a `409` of the flow routes: the run's status does not allow the call. It is a signal to a run
/// that has ended, or a retry of a run that has not failed or that cannot be retried; the detail says which.
pub const FLOW_RUN_CONFLICT: &str = "urn:cicada:problem:flow-run-conflict";

/// Body of `PUT /flows/{type}/{key}`; an empty body is an input of `null`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartFlowRunRequest {
    /// The input of the run, which must match the flow's registered contract; absent: `null`, the input of a flow that
    /// takes none. A run that exists keeps the input it was started with.
    #[serde(default)]
    pub input: Value,
}

/// Response of `PUT /flows/{type}/{key}`: `201` when [`Self::created`], `200` when the run existed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartFlowRunResponse {
    /// The run's canonical address.
    pub run: ActorAddress,
    /// True when this request created the run; false: it existed, and this input is not used.
    pub created: bool,
}

/// Response of `GET /flows/{type}/{key}`: a run without its input and its journal, which `GET /actors/{type}/{key}`
/// has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FlowRunView {
    /// The run's canonical address.
    pub run: ActorAddress,
    /// The run's status.
    pub status: FlowRunStatus,
    /// What the flow returned, `null` included; absent on a run that is not done.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub output: Option<Value>,
    /// Why the run failed, or why the main code of a cancelling run failed, at most 1000 characters; null on every
    /// other run.
    pub failure: Option<String>,
    /// The id of the wait the run is in, or the name of the signal it waits for; null otherwise, a sleep included.
    pub waiting: Option<String>,
    /// Store time of the run's creation.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub started_at: Timestamp,
    /// When the run ended; null while it runs or cleans up, and for a run that ended before 0.37.0.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub ended_at: Option<Timestamp>,
    /// How often the run was retried after a failure.
    pub retries: u32,
    /// Why this failed run cannot be retried; absent on every other run and on one that can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_retryable: Option<String>,
}

impl FlowRunView {
    /// The view of the run at `run`, created at `started_at`, with `status`, and none of the rest.
    pub fn new(run: ActorAddress, status: FlowRunStatus, started_at: Timestamp) -> Self {
        Self {
            run,
            status,
            output: None,
            failure: None,
            waiting: None,
            started_at,
            ended_at: None,
            retries: 0,
            not_retryable: None,
        }
    }
}

/// A field that is there, `null` included: serde would read `null` as absent.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// The status of a flow run, as [`FlowRunView`] and a row of the projection `cicada.flow-runs` have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FlowRunStatus {
    /// Its main code runs.
    Running,
    /// Its cleanup runs, after a `Cancel` or a failure of its main code.
    Cancelling,
    /// It returned its output.
    Done,
    /// It was cancelled and its cleanup succeeded.
    Cancelled,
    /// It failed for good; its `failure` says why.
    Failed,
}

impl FlowRunStatus {
    /// Whether the run has ended: done, cancelled or failed.
    pub fn is_ended(self) -> bool {
        matches!(self, Self::Done | Self::Cancelled | Self::Failed)
    }

    /// The status as the wire names it, such as `running`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Cancelling => "cancelling",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}

/// Body of `POST /flows/{type}/{key}/signals`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SignalFlowRunRequest {
    /// The name that a wait of the flow asks for: 1 through 100 characters of `A-Za-z0-9._~-:`.
    #[schemars(length(min = 1, max = 100), regex(pattern = r"^[A-Za-z0-9._~:-]+$"))]
    pub name: String,
    /// The signal's value, `null` included; required.
    pub value: Value,
    /// The id of the signal's message. A signal repeated with its id counts once, so a caller that got no answer can
    /// send it again; absent or null: a new one.
    #[schemars(length(max = 200))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<MessageId>,
}

/// Response of `POST /flows/{type}/{key}/retry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RetryFlowRunResponse {
    /// The id of the message that retries the run.
    pub id: MessageId,
    /// When it is delivered.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub deliver_at: Option<Timestamp>,
    /// The number of retries that the run has once it has handled this one: the `retries` of a `GET` that waits for the
    /// new end, and not for the failure that is there now.
    pub retries: u32,
}
