//! Container jobs over HTTP (ADR 0132): [`ContainerRoutes`], which a host merges next to the actor API, with their
//! OpenAPI document. The list reads the projection [`ContainerJobs`]; one job is read from its actor, with one question
//! to the container runtime and one to the output store about its log. The log itself (ADR 0138) is read by
//! [`log_reader`](crate::log_reader), one page at a time or as Server-Sent Events. Its stored files (ADR 0141) are in
//! [`files`].

mod files;

use std::collections::BTreeMap;
use std::fmt::Display;
use std::sync::Arc;
use std::time::Duration;

use aide::axum::ApiRouter;
use aide::axum::routing::get_with;
use aide::generate::GenContext;
use aide::openapi::Operation;
use aide::operation::{OperationInput, OperationOutput, ParamLocation, add_parameters, parameters_from_schema};
use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use axum::response::sse::Event;
use cicada::api::containers::{
    ContainerEndView, ContainerFailureKind, ContainerFileListView, ContainerGoal, ContainerJobStatus, ContainerLogEnd,
    ContainerLogFailure, ContainerLogInfo, ContainerLogLine, ContainerLogOrigin, ContainerLogPage, ContainerLogSource,
    ContainerLogStream, ContainerOutcome, ContainerOutputsReport, ContainerPage, ContainerSkippedFile,
    ContainerSummaryView, ContainerView,
};
use cicada::api::problem_types;
use cicada::projection::Projection;
use cicada::runtime::{ActorSystem, NodeState};
use cicada::store::{NodeId, StoreError};
use cicada::time::Timestamp;
use cicada::{ActorAddress, OpError};
use cicada_axum::support::{
    self, ApiError, ApiProblem, Params, described, json, listed, no_such_instance, paged, rows_failed, run,
};
use cicada_axum::{ApiRoutes, Scope};
use futures::Stream;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::actor::{lost_name, name_of, name_taken};
use crate::container_jobs::{is_container_job, summary};
use crate::log_reader::{
    JobLog, LogError, LogEvent, LogJob, LogPlaces, LogReader, Look, MAX_FOLLOWS, Position, ReadLine, ReadText, Stored,
    WAIT, is_here,
};
use crate::{
    ContainerActor, ContainerEnd, ContainerJob, ContainerJobs, ContainerRuntime, ContainerSettings, ContainerState,
    FailureKind, Goal, LOG_PAGE_MAX, LogStream, Outcome, OutputStore, OutputsReport, Phase,
};

/// The path before `{type}/{key}`.
const ROOT: &str = "/containers/";

/// The time between two looks for new lines, where a stream cannot follow the container itself.
const LOG_INTERVAL: Duration = Duration::from_secs(2);

/// The most reads for one page. One is enough but at the change from the store to the container, and for a reader that
/// is ahead of this node's store: then lines are read again only to be dropped, and the next page goes on with it.
const PAGE_READS: usize = 10;

/// The time between two looks of an open stream whether its node has stopped.
const STOP_INTERVAL: Duration = Duration::from_secs(1);

/// The header with which a reader of Server-Sent Events connects again after the last `id` it got.
const LAST_EVENT_ID: &str = "last-event-id";

/// Container jobs over HTTP, for programs of any language: the list of the jobs of every type, one job with its end and
/// where its log is, that log, and the files that the job left in the output store. The answers never have
/// the request of a job, as its environment can hold tokens. The reason of an end can quote a part of it, such as the
/// image, a program or a path on the host.
///
/// | Method and path | Success | Errors |
/// | --- | --- | --- |
/// | `GET /containers?type=&prefix=&label=&status=&createdSince=&createdUntil=&order=&cursor=&limit=` | 200 the jobs of every type, newest first | 404 the node declares no [`ContainerJobs`], 409 a cursor from before an upgrade |
/// | `GET /containers/{type}/{key}` | 200 the job | 404 a type that is not registered or is no container job, or no such job |
/// | `GET /containers/{type}/{key}/log?cursor=&tail=&limit=` | 200 lines of its log, and where to go on | 404 as above, but for a job that is gone and has a stored log; 503 the output store or the container runtime fails |
/// | `GET /containers/{type}/{key}/log/stream?cursor=&tail=` | 200 its log as Server-Sent Events, until the job has ended | 404 as above |
/// | `GET /containers/{type}/{key}/files` | 200 its stored files, by path | 404 as above, but for a job that is gone and has a stored file or log; 503 the output store fails |
/// | `GET /containers/{type}/{key}/files/content?path=` | 200 the contents of one, as an attachment | 404 as above, or no such file; 400 a `path` that is not absolute or has `..`; 503 as above |
///
/// The log comes from the container when `runtime` has it, and else from the output store, up to its last stored line.
/// A position in the log holds on every node, so a reader may go from one to the other. At most 32 streams at once
/// follow a container; the ones after them see its new lines every 2 seconds.
///
/// The files are those that [`ContainerJob::outputs`] asks for, and go into the store at the end of the job. A download
/// is read from the store part by part ([`OutputStore::open_file`]).
///
/// `runtime` is where this node looks for a container, and [`outputs`](Self::outputs) for its stored log and files. Name
/// each type that the host runs, with [`actor`](Self::actor) or [`job`](Self::job): the list and the view then give the
/// container's name also for a job that saved none, and look in the right runtime and store. A type that is not named,
/// such as one that a worker over HTTP hosts, is in the list and can be read too; for it the routes use the name that
/// its job saved, and `runtime` and the store of [`outputs`](Self::outputs).
///
/// The list reads the projection [`ContainerJobs`], which the host declares with `project(ContainerJobs)`; without it
/// [`build`](Self::build) logs a warning. Under `serve` with tokens the list and the files take a `read` token, and one
/// job and its log a `read` or a `worker` token. The errors are the problem documents of `cicada-axum`; the bodies are
/// in [`cicada::api::containers`].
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

    /// Looks for the stored logs and files in `store`: those of the jobs named with [`job`](Self::job), before or
    /// after this call, and of the types that are not named.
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
    /// and files looked for in that of [`outputs`](Self::outputs).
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
        let served = Arc::new(Served { system, routes: self, follows: Arc::new(Semaphore::new(MAX_FOLLOWS)) });
        let router = routes().finish_api(&mut document).with_state(served);
        ApiRoutes::new(router, support::secure(document, problem_types::ALL))
    }

    /// The prefix of the containers of the type `name`, when the host named it.
    fn prefix(&self, name: &str) -> Option<&str> {
        self.jobs.get(name).map(|job| job.prefix.as_str())
    }

    /// Where the containers of the type `name` are, and their logs.
    fn places(&self, name: &str) -> (&Arc<dyn ContainerRuntime>, Option<&Arc<dyn OutputStore>>) {
        let job = self.jobs.get(name);
        let runtime = job.and_then(|job| job.runtime.as_ref()).unwrap_or(&self.runtime);
        let store = job.and_then(|job| job.store.as_ref()).or(self.store.as_ref());
        (runtime, store)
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
    /// The places of the streams that follow a container.
    follows: Arc<Semaphore>,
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

#[allow(dead_code)]
#[derive(JsonSchema)]
struct LogQuery {
    /// Where to go on: a `next` or `position` of an earlier read or line of this job, also from another node. The first
    /// line when absent. Not with `tail`.
    cursor: Option<String>,
    /// Start this many lines before the end instead of at the first line, 1 to 1000. Not with `cursor`.
    #[schemars(range(min = 1, max = 1000))]
    tail: Option<u32>,
    /// Lines per page, 1 to 1000; 1000 by default. Not with `tail`.
    #[schemars(range(min = 1, max = 1000))]
    limit: Option<u32>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct LogStreamQuery {
    /// Where to go on: a `next` or `position` of an earlier read or line of this job, also from another node. The first
    /// line when absent. Not with `tail`.
    cursor: Option<String>,
    /// Start this many lines before the end instead of at the first line, 1 to 1000. Not with `cursor`.
    #[schemars(range(min = 1, max = 1000))]
    tail: Option<u32>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct LogStreamHeaders {
    /// The `id` of the last line read, to go on after it; it wins over `cursor` and `tail`.
    #[serde(rename = "Last-Event-ID")]
    #[schemars(extend("type" = "string"))] // absent and never null, as `aide` writes it for a query
    last_event_id: Option<String>,
}

impl OperationInput for LogStreamHeaders {
    fn operation_input(ctx: &mut GenContext, operation: &mut Operation) {
        let schema = ctx.schema.subschema_for::<Self>();
        let schema = ctx.resolve_schema(&schema).clone();
        let headers = parameters_from_schema(ctx, schema, ParamLocation::Header);
        add_parameters(ctx, operation, headers);
    }
}

/// The `text/event-stream` body of the log's stream.
struct LogEventStream;

/// Every event of the stream but `failed`, as they are framed on the wire.
const LOG_EVENT_STREAM_EXAMPLE: &str = concat!(
    "event: source\ndata: {\"source\":\"container\",\"pinnedTo\":null,\"position\":null}\n\n",
    "event: line\ndata: {\"text\":\"Compiling app v0.1.0\",\"stream\":\"err\",\"time\":\"2025-12-26T07:00:00.120Z\",",
    "\"position\":\"12.1766732400:3\"}\nid: 12.1766732400:3\n\n",
    ": keep-alive\n\n",
    "event: end\ndata: {\"status\":\"succeeded\",\"cut\":false}\n\n",
);

impl OperationOutput for LogEventStream {
    type Inner = String;

    fn operation_response(_ctx: &mut GenContext, _operation: &mut Operation) -> Option<aide::openapi::Response> {
        Some(support::event_stream_response(
            LOG_EVENT_STREAM_EXAMPLE,
            "Server-Sent Events, UTF-8, each ending in a blank line. `event: source` with `data: \
             {\"source\":\"container\",\"pinnedTo\":null,\"position\":null}` comes first and again when it changes: \
             where this node reads from (`ContainerLogSource`), and the only node or worker that has the container, if \
             one does. When no line follows at once it has a `position`, which is its `id` too. `event: line` with a \
             `ContainerLogLine` as data and its `position` as `id`, absent in the source `tail`. `event: end` with \
             `data: {\"status\":\"succeeded\",\"cut\":false}`: the job has ended and every line was sent; the body \
             ends. The status is null when the job's actor is gone. `event: failed` with `data: \
             {\"message\":\"…\"}`: this node could not read on; the body ends, connect again from the last `id`. `: \
             keep-alive` comments follow each 15 seconds without output. A body that ends without `end`, as when the \
             node stops, is not the end of the log.",
        ))
    }
}

/// The list takes a `read` token. One job and its log take a `worker` token too: a script that starts a container must
/// see how it ended with the token it started it with. The files take `read` alone: keys are easy to guess, and a job's
/// files, such as the patch or the session of an agent, are more than the leases of a worker show it.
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
        .api_route(
            "/containers/{type}/{key}/log",
            get_with(read_log, |op| {
                described(
                    op,
                    &[Scope::Read, Scope::Worker],
                    "readContainerLog",
                    "Lines of the log of a container job, from its running container, the output store, or the tail \
                     kept in its end. The answer says which, and where to go on: a page can have fewer lines than \
                     `limit` while `next` is not null. 404 no-such-instance when there is no such job and nothing is \
                     stored of it. 503 output-store-unavailable or container-runtime-unavailable when that stopped \
                     answering during the read; a node without a container runtime reads the store.",
                )
                .input::<(Path<ContainerPath>, Query<LogQuery>)>()
                .response::<200, Json<ContainerLogPage>>()
            }),
        )
        .api_route(
            "/containers/{type}/{key}/log/stream",
            get_with(stream_log, |op| {
                described(
                    op,
                    &[Scope::Read, Scope::Worker],
                    "streamContainerLog",
                    "The log of a container job as Server-Sent Events: the lines so far, then each new one until the \
                     job has ended. It is live on a node that reaches the container, and a few seconds behind on \
                     another with the output store.",
                )
                .input::<(Path<ContainerPath>, Query<LogStreamQuery>, LogStreamHeaders)>()
                .response::<200, LogEventStream>()
            }),
        )
        .api_route(
            "/containers/{type}/{key}/files",
            get_with(files::list, |op| {
                described(
                    op,
                    &[Scope::Read],
                    "listContainerFiles",
                    "The files a container job left in the output store, such as its outputs and, of an agent, its \
                     artifacts, its patch and its session. They are stored when the container ends. The list is empty \
                     for a job that stored none, and on a node without the store. 404 no-such-instance when there is \
                     no such job and nothing is stored of it. 503 output-store-unavailable when the store does not \
                     answer.",
                )
                .input::<Path<ContainerPath>>()
                .response::<200, Json<ContainerFileListView>>()
            }),
        )
        .api_route(
            "/containers/{type}/{key}/files/content",
            get_with(files::download, |op| {
                described(
                    op,
                    &[Scope::Read],
                    "downloadContainerFile",
                    "The contents of one stored file of a container job. The path is a query parameter, as given by \
                     the list of files. 404 no-such-instance when there is no such job and nothing is stored of it, \
                     and no-such-file when this node's store has no such file of it. 503 output-store-unavailable when \
                     the store does not answer.",
                )
                .input::<(Path<ContainerPath>, Query<files::FileQuery>)>()
                .response::<200, files::FileBody>()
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

/// Where the log of `job` can be. The end of a job whose container's name another job's container had is all it has.
fn job_log(job: &ContainerSummaryView, state: &ContainerState<Value>) -> JobLog {
    let end = state.end.as_ref();
    let (in_runtime, in_store) = places_to_ask(state);
    let name = job.name.as_ref().and_then(|name| Some((name.clone(), name.strip_suffix(job.key.as_str())?.to_owned())));
    let lost = |(name, prefix): &(String, String)| {
        end.or(state.pending.as_ref()).is_some_and(|end| lost_name(end, &name_taken(name, prefix)))
    };
    JobLog {
        name: name.filter(|name| !lost(name)),
        in_runtime,
        in_store,
        // A node without a container runtime is an ordinary one here, and nothing tells it from one whose runtime
        // fails: it reads the store.
        must_answer: false,
        unstarted: end.is_none() && state.phase == Phase::New,
        ended: end.is_some(),
        stored: end.map(stored).unwrap_or_default(),
        given_up: end.is_some_and(|end| end.kind == Some(FailureKind::RuntimeErrors)),
        tail: end.map(|end| end.logs.clone()).unwrap_or_default(),
    }
}

/// What `end` says about the log in the store.
fn stored(end: &ContainerEnd) -> Stored {
    match &end.outputs {
        _ if end.kind == Some(FailureKind::Missing) => Stored::Part,
        Some(report) if report.error.is_some() => Stored::Part,
        Some(_) => Stored::Whole,
        None => Stored::Unknown,
    }
}

/// Where this node reads the log of `job` from.
async fn log(routes: &ContainerRoutes, job: &ContainerSummaryView, state: &ContainerState<Value>) -> ContainerLogInfo {
    let at = job_log(job, state);
    let mut log = ContainerLogInfo { source: ContainerLogSource::None, lines: 0, bytes: 0, cut: false };
    if !at.tail.is_empty() {
        log.source = ContainerLogSource::Tail;
    }
    let Some((name, prefix)) = &at.name else { return log };
    let (runtime, store) = routes.places(&job.job_type);
    let here = async { at.in_runtime && is_here(&**runtime, name, prefix).await };
    let stored = async {
        let store = store.filter(|_| at.in_store)?;
        answered(name, "output store", store.log_end(name)).await
    };
    let (here, stored) = tokio::join!(here, stored);
    if let Some(stored) = stored {
        (log.lines, log.bytes, log.cut) = (stored.lines, stored.bytes, stored.cut);
        if stored.lines > 0 {
            log.source = ContainerLogSource::Store;
        }
    }
    if here {
        log.source = ContainerLogSource::Container;
    }
    log
}

/// The job whose log or files a request reads.
struct LogOf {
    served: Arc<Served>,
    address: ActorAddress,
    /// Of the last look: the pin and the status of its actor, `None` for one that is gone.
    pinned_to: Option<NodeId>,
    status: Option<ContainerJobStatus>,
    /// Of the last look: what the end says about the outputs.
    outputs: Option<OutputsReport>,
}

impl LogOf {
    /// The job of `address` and where its log is; `404` when there is no such job and nothing is stored of it.
    async fn find(served: Arc<Served>, address: ActorAddress) -> Result<(Self, JobLog), ApiError> {
        let (job, at) = Self::look_up(served, address).await?;
        if job.status.is_none() {
            let (_, store) = job.served.routes.places(job.address.type_name().as_str());
            let stored = match (&at.name, store) {
                (Some((name, _)), Some(store)) => {
                    let end = tokio::time::timeout(WAIT, store.log_end(name)).await;
                    let late = |_| crate::OutputError::new(crate::OutputErrorKind::Unavailable, "no answer in time");
                    end.map_err(late).and_then(|end| end).map_err(|e| failed(LogError::Outputs(e)))?.lines
                }
                _ => 0,
            };
            if stored == 0 {
                return Err(no_such_instance(&job.address).into());
            }
        }
        Ok((job, at))
    }

    /// The job of `address` and where its log is, also for one that is not there: its status is then `None`.
    async fn look_up(served: Arc<Served>, address: ActorAddress) -> Result<(Self, JobLog), ApiError> {
        let mut job = Self { served, address, pinned_to: None, status: None, outputs: None };
        let at = job.locate().await.map_err(failed)?;
        Ok((job, at))
    }

    /// Reads where the log is now. Without the job's actor, the type tells the name of its container, and the store can
    /// still have the log.
    async fn locate(&mut self) -> Result<JobLog, LogError> {
        let Served { system, routes, .. } = &*self.served;
        let Some(job) = system.get_actor(&self.address).await.map_err(LogError::Actors)? else {
            (self.pinned_to, self.status, self.outputs) = (None, None, None);
            let prefix = routes.prefix(self.address.type_name().as_str());
            let name = prefix.and_then(|prefix| Some((name_of(prefix, &self.address.name()).ok()?, prefix.to_owned())));
            // What its end said about the log is gone too.
            return Ok(JobLog { name, in_store: true, ended: true, stored: Stored::Unknown, ..JobLog::default() });
        };
        let state = ContainerState::<Value>::deserialize(&job.state).map_err(|e| LogError::Job(e.to_string()))?;
        let mut summary = summary(job.address, job.created_at, &state);
        routes.name(&mut summary);
        (self.pinned_to, self.status) = (job.pinned_to, Some(summary.status));
        let at = job_log(&summary, &state);
        self.outputs = state.end.and_then(|end| end.outputs);
        Ok(at)
    }

    /// Where the job's type has its containers and their logs.
    fn places(&self) -> LogPlaces {
        let (runtime, store) = self.served.routes.places(self.address.type_name().as_str());
        LogPlaces {
            runtime: Arc::clone(runtime),
            store: store.cloned(),
            interval: LOG_INTERVAL,
            follows: Arc::clone(&self.served.follows),
        }
    }
}

impl LogJob for LogOf {
    async fn look(&mut self) -> Result<Look, LogError> {
        self.locate().await.map(Look::Read)
    }
}

/// Where a request starts to read.
enum Start {
    /// From this position on.
    At(Position),
    /// This many lines before the end.
    Tail(u32),
}

impl Start {
    /// The `cursor` or the `tail` of `params`; the first line without either.
    fn of(params: &Params) -> Result<Self, ApiProblem> {
        match (params.get("cursor"), count(params, "tail")?) {
            (Some(_), Some(_)) => Err(ApiProblem::bad_request("cursor and tail do not go together")),
            (None, Some(lines)) => Ok(Self::Tail(lines)),
            (Some(cursor), None) => Self::at("cursor", cursor),
            (None, None) => Ok(Self::At(Position::START)),
        }
    }

    /// The position `raw`, given as `name`.
    fn at(name: &str, raw: &str) -> Result<Self, ApiProblem> {
        let position = raw.parse().map(Self::At);
        position.map_err(|_| ApiProblem::bad_request(format!("{name} is no position in a log: '{raw}'")))
    }

    fn reader(self, places: LogPlaces) -> LogReader {
        match self {
            Self::At(position) => LogReader::new(places, position),
            Self::Tail(lines) => LogReader::tail(places, lines),
        }
    }
}

/// The number of lines in the parameter `name`, 1 to 1000.
fn count(params: &Params, name: &str) -> Result<Option<u32>, ApiProblem> {
    let Some(raw) = params.get(name) else { return Ok(None) };
    let lines = raw.parse().ok().filter(|lines| (1..=LOG_PAGE_MAX).contains(lines));
    lines.map(Some).ok_or_else(|| {
        ApiProblem::bad_request(format!("{name} must be a number of lines from 1 to {LOG_PAGE_MAX}: '{raw}'"))
    })
}

async fn read_log(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let params = Params::of(req.uri())?;
        let (start, limit) = (Start::of(&params)?, count(&params, "limit")?);
        if matches!(start, Start::Tail(_)) && limit.is_some() {
            return Err(ApiProblem::bad_request("tail and limit do not go together").into());
        }
        let address = container_job(&served.system, req.uri()).await?;
        let (job, at) = LogOf::find(served, address).await?;
        let mut reader = start.reader(job.places());
        Ok(json(StatusCode::OK, &log_page(&mut reader, &at, limit.unwrap_or(LOG_PAGE_MAX)).await?))
    })
    .await
}

/// Up to `limit` lines of the log of the job of `at`. A read can give fewer lines than there are, as at the change from
/// the store to the container, or none, as while it drops lines that the reader has: then the next page goes on.
async fn log_page(reader: &mut LogReader, at: &JobLog, limit: u32) -> Result<ContainerLogPage, ApiError> {
    let mut page = ContainerLogPage {
        items: Vec::new(),
        next: None,
        position: None,
        source: ContainerLogSource::None,
        cut: false,
        ended: false,
    };
    let mut more = true;
    for _ in 0..PAGE_READS {
        if !more || page.items.len() == limit as usize {
            break;
        }
        let batch = match reader.read(at, limit - page.items.len() as u32).await {
            Ok(batch) => batch,
            // What was read is good; the next page tells the failure when it stays.
            Err(_) if !page.items.is_empty() => break,
            Err(e) => return Err(failed(e)),
        };
        (page.source, page.cut, page.ended, more) = (batch.source, batch.cut, batch.ended && !batch.more, batch.more);
        page.items.extend(batch.lines.into_iter().map(line));
    }
    let position = reader.position().filter(|_| page.source != ContainerLogSource::Tail);
    page.position = position.map(|position| position.to_string());
    page.next = page.position.clone().filter(|_| more);
    Ok(page)
}

fn line(line: ReadLine) -> ContainerLogLine {
    let position = line.position.map(|position| position.to_string());
    match line.text {
        ReadText::Kept(text) => ContainerLogLine { text, stream: None, time: None, position },
        ReadText::Line(line) => ContainerLogLine {
            text: line.text,
            stream: Some(match line.stream {
                LogStream::Out => ContainerLogStream::Out,
                LogStream::Err => ContainerLogStream::Err,
            }),
            time: Some(line.time),
            position,
        },
    }
}

/// The answer to a read that failed. Its cause goes into the node's log alone, as it can name a bucket or a host.
fn failed(error: LogError) -> ApiError {
    let (problem, title, detail) = match error {
        LogError::Actors(e) => return e.into(),
        LogError::Job(why) => {
            return OpError::Store(StoreError::Corrupt(format!("the state of a container job: {why}"))).into();
        }
        LogError::Outputs(_) => {
            (problem_types::OUTPUT_STORE_UNAVAILABLE, "Output store unavailable", "The output store failed")
        }
        LogError::Runtime(_) | LogError::Follow(_) => (
            problem_types::CONTAINER_RUNTIME_UNAVAILABLE,
            "Container runtime unavailable",
            "The container runtime that has the container failed",
        ),
    };
    tracing::warn!("The read of a container's log or files failed: {error}");
    ApiProblem::new(StatusCode::SERVICE_UNAVAILABLE, problem, title, detail).into()
}

async fn stream_log(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let start = match last_event_id(req.headers())? {
            Some(last) => last,
            None => Start::of(&Params::of(req.uri())?)?,
        };
        let address = container_job(&served.system, req.uri()).await?;
        let (job, _) = LogOf::find(served, address).await?;
        let reader = start.reader(job.places());
        Ok(support::sse(log_events(reader, job)))
    })
    .await
}

/// The position in the header `Last-Event-ID`; an empty one is that of a reader without a last event.
fn last_event_id(headers: &HeaderMap) -> Result<Option<Start>, ApiProblem> {
    let Some(last) = headers.get(LAST_EVENT_ID).filter(|last| !last.is_empty()) else { return Ok(None) };
    Start::at("Last-Event-ID", &String::from_utf8_lossy(last.as_bytes())).map(Some)
}

/// The events of the log of `job`. The node's stop ends them, so that an open stream does not hold it back.
fn log_events(reader: LogReader, job: LogOf) -> impl Stream<Item = Result<Event, axum::Error>> + Send {
    futures::stream::unfold(Some((reader, job)), |state| async move {
        let (mut reader, mut job) = state?;
        let system = job.served.system.clone();
        let event = tokio::select! {
            event = reader.next(&mut job) => event?,
            () = stopped(&system) => return None,
        };
        Some(match event {
            Ok(LogEvent::Source { source, position }) => {
                let position = position.map(|position| position.to_string());
                let origin = ContainerLogOrigin { source, pinned_to: job.pinned_to.clone(), position };
                (with_id("source", &origin, &origin.position), Some((reader, job)))
            }
            Ok(LogEvent::Line(read)) => {
                let line = line(read);
                (with_id("line", &line, &line.position), Some((reader, job)))
            }
            Ok(LogEvent::End { cut }) => {
                (Event::default().event("end").json_data(ContainerLogEnd { status: job.status, cut }), None)
            }
            Err(error) => {
                tracing::warn!("The stream of the log of {} failed: {error}", job.address);
                let what = match error {
                    LogError::Outputs(_) => "the output store failed",
                    LogError::Runtime(_) => "the container runtime failed",
                    LogError::Follow(_) => "the follow of the container's log failed",
                    LogError::Actors(_) => "the actors' store failed",
                    LogError::Job(_) => "the state of the job does not read",
                };
                let failure = ContainerLogFailure { message: format!("{what}; see the node's log") };
                (Event::default().event("failed").json_data(failure), None)
            }
        })
    })
}

/// The event `kind` with `data`, and `position` as its `id`.
fn with_id(kind: &str, data: &impl Serialize, position: &Option<String>) -> Result<Event, axum::Error> {
    let event = Event::default().event(kind).json_data(data)?;
    Ok(position.iter().fold(event, |event, id| event.id(id)))
}

/// Waits until the node of `system` has stopped. One that never started serves on.
async fn stopped(system: &ActorSystem) {
    while system.state() != NodeState::Stopped {
        tokio::time::sleep(STOP_INTERVAL).await;
    }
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
