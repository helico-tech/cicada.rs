//! A ready-made list of flow runs: the projection [`FlowRuns`] (ADR 0102, ADR 0128), one row per run of every flow, so
//! a run that failed for good is in a list without code of the host's.

use std::collections::BTreeMap;

pub use cicada::api::flows::FlowRunStatus;
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::projection::{Projection, Rows, SourceActor};
use cicada::store::MessageId;
use cicada::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::flow::{FlowState, FlowStatus, is_flow};

/// The longest failure a row holds, in characters: a run's own limit.
const MAX_FAILURE: usize = 1_000;

/// The projection `cicada.flow-runs`: one [`FlowRunRow`] per run of every flow. It finds the flows itself, by their
/// registered contracts, so a flow of a worker in another language is in the list too, and one that is registered later
/// comes in with its first run. The rows are keyed `run` and ordered by the run's creation time in milliseconds, so a
/// descending read is newest first. A read filters on `type`, `status` and `phase`. `GET /flows` of `flow_routes` reads
/// this list. Declare it with `App::project` or
/// [`ActorSystemBuilder::project`](cicada::runtime::ActorSystemBuilder::project); nothing declares it on its own.
///
/// ```
/// use cicada::prelude::*;
/// use cicada_actors::{Flow, FlowActor, FlowRuns, Step};
///
/// struct Review;
///
/// impl Flow for Review {
///     const TYPE: &'static str = "review";
///     type Input = String;
///     type Output = ();
///
///     async fn run(&self, step: &mut Step, _pr: String) -> HandlerResult {
///         step.run("check", |_key| async { Ok::<_, HandlerError>(()) }).await
///     }
/// }
///
/// # fn node(store: cicada::Store) -> cicada::ActorSystem {
/// cicada::ActorSystem::builder(store).host(FlowActor::new(Review)).project(FlowRuns).build()
/// # }
/// ```
///
/// A type is a flow when its contract takes the message `Continue` and its state has an `input` and a `journal`. A run
/// whose state is not a flow run's, such as that of another actor which only looks like a flow, has no row and leaves a
/// warning in the log, so one such run does not hold up the list.
///
/// **Versions.** [`Projection::VERSION`] is Cicada's, raised when the row changes; a host cannot raise it to rebuild
/// the list. To build it again, deploy once without `FlowRuns`, run `cicada delete projection cicada.flow-runs`, and
/// declare it again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FlowRuns;

impl Projection for FlowRuns {
    const NAME: &'static str = "cicada.flow-runs";
    // Raise it with `FLOW_VERSION` too: a node that cannot decode a newer run gives it no row, and nodes of one version
    // write over each other's rows.
    const VERSION: u32 = 2;
    const FILTERS: &'static [&'static str] = &["type", "status", "phase"];
    type Row = FlowRunRow;

    fn sources(&self) -> &[&str] {
        &[]
    }

    fn takes(&self, contract: &Contract) -> bool {
        is_flow(contract)
    }

    async fn rows(&self, run: &SourceActor) -> Result<Rows<FlowRunRow>, HandlerError> {
        let state = match FlowState::<Value, Value>::deserialize(&run.state) {
            Ok(state) => state,
            Err(e) => {
                tracing::warn!("{} is not in the list of flow runs: its state is no flow run's: {e}", run.address);
                return Ok(Rows::new());
            }
        };
        let status = FlowRunStatus::from(state.status);
        let row = FlowRunRow {
            flow_type: run.address.type_name().to_string(),
            status,
            phase: Some(if status.is_ended() { FlowRunPhase::Ended } else { FlowRunPhase::Active }),
            waiting: state.open_wait().map(|wait| wait.id().to_owned()),
            not_retryable: state.not_retryable(&run.address),
            armed: state.armed,
            retries: state.retries,
            tries: state.tries,
            failure: state.failure.map(|failure| failure.chars().take(MAX_FAILURE).collect()),
            started_at: run.created_at,
            ended_at: state.ended_at,
            parent: run.parent.clone(),
            labels: run.labels.clone(),
        };
        Ok(Rows::new().row("run", run.created_at.timestamp_millis(), row))
    }
}

/// A row of [`FlowRuns`]: one run. On the wire, `{"type":"review","status":"failed","phase":"ended",
/// "failure":"the check failed","startedAt":"2026-12-12T10:00:00Z","endedAt":"2026-12-12T10:05:00Z","waiting":null,
/// "parent":null,"labels":{},"armed":null,"retries":0,"tries":0,"notRetryable":null}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FlowRunRow {
    /// The flow's type name, [`Flow::TYPE`].
    #[serde(rename = "type")]
    pub flow_type: String,
    /// The run's status.
    pub status: FlowRunStatus,
    /// Why the run failed, or why the main code of a cancelling run failed: [`FlowState::failure`], at most 1000
    /// characters; null on every other run.
    #[schemars(length(max = 1000))]
    pub failure: Option<String>,
    /// Store time of the run's creation.
    pub started_at: Timestamp,
    /// When the run ended, [`FlowState::ended_at`]: null while it runs or cleans up, and for a run that ended before
    /// 0.37.0.
    pub ended_at: Option<Timestamp>,
    /// The id of the wait the run is parked in or waits out, or the name of the signal it waits for,
    /// [`FlowState::open_wait`]; null otherwise, a sleep included.
    pub waiting: Option<String>,
    /// The actor whose turn created the run as a child; null for an independent run.
    pub parent: Option<ActorAddress>,
    /// The run's labels.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Whether the run has ended, from its status, as a field to filter on. `None` only in a row of version 1, which a
    /// read of the projection serves until version 2 is built.
    #[serde(default)]
    pub phase: Option<FlowRunPhase>,
    /// The id of the message that runs the next turn, [`FlowState::armed`]; null when there is none.
    #[serde(default)]
    pub armed: Option<MessageId>,
    /// How often the run was retried after a failure, [`FlowState::retries`].
    #[serde(default)]
    pub retries: u32,
    /// How often the step the run is at was tried in turns that committed, [`FlowState::tries`].
    #[serde(default)]
    pub tries: u32,
    /// Why this failed run cannot be retried; null on every other run and on one that can.
    #[serde(default)]
    pub not_retryable: Option<String>,
}

/// Whether a run of a [`FlowRunRow`] has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FlowRunPhase {
    /// It runs or cleans up.
    Active,
    /// It is done, cancelled or failed.
    Ended,
}

impl From<FlowStatus> for FlowRunStatus {
    fn from(status: FlowStatus) -> Self {
        match status {
            FlowStatus::Running => Self::Running,
            FlowStatus::Cancelling => Self::Cancelling,
            FlowStatus::Done => Self::Done,
            FlowStatus::Cancelled => Self::Cancelled,
            FlowStatus::Failed => Self::Failed,
        }
    }
}
