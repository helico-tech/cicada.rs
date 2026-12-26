//! Container jobs over HTTP (ADR 0132): [`ContainerRoutes`], which a host merges next to the actor API, with their
//! OpenAPI document. The list reads the projection [`ContainerJobs`]; one job is read from its actor, with one question
//! to the container runtime and one to the output store about its log.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::sync::Arc;
use std::time::Duration;

use aide::axum::ApiRouter;
use aide::axum::routing::get_with;
use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{StatusCode, Uri};
use axum::response::Response;
use cicada::api::containers::{
    ContainerEndView, ContainerFailureKind, ContainerGoal, ContainerJobStatus, ContainerLogInfo, ContainerLogSource,
    ContainerOutcome, ContainerOutputsReport, ContainerPage, ContainerSkippedFile, ContainerSummaryView, ContainerView,
};
use cicada::api::problem_types;
use cicada::projection::Projection;
use cicada::runtime::ActorSystem;
use cicada::store::StoreError;
use cicada::time::Timestamp;
use cicada::{ActorAddress, OpError};
use cicada_axum::support::{
    self, ApiError, ApiProblem, Params, described, json, listed, no_such_instance, paged, rows_failed, run,
};
use cicada_axum::{ApiRoutes, Scope};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::actor::{lost_name, name_of, name_taken};
use crate::container_jobs::{is_container_job, summary};
use crate::{
    ContainerActor, ContainerEnd, ContainerJob, ContainerJobs, ContainerRuntime, ContainerSettings, ContainerState,
    FailureKind, Goal, Label, Outcome, OutputStore, OutputsReport, PREFIX_LABEL, Phase,
};

/// The path before `{type}/{key}`.
const ROOT: &str = "/containers/";

/// How long the read of one job waits for the container runtime, and for the output store. One that does not answer in
/// time counts as one that has nothing.
const WAIT: Duration = Duration::from_secs(2);

/// Container jobs over HTTP, for programs of any language: the list of the jobs of every type, and one job with its end
/// and where its log is. The answers never have the request of a job, as its environment can hold tokens. The reason of
/// an end can quote a part of it, such as the image, a program or a path on the host.
///
/// | Method and path | Success | Errors |
/// | --- | --- | --- |
/// | `GET /containers?type=&prefix=&label=&status=&createdSince=&createdUntil=&order=&cursor=&limit=` | 200 the jobs of every type, newest first | 404 the node declares no [`ContainerJobs`], 409 a cursor from before an upgrade |
/// | `GET /containers/{type}/{key}` | 200 the job | 404 a type that is not registered or is no container job, or no such job |
///
/// `runtime` is where this node looks for a container, and [`outputs`](Self::outputs) for its stored log. Name each
/// type that the host runs, with [`actor`](Self::actor) or [`job`](Self::job): the list and the view then give the
/// container's name also for a job that saved none, and look in the right runtime and store. A type that is not named,
/// such as one that a worker over HTTP hosts, is in the list and can be read too; for it the routes use the name that
/// its job saved, and `runtime` and the store of [`outputs`](Self::outputs).
///
/// The list reads the projection [`ContainerJobs`], which the host declares with `project(ContainerJobs)`; without it
/// [`build`](Self::build) logs a warning. Under `serve` with tokens the list takes a `read` token, and one job a `read`
/// or a `worker` token. The errors are the problem documents of `cicada-axum`; the bodies are in
/// [`cicada::api::containers`].
///
/// An `App` of `cicada-app` takes them with `App::routes(move |system| routes.build(system))`, behind its token check,
/// and describes them in its `GET /openapi.json`. A host with a server of its own merges them:
///
/// ```
/// use std::sync::Arc;
/// use cicada_containers::{ContainerActor, ContainerRoutes, ContainerRuntime, ContainerSettings, FakeRuntime};
///
/// # fn example(system: cicada::ActorSystem) -> Result<axum::Router, Box<dyn std::error::Error>> {
/// let runtime: Arc<dyn ContainerRuntime> = Arc::new(FakeRuntime::new()); // `DockerRuntime::new()` outside tests
/// let jobs = ContainerActor::generic(Arc::clone(&runtime), ContainerSettings::new("job-")?);
/// let routes = ContainerRoutes::new(runtime).actor(&jobs);
/// // `jobs` goes to the node.
/// # Ok(
/// cicada_axum::actor_api(system.clone()).merge(routes.build(system)) // .layer(your_auth_layer)
/// # )
/// # }
/// ```
pub struct ContainerRoutes {
    runtime: Arc<dyn ContainerRuntime>,
    store: Option<Arc<dyn OutputStore>>,
    jobs: BTreeMap<String, Job>,
}

/// A type that the host named: the prefix of its containers, and where they and their logs are when not in the router's
/// own runtime and store.
struct Job {
    prefix: String,
    runtime: Option<Arc<dyn ContainerRuntime>>,
    store: Option<Arc<dyn OutputStore>>,
}

impl ContainerRoutes {
    /// Routes that look for containers in `runtime`, with no store and no type named. `runtime` is a `DockerRuntime`, a
    /// `FakeRuntime` or an `Arc<dyn ContainerRuntime>`.
    pub fn new(runtime: impl Into<Arc<dyn ContainerRuntime>>) -> Self {
        Self { runtime: runtime.into(), store: None, jobs: BTreeMap::new() }
    }

    /// Looks for the stored logs in `store`: that of the jobs named with [`job`](Self::job), before or after this call,
    /// and of the types that are not named.
    pub fn outputs(mut self, store: Arc<dyn OutputStore>) -> Self {
        self.store = Some(store);
        self
    }

    /// Names the type of `J`, whose containers have the prefix of `settings`, in the runtime and the store of these
    /// routes.
    pub fn job<J: ContainerJob>(mut self, settings: &ContainerSettings) -> Self {
        let job = Job { prefix: settings.prefix.clone(), runtime: None, store: None };
        self.jobs.insert(J::TYPE.to_owned(), job);
        self
    }

    /// Names the type of `actor`, with its prefix and its own runtime and store. An actor without a store has its logs
    /// looked for in that of [`outputs`](Self::outputs).
    pub fn actor<J: ContainerJob>(mut self, actor: &ContainerActor<J>) -> Self {
        let job = Job {
            prefix: actor.settings.prefix.clone(),
            runtime: Some(Arc::clone(&actor.runtime)),
            store: actor.store.clone(),
        };
        self.jobs.insert(J::TYPE.to_owned(), job);
        self
    }

    /// The routes on `system`, for `App::routes` or to merge into a router.
    pub fn build(self, system: ActorSystem) -> ApiRoutes {
        if system.projection(ContainerJobs::NAME).is_none() {
            tracing::warn!(
                "The container routes are served without the list of container jobs, so GET /containers answers 404: \
                 declare it with `.project(cicada_containers::ContainerJobs)`"
            );
        }
        let mut document = support::empty_document();
        let served = Arc::new(Served { system, routes: self });
        let router = routes().finish_api(&mut document).with_state(served);
        ApiRoutes::new(router, support::secure(document, problem_types::ALL))
    }

    /// The prefix of the containers of the type `name`, when the host named it.
    fn prefix(&self, name: &str) -> Option<&str> {
        self.jobs.get(name).map(|job| job.prefix.as_str())
    }

    /// Where the containers of the type `name` are, and their logs.
    fn places(&self, name: &str) -> (&dyn ContainerRuntime, Option<&dyn OutputStore>) {
        let job = self.jobs.get(name);
        let runtime = job.and_then(|job| job.runtime.as_ref()).unwrap_or(&self.runtime);
        let store = job.and_then(|job| job.store.as_ref()).or(self.store.as_ref());
        (runtime.as_ref(), store.map(|store| store.as_ref()))
    }

    /// Gives `job` the name that its type has for its key, when it saved none.
    fn name(&self, job: &mut ContainerSummaryView) {
        if job.name.is_none() {
            job.name = self.prefix(&job.job_type).and_then(|prefix| name_of(prefix, &job.key).ok());
        }
    }
}

/// What the handlers share.
struct Served {
    system: ActorSystem,
    routes: ContainerRoutes,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct ContainerPath {
    /// The container job type, e.g. `cicada.container`.
    r#type: String,
    /// The job's key: one name, percent-encoded, e.g. `build-42`.
    key: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
#[serde(rename_all = "camelCase")]
struct ContainersQuery {
    /// Only jobs of this type. Repeat it for more, at most 100: a job of any of them.
    r#type: Option<Vec<String>>,
    /// A prefix of the job's address: `cicada.container/` is one type, `cicada.container/build-` a key prefix. Every
    /// type by default.
    prefix: Option<String>,
    /// A label the job must have, `name=value`, split at the first `=`, so a value may hold `=`. Repeat it for more:
    /// the job must have all of them. At most 16, each name once.
    label: Option<Vec<String>>,
    /// Only jobs of this status. Repeat it for more: a job of any of them. All by default.
    status: Option<Vec<ContainerJobStatus>>,
    /// Only jobs that were created at or after this instant, in whole milliseconds.
    created_since: Option<Timestamp>,
    /// Only jobs that were created before this instant, in whole milliseconds.
    created_until: Option<Timestamp>,
    /// `desc` (by default) for the jobs that were created last first, or `asc` for the oldest first.
    order: Option<String>,
    /// The `next` of the previous page, read with the same filters and order.
    cursor: Option<String>,
    /// Items per page, 1 to 1000; 100 by default.
    limit: Option<u32>,
}

/// The list takes a `read` token. One job takes a `worker` token too: a script that starts a container must see how it
/// ended with the token it started it with.
fn routes() -> ApiRouter<Arc<Served>> {
    ApiRouter::new()
        .api_route(
            "/containers",
            get_with(list, |op| {
                described(
                    op,
                    &[Scope::Read],
                    "listContainers",
                    "Container jobs of every type, newest first by their creation, without their request. The list is \
                     the projection cicada.container-jobs, so a job can be a moment behind; a page can be short, or \
                     empty, while next is not null. 404 no-such-projection when the serving node does not keep the \
                     list. 409 projection-version-changed for a cursor from before an upgrade that built the list \
                     anew: read again from the first page.",
                )
                .description(
                    "Live. GET /projections/cicada.container-jobs/changes says when to read again, and GET \
                     /changes?prefix=<job> for one job.",
                )
                .input::<Query<ContainersQuery>>()
                .response::<200, Json<ContainerPage>>()
            }),
        )
        .api_route(
            "/containers/{type}/{key}",
            get_with(read, |op| {
                described(
                    op,
                    &[Scope::Read, Scope::Worker],
                    "getContainer",
                    "A container job: its status, its end, and where this node reads its log. The request is left out, \
                     as its environment can hold tokens: GET /actors/{type}/{key} has it. The end can quote a part of \
                     it, such as the image or a path on the host. A container runtime or an output store that does not \
                     answer within 2 seconds counts as one that has nothing.",
                )
                .input::<Path<ContainerPath>>()
                .response::<200, Json<ContainerView>>()
            }),
        )
}

async fn list(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let params = Params::of(req.uri())?;
        let declares = ("container jobs", ".project(cicada_containers::ContainerJobs)");
        let mut query = listed::<ContainerJobs>(&served.system, &params, declares, ("createdSince", "createdUntil"))?;
        let statuses: Vec<&str> = params.all("status").map(status).collect::<Result<_, _>>()?;
        if !statuses.is_empty() {
            query = query.filter_any("status", statuses);
        }
        let query = paged(query, &params)?.limit(params.limit()?);
        let page = query.page().await.map_err(|e| rows_failed(ContainerJobs::NAME, e))?;
        let mut items: Vec<ContainerSummaryView> = page.items.into_iter().map(|item| item.row).collect();
        items.iter_mut().for_each(|job| served.routes.name(job));
        let next = page.next.map(|cursor| cursor.0);
        Ok(json(StatusCode::OK, &ContainerPage { items, next, complete: page.complete }))
    })
    .await
}

fn status(raw: &str) -> Result<&'static str, ApiProblem> {
    let known = ContainerJobStatus::from_name(raw);
    known.map(ContainerJobStatus::name).ok_or_else(|| {
        let names = ContainerJobStatus::ALL.map(ContainerJobStatus::name).join(", ");
        ApiProblem::bad_request(format!("status must be one of {names}: '{raw}'"))
    })
}

async fn read(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let address = container_job(&served.system, req.uri()).await?;
        let job = served.system.get_actor(&address).await?.ok_or_else(|| no_such_instance(&address))?;
        let state = ContainerState::<Value>::deserialize(&job.state)
            .map_err(|e| OpError::Store(StoreError::Corrupt(format!("{address} is no container job's state: {e}"))))?;
        let mut summary = summary(job.address, job.created_at, &state);
        served.routes.name(&mut summary);
        summary.parent = job.parent;
        summary.labels = job.labels;
        let log = log(&served.routes, &summary, &state).await;
        let mut view = ContainerView::new(summary, log);
        view.goal = state.goal.map(goal);
        view.pinned_to = job.pinned_to;
        view.deadline = state.deadline;
        view.errors = state.errors;
        view.end = state.end.map(end);
        view.undelivered = state.undelivered;
        Ok(json(StatusCode::OK, &view))
    })
    .await
}

/// The job that `uri` addresses, whose type is registered and is a container job's. A `404` otherwise.
async fn container_job(system: &ActorSystem, uri: &Uri) -> Result<ActorAddress, ApiError> {
    let address = support::address(uri, ROOT)?;
    let name = address.type_name();
    let registered = system.types().await?.into_iter().find(|t| t.name() == name);
    let why = match registered {
        None => format!("No registered type {name}"),
        Some(found) if is_container_job(&found.contract) => return Ok(address),
        Some(_) => format!("The type {name} is no container job"),
    };
    Err(ApiProblem::new(StatusCode::NOT_FOUND, problem_types::NO_SUCH_TYPE, "No such container job", why).into())
}

/// Where this node reads the log of `job` from. The label of the container's prefix says that the container is this
/// job's: the actor puts it on every container it makes.
async fn log(routes: &ContainerRoutes, job: &ContainerSummaryView, state: &ContainerState<Value>) -> ContainerLogInfo {
    let mut log = ContainerLogInfo { source: ContainerLogSource::None, lines: 0, bytes: 0, cut: false };
    let tail = state.end.as_ref().is_some_and(|end| !end.logs.is_empty());
    if tail {
        log.source = ContainerLogSource::Tail;
    }
    let (ask_runtime, ask_store) = places_to_ask(state);
    let Some((name, prefix)) = job.name.as_ref().and_then(|name| Some((name, name.strip_suffix(job.key.as_str())?)))
    else {
        return log;
    };
    if state.end.as_ref().or(state.pending.as_ref()).is_some_and(|end| lost_name(end, &name_taken(name, prefix))) {
        return log;
    }
    let (runtime, store) = routes.places(&job.job_type);
    let label = Label::new(PREFIX_LABEL, prefix);
    let here = async {
        if !ask_runtime {
            return None;
        }
        answered(name, "container runtime", runtime.has_label(name, &label)).await
    };
    let stored = async {
        let store = store.filter(|_| ask_store)?;
        answered(name, "output store", store.log_end(name)).await
    };
    let (here, stored) = tokio::join!(here, stored);
    if let Some(stored) = stored {
        (log.lines, log.bytes, log.cut) = (stored.lines, stored.bytes, stored.cut);
        if stored.lines > 0 {
            log.source = ContainerLogSource::Store;
        }
    }
    if here == Some(Some(true)) {
        log.source = ContainerLogSource::Container;
    }
    log
}

/// Whether the runtime and the store can have the log of the job of `state`. What an older job of the same key left
/// under the name is not to be taken for it, and nothing but the end tells: a job whose start was not saved, as the
/// commit was lost, has no `started_at` although it ran, and one of before 0.42.0 has no name either.
fn places_to_ask(state: &ContainerState<Value>) -> (bool, bool) {
    let Some(end) = &state.end else { return (state.phase != Phase::New, state.phase != Phase::New) };
    // The deadline is saved with the start, also before 0.42.0.
    let started = state.started_at.is_some() || state.deadline.is_some();
    let empty = end.code.is_none() && end.logs.is_empty() && end.outputs.is_none();
    match (end.outcome, end.kind) {
        (_, Some(FailureKind::NotStarted)) => (false, false),
        // No container was found, or a job of before 0.21.0 failed, which has no kind. One that is known to have started
        // has lost its container, and an archiver can have its log.
        (Outcome::Stopped | Outcome::Failed, None) if empty => (started, started),
        // Given up, maybe before the actor could look or empty the store: the label tells the container, and nothing
        // tells what is stored.
        (_, Some(FailureKind::RuntimeErrors)) => (true, started),
        _ => (true, true),
    }
}

/// The answer of `asked`, what this node looks for the container `name` in; none when it fails or takes longer than
/// [`WAIT`], with a line in the log.
async fn answered<T, E: Display>(name: &str, asked: &str, answer: impl Future<Output = Result<T, E>>) -> Option<T> {
    match tokio::time::timeout(WAIT, answer).await {
        Ok(Ok(answer)) => return Some(answer),
        Ok(Err(e)) => tracing::warn!("The {asked} did not say what it has of the container {name}: {e}"),
        Err(_) => tracing::warn!("The {asked} did not say within {WAIT:?} what it has of the container {name}"),
    }
    None
}

fn goal(goal: Goal) -> ContainerGoal {
    match goal {
        Goal::Run => ContainerGoal::Run,
        Goal::Stop => ContainerGoal::Stop,
        Goal::Remove => ContainerGoal::Remove,
    }
}

fn end(end: ContainerEnd) -> ContainerEndView {
    ContainerEndView {
        outcome: match end.outcome {
            Outcome::Exited => ContainerOutcome::Exited,
            Outcome::Failed => ContainerOutcome::Failed,
            Outcome::TimedOut => ContainerOutcome::TimedOut,
            Outcome::Stopped => ContainerOutcome::Stopped,
        },
        code: end.code,
        kind: end.kind.map(|kind| match kind {
            FailureKind::NotStarted => ContainerFailureKind::NotStarted,
            FailureKind::OutOfMemory => ContainerFailureKind::OutOfMemory,
            FailureKind::RuntimeEnded => ContainerFailureKind::RuntimeEnded,
            FailureKind::Missing => ContainerFailureKind::Missing,
            FailureKind::RuntimeErrors => ContainerFailureKind::RuntimeErrors,
        }),
        reason: end.reason,
        logs: end.logs,
        outputs: end.outputs.map(report),
    }
}

fn report(report: OutputsReport) -> ContainerOutputsReport {
    let skipped = |file: crate::SkippedFile| ContainerSkippedFile { path: file.path, reason: file.reason };
    ContainerOutputsReport {
        stored: report.stored,
        bytes: report.bytes,
        skipped: report.skipped,
        first_skipped: report.first_skipped.into_iter().map(skipped).collect(),
        error: report.error,
        log_cut: report.log_cut,
    }
}
