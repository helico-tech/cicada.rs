//! A ready-made list of flow runs: the projection [`FlowRuns`] (ADR 0102), one row per run of the flow types a host
//! names, so a run that failed for good is in a list without code of the host's.

use std::collections::BTreeMap;

use cicada::prelude::*;
use cicada::projection::{Projection, Rows, SourceActor};
use cicada::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::flow::{Flow, FlowState, FlowStatus};

/// The longest failure a row holds, in characters: a run's own limit.
const MAX_FAILURE: usize = 1_000;

/// The source a [`FlowRuns`] without a flow names: no type name, so the node refuses to start, and the refusal says
/// what is missing.
const NO_FLOW: &str = "(none: add a flow with FlowRuns::flow)";

/// The projection `cicada.flow-runs`: one [`FlowRunRow`] per run of the flow types added with [`FlowRuns::flow`], keyed
/// `run` and ordered by the run's creation time in milliseconds, so a descending read is newest first. A read filters
/// on `type` and `status`. Declare it with `App::project` or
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
///         step.run("check", |_key| async { Ok(()) }).await
///     }
/// }
///
/// # fn node(store: cicada::Store) -> cicada::ActorSystem {
/// cicada::ActorSystem::builder(store).host(FlowActor::new(Review)).project(FlowRuns::new().flow::<Review>()).build()
/// # }
/// ```
///
/// A node declares it once: a second is refused at start as a name declared twice, and so is one without a flow, as a
/// projection without a source. A flow added twice counts once. Each run's state is read as JSON, so the list needs
/// no input or output type, and a state that is not a flow run's is that run's error, kept from the list and tried
/// again later.
///
/// **Versions.** [`Projection::VERSION`] is Cicada's, raised when the row changes; a host cannot raise it to rebuild
/// the list. A flow type added later fills in its runs while reads still say `complete: true`, as the version is the
/// same. A type no longer added keeps the rows of its runs, as the runner reads only the types named: to drop them,
/// deploy once without `FlowRuns`, run `cicada delete projection cicada.flow-runs`, and declare it again.
#[derive(Debug, Clone, Default)]
pub struct FlowRuns {
    sources: Vec<&'static str>,
}

impl FlowRuns {
    /// The list of no flow: add each with [`Self::flow`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the runs of the flow `F`, under its [`Flow::TYPE`]; a flow added twice counts once.
    pub fn flow<F: Flow>(mut self) -> Self {
        if !self.sources.contains(&F::TYPE) {
            self.sources.push(F::TYPE);
        }
        self
    }
}

impl Projection for FlowRuns {
    const NAME: &'static str = "cicada.flow-runs";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &["type", "status"];
    type Row = FlowRunRow;

    fn sources(&self) -> &[&str] {
        if self.sources.is_empty() { &[NO_FLOW] } else { &self.sources }
    }

    async fn rows(&self, run: &SourceActor) -> Result<Rows<FlowRunRow>, HandlerError> {
        let state: FlowState<Value, Value> = serde_json::from_value(run.state.clone())
            .map_err(|e| HandlerError::msg(format!("{} is no flow run's state: {e}", run.address)))?;
        let row = FlowRunRow {
            flow_type: run.address.type_name().to_string(),
            status: state.status.into(),
            waiting: state.open_wait().map(|wait| wait.id().to_owned()),
            failure: state.failure.map(|failure| failure.chars().take(MAX_FAILURE).collect()),
            started_at: run.created_at,
            ended_at: state.ended_at,
            parent: run.parent.clone(),
            labels: run.labels.clone(),
        };
        Ok(Rows::new().row("run", run.created_at.timestamp_millis(), row))
    }
}

/// A row of [`FlowRuns`]: one run. On the wire, `{"type":"review","status":"failed","failure":"the check failed",
/// "startedAt":"2026-12-12T10:00:00Z","endedAt":"2026-12-12T10:05:00Z","waiting":null,"parent":null,"labels":{}}`.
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
    /// The id of the wait the run is parked in or waits out, [`FlowState::open_wait`]; null otherwise, a sleep
    /// included.
    pub waiting: Option<String>,
    /// The actor whose turn created the run as a child; null for an independent run.
    pub parent: Option<ActorAddress>,
    /// The run's labels.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

/// The status of a run in a [`FlowRunRow`], as [`FlowStatus`] names it.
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
