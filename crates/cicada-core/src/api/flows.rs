//! The bodies of the flow routes: `/flows/{type}/{key}` (ADR 0122), with which a caller starts, reads, signals, cancels
//! and retries a flow run without knowing the state of a flow, and `/flows`, `/flows/stats` and `/flows/types` (ADR
//! 0128), the runs of every flow, their counts and the flows themselves, and `/flows/bulk-cancel` and
//! `/flows/bulk-retry` (ADR 0136), which act on many runs in one call. `cicada-actors` serves them behind its feature
//! `http`; they are here because `cicada-client` and `cicada-app` speak them and do not depend on that crate.
//!
//! Request bodies decode strictly, as those of the other routes. In a response only [`FlowRunView::output`],
//! [`FlowRunView::not_retryable`], [`FlowRunView::input`], [`FlowRunView::steps`] and [`FlowStepView::result`] can be
//! absent; every other absent value is `null`.

use std::collections::BTreeMap;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::null_as_empty;
use crate::address::ActorAddress;
use crate::store::MessageId;
use crate::time::{Timestamp, serde_instant};

/// The longest `wait` of `GET /flows/{type}/{key}`; a longer one is a `400`. A caller that waits longer asks again.
pub const MAX_FLOW_RUN_WAIT: Duration = Duration::from_secs(60);

/// The problem type of a `409` of the flow routes: the run's status does not allow the call. It is a signal to a run
/// that has ended, or a retry of a run that is neither failed nor stuck, or that cannot be retried; the detail says
/// which.
pub const FLOW_RUN_CONFLICT: &str = "urn:cicada:problem:flow-run-conflict";

/// Body of `PUT /flows/{type}/{key}`; an empty body is an input of `null`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartFlowRunRequest {
    /// The input of the run, which must match the flow's registered contract; absent: `null`, the input of a flow that
    /// takes none. A run that exists keeps the input it was started with.
    #[serde(default)]
    pub input: Value,
    /// Labels of the new run, name to value, to find it by in `GET /flows`: at most 16, a name matching
    /// `[a-z][a-z0-9._-]*` of at most 100 characters, a value of 1 to 100 characters without a control character; `400`
    /// otherwise. Absent, null or `{}` for none. A run that exists keeps its own.
    #[schemars(with = "Option<BTreeMap<String, String>>")]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "null_as_empty")]
    pub labels: BTreeMap<String, String>,
}

/// Response of `PUT /flows/{type}/{key}`: `201` when [`Self::created`], `200` when the run existed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartFlowRunResponse {
    /// The run's canonical address.
    pub run: ActorAddress,
    /// True when this request created the run; false: it existed, and this input is not used.
    pub created: bool,
}

/// A flow run, as `GET /flows/{type}/{key}` and each item of `GET /flows` have it.
///
/// A server before 0.42.0 does not send `paused`, `nextTurnAt`, `turnRunning`, `failures`, `lastError` and `stuck`: they
/// read as false, 0 and null then, which says nothing about the run.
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
    /// The id of the wait the run is in, or the name of the signal it waits for; null otherwise, a sleep included,
    /// which `nextTurnAt` shows.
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
    /// True while the run's mailbox is paused: it does nothing until `POST /actors/{type}/{key}/mailbox/resume`.
    #[serde(default)]
    pub paused: bool,
    /// When the message that runs the next turn is due: the end of a sleep, the deadline of a wait, or the next attempt
    /// of a step. A time in the past while `turnRunning` is false: the turn waits for a node or a worker. Null when
    /// there is no such message: while the run waits for a reply or a signal without a deadline, when it is stuck, and
    /// once it has ended.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub next_turn_at: Option<Timestamp>,
    /// Whether a turn of the run is running now.
    #[serde(default)]
    pub turn_running: bool,
    /// How often the step the run is at has failed and is tried again; 0 when it has not, and once the step is over.
    #[serde(default)]
    pub failures: u32,
    /// The error of the last of those `failures`. Null when there are none, and for a step with a retry policy of its
    /// own, whose errors are only in the log of the node.
    #[serde(default)]
    pub last_error: Option<String>,
    /// Why this run, which has not ended, will not go on by itself; null on every other run.
    /// `POST /flows/{type}/{key}/retry` moves it on.
    #[serde(default)]
    pub stuck: Option<FlowRunStuckView>,
    /// The input the run was started with, `null` included; absent unless `include` names `input`.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub input: Option<Value>,
    /// The run's steps in the order it reached them, those of its cleanup last; absent unless `include` names `steps`
    /// or `results`. The step that runs or is tried now is not among them, as its id is known only once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<FlowStepView>>,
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
            paused: false,
            next_turn_at: None,
            turn_running: false,
            failures: 0,
            last_error: None,
            stuck: None,
            input: None,
            steps: None,
        }
    }
}

/// What `include` of `GET /flows/{type}/{key}` adds to a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FlowRunInclude {
    /// Its input: [`FlowRunView::input`].
    Input,
    /// Its steps as a timeline: [`FlowRunView::steps`].
    Steps,
    /// Those steps with what each gave: [`FlowStepView::result`].
    Results,
}

impl FlowRunInclude {
    /// Every part.
    pub const ALL: [Self; 3] = [Self::Input, Self::Steps, Self::Results];

    /// The part as the wire names it, such as `steps`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Steps => "steps",
            Self::Results => "results",
        }
    }
}

/// Why a run will not go on by itself: the message that was to run its next turn is gone. When a retry failed too, this
/// tells the newest failure. A run in a wait with a deadline can be stuck too: a reply or a signal still moves it, its
/// deadline does not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FlowRunStuckView {
    /// What became of that message.
    pub reason: FlowRunStuckReason,
    /// The error of the turn that failed; null for every other reason.
    pub error: Option<String>,
    /// When that message ended (store time); null when it is unknown and for a run that was not started.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub since: Option<Timestamp>,
    /// The id of that message, for `GET /messages/{id}`; null for a run that was not started.
    pub message: Option<MessageId>,
}

impl FlowRunStuckView {
    /// A run stuck for `reason`, with none of the rest.
    pub fn new(reason: FlowRunStuckReason) -> Self {
        Self { reason, error: None, since: None, message: None }
    }
}

/// What became of the message that was to run the next turn of a stuck run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FlowRunStuckReason {
    /// Its turn failed for good without ending the run, such as on a panic, a time-out, code that no longer fits the
    /// saved steps, or too many lost claims.
    Failed,
    /// It, or its turn, was cancelled by an operator.
    Cancelled,
    /// It was removed with a purge of the run's mailbox.
    Purged,
    /// It is gone and no outcome tells why, mostly as it is no longer kept.
    Unknown,
    /// No turn began the run, and no outcome of its first message is kept: mostly its start ended before it was sent.
    NotStarted,
}

impl FlowRunStuckReason {
    /// The reason as the wire names it, such as `notStarted`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Purged => "purged",
            Self::Unknown => "unknown",
            Self::NotStarted => "notStarted",
        }
    }
}

/// One step of a run: a call, a sleep, a message or a wait. A step is listed once it is saved, which for a call is when
/// it ended. The step that runs now is not in the list, and no step tells its number of attempts or its duration;
/// `failures` of the run counts those of the step it is at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FlowStepView {
    /// The id the flow's code gives it. Unique within its phase, but for signals, whose id is the signal's name.
    pub id: String,
    /// Which code reached it.
    pub phase: FlowStepPhase,
    /// What it is.
    pub kind: FlowStepKind,
    /// How it stands.
    pub status: FlowStepStatus,
    /// Store time of the turn that saved it, or that ended a wait: about when a call ended, a message was sent, a sleep
    /// or an open wait began, and a closed wait closed. Null on a step saved before 0.32.0.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub at: Option<Timestamp>,
    /// When a sleep ends, or the deadline of a wait; null for none.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub until: Option<Timestamp>,
    /// Why a call failed for good, or the run that a request asked; on a wait for a signal, why the last signal of that
    /// name was refused, as its value did not fit. Null otherwise. At most 1000 characters.
    pub error: Option<String>,
    /// Where a message or a request went, such as a run that this one started; null otherwise.
    pub to: Option<ActorAddress>,
    /// The id of that message, for `GET /messages/{id}`; null otherwise.
    pub message: Option<MessageId>,
    /// The ids of the requests a wait is for, each a step of this list; empty for every other kind.
    pub waits_for: Vec<String>,
    /// What a call returned, the answer to a request, or the value of a signal, `null` included. Absent when there is
    /// none, and unless `include` names `results`.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub result: Option<Value>,
}

impl FlowStepView {
    /// The step `id` of `phase`, with none of the rest.
    pub fn new(id: String, phase: FlowStepPhase, kind: FlowStepKind, status: FlowStepStatus) -> Self {
        Self {
            id,
            phase,
            kind,
            status,
            at: None,
            until: None,
            error: None,
            to: None,
            message: None,
            waits_for: Vec::new(),
            result: None,
        }
    }
}

/// Which code of a flow reached a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FlowStepPhase {
    /// The flow itself.
    Main,
    /// The cleanup after a cancel or a failure.
    Cleanup,
}

impl FlowStepPhase {
    /// The phase as the wire names it, such as `cleanup`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Cleanup => "cleanup",
        }
    }
}

/// What a step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FlowStepKind {
    /// A call of the flow's code.
    Step,
    /// A sleep.
    Sleep,
    /// A message to an actor.
    Send,
    /// A message to an actor or a run that answers it.
    Request,
    /// A wait for the answers of requests.
    Wait,
    /// A wait for a signal from outside.
    Signal,
}

impl FlowStepKind {
    /// The kind as the wire names it, such as `sleep`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::Sleep => "sleep",
            Self::Send => "send",
            Self::Request => "request",
            Self::Wait => "wait",
            Self::Signal => "signal",
        }
    }
}

/// How a step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FlowStepStatus {
    /// It is over; a message was sent, a request was answered.
    Done,
    /// It failed: a call for good, a request with the failure of the run it asked.
    Failed,
    /// A sleep or a wait that is not over, or a request without an answer.
    Open,
    /// The deadline of the wait passed.
    TimedOut,
}

impl FlowStepStatus {
    /// The status as the wire names it, such as `timedOut`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Open => "open",
            Self::TimedOut => "timedOut",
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

/// Body of `POST /flows/bulk-cancel`: either `runs` or a filter of at least one of the other fields but `stuck`. Both,
/// neither and `stuck` alone are `400`. `GET /flows?status=running` with the same filter shows the runs first. A field
/// that is `null` is no filter, as if it were left out, and so are `labels` without a label.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BulkCancelFlowRunsRequest {
    /// The addresses of the runs to act on, `type/key`, at most 1000. Not together with a filter.
    #[schemars(length(max = 1000))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs: Option<Vec<ActorAddress>>,
    /// Only runs whose address starts with this; `""` is every run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Only runs with all of these labels, name to value; at most 16.
    #[schemars(with = "Option<BTreeMap<String, String>>")]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "null_as_empty")]
    pub labels: BTreeMap<String, String>,
    /// True: only stuck runs; absent, null or false: every run that is `running`. Alone it is no filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stuck: Option<bool>,
}

impl BulkCancelFlowRunsRequest {
    /// A request for these runs.
    pub fn runs(runs: impl IntoIterator<Item = ActorAddress>) -> Self {
        Self { runs: Some(runs.into_iter().collect()), ..Self::default() }
    }

    /// A request for the runs whose address starts with `prefix`; empty for all. Set the other fields to narrow it.
    pub fn prefix(prefix: impl Into<String>) -> Self {
        Self { prefix: Some(prefix.into()), ..Self::default() }
    }
}

/// Body of `POST /flows/bulk-retry`: either `runs`, failed and stuck ones alike, or a filter of at least one of the
/// other fields but `stuck`. Both, neither and `stuck` alone are `400`. `GET /flows?status=failed`, or `?stuck=true`,
/// with the same filter shows the runs first. A field that is `null` is no filter, as if it were left out, and so are
/// `labels` without a label.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BulkRetryFlowRunsRequest {
    /// The addresses of the runs to act on, `type/key`, at most 1000. Not together with a filter.
    #[schemars(length(max = 1000))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs: Option<Vec<ActorAddress>>,
    /// Only runs whose address starts with this; `""` is every run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Only runs with all of these labels, name to value; at most 16.
    #[schemars(with = "Option<BTreeMap<String, String>>")]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "null_as_empty")]
    pub labels: BTreeMap<String, String>,
    /// Only runs that failed at or after this instant, such as the start of an incident. Not together with `stuck`, as
    /// a stuck run has not ended.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, skip_serializing_if = "Option::is_none", with = "serde_instant::option")]
    pub ended_since: Option<Timestamp>,
    /// Only runs that failed before this instant, such as the time of the listing you looked at. It leaves out a run
    /// that failed again, or whose retry failed, at or after it, so that repeating the call comes to an end. Not
    /// together with `stuck`.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, skip_serializing_if = "Option::is_none", with = "serde_instant::option")]
    pub ended_until: Option<Timestamp>,
    /// True: the stuck runs that match; absent, null or false: the failed ones. Alone it is no filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stuck: Option<bool>,
}

impl BulkRetryFlowRunsRequest {
    /// A request for these runs.
    pub fn runs(runs: impl IntoIterator<Item = ActorAddress>) -> Self {
        Self { runs: Some(runs.into_iter().collect()), ..Self::default() }
    }

    /// A request for the failed runs whose address starts with `prefix`; empty for all. Set the other fields to narrow
    /// it, or `stuck` for the stuck runs.
    pub fn prefix(prefix: impl Into<String>) -> Self {
        Self { prefix: Some(prefix.into()), ..Self::default() }
    }
}

/// Response of `POST /flows/bulk-cancel` and `POST /flows/bulk-retry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BulkFlowRunsResponse {
    /// How many runs were asked; ones that the call skipped are not counted.
    pub affected: u64,
    /// True when one more run could be asked: the call has asked 1000, or has asked one and worked for 5 seconds. Call
    /// again.
    pub more: bool,
    /// False while the node still builds the list that a filter reads, so that runs may be missing: call again once it
    /// is complete. Always true for `runs`, which needs no list.
    pub complete: bool,
}

/// Response of `POST /flows/{type}/{key}/retry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RetryFlowRunResponse {
    /// The id of the message that retries the run, or moves it on.
    pub id: MessageId,
    /// When it is delivered.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(with = "serde_instant::option")]
    pub deliver_at: Option<Timestamp>,
    /// The number of retries that the run has once it has handled this one: the `retries` of a `GET` that waits for the
    /// new end, and not for the failure that is there now. A stuck run that is moved on keeps its number.
    pub retries: u32,
}
