//! Flow runs over HTTP (ADR 0122): [`flow_routes`], which a host merges next to the actor API, with their OpenAPI
//! document. A run is an actor, so the routes create it, send it the messages of [`FlowMsg`] and read its state, for
//! every registered type whose contract is a flow's; the node needs no Rust type of it. The routes that list and count
//! the runs are in `list.rs`.

use std::ops::ControlFlow;
use std::time::Duration;

use aide::axum::ApiRouter;
use aide::axum::routing::{get_with, post_with};
use aide::openapi::ReferenceOr;
use aide::transform::TransformOperation;
use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{StatusCode, Uri};
use axum::response::Response;
use cicada::api::flows::{
    FLOW_RUN_CONFLICT, FlowRunView, MAX_FLOW_RUN_WAIT, RetryFlowRunResponse, SignalFlowRunRequest, StartFlowRunRequest,
    StartFlowRunResponse,
};
use cicada::api::{SendResponse, problem_types};
use cicada::message;
use cicada::projection::Projection;
use cicada::runtime::wait::Wait;
use cicada::runtime::{ActorApiError, ActorSnapshot, ActorSystem, NodeState};
use cicada::store::StoreError;
use cicada::time::parse_duration;
use cicada::{ActorAddress, CreateOptions, OpError, SendOptions};
use cicada_axum::support::{self, ApiError, ApiProblem, Params, described, json, no_such_instance, run};
use cicada_axum::{ApiRoutes, Scope};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use super::{FlowMsg, FlowState, FlowStatus, is_flow, list};
use crate::flow_runs::FlowRuns;

/// The path before `{type}/{key}`.
const ROOT: &str = "/flows/";

/// The largest request body, as that of the actor API by default.
const MAX_BODY: usize = cicada_axum::DEFAULT_MAX_REQUEST_BODY_BYTES;

/// The routes of flow runs on `system`: a caller of any language starts, reads, signals, cancels and retries a run by
/// the flow's type name and the run's key. They work for every flow type that is registered, also one that only a
/// worker hosts.
///
/// | Method and path | Success | Errors |
/// | --- | --- | --- |
/// | `PUT /flows/{type}/{key}` body `{input}` | 201 started, 200 it existed and keeps its input | 422 an input that does not fit the registered contract |
/// | `GET /flows/{type}/{key}?wait=30s&retries=1` | 200 the run, once it ended or the wait is over | 400 a wait of more than 60 s |
/// | `POST /flows/{type}/{key}/signals` body `{name, value, id?}` | 202, 200 a repeated id | 409 the run has ended, 422 a name or a value that no run takes |
/// | `POST /flows/{type}/{key}/cancel` | 202, also for a run that has ended | |
/// | `POST /flows/{type}/{key}/retry` | 202 | 409 the run has not failed, or cannot be retried |
/// | `GET /flows?type=&prefix=&label=&parent=&status=&startedSince=&startedUntil=&endedSince=&order=&cursor=&limit=` | 200 the runs of every flow, newest first | 404 the node declares no [`FlowRuns`], 409 a cursor from before an upgrade |
/// | `GET /flows/stats?type=&prefix=&label=&startedSince=&startedUntil=` | 200 the runs of every flow, counted by type and status | 404 the node declares no [`FlowRuns`] |
/// | `GET /flows/types` | 200 every registered flow, with the JSON Schema of its input | |
///
/// Those of one run are a `404` for a type that is not registered or is no flow, and all but the start for a run that
/// does not exist. The errors are the problem documents of `cicada-axum`; the bodies are in [`cicada::api::flows`].
/// Under `serve` with tokens a `read` token is enough for the reads, and a `worker` token for all but the list and the
/// counts.
///
/// The list and the counts read the projection [`FlowRuns`], which the host declares with `project(FlowRuns)`; without
/// it this function logs a warning. `complete` in their answers is false while the node still builds the list.
///
/// An `App` of `cicada-app` takes them with `App::routes(cicada_actors::flow_routes)`, behind its token check, and
/// describes them in its `GET /openapi.json`. A host with a server of its own merges them, and its own authentication
/// must cover them, as they start work; with [`cicada_axum::actor_api_documenting`] its document has them too:
///
/// ```
/// # fn example(system: cicada::ActorSystem) -> axum::Router {
/// cicada_axum::actor_api(system.clone()).merge(cicada_actors::flow_routes(system)) // .layer(your_auth_layer)
/// # }
/// ```
pub fn flow_routes(system: ActorSystem) -> ApiRoutes {
    if system.projection(FlowRuns::NAME).is_none() {
        tracing::warn!(
            "The flow routes are served without the list of flow runs, so GET /flows and GET /flows/stats answer 404: \
             declare it with `.project(cicada_actors::FlowRuns)`"
        );
    }
    let mut document = support::empty_document();
    let router = routes().merge(list::routes()).finish_api(&mut document).with_state(system);
    let types: Vec<&str> = problem_types::ALL.iter().copied().chain([FLOW_RUN_CONFLICT]).collect();
    ApiRoutes::new(router, support::secure(document, &types))
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct FlowRunPath {
    /// The flow's type name, e.g. `flows.onboarding`.
    r#type: String,
    /// The run's key: one name, percent-encoded, e.g. `user-42` or `jan%40example.com`.
    key: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct FlowRunQuery {
    /// How long the answer may wait for the run's end, e.g. `30s` or `PT30S`, at most 60 s; none by default.
    wait: Option<String>,
    /// Only with `wait`: an end counts once the run was retried this often. Give the `retries` of a retry's answer, or
    /// the wait may return the failure from before it.
    retries: Option<u32>,
}

/// Those of one run take a `worker` token (ADR 0122): one can create and send to any actor and leases turns
/// with their state, so they give it nothing new. The read takes a `read` token too, as every route that reads (ADR 0126).
fn routes() -> ApiRouter<ActorSystem> {
    ApiRouter::new()
        .api_route(
            "/flows/{type}/{key}",
            get_with(read, |op| {
                described(
                    op,
                    &[Scope::Read, Scope::Worker],
                    "getFlowRun",
                    "A flow run: its status, its output or failure, and what it waits for. With wait, the answer comes \
                     when the run has ended, or with the run as it is when that time is over or the node stops: look \
                     at status, and ask again.",
                )
                .input::<(Path<FlowRunPath>, Query<FlowRunQuery>)>()
                .response::<200, Json<FlowRunView>>()
            })
            .put_with(start, |op| {
                described(
                    op,
                    &[Scope::Worker],
                    "startFlowRun",
                    "Starts a flow run with an input, which must match the flow's registered contract. A run that \
                     exists goes on as it is, and the input is not used.",
                )
                .input::<(Path<FlowRunPath>, Json<StartFlowRunRequest>)>()
                .with(optional_body)
                .response_with::<201, Json<StartFlowRunResponse>, _>(|r| r.description("Started."))
                .response_with::<200, Json<StartFlowRunResponse>, _>(|r| {
                    r.description("It existed, and keeps the input it was started with.")
                })
            }),
        )
        .api_route(
            "/flows/{type}/{key}/signals",
            post_with(signal, |op| {
                described(
                    op,
                    &[Scope::Worker],
                    "signalFlowRun",
                    "Sends a run a signal, which it keeps until it waits for one of that name. 409 when the run has \
                     ended. Idempotent on its id.",
                )
                .input::<(Path<FlowRunPath>, Json<SignalFlowRunRequest>)>()
                .response_with::<202, Json<SendResponse>, _>(|r| r.description("Accepted."))
                .response_with::<200, Json<SendResponse>, _>(|r| r.description("That id was already accepted."))
            }),
        )
        .api_route(
            "/flows/{type}/{key}/cancel",
            post_with(cancel, |op| {
                described(
                    op,
                    &[Scope::Worker],
                    "cancelFlowRun",
                    "Asks a run to stop: it cleans up and is then cancelled. A run that has ended keeps its end.",
                )
                .input::<Path<FlowRunPath>>()
                .response_with::<202, Json<SendResponse>, _>(|r| r.description("Accepted."))
            }),
        )
        .api_route(
            "/flows/{type}/{key}/retry",
            post_with(retry, |op| {
                described(
                    op,
                    &[Scope::Worker],
                    "retryFlowRun",
                    "Runs a failed run again from where it failed. 409, with the reason, when it has not failed or \
                     cannot be retried.",
                )
                .input::<Path<FlowRunPath>>()
                .response_with::<202, Json<RetryFlowRunResponse>, _>(|r| r.description("Accepted."))
            }),
        )
}

/// The body of `op` may be left out; `aide` marks every body as required.
fn optional_body(mut op: TransformOperation<'_>) -> TransformOperation<'_> {
    if let Some(ReferenceOr::Item(body)) = &mut op.inner_mut().request_body {
        body.required = false;
    }
    op
}

// ---- handlers ----

async fn start(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let address = flow_run(&system, req.uri()).await?;
        let StartFlowRunRequest { input } = support::body(req, MAX_BODY).await?.unwrap_or_default();
        let state = serde_json::to_value(FlowState::<Value>::new(input)).expect("a state of JSON encodes");
        let created = support::create(&system, &address, state, CreateOptions::new())
            .await
            .map_err(|e| about_input(&address, e))?;
        // The create and the `Continue` are two commits, so a start can end between them: the next one goes on there.
        if created || never_began(&system, &address).await? {
            send(&system, &address, &FlowMsg::Continue, SendOptions::new()).await?;
        }
        let status = if created { StatusCode::CREATED } else { StatusCode::OK };
        Ok(json(status, &StartFlowRunResponse { run: address, created }))
    })
    .await
}

async fn read(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let address = flow_run(&system, req.uri()).await?;
        let params = Params::of(req.uri())?;
        let wait = params.get("wait").map(wait_of).transpose()?;
        let retries = params.get("retries").map(retries_of).transpose()?.unwrap_or(0);
        if let Some(wait) = wait
            && let Some(run) = ended(&system, &address, wait, retries).await
        {
            return Ok(json(StatusCode::OK, &view(run)?));
        }
        let run = existing(&system, &address).await?;
        Ok(json(StatusCode::OK, &view(run)?))
    })
    .await
}

async fn signal(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let address = flow_run(&system, req.uri()).await?;
        let body: SignalFlowRunRequest = support::body(req, MAX_BODY)
            .await?
            .ok_or_else(|| ApiProblem::bad_request(r#"A signal needs a body: {"name": ..., "value": ...}"#))?;
        let message = FlowMsg::signal(body.name, &body.value)
            .map_err(|e| support::unprocessable(problem_types::INVALID_PAYLOAD, "Invalid signal", e.to_string()))?;
        let status = state(&existing(&system, &address).await?)?.status;
        // One that is known is a repeat, which the send answers: the run may have ended because of it.
        let repeated = match &body.id {
            Some(id) => system.status(id).await?.is_some(),
            None => false,
        };
        if status.is_ended() && !repeated {
            return Err(conflict(format!("{address} is {} and takes no more signals", status.name())).into());
        }
        let options = SendOptions { id: body.id, ..SendOptions::new() };
        let (status, sent) = send(&system, &address, &message, options).await?;
        Ok(json(status, &sent))
    })
    .await
}

async fn cancel(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let address = flow_run(&system, req.uri()).await?;
        let (status, sent) = send(&system, &address, &FlowMsg::Cancel, SendOptions::new()).await?;
        Ok(json(status, &sent))
    })
    .await
}

async fn retry(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let address = flow_run(&system, req.uri()).await?;
        let state = state(&existing(&system, &address).await?)?;
        if let Some(refusal) = state.retry_refusal(&address) {
            return Err(conflict(refusal).into());
        }
        let (status, sent) = send(&system, &address, &FlowMsg::Retry, SendOptions::new()).await?;
        let retries = state.retries.saturating_add(1);
        Ok(json(status, &RetryFlowRunResponse { id: sent.id, deliver_at: sent.deliver_at, retries }))
    })
    .await
}

// ---- what they share ----

/// The run that `uri` addresses, whose type is registered and is a flow's. A `404` otherwise.
async fn flow_run(system: &ActorSystem, uri: &Uri) -> Result<ActorAddress, ApiError> {
    let address = support::address(uri, ROOT)?;
    let name = address.type_name();
    let registered = system.types().await?.into_iter().find(|t| t.name() == name);
    let why = match registered {
        None => format!("No registered type {name}"),
        Some(found) if is_flow(&found.contract) => return Ok(address),
        Some(_) => format!("The type {name} is no flow"),
    };
    Err(ApiProblem::new(StatusCode::NOT_FOUND, problem_types::NO_SUCH_TYPE, "No such flow", why).into())
}

/// The run at `address`; a `404` when it does not exist.
async fn existing(system: &ActorSystem, address: &ActorAddress) -> Result<ActorSnapshot, ApiError> {
    Ok(system.get_actor(address).await?.ok_or_else(|| no_such_instance(address))?)
}

/// Whether no turn of the run at `address`, which exists, has begun it and no message is there that will: a start ended
/// before its `Continue`. A run that began has an armed message or an entry in its journal, or has ended.
async fn never_began(system: &ActorSystem, address: &ActorAddress) -> Result<bool, ApiError> {
    // Read before the state: a `Continue` that is gone here has left its mark there.
    let pending = system.mailbox(address, None, cicada_axum::MAX_PAGE_SIZE).await?;
    let begins = |kind: &str| matches!(kind, "Continue" | "Start");
    if pending.is_some_and(|page| page.items.iter().any(|m| begins(&m.message.message_type))) {
        return Ok(false);
    }
    let state = state(&existing(system, address).await?)?;
    Ok(state.status == FlowStatus::Running && state.armed.is_none() && state.journal.is_empty())
}

/// The run at `address` once it has ended with at least `retries` retries; `None` when `wait` passed, the node stops or
/// the run cannot be read, so that a read without a wait gives the answer. It holds nothing between two reads, and ends
/// with the request.
async fn ended(system: &ActorSystem, address: &ActorAddress, wait: Duration, retries: u32) -> Option<ActorSnapshot> {
    let stopping = || matches!(system.state(), NodeState::Stopping | NodeState::Stopped);
    let read = || async {
        // A store that is closed answers no more, and a wait would ask it again.
        if stopping() { Ok(None) } else { system.get_actor(address).await.map_err(ActorApiError::from) }
    };
    let judge = |run: Option<ActorSnapshot>| match run {
        None => ControlFlow::Break(None),
        Some(run) => match state(&run) {
            Ok(state) if !state.status.is_ended() || state.retries < retries => ControlFlow::Continue(String::new()),
            _ => ControlFlow::Break(Some(run)),
        },
    };
    Wait::new(wait).poll(String::new(), read, judge).await.ok().flatten()
}

/// Sends the run at `address` one of its messages.
async fn send(
    system: &ActorSystem,
    address: &ActorAddress,
    message: &FlowMsg,
    options: SendOptions,
) -> Result<(StatusCode, SendResponse), ApiError> {
    let encoded = message::encode(message).expect("a flow's message encodes");
    support::deliver(system, address, &encoded.message_type, encoded.payload, options).await
}

/// The state of `run`, whose type is a flow's; one that does not decode is corrupt.
fn state(run: &ActorSnapshot) -> Result<FlowState<Value, Value>, ApiError> {
    FlowState::deserialize(&run.state)
        .map_err(|e| OpError::Store(StoreError::Corrupt(format!("{} is no flow run's state: {e}", run.address))).into())
}

/// `run` as the wire has it.
fn view(run: ActorSnapshot) -> Result<FlowRunView, ApiError> {
    let state = state(&run)?;
    let mut view = FlowRunView::new(run.address, state.status.into(), run.created_at);
    view.waiting = state.open_wait().map(|wait| wait.id().to_owned());
    view.not_retryable = state.not_retryable(&view.run);
    view.labels = run.labels;
    view.parent = run.parent;
    view.output = state.output;
    view.failure = state.failure;
    view.ended_at = state.ended_at;
    view.retries = state.retries;
    Ok(view)
}

/// A refused create, as the caller sees it: all it gave is the input.
fn about_input(run: &ActorAddress, error: ApiError) -> ApiError {
    match error {
        ApiError::Problem(mut problem) if problem.problem_type == problem_types::INVALID_STATE => {
            problem.title = "Invalid input";
            let flow = run.type_name();
            problem.detail =
                format!("The input does not fit the contract of {flow}, as `input` of its state: {}", problem.detail);
            problem.into()
        }
        error => error,
    }
}

fn conflict(why: String) -> ApiProblem {
    ApiProblem::new(StatusCode::CONFLICT, FLOW_RUN_CONFLICT, "The run's status does not allow it", why)
}

fn wait_of(raw: &str) -> Result<Duration, ApiProblem> {
    let wait = parse_duration(raw)
        .map_err(|_| ApiProblem::bad_request(format!("wait must be a duration such as 30s or PT30S: '{raw}'")))?;
    if wait > MAX_FLOW_RUN_WAIT {
        return Err(ApiProblem::bad_request(format!(
            "wait is at most {MAX_FLOW_RUN_WAIT:?}: '{raw}'; ask again after it"
        )));
    }
    Ok(wait)
}

fn retries_of(raw: &str) -> Result<u32, ApiProblem> {
    raw.parse().map_err(|_| ApiProblem::bad_request(format!("retries must be a whole number: '{raw}'")))
}
