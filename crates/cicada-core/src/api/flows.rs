//! The bodies of the flow routes: `/flows/{type}/{key}` (ADR 0122), with which a caller starts, reads, signals, cancels
//! and retries a flow run without knowing the state of a flow, and `/flows`, `/flows/stats` and `/flows/types` (ADR
//! 0128), the runs of every flow, their counts and the flows themselves. `cicada-actors` serves them behind its feature
//! `http`; they are here because `cicada-client` and `cicada-app` speak them and do not depend on that crate.
//!
//! Request bodies decode strictly, as those of the other routes. In a response only [`FlowRunView::output`] and
//! [`FlowRunView::not_retryable`] can be absent; every other absent value is `null`.

use std::collections::BTreeMap;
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

/// A flow run, as `GET /flows/{type}/{key}` and each item of `GET /flows` have it: without its input and its journal,
/// which `GET /actors/{type}/{key}` has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FlowRunView {
    /// The run's canonical address.
    pub run: ActorAddress,
    /// The flow type. A view from a server before 0.42.0, which does not write it, reads as empty.
    #[serde(rename = "type", default)]
    pub flow_type: String,
    /// The run's key, decoded. A view from a server before 0.42.0 reads as empty.
    #[serde(default)]
    pub key: String,
    /// The run's status.
    pub status: FlowRunStatus,
    /// What the flow returned, `null` included; absent on a run that is not done, and in a list.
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
    /// The run's labels, name to value, fixed since its start; `{}` for none.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// The actor whose turn created the run as a child; null for an independent run.
    #[serde(default)]
    pub parent: Option<ActorAddress>,
}

impl FlowRunView {
    /// The view of the run at `run`, created at `started_at`, with `status`, and none of the rest.
    pub fn new(run: ActorAddress, status: FlowRunStatus, started_at: Timestamp) -> Self {
        Self {
            flow_type: run.type_name().to_string(),
            key: run.name(),
            run,
            status,
            output: None,
            failure: None,
            waiting: None,
            started_at,
            ended_at: None,
            retries: 0,
            not_retryable: None,
            labels: BTreeMap::new(),
            parent: None,
        }
    }
}

/// One page of `GET /flows`.
///
/// Paging: pass [`Self::next`] back as the `cursor` query parameter, with the same filters and order. After an upgrade
/// that rebuilt the list a cursor can be `409 projection-version-changed`: read again from the first page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "FlowRunViewPage")]
pub struct FlowRunPage {
    /// The runs, by their start; without `output`.
    pub items: Vec<FlowRunView>,
    /// Opaque cursor of the next page, or null when this is the last one.
    pub next: Option<String>,
    /// False while the list is still being built for the first time, or again after an upgrade, so runs can be missing.
    pub complete: bool,
}

/// Response of `GET /flows/stats`. The counts stand on the same list as `GET /flows`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FlowStatsView {
    /// The counts of all matching runs.
    pub total: FlowStatusCounts,
    /// The counts per flow type, by name; a type without a matching run is left out.
    pub types: Vec<FlowTypeStatsView>,
    /// False while the list is still being built for the first time, or again after an upgrade, so the counts are too
    /// low.
    pub complete: bool,
}

/// The runs of one flow type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FlowTypeStatsView {
    /// The flow type.
    #[serde(rename = "type")]
    pub flow_type: String,
    /// Its runs by status.
    pub counts: FlowStatusCounts,
}

/// Flow runs by status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FlowStatusCounts {
    /// Runs that have not ended and are not cancelling.
    pub running: u64,
    /// Runs that are cleaning up after a cancel or a failure of their main code.
    pub cancelling: u64,
    /// Runs that ended well.
    pub done: u64,
    /// Runs that were cancelled.
    pub cancelled: u64,
    /// Runs that ended with a failure.
    pub failed: u64,
}

impl FlowStatusCounts {
    /// Adds `count` runs of `status`.
    pub fn add(&mut self, status: FlowRunStatus, count: u64) {
        *match status {
            FlowRunStatus::Running => &mut self.running,
            FlowRunStatus::Cancelling => &mut self.cancelling,
            FlowRunStatus::Done => &mut self.done,
            FlowRunStatus::Cancelled => &mut self.cancelled,
            FlowRunStatus::Failed => &mut self.failed,
        } += count;
    }
}

/// Response of `GET /flows/types`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FlowTypeListView {
    /// Every registered type that is a flow, by name.
    pub items: Vec<FlowTypeView>,
}

/// A registered type that is a flow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FlowTypeView {
    /// The flow's type name, e.g. `flows.onboarding`; `GET /types/{name}` has its whole contract.
    #[serde(rename = "type")]
    pub flow_type: String,
    /// The JSON Schema (draft 2020-12) of the input of a run, a standalone document.
    pub input: Value,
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
    /// Every status.
    pub const ALL: [Self; 5] = [Self::Running, Self::Cancelling, Self::Done, Self::Cancelled, Self::Failed];

    /// The status that the wire names `name`, such as `running`.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.name() == name)
    }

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
