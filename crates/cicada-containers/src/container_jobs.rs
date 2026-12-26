//! A ready-made list of container jobs: the projection [`ContainerJobs`] (ADR 0102, ADR 0132), one row per job of
//! every container job type.

use cicada::api::containers::{ContainerJobStatus, ContainerSummaryView};
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::projection::{Projection, Rows, SourceActor};
use serde::Deserialize;
use serde_json::Value;

use crate::{ContainerState, Outcome, Phase};

/// The projection `cicada.container-jobs`: one [`ContainerSummaryView`] per job of every container job type. It finds
/// the types itself, by their registered contracts, so a job that only a worker over HTTP hosts is in the list too, and
/// a type that is registered later comes in with its first job. The rows are keyed `job` and ordered by the creation
/// of the job in milliseconds, so a descending read is newest first. A read filters on `type` and `status`.
/// `GET /containers` of `ContainerRoutes` (feature `http`) reads this list. Declare it with `App::project` or
/// [`ActorSystemBuilder::project`](cicada::runtime::ActorSystemBuilder::project); nothing declares it on its own.
///
/// ```
/// use cicada_containers::{ContainerActor, ContainerJobs, ContainerSettings, FakeRuntime};
///
/// # fn node(store: cicada::Store) -> Result<cicada::ActorSystem, Box<dyn std::error::Error>> {
/// let jobs = ContainerActor::generic(FakeRuntime::new(), ContainerSettings::new("job-")?);
/// # Ok(
/// cicada::ActorSystem::builder(store).host(jobs).project(ContainerJobs).build()
/// # )
/// # }
/// ```
///
/// A row never has the request of a job, nor its log. A type is a container job when its contract takes the messages
/// `Start`, `Stop`, `Remove` and `Poll` and its state has a `request` and a `phase`. A job whose state is not a
/// [`ContainerState`] has no row and leaves a warning in the log. A running job that is only polled changes nothing in
/// its row, so nothing is written for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContainerJobs;

impl Projection for ContainerJobs {
    const NAME: &'static str = "cicada.container-jobs";
    // Raise it with `CONTAINER_VERSION` too: a node that cannot decode a newer job gives it no row, and nodes of one
    // version write over each other's rows.
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &["type", "status"];
    type Row = ContainerSummaryView;

    fn sources(&self) -> &[&str] {
        &[]
    }

    fn takes(&self, contract: &Contract) -> bool {
        is_container_job(contract)
    }

    async fn rows(&self, job: &SourceActor) -> Result<Rows<ContainerSummaryView>, HandlerError> {
        let state = match ContainerState::<Value>::deserialize(&job.state) {
            Ok(state) => state,
            Err(e) => {
                tracing::warn!("{} is not in the list of container jobs: its state is no job's: {e}", job.address);
                return Ok(Rows::new());
            }
        };
        let mut row = summary(job.address.clone(), job.created_at, &state);
        row.parent = job.parent.clone();
        row.labels = job.labels.clone();
        Ok(Rows::new().row("job", job.created_at.timestamp_millis(), row))
    }
}

/// Whether `contract` is a container job's.
pub(crate) fn is_container_job(contract: &Contract) -> bool {
    let fields = &contract.state_schema()["properties"];
    ["Start", "Stop", "Remove", "Poll"].iter().all(|message| contract.accepts(message))
        && !fields["request"].is_null()
        && !fields["phase"].is_null()
}

/// What the list and the view of one job have of `state`, without the parent and the labels.
pub(crate) fn summary(
    address: ActorAddress,
    created_at: cicada::time::Timestamp,
    state: &ContainerState<Value>,
) -> ContainerSummaryView {
    let mut view = ContainerSummaryView::new(address, status(state), created_at);
    view.name = state.name.clone();
    view.code = state.end.as_ref().and_then(|end| end.code);
    view.started_at = state.started_at;
    view.ended_at = state.ended_at;
    view.removed = state.phase == Phase::Removed;
    view
}

fn status(state: &ContainerState<Value>) -> ContainerJobStatus {
    match (state.phase, &state.end) {
        (Phase::New, _) if state.goal.is_none() => ContainerJobStatus::New,
        (Phase::New, _) => ContainerJobStatus::Starting,
        (Phase::Started, _) => ContainerJobStatus::Running,
        // An ended job always has its end.
        (Phase::Collecting, _) | (_, None) => ContainerJobStatus::Collecting,
        (_, Some(end)) => match end.outcome {
            Outcome::Exited if end.success() => ContainerJobStatus::Succeeded,
            Outcome::Exited | Outcome::Failed => ContainerJobStatus::Failed,
            Outcome::TimedOut => ContainerJobStatus::TimedOut,
            Outcome::Stopped => ContainerJobStatus::Stopped,
        },
    }
}
