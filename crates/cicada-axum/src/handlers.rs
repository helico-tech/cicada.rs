//! The route handlers. Each runs its work inside [`run`], which renders every failure, a panic included, as a problem.

use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use axum::extract::{Extension, Path, Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use cicada::address::TypeName;
use cicada::api::leases::{
    CompleteTurnRequest, CompleteTurnResponse, LeaseTurnsRequest, LeaseTurnsResponse, ReleaseTurnRequest,
    RenewTurnRequest, RenewTurnResponse,
};
use cicada::api::{
    ActorView, BulkActorsRequest, BulkFailuresRequest, BulkRequest, BulkResponse, CallerView, CreateActorRequest,
    CreateActorResponse, HealthView, MailboxMessageView, MessageStatusView, MessageView, NodeDetailView, NodeListView,
    NodeView, OutcomeView, PageView, ProjectionListView, ProjectionRowsView, ProjectionSchemaView, ProjectionView,
    PurgeResponse, RegisterTypeRequest, RemoveProjectionResponse, ReplaceStateRequest, RequestError, RunningTurnView,
    SendRequest, SendResponse, ServingNodeView, StatsView, StoredProjectionView, TypeListView, TypeView, WatchRequest,
    WatchView, WorkerDetailView, WorkerListView, WorkerView, problem_types,
};
use cicada::contract::Contract;
use cicada::projection::{DeclaredProjection, RemoveProjectionResult, RowsError};
use cicada::runtime::{
    BulkResult, CompleteTurnResult, RegisterContractResult, RegisteredType, ReplaceActorStateResult, RetryResult,
    TurnFailure, TurnReport, WatchResult,
};
use cicada::store::{CancelResult, DeleteResult, DeliverNowResult, MessageId, NodeId, RemoveTypeResult};
use cicada::{
    ActorAddress, ActorSystem, CreateActorResult, CreateOptions, FailureCause, OpError, SendOptions, SendResult,
};
use futures::FutureExt;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Api;
use crate::limits::{NotNew, TypeLimit, forbidden};
use crate::problem::{ApiError, ApiProblem, json, panicked};
use crate::request::{self, Params};
use crate::schema_check;

type Shared = State<Arc<Api>>;
/// What a handler's work gives.
pub type Outcome = Result<Response, ApiError>;

/// Runs a handler's work and renders its failure as a problem with `instance`.
pub async fn run(instance: String, work: impl Future<Output = Outcome>) -> Response {
    match AssertUnwindSafe(work).catch_unwind().await {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => e.render(&instance),
        Err(panic) => panicked(&instance, panic),
    }
}

/// The `404` for an actor that does not exist.
pub fn no_such_instance(address: &ActorAddress) -> ApiProblem {
    ApiProblem::new(
        StatusCode::NOT_FOUND,
        problem_types::NO_SUCH_INSTANCE,
        "No such actor",
        format!("{address} does not exist"),
    )
}

fn no_such_message(id: &MessageId) -> ApiProblem {
    ApiProblem::new(
        StatusCode::NOT_FOUND,
        problem_types::NO_SUCH_MESSAGE,
        "No such message",
        format!("Message {id} is unknown or past retention"),
    )
}

fn no_such_type(address: &ActorAddress) -> ApiProblem {
    ApiProblem::new(
        StatusCode::NOT_FOUND,
        problem_types::NO_SUCH_TYPE,
        "No such actor type",
        format!("No registered actor type matches {address}"),
    )
}

fn no_running_turn(address: &ActorAddress) -> ApiProblem {
    ApiProblem::new(
        StatusCode::NOT_FOUND,
        problem_types::NO_RUNNING_TURN,
        "No running turn",
        format!("No turn is running on {address}"),
    )
}

fn no_such_node(id: &str) -> ApiProblem {
    ApiProblem::new(
        StatusCode::NOT_FOUND,
        problem_types::NO_SUCH_NODE,
        "No such node",
        format!("No node {id} is known"),
    )
}

fn no_such_worker(id: &str) -> ApiProblem {
    ApiProblem::new(
        StatusCode::NOT_FOUND,
        problem_types::NO_SUCH_WORKER,
        "No such worker",
        format!("No worker {id} was seen in the last day"),
    )
}

fn message_running(id: &MessageId) -> ApiProblem {
    ApiProblem::new(
        StatusCode::CONFLICT,
        problem_types::MESSAGE_RUNNING,
        "Message is running",
        format!("Message {id} is being handled"),
    )
}

fn message_finished(id: &MessageId, status: cicada::store::OutcomeStatus) -> ApiProblem {
    ApiProblem::new(
        StatusCode::CONFLICT,
        problem_types::MESSAGE_FINISHED,
        "Message is finished",
        format!("Message {id} already has outcome {status}"),
    )
}

/// A `422`.
pub fn unprocessable(problem_type: &'static str, title: &'static str, detail: impl Into<String>) -> ApiProblem {
    ApiProblem::new(StatusCode::UNPROCESSABLE_ENTITY, problem_type, title, detail)
}

fn invalid_state(why: String) -> ApiProblem {
    unprocessable(problem_types::INVALID_STATE, "Invalid state", why)
}

fn invalid_address(why: String) -> ApiProblem {
    unprocessable(problem_types::INVALID_ADDRESS, "Invalid address", why)
}

// ---- /actors/{type}/{key} ----

pub(crate) async fn put_actor(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        let limit = TypeLimit::of(&req);
        let body: CreateActorRequest =
            request::body(req, api.config.max_request_body_bytes).await?.ok_or_else(|| {
                ApiProblem::bad_request(r#"A create needs a body with the initial state: {"state": ...}"#)
            })?;
        if let Some(limit) = limit {
            match limit.may_create(&api.system, &address, &body.state).await? {
                Ok(()) => {}
                Err(NotNew::NoSuchType) => return Err(no_such_type(&address).into()),
                Err(NotNew::Refused(why)) => return Err(forbidden(why).into()),
            }
        }
        let mut options = CreateOptions::new();
        options.pinned_to = body.pinned_to;
        options.labels = body.labels;
        let created = create(&api.system, &address, body.state, options).await?;
        let status = if created { StatusCode::CREATED } else { StatusCode::OK };
        Ok(json(status, &CreateActorResponse { address, created }))
    })
    .await
}

/// Creates `address` with `state`, checked against the registered schema: true when it was created, false when it
/// existed. Every refusal is a problem.
pub async fn create(
    system: &ActorSystem,
    address: &ActorAddress,
    state: Value,
    options: CreateOptions,
) -> Result<bool, ApiError> {
    let what = format!("the state of {}", address.type_name());
    let check = |schema: &Value, state: &Value| schema_check::check(schema, state, &what);
    match system.create_actor_checked_with(address, state, options, &check).await? {
        CreateActorResult::Created => Ok(true),
        CreateActorResult::Exists(_) => Ok(false),
        CreateActorResult::NoSuchType => Err(no_such_type(address).into()),
        CreateActorResult::InvalidState(e) => Err(invalid_state(e).into()),
        CreateActorResult::InvalidAddress(e) => Err(invalid_address(e).into()),
    }
}

pub(crate) async fn replace_state(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        let body: ReplaceStateRequest =
            request::body(req, api.config.max_request_body_bytes).await?.ok_or_else(|| {
                ApiProblem::bad_request(
                    r#"A replace needs a body with the new state and the version it replaces: {"state": ..., "expectedVersion": ...}"#,
                )
            })?;
        let what = format!("the state of {}", address.type_name());
        let check = |schema: &Value, state: &Value| schema_check::check(schema, state, &what);
        match api.system.replace_state_checked(&address, body.state, body.expected_version, &check).await? {
            ReplaceActorStateResult::Replaced(now) => Ok(json(StatusCode::OK, &ActorView::from(now))),
            ReplaceActorStateResult::NoSuchType => Err(no_such_type(&address).into()),
            ReplaceActorStateResult::NoSuchInstance => Err(no_such_instance(&address).into()),
            ReplaceActorStateResult::InvalidState(e) => Err(invalid_state(e).into()),
            ReplaceActorStateResult::InvalidAddress(e) => Err(invalid_address(e).into()),
            ReplaceActorStateResult::TurnRunning => Err(ApiProblem::new(
                StatusCode::CONFLICT,
                problem_types::TURN_RUNNING,
                "A turn is running",
                format!("A turn is running on {address}; pause the actor and wait until it has ended"),
            )
            .into()),
            ReplaceActorStateResult::VersionChanged { version } => Err(ApiProblem::new(
                StatusCode::CONFLICT,
                problem_types::STATE_VERSION_CHANGED,
                "The state has another version",
                format!("{address} has version {version}, not {}; read it again", body.expected_version),
            )
            .into()),
        }
    })
    .await
}

pub(crate) async fn get_actor(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        let snapshot = api.system.get_actor(&address).await?.ok_or_else(|| no_such_instance(&address))?;
        Ok(json(StatusCode::OK, &ActorView::from(snapshot)))
    })
    .await
}

pub(crate) async fn mailbox(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        let params = Params::of(req.uri())?;
        let page = api
            .system
            .mailbox(&address, params.cursor().as_ref(), params.limit()?)
            .await?
            .ok_or_else(|| no_such_instance(&address))?;
        Ok(json(StatusCode::OK, &PageView::of(page, MailboxMessageView::from)))
    })
    .await
}

pub(crate) async fn children(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        let params = Params::of(req.uri())?;
        let page = api
            .system
            .list_children(&address, params.cursor().as_ref(), params.limit()?)
            .await?
            .ok_or_else(|| no_such_instance(&address))?;
        Ok(json(StatusCode::OK, &PageView::of(page, |a| a)))
    })
    .await
}

pub(crate) async fn pause_mailbox(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        if !api.system.pause_mailbox(&address).await? {
            return Err(no_such_instance(&address).into());
        }
        Ok(StatusCode::NO_CONTENT.into_response())
    })
    .await
}

pub(crate) async fn resume_mailbox(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        if !api.system.resume_mailbox(&address).await? {
            return Err(no_such_instance(&address).into());
        }
        Ok(StatusCode::NO_CONTENT.into_response())
    })
    .await
}

pub(crate) async fn purge_mailbox(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        let purged = api.system.purge_mailbox(&address).await?.ok_or_else(|| no_such_instance(&address))?;
        Ok(json(StatusCode::OK, &PurgeResponse { purged }))
    })
    .await
}

pub(crate) async fn running_turn(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        let turn = api.system.running_turn(&address).await?.ok_or_else(|| no_running_turn(&address))?;
        Ok(json(StatusCode::OK, &RunningTurnView::from(turn)))
    })
    .await
}

pub(crate) async fn cancel_turn(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        if !api.system.cancel_turn(&address).await? {
            return Err(no_running_turn(&address).into());
        }
        Ok(StatusCode::ACCEPTED.into_response())
    })
    .await
}

pub(crate) async fn delete_actor(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        match api.system.delete_actor(&address).await? {
            DeleteResult::Deleted { .. } => Ok(StatusCode::NO_CONTENT.into_response()),
            DeleteResult::Absent => Err(no_such_instance(&address).into()),
        }
    })
    .await
}

pub(crate) async fn post_actor(req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        Err(ApiProblem {
            allow: Some("GET, PUT, DELETE"),
            ..ApiProblem::new(
                StatusCode::METHOD_NOT_ALLOWED,
                problem_types::METHOD_NOT_ALLOWED,
                "Method not allowed",
                "POST is only defined on /actors/{type}/{key}/messages",
            )
        }
        .into())
    })
    .await
}

pub(crate) async fn send_message(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let address = request::address(req.uri(), "/actors/")?;
        send(&api, address, req).await
    })
    .await
}

async fn send(api: &Api, address: ActorAddress, req: Request) -> Outcome {
    let body: SendRequest = request::body(req, api.config.max_request_body_bytes)
        .await?
        .ok_or_else(|| ApiProblem::bad_request("A send needs a JSON body with a type"))?;
    let delivery = body.delivery().map_err(|e| ApiProblem::bad_request(e.to_string()))?;
    let options = SendOptions {
        delivery,
        correlation_id: body.correlation_id,
        headers: body.headers,
        retry: body.retry,
        retention: body.retention,
        id: body.id,
    };
    let (status, response) = deliver(&api.system, &address, &body.message_type, body.payload, options).await?;
    Ok(json(status, &response))
}

/// Sends `address` a message, its payload checked against the registered schema: `202` when it was accepted, `200` when
/// its id was before. Every refusal is a problem.
pub async fn deliver(
    system: &ActorSystem,
    address: &ActorAddress,
    message_type: &str,
    payload: Value,
    mut options: SendOptions,
) -> Result<(StatusCode, SendResponse), ApiError> {
    let id = options.id.get_or_insert_with(MessageId::random).clone();
    let what = format!("message type '{message_type}' of {}", address.type_name());
    let check = |schema: &Value, payload: &Value| schema_check::check(schema, payload, &what);
    match system.send_message_checked(address, message_type, payload, options, &check).await? {
        SendResult::Accepted(m) => {
            Ok((StatusCode::ACCEPTED, SendResponse { id: m.id, deliver_at: Some(m.deliver_at) }))
        }
        SendResult::Duplicate(existing) => {
            Ok((StatusCode::OK, SendResponse { id, deliver_at: existing.map(|m| m.deliver_at) }))
        }
        SendResult::IdConflict(existing) => Err(ApiProblem::new(
            StatusCode::CONFLICT,
            problem_types::MESSAGE_ID_CONFLICT,
            "Message id in use",
            format!("Message id {id} was already accepted for a {} message to {}", existing.message_type, existing.to),
        )
        .into()),
        SendResult::NoSuchInstance => Err(no_such_instance(address).into()),
        SendResult::NoSuchType => Err(no_such_type(address).into()),
        SendResult::UnknownType { message_type, type_name } => Err(unprocessable(
            problem_types::UNKNOWN_MESSAGE_TYPE,
            "Unknown message type",
            format!("{type_name} does not accept message type '{message_type}'"),
        )
        .into()),
        // The error names the message type and says which check refused it and why already.
        SendResult::InvalidPayload { error, .. } => {
            Err(unprocessable(problem_types::INVALID_PAYLOAD, "Invalid payload", error).into())
        }
    }
}

// ---- listings ----

pub(crate) async fn list_actors(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let params = Params::of(req.uri())?;
        let (mut filter, labelled) = params.actor_filter()?;
        filter.paused = params.flag("paused")?;
        let applied = (labelled, filter.paused.is_some());
        let page = api.system.list_actors(filter, params.cursor().as_ref(), params.limit()?).await?;
        Ok(filters_applied(json(StatusCode::OK, &PageView::of(page, |a| a)), applied))
    })
    .await
}

pub(crate) async fn list_actor_states(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let params = Params::of(req.uri())?;
        let (mut filter, labelled) = params.actor_filter()?;
        filter.paused = params.flag("paused")?;
        let applied = (labelled, filter.paused.is_some());
        let page = api.system.list_actors_with_state(filter, params.cursor().as_ref(), params.limit()?).await?;
        Ok(filters_applied(json(StatusCode::OK, &PageView::of(page, ActorView::from)), applied))
    })
    .await
}

/// `response` with `Cicada-Label-Filter: applied` when the request had a `label`, and `Cicada-Paused-Filter: applied`
/// when it had `paused`, so that a client can tell this server from an older one that ignores the parameter.
fn filters_applied(mut response: Response, (labelled, paused): (bool, bool)) -> Response {
    for (header, asked) in [(LABEL_FILTER, labelled), (PAUSED_FILTER, paused)] {
        if asked {
            let applied = HeaderValue::from_static(cicada::api::LABEL_FILTER_APPLIED);
            response.headers_mut().insert(HeaderName::from_static(header), applied);
        }
    }
    response
}

/// [`cicada::api::LABEL_FILTER_HEADER`] in lower case, as a static header name must be.
const LABEL_FILTER: &str = "cicada-label-filter";
/// [`cicada::api::PAUSED_FILTER_HEADER`] in lower case.
const PAUSED_FILTER: &str = "cicada-paused-filter";

/// `GET /changes?prefix=`: the change hints under the first `prefix` as Server-Sent Events, subscribed before the `200`
/// with no store query, so a closed store gives an empty body and an unready one keep-alive comments.
pub(crate) async fn changes(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let params = Params::of(req.uri())?;
        Ok(crate::changes::event_stream(api.system.changes(&params.prefix())))
    })
    .await
}

pub(crate) async fn list_pending(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let params = Params::of(req.uri())?;
        let filter = params.message_filter()?;
        let page = api.system.list_pending(filter, params.cursor().as_ref(), params.limit()?).await?;
        Ok(json(StatusCode::OK, &PageView::of(page, MessageView::from)))
    })
    .await
}

pub(crate) async fn outcomes(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let params = Params::of(req.uri())?;
        let page = api.system.outcomes(&params.outcomes_query()?).await?;
        Ok(json(StatusCode::OK, &PageView::of(page, OutcomeView::from)))
    })
    .await
}

pub(crate) async fn list_turns(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let params = Params::of(req.uri())?;
        let node = params.node();
        let page = api
            .system
            .list_running_turns(node.as_ref(), &params.prefix(), params.cursor().as_ref(), params.limit()?)
            .await?;
        Ok(json(StatusCode::OK, &PageView::of(page, RunningTurnView::from)))
    })
    .await
}

pub(crate) async fn stats(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let params = Params::of(req.uri())?;
        Ok(json(StatusCode::OK, &StatsView::from(api.system.stats(&params.prefix()).await?)))
    })
    .await
}

// ---- /messages/{id} ----

pub(crate) async fn message_status(State(api): Shared, Path(id): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let id = request::message_id(&id)?;
        let status = api.system.status(&id).await?.ok_or_else(|| no_such_message(&id))?;
        Ok(json(StatusCode::OK, &MessageStatusView::from(status)))
    })
    .await
}

pub(crate) async fn caused(State(api): Shared, Path(id): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let id = request::message_id(&id)?;
        let params = Params::of(req.uri())?;
        let page = api
            .system
            .caused_by(&id, params.cursor().as_ref(), params.limit()?)
            .await?
            .ok_or_else(|| no_such_message(&id))?;
        Ok(json(StatusCode::OK, &PageView::of(page, MessageStatusView::from)))
    })
    .await
}

pub(crate) async fn cancel_message(State(api): Shared, Path(id): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let id = request::message_id(&id)?;
        match api.system.cancel(&id).await? {
            CancelResult::Cancelled(_) => Ok(StatusCode::NO_CONTENT.into_response()),
            CancelResult::NotFound => Err(no_such_message(&id).into()),
            CancelResult::Running => Err(message_running(&id).into()),
            CancelResult::AlreadyFinished(outcome) => Err(message_finished(&id, outcome.status).into()),
        }
    })
    .await
}

pub(crate) async fn retry_message(State(api): Shared, Path(id): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let id = request::message_id(&id)?;
        match api.system.retry_message(&id).await? {
            RetryResult::Accepted(m) => {
                Ok(json(StatusCode::ACCEPTED, &SendResponse { id: m.id, deliver_at: Some(m.deliver_at) }))
            }
            RetryResult::NotFound => Err(no_such_message(&id).into()),
            RetryResult::NoSuchInstance(address) => Err(no_such_instance(&address).into()),
            RetryResult::NotRetryable { state } => Err(ApiProblem::new(
                StatusCode::CONFLICT,
                problem_types::MESSAGE_NOT_RETRYABLE,
                "Message cannot be retried",
                format!("Message {id} is {state}; only failed or cancelled messages can be retried"),
            )
            .into()),
            RetryResult::TooDeep(why) => Err(ApiProblem::new(
                StatusCode::CONFLICT,
                problem_types::MESSAGE_NOT_RETRYABLE,
                "Message cannot be retried",
                format!("Message {id} cannot be retried: {why}"),
            )
            .into()),
        }
    })
    .await
}

pub(crate) async fn deliver_now(State(api): Shared, Path(id): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let id = request::message_id(&id)?;
        match api.system.deliver_now(&id).await? {
            DeliverNowResult::Delivered(m) => Ok(json(StatusCode::OK, &MessageView::from(m))),
            DeliverNowResult::NotFound => Err(no_such_message(&id).into()),
            DeliverNowResult::Running => Err(message_running(&id).into()),
            DeliverNowResult::AlreadyFinished(outcome) => Err(message_finished(&id, outcome.status).into()),
        }
    })
    .await
}

/// A bulk action: `select` reads what the body `B` asks for, and `act` does it.
async fn bulk<B: DeserializeOwned, S>(
    api: &Api,
    req: Request,
    select: impl FnOnce(&B) -> Result<S, RequestError>,
    act: impl AsyncFnOnce(S) -> Result<BulkResult, cicada::OpError>,
) -> Outcome {
    let body: B = request::body(req, api.config.max_request_body_bytes)
        .await?
        .ok_or_else(|| ApiProblem::bad_request("A bulk action needs a JSON body that says what to act on"))?;
    let selection = select(&body).map_err(|e| ApiProblem::bad_request(e.to_string()))?;
    Ok(json(StatusCode::OK, &BulkResponse::from(act(selection).await?)))
}

pub(crate) async fn bulk_cancel(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(
        instance,
        async move { bulk(&api, req, BulkRequest::selection, async |s| api.system.bulk_cancel(s).await).await },
    )
    .await
}

pub(crate) async fn bulk_retry(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        bulk(&api, req, BulkFailuresRequest::selection, async |s| api.system.bulk_retry(s).await).await
    })
    .await
}

pub(crate) async fn bulk_pause_actors(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        bulk(&api, req, BulkActorsRequest::selection, async |s| api.system.bulk_pause_actors(s).await).await
    })
    .await
}

pub(crate) async fn bulk_resume_actors(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        bulk(&api, req, BulkActorsRequest::selection, async |s| api.system.bulk_resume_actors(s).await).await
    })
    .await
}

pub(crate) async fn bulk_delete_actors(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        bulk(&api, req, BulkActorsRequest::selection, async |s| api.system.bulk_delete_actors(s).await).await
    })
    .await
}

pub(crate) async fn bulk_dismiss(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        bulk(&api, req, BulkFailuresRequest::selection, async |s| api.system.bulk_dismiss(s).await).await
    })
    .await
}

// ---- /watches ----

pub(crate) async fn list_watches(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let params = Params::of(req.uri())?;
        let (watcher, target) = (params.watcher()?, params.target()?);
        let page =
            api.system.watches(watcher.as_ref(), target.as_ref(), params.cursor().as_ref(), params.limit()?).await?;
        Ok(json(StatusCode::OK, &PageView::of(page, WatchView::from)))
    })
    .await
}

pub(crate) async fn put_watch(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let limit = TypeLimit::of(&req);
        let body: WatchRequest = request::body(req, api.config.max_request_body_bytes)
            .await?
            .ok_or_else(|| ApiProblem::bad_request(r#"A watch needs a body: {"target": ..., "watcher": ...}"#))?;
        if let Some(limit) = limit {
            limit.may_watch(&body.target, &body.watcher)?;
        }
        let view = WatchView { target: body.target.clone(), watcher: body.watcher.clone() };
        match api.system.set_watch(&body.target, &body.watcher).await? {
            WatchResult::Created => Ok(json(StatusCode::CREATED, &view)),
            WatchResult::Exists => Ok(json(StatusCode::OK, &view)),
            WatchResult::NoSuchType => Err(no_such_type(&body.watcher).into()),
            WatchResult::NoSuchInstance => Err(no_such_instance(&body.watcher).into()),
            WatchResult::NotAWatcher(why) => {
                Err(unprocessable(problem_types::NOT_A_WATCHER, "Not a watcher", why).into())
            }
        }
    })
    .await
}

pub(crate) async fn delete_watch(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let params = Params::of(req.uri())?;
        let missing = |name: &str| {
            ApiProblem::bad_request(format!("A watch to remove is named by target and watcher; {name} is missing"))
        };
        let target = params.target()?.ok_or_else(|| missing("target"))?;
        let watcher = params.watcher()?.ok_or_else(|| missing("watcher"))?;
        if !api.system.unwatch(&target, &watcher).await? {
            return Err(ApiProblem::new(
                StatusCode::NOT_FOUND,
                problem_types::NO_SUCH_WATCH,
                "No such watch",
                format!("{watcher} does not watch {target}"),
            )
            .into());
        }
        Ok(StatusCode::NO_CONTENT.into_response())
    })
    .await
}

// ---- /node ----

/// The node that answers. It must not read the store: a client asks it first, also while the store is away.
pub(crate) async fn serving_node(State(api): Shared, caller: Option<Extension<CallerView>>) -> Response {
    let system = &api.system;
    let view = ServingNodeView {
        id: system.node_id().clone(),
        state: system.state().name().to_owned(),
        cicada_version: env!("CARGO_PKG_VERSION").to_owned(),
        app_version: api.config.app_version.clone(),
        label: system.config().label.clone(),
        dev: system.replaces_contracts(),
        operations: api.operations.clone(),
        projections: system.projection_names().into_iter().map(str::to_owned).collect(),
        max_request_body_bytes: api.config.max_request_body_bytes,
        settings: system.settings(),
        caller: caller.map(|Extension(caller)| caller).unwrap_or_default(),
    };
    json(StatusCode::OK, &view)
}

// ---- /nodes ----

pub(crate) async fn nodes(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let items = api.system.nodes().await?.iter().map(NodeView::from).collect();
        Ok(json(StatusCode::OK, &NodeListView { items }))
    })
    .await
}

// ---- /workers ----

pub(crate) async fn workers(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let items = api.system.workers().await?.iter().map(WorkerView::from).collect();
        Ok(json(StatusCode::OK, &WorkerListView { items }))
    })
    .await
}

pub(crate) async fn worker(State(api): Shared, Path(id): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let worker_id = NodeId::new(&id).map_err(|_| no_such_worker(&id))?;
        let worker = api.system.worker(&worker_id).await?.ok_or_else(|| no_such_worker(&id))?;
        Ok(json(StatusCode::OK, &WorkerDetailView::from(worker)))
    })
    .await
}

pub(crate) async fn node(State(api): Shared, Path(id): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let node_id = NodeId::new(&id).map_err(|_| no_such_node(&id))?;
        let node = api.system.node(&node_id).await?.ok_or_else(|| no_such_node(&id))?;
        Ok(json(StatusCode::OK, &NodeDetailView::from(node)))
    })
    .await
}

// ---- /projections ----

/// The projection `name` this node declares, or `404 no-such-projection`.
fn declared(api: &Api, name: &str) -> Result<DeclaredProjection, ApiProblem> {
    api.system.projection(name).ok_or_else(|| {
        ApiProblem::new(
            StatusCode::NOT_FOUND,
            problem_types::NO_SUCH_PROJECTION,
            "No such projection",
            format!("This node declares no projection {name}"),
        )
    })
}

pub(crate) async fn projections(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let mut items = Vec::new();
        for status in api.system.projections().await? {
            // Every status is of a declared projection.
            if let Some(projection) = api.system.projection(&status.name) {
                items.push(ProjectionView::of(&projection, status));
            }
        }
        let undeclared =
            api.system.undeclared_projections().await?.into_iter().map(StoredProjectionView::from).collect();
        Ok(json(StatusCode::OK, &ProjectionListView { items, undeclared }))
    })
    .await
}

/// `GET /projections/{name}?filter=&order=&cursor=&limit=`: one page of the rows of the version reads serve.
pub(crate) async fn projection_rows(State(api): Shared, Path(name): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let projection = declared(&api, &name)?;
        let params = Params::of(req.uri())?;
        let mut query = projection.rows().limit(params.limit()?);
        for (field, value) in params.projection_filters()? {
            query = query.filter(field, value);
        }
        if params.descending()? {
            query = query.descending();
        }
        if let Some(cursor) = params.cursor() {
            query = query.after(cursor);
        }
        let page = query.page().await.map_err(|e| rows_failed(&name, e))?;
        Ok(json(StatusCode::OK, &ProjectionRowsView::from(page)))
    })
    .await
}

/// The answer to a read of the rows of projection `name` that failed.
pub fn rows_failed(name: &str, error: RowsError) -> ApiError {
    let conflict = |problem_type, title, detail| ApiProblem::new(StatusCode::CONFLICT, problem_type, title, detail);
    match error {
        RowsError::Invalid(detail) => ApiProblem::bad_request(detail).into(),
        RowsError::VersionChanged { .. } => conflict(
            problem_types::PROJECTION_VERSION_CHANGED,
            "Projection version changed",
            format!("Projection {name}: {error}"),
        )
        .into(),
        RowsError::VersionRemoved { .. } => conflict(
            problem_types::PROJECTION_VERSION_REMOVED,
            "Projection version removed",
            format!("Projection {name}: {error}, built by a newer node: ask that one, or upgrade this node"),
        )
        .into(),
        RowsError::Store(e) => OpError::Store(e).into(),
        e => {
            tracing::error!("Projection {name} could not be read: {e}");
            ApiProblem::internal().into()
        }
    }
}

pub(crate) async fn projection_schema(State(api): Shared, Path(name): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let projection = declared(&api, &name)?;
        Ok(json(StatusCode::OK, &ProjectionSchemaView { version: projection.version(), schema: projection.schema() }))
    })
    .await
}

/// `GET /projections/{name}/changes`: the hints of a projection this node declares as Server-Sent Events, subscribed
/// before the `200`; an empty body while its runner does not run.
pub(crate) async fn projection_changes(State(api): Shared, Path(name): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let projection = declared(&api, &name)?;
        Ok(crate::changes::projection_event_stream(projection.changes()))
    })
    .await
}

/// `DELETE /projections/{name}`: every stored version of a projection this node does not declare.
pub(crate) async fn remove_projection(State(api): Shared, Path(name): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        match api.system.remove_projection(&name).await? {
            RemoveProjectionResult::Removed { versions } => {
                Ok(json(StatusCode::OK, &RemoveProjectionResponse { versions }))
            }
            RemoveProjectionResult::Absent => Err(ApiProblem::new(
                StatusCode::NOT_FOUND,
                problem_types::NO_SUCH_PROJECTION,
                "No such projection",
                format!("No version of projection {name} is stored"),
            )
            .into()),
            RemoveProjectionResult::Declared => Err(ApiProblem::new(
                StatusCode::CONFLICT,
                problem_types::PROJECTION_DECLARED,
                "Projection is declared",
                format!("This node declares projection {name}; remove it from the app on every node first"),
            )
            .into()),
        }
    })
    .await
}

// ---- types and health ----

pub(crate) async fn types(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let types = api.system.types().await?;
        let paused = api.system.paused_types().await?;
        let items = types.iter().map(|t| TypeView::of(t, paused.contains(t.name()))).collect();
        Ok(json(StatusCode::OK, &TypeListView { items, replaces_contracts: api.system.replaces_contracts() }))
    })
    .await
}

pub(crate) async fn type_by_name(State(api): Shared, Path(name): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let found = api.system.types().await?.into_iter().find(|t| t.name().as_str() == name);
        type_view(&api.system, &found.ok_or_else(|| type_not_registered(&name))?).await
    })
    .await
}

/// The `404` for a name that is not registered.
fn type_not_registered(name: &str) -> ApiProblem {
    ApiProblem::new(
        StatusCode::NOT_FOUND,
        problem_types::NO_SUCH_TYPE,
        "No such actor type",
        format!("No registered actor type {name}"),
    )
}

/// The `200` with `registered` and whether it is paused now.
async fn type_view(system: &ActorSystem, registered: &RegisteredType) -> Outcome {
    let paused = system.paused_types().await?.contains(registered.name());
    Ok(json(StatusCode::OK, &TypeView::of(registered, paused)))
}

pub(crate) async fn pause_type(State(api): Shared, Path(name): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        // A name that is not a valid type name cannot be registered.
        let type_name = TypeName::parse(&name).map_err(|_| type_not_registered(&name))?;
        if !api.system.pause_type(&type_name).await? {
            return Err(type_not_registered(&name).into());
        }
        Ok(StatusCode::NO_CONTENT.into_response())
    })
    .await
}

pub(crate) async fn resume_type(State(api): Shared, Path(name): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let type_name = TypeName::parse(&name).map_err(|_| type_not_registered(&name))?;
        if !api.system.resume_type(&type_name).await? {
            return Err(type_not_registered(&name).into());
        }
        Ok(StatusCode::NO_CONTENT.into_response())
    })
    .await
}

/// The highest version and base version of a type (ADR 0100): a PostgreSQL `integer` holds them.
const MAX_VERSION: u32 = i32::MAX as u32;

pub(crate) async fn register_type(State(api): Shared, Path(name): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let type_name = TypeName::parse(&name).map_err(|e| ApiProblem::bad_request(e.to_string()))?;
        if let Some(limit) = TypeLimit::of(&req) {
            limit.may_host(&type_name)?;
        }
        let body: RegisterTypeRequest = request::body(req, api.config.max_request_body_bytes).await?.ok_or_else(|| {
            ApiProblem::bad_request(
                r#"A registration needs a body with the schemas: {"state": ..., "messages": {...}}"#,
            )
        })?;
        let (version, base_version) = (body.version.unwrap_or(1), body.base_version.unwrap_or(0));
        if version == 0 || version > MAX_VERSION || base_version > MAX_VERSION {
            return Err(ApiProblem::bad_request(format!(
                "A version is 1 to {MAX_VERSION} and a base version 0 to {MAX_VERSION}; got {version} and {base_version}"
            ))
            .into());
        }
        let contract = Contract::new(type_name, body.state, body.messages)
            .with_create_on_send(body.create_on_send)
            .versioned(version, base_version);
        if let Some(state) = contract.create_on_send()
            && !schema_check::check(contract.state_schema(), state, &format!("the state of {name}"))
        {
            let detail = "The first state in createOnSend does not match the state schema".to_owned();
            return Err(unprocessable(problem_types::INVALID_CONTRACT, "Invalid contract", detail).into());
        }
        match api.system.register_contract(&contract).await? {
            RegisterContractResult::Registered(registered) | RegisterContractResult::Replaced { registered, .. } => {
                type_view(&api.system, &registered).await
            }
            RegisterContractResult::Conflict { existing, requested_hash, reason } => Err(ApiProblem::new(
                StatusCode::CONFLICT,
                problem_types::CONTRACT_CONFLICT,
                "Contract conflict",
                format!(
                    "{reason}; type {name} is registered with contract {}, this request has {requested_hash}",
                    existing.definition.contract_hash
                ),
            )
            .into()),
            RegisterContractResult::InvalidContract(e) => {
                Err(unprocessable(problem_types::INVALID_CONTRACT, "Invalid contract", e).into())
            }
        }
    })
    .await
}

pub(crate) async fn remove_type(State(api): Shared, Path(name): Path<String>, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        // A name that is not a valid type name cannot be registered.
        let type_name = TypeName::parse(&name).map_err(|_| type_not_registered(&name))?;
        match api.system.remove_type(&type_name).await? {
            RemoveTypeResult::Removed => Ok(StatusCode::NO_CONTENT.into_response()),
            RemoveTypeResult::Absent => Err(type_not_registered(&name).into()),
            RemoveTypeResult::InUse => Err(ApiProblem::new(
                StatusCode::CONFLICT,
                problem_types::TYPE_IN_USE,
                "Type is in use",
                format!("Actors of type {name} exist; delete them first"),
            )
            .into()),
        }
    })
    .await
}

// ---- remote turns (ADR 0040) ----

pub(crate) async fn lease_turns(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let limit = TypeLimit::of(&req);
        let body: LeaseTurnsRequest = request::unique_body(req, api.config.max_request_body_bytes).await?;
        if let Some(limit) = limit {
            body.types.keys().try_for_each(|name| limit.may_host(name))?;
        }
        let result = api.system.lease_turns_about(&body.owner, &body.types, body.limit, body.about.as_ref()).await?;
        Ok(json(StatusCode::OK, &LeaseTurnsResponse::from(result)))
    })
    .await
}

pub(crate) async fn renew_turn(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let limit = TypeLimit::of(&req);
        let body: RenewTurnRequest = request::unique_body(req, api.config.max_request_body_bytes).await?;
        if let Some(limit) = &limit {
            limit.may_host(body.actor.type_name())?;
        }
        let result = api.system.renew_turn(&body.actor, body.epoch).await?;
        Ok(json(StatusCode::OK, &RenewTurnResponse::from(result)))
    })
    .await
}

pub(crate) async fn release_turn(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let limit = TypeLimit::of(&req);
        let body: ReleaseTurnRequest = request::unique_body(req, api.config.max_request_body_bytes).await?;
        if let Some(limit) = &limit {
            limit.may_host(body.actor.type_name())?;
        }
        api.system.release_turn(&body.actor, body.epoch).await?;
        Ok(StatusCode::NO_CONTENT.into_response())
    })
    .await
}

/// Calls the core completion once and answers its actual result; no retry, fallback or release here.
pub(crate) async fn complete_turn(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let limit = TypeLimit::of(&req);
        let body: CompleteTurnRequest = request::unique_body(req, api.config.max_request_body_bytes).await?;
        if let Some(limit) = &limit {
            limit.may_host(body.actor.type_name())?;
        }
        let report = TurnReport::try_from(body.report).map_err(|e| ApiProblem::bad_request(e.to_string()))?;
        if let (Some(limit), TurnReport::Returned { effects, .. }) = (&limit, &report)
            && let Some(reason) = limit.refuses(&api.system, effects).await?
        {
            // The worker reports this failure next, as after a commit that the store refused.
            let failure = TurnFailure { cause: FailureCause::Commit, retryable: false, reason, default_retry: None };
            let rejected = CompleteTurnResult::Rejected(failure);
            return Ok(json(StatusCode::OK, &CompleteTurnResponse::from(rejected)));
        }
        let result = api.system.complete_turn(&body.actor, body.epoch, &body.message_id, report).await?;
        Ok(json(StatusCode::OK, &CompleteTurnResponse::from(result)))
    })
    .await
}

pub(crate) async fn openapi(State(api): Shared) -> Response {
    json(StatusCode::OK, &api.document)
}

pub(crate) async fn health(State(api): Shared, req: Request) -> Response {
    let instance = request::instance(&req);
    run(instance, async move {
        let system = &api.system;
        if !system.health().await {
            return Err(ApiProblem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                problem_types::UNHEALTHY,
                "Node unhealthy",
                format!(
                    "Node {} is {} or its store is unreachable",
                    system.node_id(),
                    system.state().name().to_lowercase()
                ),
            )
            .into());
        }
        let view = HealthView {
            status: "up".to_owned(),
            node: system.node_id().to_string(),
            state: system.state().name().to_owned(),
        };
        Ok(json(StatusCode::OK, &view))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::tests::problem_of;

    async fn panicking() -> Outcome {
        panic!("a bug")
    }

    #[tokio::test]
    async fn a_handler_that_panics_answers_500_with_its_instance() {
        let (status, problem) = problem_of(run("/actors/counter/x".to_owned(), panicking()).await).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(problem.problem_type, problem_types::INTERNAL_ERROR);
        assert_eq!(problem.instance.as_deref(), Some("/actors/counter/x"));
    }

    #[test]
    fn the_filter_headers_are_those_of_the_wire_model() {
        for (header, name) in
            [(LABEL_FILTER, cicada::api::LABEL_FILTER_HEADER), (PAUSED_FILTER, cicada::api::PAUSED_FILTER_HEADER)]
        {
            assert_eq!(HeaderName::from_static(header), HeaderName::try_from(name).unwrap());
        }
    }
}
