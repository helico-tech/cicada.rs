//! A ready-made list of flow runs: the projection [`FlowRuns`] (ADR 0102), one row per run of the flow types a host
//! names, so a run that failed for good is in a list without code of the host's.

use std::borrow::Cow;
use std::collections::BTreeMap;

use cicada::prelude::*;
use cicada::projection::{Projection, Rows, SourceActor};
use cicada::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::flow::{Flow, FlowState, FlowStatus};

/// The longest failure a row holds, in characters: a run's own limit.
const MAX_FAILURE: usize = 1_000;

/// The projection `cicada.flow-runs`: one [`FlowRunRow`] per run of the flow types it names, the first given to
/// [`FlowRuns::of`] and more added with [`FlowRuns::flow`], so a list without a flow cannot be built. A flow without a
/// Rust type here, such as one of a worker in another language, is given by its type name with [`FlowRuns::named`] and
/// [`FlowRuns::flow_named`]. The rows are keyed `run` and ordered by the run's creation time in milliseconds, so a
/// descending read is newest first. A read filters on `type` and `status`. Declare it with `App::project` or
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
/// cicada::ActorSystem::builder(store).host(FlowActor::new(Review)).project(FlowRuns::of::<Review>()).build()
/// # }
/// ```
///
/// A node declares it once: a second is refused at start as a name declared twice. A flow added twice counts once.
/// Each run's state is read as JSON, so the list needs no input or output type, and a state that is not a flow run's
/// is that run's error, kept from the list and tried again later.
///
/// **Versions.** [`Projection::VERSION`] is Cicada's, raised when the row changes; a host cannot raise it to rebuild
/// the list. A flow type added later fills in its runs while reads still say `complete: true`, as the version is the
/// same. A type no longer added keeps the rows of its runs, as the runner reads only the types named: to drop them,
/// deploy once without `FlowRuns`, run `cicada delete projection cicada.flow-runs`, and declare it again.
#[derive(Debug, Clone)]
pub struct FlowRuns {
    sources: Vec<&'static str>,
    /// Those of `sources` added by name alone, which this host need not host.
    external: Vec<&'static str>,
}

impl FlowRuns {
    /// The list of the runs of the flow `F`, under its [`Flow::TYPE`]; add more flows with [`Self::flow`].
    pub fn of<F: Flow>() -> Self {
        Self { sources: vec![F::TYPE], external: Vec::new() }
    }

    /// Adds the runs of the flow `F`, under its [`Flow::TYPE`]; a flow added twice counts once.
    pub fn flow<F: Flow>(mut self) -> Self {
        self.external.retain(|name| *name != F::TYPE);
        if !self.sources.contains(&F::TYPE) {
            self.sources.push(F::TYPE);
        }
        self
    }

    /// The list of the runs of the flow type `name`, for a flow this host has no Rust type of, such as one that a
    /// worker in another language runs; add more flows with [`Self::flow_named`] or [`Self::flow`]. An `App` needs no
    /// `host` for it, unless the flow is also added by its type ([`Projection::external_sources`]). A name that is no
    /// type name stops the node at its start. The type need not be registered yet: its runs appear once it has some.
    ///
    /// ```
    /// use cicada_actors::FlowRuns;
    ///
    /// # fn node(store: cicada::Store) -> cicada::ActorSystem {
    /// cicada::ActorSystem::builder(store)
    ///     .project(FlowRuns::named("flows.onboarding").flow_named("flows.offboarding"))
    ///     .build()
    /// # }
    /// ```
    pub fn named(name: impl Into<Cow<'static, str>>) -> Self {
        Self { sources: Vec::new(), external: Vec::new() }.flow_named(name)
    }

    /// Adds the runs of the flow type `name`, as [`Self::named`] takes it; a flow added twice counts once, by name or by
    /// type. A name made at run time, such as one from the host's settings, is kept until the process ends.
    pub fn flow_named(mut self, name: impl Into<Cow<'static, str>>) -> Self {
        let name = name.into();
        if !self.sources.contains(&name.as_ref()) {
            // `Projection::sources` lends a slice of `&str`, which owned names cannot give.
            let name = match name {
                Cow::Borrowed(name) => name,
                Cow::Owned(name) => name.leak(),
            };
            self.sources.push(name);
            self.external.push(name);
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
        &self.sources
    }

    fn external_sources(&self) -> &[&str] {
        &self.external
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
    /// The id of the wait the run is parked in or waits out, or the name of the signal it waits for,
    /// [`FlowState::open_wait`]; null otherwise, a sleep included.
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
