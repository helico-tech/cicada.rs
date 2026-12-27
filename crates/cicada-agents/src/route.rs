//! The routes of an agent run (ADR 0149), below `/agent-runs/{type}/{key}`: its transcript as Server-Sent Events, the
//! files that it left, and its stop. [`AgentRunRoutes`] serves them for one or more run types, with their OpenAPI
//! document. They read a run through its actor and the output store, so a node that hosts none of the runs serves them
//! too.

use std::collections::BTreeMap;
use std::sync::Arc;

use aide::axum::ApiRouter;
use aide::axum::routing::{get_with, post_with};
use aide::generate::GenContext;
use aide::openapi::Operation;
use aide::operation::{OperationInput, OperationOutput, ParamLocation, add_parameters, parameters_from_schema};
use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::sse::Event;
use axum::response::{IntoResponse, Response};
use cicada::api::agents::{AgentRunFileListView, AgentRunFileView};
use cicada::api::problem_types;
use cicada::runtime::{ActorSystem, SendResult};
use cicada::store::StoreError;
use cicada::{ActorAddress, OpError, SendOptions};
use cicada_actors::FlowStatus;
use cicada_axum::support::{self, ApiError, ApiProblem, Params, described, json, no_such_instance, run};
use cicada_axum::{ApiRoutes, Scope};
use cicada_containers::route_support::{FileBody, attachment, in_time, late_store, stopped};
use cicada_containers::{
    ArchiveSettings, ContainerSettings, OutputError, OutputErrorKind, OutputStore, clean_output_path,
};
use futures::{Stream, StreamExt};
use schemars::JsonSchema;
use serde_json::json;
use tokio::sync::Semaphore;

use crate::run::{AgentRuns, Runs, START};
use crate::transcript::{
    self, Item, Items, MAX_FOLLOWS, MAX_TRANSCRIPT_BYTES, Readers, RunState, TranscriptError, TranscriptLine,
    container_address, container_key, is_ended,
};

/// The path before `{type}/{key}`.
const ROOT: &str = "/agent-runs/";

/// The folder of a run's files in its container.
const OUT: &str = "/out/";

/// The header with which `EventSource` connects again after the last `id` it got.
const LAST_EVENT_ID: &str = "last-event-id";

/// The routes of agent runs, for programs of any language: follow a run while it works, read the files that it left,
/// and stop it. The start and the end of a run are those of every flow, at `/flows/{type}/{key}`.
///
/// | Method and path | Success | Errors |
/// | --- | --- | --- |
/// | `GET /agent-runs/{type}/{key}/transcript?from=` | 200 the events of its [transcript](AgentRuns::transcript) as Server-Sent Events, until the run has ended | 404 no such run or type; 400 a `from` or a `Last-Event-ID` that is not a whole number |
/// | `GET /agent-runs/{type}/{key}/files` | 200 the files below `/out` of the run, by path | 404 as above |
/// | `GET /agent-runs/{type}/{key}/files/content?path=` | 200 the contents of one, as an attachment | 404 as above, or no such file; 400 a `path` that leaves the folder of the run |
/// | `POST /agent-runs/{type}/{key}/stop` | 204 the agent is told to stop, or the run has ended already | 404 as above; 409 the run has not asked for its container yet |
///
/// Name the run types of the host with [`runs`](Self::runs). A node that hosts none of a type still serves its runs:
/// name them with [`runs_elsewhere`](Self::runs_elsewhere), with the output store that the runner writes to. The first
/// three routes are a `503` on a node that names no store. For the runs of one type, [`AgentRuns::routes`] is shorter.
///
/// **Tokens.** Under `serve` with tokens the three reads take a `read` or a `worker` token, and the stop a `worker` or
/// an `operator` token. A `worker` token that is limited to types reaches the runs of a type that it calls and that
/// another program hosts (ADR 0146). A browser's `EventSource` sends no `Authorization` header: a page reads the stream
/// with `fetch`, or through a server of its own.
///
/// **The transcript.** A node follows the container of a run itself only when it hosts the type of the container.
/// Another node reads the stored log, so an event comes within about two intervals of the archiver, 4 seconds by
/// default, and no `delta` comes.
///
/// - Each event is `event: event` with `id: <seq>` and the event's line as its `data`, in `seq` order. Its text comes
///   from the agent (tool answers, web pages): a page shows it as plain text.
/// - It starts at `?from=<seq>` (1 without it); a `Last-Event-ID` header, which `EventSource` sends when it connects
///   again, wins: the stream starts after it.
/// - When the run's transcript file is over [`MAX_TRANSCRIPT_BYTES`], one `event: notice` with `{"message": …}` and no
///   `id` comes before the events of the stored log.
/// - At the transcript's end comes `event: end` with `{}`, and the response ends; with `{"cut": true}` when the node
///   knows that events are missing ([`Transcript::is_cut`](crate::Transcript::is_cut)). A reader that then connects
///   again reads the whole file each time.
/// - A failure is `event: failed` with `{"message": …}`, and the response ends: connect again from the last `id`. A
///   failed lookup of the run in the actors' store is a `200` with that one event. The message names only the kind of
///   failure, as the error can name a bucket or a database: that goes to the node's log, with the run. The messages of
///   `notice` and `failed` are for people and may change.
/// - A comment `keep-alive` follows each 15 seconds without output. A response that ends without `end`, as when the
///   node stops, is not the end of the transcript.
///
/// **The files** are those that the run's agent left below `/out`; they are stored when it ends. A `path` is relative
/// to that folder: `report.json` is `/out/report.json`.
///
/// **The stop** sends [`Stop`](cicada_containers::ContainerMsg::Stop) to the run's container. The run then ends on its
/// usual path, with a [`RunEnd`](crate::RunEnd) whose outcome is `stopped`. While the image of the agent is pulled the
/// stop waits for the pull. Then the container starts all the same and is stopped right after: a short command can have
/// done all its work, and the run still ends `stopped`. A run that waits for a permit, a place or a runner has no
/// container to stop, a `409` `agent-run-not-started`: try again, or cancel it at `POST /flows/{type}/{key}/cancel`,
/// which ends it `cancelled` without a [`RunEnd`](crate::RunEnd).
///
/// The errors are the problem documents of `cicada-axum`; the bodies are in [`cicada::api::agents`]. An `App` of
/// `cicada-app` takes the routes with `App::routes`, behind its token check, and describes them in its
/// `GET /openapi.json`. A host with a server of its own merges them, and its own authentication must cover them:
///
/// ```
/// use cicada_agents::{AgentRunRoutes, AgentRuns, Runs};
///
/// # fn example<R: Runs, S: Runs>(coders: &AgentRuns<R>, reviewers: &AgentRuns<S>, system: cicada::ActorSystem) {
/// let routes = AgentRunRoutes::new().runs(coders).runs(reviewers).build(system.clone());
/// let router = cicada_axum::actor_api(system).merge(routes); // .layer(your_auth_layer)
/// # let _: axum::Router = router;
/// # }
/// ```
#[derive(Default)]
pub struct AgentRunRoutes {
    runs: BTreeMap<&'static str, Named>,
}

/// The runs of one type.
struct Named {
    /// The type name of their containers.
    containers: &'static str,
    /// What reads their transcripts and files; none on a node without their store.
    readers: Option<Readers>,
}

impl AgentRunRoutes {
    /// Routes for no run type yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Serves `runs`. Call [`AgentRuns::archiver`] first: this copies its interval.
    pub fn runs<R: Runs>(mut self, runs: &AgentRuns<R>) -> Self {
        self.runs.insert(R::TYPE, Named { containers: R::CONTAINER_TYPE, readers: Some(runs.readers()) });
        self
    }

    /// Serves the runs of `R`, which only other nodes or workers host, with their containers under `settings` and their
    /// outputs in `outputs`: those that the host of the runs gave [`AgentRuns::new`]. Without `outputs` a run can be
    /// stopped, and its transcript and files are a `503`.
    pub fn runs_elsewhere<R: Runs>(
        mut self,
        settings: &ContainerSettings,
        outputs: Option<Arc<dyn OutputStore>>,
    ) -> Self {
        let follows = Arc::new(Semaphore::new(MAX_FOLLOWS));
        let interval = ArchiveSettings::new().interval;
        let readers =
            outputs.map(|outputs| Readers::new::<R>(None, outputs, settings.prefix.clone(), interval, follows));
        self.runs.insert(R::TYPE, Named { containers: R::CONTAINER_TYPE, readers });
        self
    }

    /// The routes on `system`, for `App::routes` or to merge into a router.
    pub fn build(mut self, system: ActorSystem) -> ApiRoutes {
        let hosted = system.hosted_types();
        for named in self.runs.values_mut() {
            if let Some(readers) = &mut named.readers
                && !hosted.iter().any(|hosted| hosted.as_str() == named.containers)
            {
                // The containers are on the machine of another node or worker.
                readers.places.runtime = None;
            }
        }
        let mut document = support::empty_document();
        let served = Arc::new(Served { system, runs: self.runs });
        let router = routes().finish_api(&mut document).with_state(served);
        ApiRoutes::new(router, support::secure(document, problem_types::ALL))
    }
}

/// What the handlers share.
struct Served {
    system: ActorSystem,
    runs: BTreeMap<&'static str, Named>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct AgentRunPath {
    /// The type of the runs, e.g. `cicada.agent-run`.
    r#type: String,
    /// The run's key: one name, percent-encoded, e.g. `scan-42`.
    key: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct TranscriptQuery {
    /// The `seq` of the first event to give; 1 by default.
    from: Option<u64>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct TranscriptHeaders {
    /// The `id` of the last event read, to go on after it; it wins over `from`.
    #[serde(rename = "Last-Event-ID")]
    #[schemars(extend("type" = "string"))] // absent and never null, as `aide` writes it for a query
    last_event_id: Option<String>,
}

impl OperationInput for TranscriptHeaders {
    fn operation_input(ctx: &mut GenContext, operation: &mut Operation) {
        let schema = ctx.schema.subschema_for::<Self>();
        let schema = ctx.resolve_schema(&schema).clone();
        let headers = parameters_from_schema(ctx, schema, ParamLocation::Header);
        add_parameters(ctx, operation, headers);
    }
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct AgentRunFileQuery {
    /// The path of the file below `/out` of the run, as the list of files has it, e.g. `report.json`. An absolute path
    /// and one with `..` or a control character are refused.
    path: String,
}

/// The `text/event-stream` body of a transcript.
struct TranscriptEventStream;

/// Every event of the stream but `failed`, as they are framed on the wire.
const TRANSCRIPT_EXAMPLE: &str = concat!(
    "id: 1\nevent: event\ndata: {\"seq\":1,\"time\":\"2026-12-12T10:00:00.000Z\",\"kind\":\"thought\",",
    "\"text\":\"Read the tests first\"}\n\n",
    ": keep-alive\n\n",
    "event: end\ndata: {}\n\n",
);

impl OperationOutput for TranscriptEventStream {
    type Inner = String;

    fn operation_response(_ctx: &mut GenContext, _operation: &mut Operation) -> Option<aide::openapi::Response> {
        Some(support::event_stream_response(
            TRANSCRIPT_EXAMPLE,
            "Server-Sent Events, UTF-8, each ending in a blank line. `event: event` with an event of the agent as \
             data, the JSON object as the agent wrote it, and its `seq` as `id`; the numbers rise, and some can be \
             left out. `event: notice` with `data: {\"message\":\"…\"}` and no `id`: the events after it come from the \
             stored log, where a long one is cut. `event: end` with `data: {}`: the run has ended, and no event is \
             known to be missing; the body ends. `event: end` with `data: {\"cut\":true}`: the run has ended, and \
             events are missing: the stored log reached its cap or stops before the last event, the outputs of the run \
             were removed, or this node does not read the output store of the runner; the body ends, and to connect \
             again to this node gives no more. `event: failed` with `data: {\"message\":\"…\"}`: this node could not \
             read on; the body ends, connect again from the last `id`. `: keep-alive` comments follow each 15 seconds \
             without output. A body that ends without `end`, as when the node stops, is not the end of the transcript.",
        ))
    }
}

/// A program that starts a run with its `worker` token reads and stops it with that token too. A `read` token reads
/// all.
fn routes() -> ApiRouter<Arc<Served>> {
    ApiRouter::new()
        .api_route(
            "/agent-runs/{type}/{key}/transcript",
            get_with(transcript, |op| {
                described(
                    op,
                    &[Scope::Read, Scope::Worker],
                    "streamAgentRunTranscript",
                    "What an agent run did, as Server-Sent Events: the events so far, then each new one until the run \
                     has ended. It is live on a node that hosts the containers of the runs, and a few seconds behind \
                     on another. 404 no-such-type when this node does not serve runs of the type. 503 \
                     output-store-unavailable when it has no output store.",
                )
                .input::<(Path<AgentRunPath>, Query<TranscriptQuery>, TranscriptHeaders)>()
                .response::<200, TranscriptEventStream>()
            }),
        )
        .api_route(
            "/agent-runs/{type}/{key}/files",
            get_with(files, |op| {
                described(
                    op,
                    &[Scope::Read, Scope::Worker],
                    "listAgentRunFiles",
                    "The files that an agent run left in its folder /out, such as its result, its transcript and its \
                     patch. They are stored when the agent ends. The list is empty for a run that left none, and after \
                     its files were removed for their age. 404 no-such-type when this node does not serve runs of the \
                     type. 503 output-store-unavailable when the output store does not answer or this node has none.",
                )
                .input::<Path<AgentRunPath>>()
                .response::<200, Json<AgentRunFileListView>>()
            }),
        )
        .api_route(
            "/agent-runs/{type}/{key}/files/content",
            get_with(download, |op| {
                described(
                    op,
                    &[Scope::Read, Scope::Worker],
                    "downloadAgentRunFile",
                    "The contents of one file of an agent run. The path is a query parameter, as given by the list of \
                     files. 404 no-such-file when the store has no such file of the run. 503 output-store-unavailable \
                     when the output store does not answer or this node has none.",
                )
                .input::<(Path<AgentRunPath>, Query<AgentRunFileQuery>)>()
                .response::<200, FileBody>()
            }),
        )
        .api_route(
            "/agent-runs/{type}/{key}/stop",
            post_with(stop, |op| {
                described(
                    op,
                    &[Scope::Worker],
                    "stopAgentRun",
                    "Stops the agent of a run. The run then ends with the outcome stopped, its files and its costs \
                     included; wait for that at GET /flows/{type}/{key}. While the image of the agent is pulled the \
                     stop waits for the pull: the container then still starts and is stopped right after, so a short \
                     command can have done all its work. A run that has ended, or is being cancelled, stays as it is. \
                     409 agent-run-not-started when the run has not asked for its container yet, as while it waits for \
                     a permit or for a runner: try again, or cancel it.",
                )
                .input::<Path<AgentRunPath>>()
                .response_with::<204, (), _>(|r| {
                    r.description("The agent is told to stop, or there is nothing left to stop.")
                })
            }),
        )
}

impl Served {
    /// The run that `uri` addresses, and what this node knows of its type. A `404` for a type that is not served.
    fn find(&self, uri: &Uri) -> Result<(ActorAddress, &Named), ApiProblem> {
        let address = support::address(uri, ROOT)?;
        let name = address.type_name();
        let named = self.runs.get(name.as_str()).ok_or_else(|| {
            let why = format!("This node does not serve agent runs of the type {name}");
            ApiProblem::new(StatusCode::NOT_FOUND, problem_types::NO_SUCH_TYPE, "No such type of agent runs", why)
        })?;
        Ok((address, named))
    }

    /// The state of the run at `address`; a `404` when it does not exist.
    async fn state(&self, address: &ActorAddress) -> Result<RunState, ApiError> {
        let run = self.system.get_actor(address).await?.ok_or_else(|| no_such_instance(address))?;
        serde_json::from_value(run.state).map_err(|why| corrupt(address, why))
    }
}

impl Named {
    /// What reads the transcripts and the files; a `503` on a node without their store.
    fn readers(&self) -> Result<&Readers, ApiProblem> {
        self.readers.as_ref().ok_or_else(|| {
            no_store("This node has no output store for agent runs: give it the one that their runner writes to")
        })
    }
}

fn no_store(why: &str) -> ApiProblem {
    let problem = problem_types::OUTPUT_STORE_UNAVAILABLE;
    ApiProblem::new(StatusCode::SERVICE_UNAVAILABLE, problem, "Output store unavailable", why)
}

/// The answer for a run whose saved state does not read.
fn corrupt(address: &ActorAddress, why: impl std::fmt::Display) -> ApiError {
    OpError::Store(StoreError::Corrupt(format!("{address} is no agent run's state: {why}"))).into()
}

/// The answer of the output store, whose failure is a `503`. Its cause goes into the node's log alone, as it can name a
/// bucket or a host.
async fn answered<T>(run: &ActorAddress, read: impl Future<Output = Result<T, OutputError>>) -> Result<T, ApiError> {
    in_time(read, late_store).await.map_err(|error| {
        tracing::warn!(%run, "The read of an agent run's files failed: {error}");
        no_store("The output store failed").into()
    })
}

async fn transcript(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let (address, named) = served.find(req.uri())?;
        let from = from_seq(req.uri(), req.headers())?;
        let readers = named.readers()?.clone();
        match transcript::read(readers, &served.system, address.clone(), from).await {
            Ok(Some(lines)) => Ok(support::sse(events(served.system.clone(), address, lines.into_items()))),
            Ok(None) => Err(no_such_instance(&address).into()),
            // The lookup failed: a `200` that ends at once, so `EventSource` connects again rather than give up.
            Err(error) => Ok(support::sse(futures::stream::once(async move { Ok(failed(&address, &error)) }))),
        }
    })
    .await
}

/// The first `seq` to give: after a `Last-Event-ID`, else `from`, else 1.
fn from_seq(uri: &Uri, headers: &HeaderMap) -> Result<u64, ApiProblem> {
    if let Some(last) = headers.get(LAST_EVENT_ID) {
        let last: Option<u64> = last.to_str().ok().and_then(|text| text.parse().ok());
        let last = last.ok_or_else(|| ApiProblem::bad_request("Last-Event-ID is not a whole number"))?;
        return Ok(last.saturating_add(1));
    }
    match Params::of(uri)?.get("from") {
        Some(from) => from.parse().map_err(|_| ApiProblem::bad_request("from is not a whole number")),
        None => Ok(1),
    }
}

/// The events of `items`: each line as an `event` with its `seq` as `id`, an oversized transcript file as a `notice`,
/// then `end` at its end, which says when events are missing, or `failed` for its error, logged with the run's
/// `address`; the transcript is dropped with the last one. The node's stop ends them, so that an open stream does not
/// hold it back.
fn events(
    system: ActorSystem,
    address: ActorAddress,
    items: Items,
) -> impl Stream<Item = Result<Event, axum::Error>> + Send {
    futures::stream::unfold(Some((system, address, items)), |state| async move {
        let (system, address, mut items) = state?;
        let item = tokio::select! {
            item = items.next() => item,
            () = stopped(&system) => return None,
        };
        let (event, more) = match item {
            Some(Ok(Item::Line(line))) => (event(&line), true),
            Some(Ok(Item::Oversized(size))) => (notice(size), true),
            Some(Ok(Item::Cut)) => (Event::default().event("end").data(r#"{"cut":true}"#), false),
            Some(Err(error)) => (failed(&address, &error), false),
            None => (Event::default().event("end").data("{}"), false),
        };
        Some((Ok(event), more.then_some((system, address, items))))
    })
}

/// The `event` of one line.
fn event(line: &TranscriptLine) -> Event {
    Event::default().id(line.seq.to_string()).event("event").data(&line.line)
}

/// The `notice` that the transcript file of `size` bytes is over the cap, for a person reading the page. It has no
/// `id`, so `EventSource` keeps the last event's.
fn notice(size: u64) -> Event {
    let message = format!(
        "the run's transcript file is {size} bytes, more than the {MAX_TRANSCRIPT_BYTES} a node reads: from here on \
         the events come from the stored log, where a long event is cut"
    );
    Event::default().event("notice").data(json!({ "message": message }).to_string())
}

/// The `failed` event of `error` (not `error`, which `EventSource` fires itself): only the kind of failure, as the
/// error's text can name a store's bucket or database; the error itself goes to the log, with the run at `address`.
fn failed(address: &ActorAddress, error: &TranscriptError) -> Event {
    let runs = address.type_name().as_str();
    if matches!(error, TranscriptError::Actors(OpError::Store(StoreError::Unavailable(_)))) {
        tracing::warn!(runs, run = %address, %error, "a run's transcript failed: the actors' store is unavailable");
    } else {
        tracing::error!(runs, run = %address, %error, "a run's transcript failed");
    }
    let data = json!({"message": format!("{}; see the node's log", kind(error))});
    Event::default().event("failed").data(data.to_string())
}

/// The kind of `error`, for a person reading the page.
fn kind(error: &TranscriptError) -> &'static str {
    match error {
        TranscriptError::Outputs(_) => "the output store failed",
        TranscriptError::Runtime(_) => "the container runtime failed",
        TranscriptError::Follow(_) => "the follow of the container's log failed",
        TranscriptError::Actors(_) => "the actors' store failed",
        TranscriptError::Run(_) => "the run could not be read",
    }
}

/// The name of the outputs of the run at `address` with `state`; `None` before it has a container.
fn outputs_of(address: &ActorAddress, state: &RunState, readers: &Readers) -> Result<Option<String>, ApiError> {
    let key = container_key(state).map_err(|why| corrupt(address, why))?;
    Ok(key.map(|key| format!("{}{key}", readers.prefix)))
}

async fn files(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let (address, named) = served.find(req.uri())?;
        let readers = named.readers()?;
        let state = served.state(&address).await?;
        let stored = match outputs_of(&address, &state, readers)? {
            Some(name) => answered(&address, readers.outputs.files(&name)).await?,
            None => Vec::new(),
        };
        // Beside `/out` is the record of the run, which is Cicada's own (ADR 0104).
        let items = stored.iter().filter_map(|file| {
            Some(AgentRunFileView { path: file.path.strip_prefix(OUT)?.to_owned(), size: file.size })
        });
        Ok(json(StatusCode::OK, &AgentRunFileListView { items: items.collect(), complete: is_ended(&state) }))
    })
    .await
}

async fn download(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let path = file_path(&Params::of(req.uri())?)?;
        let (address, named) = served.find(req.uri())?;
        let readers = named.readers()?;
        let state = served.state(&address).await?;
        let file = match outputs_of(&address, &state, readers)? {
            Some(name) => answered(&address, readers.outputs.open_file(&name, &path)).await?,
            None => None,
        };
        let file = file.ok_or_else(|| {
            let hint = if is_ended(&state) { "" } else { ": the files of a run are stored when its agent ends" };
            let why = format!("No file {path} of {address} is stored here{hint}");
            ApiProblem::new(StatusCode::NOT_FOUND, problem_types::NO_SUCH_FILE, "No such file", why)
        })?;
        Ok(attachment(file, address.to_string()))
    })
    .await
}

/// The absolute path of the file that `path` names below the folder of the run; a `400` for one that leaves it.
fn file_path(params: &Params) -> Result<String, ApiProblem> {
    let below = params.get("path").ok_or_else(|| ApiProblem::bad_request("path is required: that of a file"))?;
    if below.starts_with('/') {
        let why = format!("path: {below:?} is absolute; give the path below /out, such as report.json");
        return Err(ApiProblem::bad_request(why));
    }
    let clean = clean_output_path(&format!("{OUT}{below}")).and_then(|path| {
        let inside = path.starts_with(OUT);
        let empty = || OutputError::new(OutputErrorKind::Invalid, format!("{below:?} names no file"));
        inside.then_some(path).ok_or_else(empty)
    });
    clean.map_err(|e| ApiProblem::bad_request(format!("path: {}", e.message)))
}

async fn stop(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let (address, named) = served.find(req.uri())?;
        let state = served.state(&address).await?;
        // A run that is being cancelled has stopped its container already.
        if state.status != FlowStatus::Running {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        let key = container_key(&state).map_err(|why| corrupt(&address, why))?;
        let Some(key) = key.filter(|_| state.journal.iter().any(|entry| entry.id() == START)) else {
            let why = format!(
                "{address} has not asked for its container yet, so there is nothing to stop: try again, or cancel the \
                 run with POST /flows/{address}/cancel"
            );
            let problem = problem_types::AGENT_RUN_NOT_STARTED;
            return Err(ApiProblem::new(StatusCode::CONFLICT, problem, "Agent run not started", why).into());
        };
        let container = container_address(named.containers, &key).map_err(|why| corrupt(&address, why))?;
        match served.system.send_message(&container, "Stop", json!({}), SendOptions::new()).await? {
            // The start made it, so one that is not there has ended and was removed: the run is about to end.
            SendResult::Accepted(_) | SendResult::Duplicate(_) | SendResult::NoSuchInstance => {}
            refused => return Err(corrupt(&address, format!("its container refused Stop: {refused:?}"))),
        }
        Ok(StatusCode::NO_CONTENT.into_response())
    })
    .await
}
