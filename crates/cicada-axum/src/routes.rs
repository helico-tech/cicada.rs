//! The routes of the API and the OpenAPI document generated from them.
//!
//! The handlers read their requests by hand, so that every failure is a problem+json answer. Each route therefore states
//! its inputs and responses here, next to the scopes that reach it; the types below exist only to describe them.

use std::sync::Arc;

use aide::axum::ApiRouter;
use aide::axum::routing::{get_with, post_with, put_with};
use aide::generate::GenContext;
use aide::openapi::{
    Header, HeaderStyle, Info, MediaType, OpenApi, Operation, ParameterSchemaOrContent, ReferenceOr, Response,
    SchemaObject,
};
use aide::operation::OperationOutput;
use aide::transform::TransformOperation;
use axum::Json;
use axum::Router;
use axum::extract::{Path, Query};
use axum::routing::post;
use cicada::ActorSystem;
use cicada::api::leases::{
    CompleteTurnRequest, CompleteTurnResponse, LeaseTurnsRequest, LeaseTurnsResponse, ReleaseTurnRequest,
    RenewTurnRequest, RenewTurnResponse,
};
use cicada::api::{
    ActorView, BulkActorsRequest, BulkFailuresRequest, BulkRequest, BulkResponse, CreateActorRequest,
    CreateActorResponse, HealthView, MailboxMessageView, MessageStatusView, MessageView, NodeDetailView, NodeListView,
    OutcomeView, PageView, Problem, ProjectionListView, ProjectionRowsView, ProjectionSchemaView, PurgeResponse,
    RegisterTypeRequest, RemoveProjectionResponse, ReplaceStateRequest, RunningTurnView, SendRequest, SendResponse,
    ServingNodeView, StatsView, TypeListView, TypeView, WatchRequest, WatchView, WorkerDetailView, WorkerListView,
    problem_types,
};
use schemars::JsonSchema;
use serde_json::json;

use crate::document::{self, each_operation, settled};
use crate::scopes::{BEARER, scopes_of};
use crate::{Api, ApiConfig, ApiRoutes, DocumentClash, PROBLEM_JSON, Scope, handlers};
use Scope::{Operator, Read, Worker};

/// What a router allows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// Only routes that read.
    Read,
    /// Every route.
    Full,
}

/// A problem+json answer, the form of every error.
pub struct ProblemJson;

impl OperationOutput for ProblemJson {
    type Inner = Problem;

    fn operation_response(ctx: &mut GenContext, operation: &mut Operation) -> Option<Response> {
        let mut response = Json::<Problem>::operation_response(ctx, operation)?;
        let media = response.content.shift_remove("application/json")?;
        response.content.insert(PROBLEM_JSON.to_owned(), media);
        response.description = "An error (RFC 9457).".to_owned();
        Some(response)
    }
}

/// The `text/event-stream` body of `GET /changes`. OpenAPI 3.1 has no schema for the items of a stream, so the body
/// is a string with examples and the events are described in words.
struct EventStream;

/// Both events, as they are framed on the wire.
const EVENT_STREAM_EXAMPLE: &str =
    "event: resync\ndata: {}\n\nevent: changed\ndata: {\"address\":\"order/42\"}\n\n: keep-alive\n\n";

impl OperationOutput for EventStream {
    type Inner = String;

    fn operation_response(_ctx: &mut GenContext, _operation: &mut Operation) -> Option<Response> {
        Some(event_stream_response(
            EVENT_STREAM_EXAMPLE,
            "Server-Sent Events, UTF-8, each ending in a blank line. `event: changed` with `data: \
             {\"address\":\"<canonical address>\"}`: read that actor again (404 means it is gone). `event: resync` \
             with `data: {}`: hints may have been missed, list the prefix again (`GET /actors/states`). The first \
             event is `resync`, once the store's source of hints is live; `: keep-alive` comments follow each 15 \
             seconds without output and do not mean it is live. No `id` or `retry` field and no replay: \
             `Last-Event-ID` is ignored and every request starts with a `resync`. The body ends without a final event \
             when the store is closed (at once when it was closed before); stopping the node leaves it open.",
        ))
    }
}

/// The `text/event-stream` body of `GET /projections/{name}/changes`, described as [`EventStream`] is.
struct ProjectionEventStream;

/// Both events of a projection, as they are framed on the wire.
const PROJECTION_EVENT_STREAM_EXAMPLE: &str =
    "event: resync\ndata: {}\n\nevent: changed\ndata: {\"source\":\"sigrid.repo/monorepo\"}\n\n: keep-alive\n\n";

impl OperationOutput for ProjectionEventStream {
    type Inner = String;

    fn operation_response(_ctx: &mut GenContext, _operation: &mut Operation) -> Option<Response> {
        Some(event_stream_response(
            PROJECTION_EVENT_STREAM_EXAMPLE,
            "Server-Sent Events, UTF-8, each ending in a blank line, sent by the serving node's own runner of the \
             projection. The first event is `resync` with `data: {}`. `event: changed` with `data: \
             {\"source\":\"<canonical address>\"}`: that source's rows in the version reads serve changed, a deleted \
             source's too; read the rows again. `event: resync`: the version reads serve or its completeness may have \
             changed, or hints may have been missed; read the rows again. One commit can send several events. \
             `: keep-alive` comments follow each 15 seconds without output. No `id` or `retry` field and no replay. \
             The body ends when the projection's runner stops (after a last `resync`, as a newer version completed) \
             or the node stops; while no runner runs it ends at once without an event: open it again after a delay.",
        ))
    }
}

/// A `200` response with a `text/event-stream` body of string events, with `example` and `description`.
pub fn event_stream_response(example: &str, description: &str) -> Response {
    let media = MediaType {
        schema: Some(SchemaObject {
            json_schema: schemars::json_schema!({"type": "string"}),
            external_docs: None,
            example: None,
        }),
        example: Some(serde_json::Value::String(example.to_owned())),
        ..MediaType::default()
    };
    Response {
        description: description.to_owned(),
        content: [("text/event-stream".to_owned(), media)].into_iter().collect(),
        ..Response::default()
    }
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct ChangesQuery {
    /// A literal prefix of the address, as for `GET /actors` (`sync/`, `sync/ac`); all actors when absent or empty.
    prefix: Option<String>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct ActorPath {
    /// The type name, e.g. `sync`.
    r#type: String,
    /// The key: one name, percent-encoded, e.g. `acme`, `acme:7` or `jan%40example.com`; `_` for a singleton.
    key: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct MessagePath {
    /// The message id.
    id: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct TypePath {
    /// The type name, e.g. `sync`.
    name: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct NodePath {
    /// The node id.
    node: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct WorkerPath {
    /// The worker id: the owner that its lease requests name.
    worker: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct TurnsQuery {
    /// Only turns held by this node.
    node: Option<String>,
    /// A prefix of the address: `sync/` is one type, `sync/ac` a key prefix.
    prefix: Option<String>,
    /// The `next` of the previous page.
    cursor: Option<String>,
    /// Items per page, 1 to 1000; 100 by default.
    limit: Option<u32>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct PageQuery {
    /// The `next` of the previous page.
    cursor: Option<String>,
    /// Items per page, 1 to 1000; 100 by default.
    limit: Option<u32>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct ActorListQuery {
    /// A prefix of the address: `sync/` is one type, `sync/ac` a key prefix.
    prefix: Option<String>,
    /// A label the actor must have, `name=value`, split at the first `=`, so a value may hold `=`. Repeat it for more:
    /// the actor must have all of them. At most 16, each name once; the answer then has the header
    /// `Cicada-Label-Filter: applied`.
    label: Option<Vec<String>>,
    /// `true` for only actors whose mailbox is paused, `false` for only the others; all by default. The answer then has
    /// the header `Cicada-Paused-Filter: applied`.
    paused: Option<bool>,
    /// The `next` of the previous page.
    cursor: Option<String>,
    /// Items per page, 1 to 1000; 100 by default.
    limit: Option<u32>,
}

/// The header of an actor listing that says it applied a filter of the request.
fn filter_header(description: &str) -> ReferenceOr<Header> {
    ReferenceOr::Item(Header {
        description: Some(description.to_owned()),
        style: HeaderStyle::Simple,
        required: false,
        deprecated: None,
        format: ParameterSchemaOrContent::Schema(SchemaObject {
            json_schema: schemars::json_schema!({"type": "string", "const": "applied"}),
            external_docs: None,
            example: None,
        }),
        example: None,
        examples: Default::default(),
        extensions: Default::default(),
    })
}

/// The `200` of an actor listing with `R` as its body and the headers that name the filters it applied.
fn listed<'a, R: OperationOutput>(op: TransformOperation<'a>) -> TransformOperation<'a> {
    op.response_with::<200, R, _>(|mut r| {
        let labels = "`applied` when the request had a `label`: the listing is filtered by its labels. A server before \
                      0.34.0 ignores `label` and answers without this header; treat that answer as unfiltered.";
        let paused = "`applied` when the request had `paused`: the listing is filtered by it. A server before 0.42.0 \
                      ignores `paused` and answers without this header; treat that answer as unfiltered.";
        r.inner().headers.insert(cicada::api::LABEL_FILTER_HEADER.to_owned(), filter_header(labels));
        r.inner().headers.insert(cicada::api::PAUSED_FILTER_HEADER.to_owned(), filter_header(paused));
        r
    })
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct MessagesQuery {
    /// A prefix of the address: `sync/` is one type, `sync/ac` a key prefix.
    prefix: Option<String>,
    /// Only messages of this type name. A page may hold fewer items than `limit`, or none, while `next` is set: page
    /// until `next` is null.
    #[schemars(rename = "messageType", length(min = 1, max = 200))]
    message_type: Option<String>,
    /// Only messages with exactly this correlation id. Together with `overdue` a page may hold fewer items than `limit`,
    /// or none, while `next` is set: page until `next` is null.
    #[schemars(rename = "correlationId", length(min = 1, max = 1000))]
    correlation_id: Option<String>,
    /// `true` for only the message that each actor would run next, when it is due and neither running nor held by a
    /// pause of that actor, the longest overdue first: what waits for capacity. All pending messages by default.
    overdue: Option<bool>,
    /// The `next` of the previous page.
    cursor: Option<String>,
    /// Items per page, 1 to 1000; 100 by default.
    limit: Option<u32>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct ProjectionPath {
    /// The projection's name, e.g. `code-findings`.
    name: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct ProjectionRowsQuery {
    /// Only rows whose field is the value, `field=value`, split at the first `=`, so a value may hold `=`. Repeat it
    /// for more fields, all of which must match, each field once. A field the serving node does not declare as a filter
    /// is `400`, naming those it declares.
    filter: Option<Vec<String>>,
    /// `asc` (by default) or `desc`: the order of `ord`, then source and key.
    order: Option<String>,
    /// The `next` of the previous page, read with the same filters and order.
    cursor: Option<String>,
    /// Items per page, 1 to 1000; 100 by default.
    limit: Option<u32>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct WatchesQuery {
    /// Only the watches of this watcher, `type/key`.
    watcher: Option<String>,
    /// Only the watches stored with exactly this target: an address, a type prefix or `*`.
    target: Option<String>,
    /// The `next` of the previous page.
    cursor: Option<String>,
    /// Items per page, 1 to 1000; 100 by default.
    limit: Option<u32>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct WatchQuery {
    /// The target of the watch: an address, a type prefix or `*`.
    target: String,
    /// The watcher, `type/key`.
    watcher: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct StatsQuery {
    /// A prefix of the address: `sync/` is one type, `sync/ac` a key prefix.
    prefix: Option<String>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct OutcomesQuery {
    /// Only outcomes of this status: `done`, `failed`, `cancelled` or `purged`; all by default.
    status: Option<String>,
    /// The one actor, `type/key`, without the longer addresses that a prefix matches. Not together with `prefix`.
    address: Option<String>,
    /// A prefix of the address: `sync/` is one type, `sync/ac` a key prefix.
    prefix: Option<String>,
    /// Only messages that finished at or after this instant.
    since: Option<String>,
    /// Only messages that finished before this instant, which is not included.
    until: Option<String>,
    /// `false` for only outcomes that were neither retried nor dismissed, `true` for only those that were; all by
    /// default.
    handled: Option<bool>,
    /// Only messages of this type name. A page may hold fewer items than `limit`, or none, while `next` is set: page
    /// until `next` is null.
    #[schemars(rename = "messageType", length(min = 1, max = 200))]
    message_type: Option<String>,
    /// Only outcomes whose error contains this text, compared exactly, case included. A page may hold fewer items than
    /// `limit`, or none, while `next` is set: page until `next` is null.
    #[schemars(rename = "errorContains", length(min = 1, max = 200))]
    error_contains: Option<String>,
    /// Only messages whose turn ran on this node or worker, by its id. One that failed at the claim limit names none. A
    /// page may hold fewer items than `limit`, or none, while `next` is set: page until `next` is null.
    node: Option<String>,
    /// Only messages with exactly this correlation id.
    #[schemars(rename = "correlationId", length(min = 1, max = 1000))]
    correlation_id: Option<String>,
    /// `asc` (by default) for the oldest first, or `desc` for the newest first.
    order: Option<String>,
    /// The `next` of the previous page, read with the same filters and order.
    cursor: Option<String>,
    /// Items per page, 1 to 1000; 100 by default.
    limit: Option<u32>,
}

/// An operation with its id and its summary, whose errors are problems, and the lowest scopes that reach it, of which a
/// token needs one. None is a route that needs no token.
pub fn described<'a>(
    mut op: TransformOperation<'a>,
    scopes: &[Scope],
    id: &str,
    summary: &str,
) -> TransformOperation<'a> {
    // `aide` leaves out an empty list, so an open route states an empty requirement, which `secure` turns into `[]`.
    let requirement = |scope: &Scope| [(BEARER.to_owned(), vec![scope.name().to_owned()])].into_iter().collect();
    let open = scopes.is_empty().then(Default::default);
    op.inner_mut().security = scopes.iter().map(requirement).chain(open).collect();
    op.id(id).summary(summary).default_response::<ProblemJson>()
}

fn no_content<'a>(op: TransformOperation<'a>, description: &str) -> TransformOperation<'a> {
    op.response_with::<204, (), _>(|r| r.description(description))
}

fn routes(access: Access) -> ApiRouter<Arc<Api>> {
    let full = access == Access::Full;

    let mut actor = get_with(handlers::get_actor, |op| {
        described(op, &[Read], "getActor", "One actor: its address, type, state, version and parent.")
            .input::<Path<ActorPath>>()
            .response::<200, Json<ActorView>>()
    });
    let children = get_with(handlers::children, |op| {
        described(
            op,
            &[Read],
            "listChildren",
            "The direct children of one actor, in address order: the actors its turns created as children.",
        )
        .input::<(Path<ActorPath>, Query<PageQuery>)>()
        .response::<200, Json<PageView<cicada::ActorAddress>>>()
    });
    let mailbox = get_with(handlers::mailbox, |op| {
        described(
            op,
            &[Read],
            "listMailbox",
            "The pending messages of one actor, in delivery order, each marked running or pending.",
        )
        .input::<(Path<ActorPath>, Query<PageQuery>)>()
        .response::<200, Json<PageView<MailboxMessageView>>>()
    });
    let message = get_with(handlers::message_status, |op| {
        described(
            op,
            &[Read],
            "getMessage",
            "A message: pending, running or finished, with the retry or dismissal of a failure.",
        )
        .input::<Path<MessagePath>>()
        .response::<200, Json<MessageStatusView>>()
    });
    let mut type_by_name = get_with(handlers::type_by_name, |op| {
        described(op, &[Read, Worker], "getType", "One registered type with its JSON Schemas and whether it is paused.")
            .input::<Path<TypePath>>()
            .response::<200, Json<TypeView>>()
    });
    let mut watches = get_with(handlers::list_watches, |op| {
        described(
            op,
            &[Read],
            "listWatches",
            "The stored watches in the order of target and watcher, of one watcher and/or exactly one target.",
        )
        .input::<Query<WatchesQuery>>()
        .response::<200, Json<PageView<WatchView>>>()
    });
    let mut projection = get_with(handlers::projection_rows, |op| {
        described(
            op,
            &[Read],
            "listProjectionRows",
            "One page of the rows of a projection the serving node declares, filtered on its declared fields, from the \
             version reads serve: the highest complete one, any node's, or this node's while none is complete. 404 \
             no-such-projection for a name it does not declare. 409 projection-version-changed for a cursor of a \
             version no longer read: read again from the first page.",
        )
        .input::<(Path<ProjectionPath>, Query<ProjectionRowsQuery>)>()
        .response::<200, Json<ProjectionRowsView>>()
    });
    if full {
        projection = projection.delete_with(handlers::remove_projection, |op| {
            described(
                op,
                &[Operator],
                "removeProjection",
                "Removes every stored version of a projection, with its rows, in one transaction (ADR 0102). 404 \
                 no-such-projection when no version is stored. 409 projection-declared while the serving node \
                 declares it. Another node that still declares it builds it again at its next scan.",
            )
            .input::<Path<ProjectionPath>>()
            .response::<200, Json<RemoveProjectionResponse>>()
        });
        watches = watches
            .put_with(handlers::put_watch, |op| {
                described(
                    op,
                    &[Worker],
                    "setWatch",
                    "Sets a watch: the watcher is told when a message to the target fails, and when a watched actor \
                     goes away. Idempotent. The watcher must exist and declare the messages Failed and Stopped.",
                )
                .input::<Json<WatchRequest>>()
                .response_with::<201, Json<WatchView>, _>(|r| r.description("Set."))
                .response_with::<200, Json<WatchView>, _>(|r| r.description("It was set already."))
            })
            .delete_with(handlers::delete_watch, |op| {
                no_content(
                    described(op, &[Operator], "removeWatch", "Removes a watch; 404 when it is not stored.")
                        .input::<Query<WatchQuery>>(),
                    "Removed.",
                )
            });
        type_by_name = type_by_name
            .put_with(handlers::register_type, |op| {
                described(
                    op,
                    &[Worker],
                    "registerType",
                    "Registers a contract without hosting its type, so that creates and sends are accepted before a \
                     worker runs it. The server computes the hash. An equal hash answers the stored type with its \
                     first descriptions. A different one replaces the registration when its version or base version is \
                     higher and none is lower, or, for a type that the node does not host, on a node that runs as \
                     `dev`; else it is a 409. Schemas are checked for shape (422), not compiled.",
                )
                .input::<(Path<TypePath>, Json<RegisterTypeRequest>)>()
                .response_with::<200, Json<TypeView>, _>(|r| r.description("Registered, now or before."))
            })
            .delete_with(handlers::remove_type, |op| {
                no_content(
                    described(
                        op,
                        &[Operator],
                        "removeType",
                        "Removes a type's registration. Refused while actors of the type exist (409). A node that \
                         hosts the type registers it again at its next start.",
                    )
                    .input::<Path<TypePath>>(),
                    "Removed.",
                )
            });
        actor = actor
            .put_with(handlers::put_actor, |op| {
                described(
                    op,
                    &[Worker],
                    "createActor",
                    "Creates an actor with its initial state, which must match the registered state schema. An \
                     existing one is left untouched.",
                )
                .input::<(Path<ActorPath>, Json<CreateActorRequest>)>()
                .response_with::<201, Json<CreateActorResponse>, _>(|r| r.description("Created."))
                .response_with::<200, Json<CreateActorResponse>, _>(|r| r.description("It already existed."))
            })
            .delete_with(handlers::delete_actor, |op| {
                no_content(
                    described(
                        op,
                        &[Operator],
                        "deleteActor",
                        "Deletes an actor and every descendant (its children, theirs, and so on) and purges their \
                         mailboxes, in one transaction.",
                    )
                    .input::<Path<ActorPath>>(),
                    "Deleted.",
                )
            });
    }

    let router = ApiRouter::new()
        .api_route(
            "/actors",
            get_with(handlers::list_actors, |op| {
                let op = described(op, &[Read], "listActors", "Actor addresses, by prefix, labels and paused mailbox.");
                listed::<Json<PageView<cicada::ActorAddress>>>(op.input::<Query<ActorListQuery>>())
            }),
        )
        .api_route(
            "/actors/states",
            get_with(handlers::list_actor_states, |op| {
                let op = described(
                    op,
                    &[Read],
                    "listActorStates",
                    "Actors with their state, by prefix, labels and paused mailbox: the view of each actor GET \
                     /actors/{type}/{key} returns, with the order, filter and paging of listActors. A page is one read \
                     of the store; there is no snapshot across pages. Large states make large pages: pick a smaller \
                     limit for them.",
                );
                listed::<Json<PageView<ActorView>>>(op.input::<Query<ActorListQuery>>())
            }),
        )
        .api_route("/actors/{type}/{key}", actor)
        .api_route("/actors/{type}/{key}/children", children)
        .api_route("/actors/{type}/{key}/mailbox", mailbox)
        .api_route(
            "/actors/{type}/{key}/turn",
            get_with(handlers::running_turn, |op| {
                described(op, &[Read], "getTurn", "The turn running now on one actor; 404 when there is none.")
                    .input::<Path<ActorPath>>()
                    .response::<200, Json<RunningTurnView>>()
            }),
        )
        .api_route(
            "/changes",
            get_with(handlers::changes, |op| {
                described(
                    op,
                    &[Read],
                    "streamActorChanges",
                    "Hints that actors under a prefix may have changed, as Server-Sent Events (ADR 0035): best \
                     effort, with no state, history or replay. Read a changed actor again, and the whole prefix after \
                     a resync.",
                )
                .input::<Query<ChangesQuery>>()
                .response::<200, EventStream>()
            }),
        )
        .api_route(
            "/messages",
            get_with(handlers::list_pending, |op| {
                described(
                    op,
                    &[Read],
                    "listMessages",
                    "The pending messages of every actor under a prefix, by message type and correlation id, or only \
                     the overdue ones.",
                )
                .description("In the order of address, delivery time and sequence, unless `overdue` says otherwise.")
                .input::<Query<MessagesQuery>>()
                .response::<200, Json<PageView<MessageView>>>()
            }),
        )
        .api_route("/messages/{id}", message)
        .api_route(
            "/messages/{id}/caused",
            get_with(handlers::caused, |op| {
                described(
                    op,
                    &[Read],
                    "listCaused",
                    "The messages the turn that handled a message sent, one level down.",
                )
                .input::<(Path<MessagePath>, Query<PageQuery>)>()
                .response::<200, Json<PageView<MessageStatusView>>>()
            }),
        )
        .api_route(
            "/outcomes",
            get_with(handlers::outcomes, |op| {
                described(
                    op,
                    &[Read],
                    "listOutcomes",
                    "Finished messages with envelope and error, by actor, status, time, type, error and correlation \
                     id, from old to new or the newest first.",
                )
                .description(
                    "Open failures are `status=failed&handled=false`. A client that polls for new failures reads \
                     those with `order=desc` and a small `limit`.",
                )
                .input::<Query<OutcomesQuery>>()
                .response::<200, Json<PageView<OutcomeView>>>()
            }),
        )
        .api_route(
            "/stats",
            get_with(handlers::stats, |op| {
                described(
                    op,
                    &[Read],
                    "getStats",
                    "Counts of actors, turns, pending messages and failures under a prefix, in total and per type.",
                )
                .description(
                    "The cost grows with the number of rows under the prefix: ask every ten seconds or less often. \
                     The counts share one clock but not one snapshot.",
                )
                .input::<Query<StatsQuery>>()
                .response::<200, Json<StatsView>>()
            }),
        )
        .api_route(
            "/node",
            get_with(handlers::serving_node, |op| {
                described(
                    op,
                    &[Read, Worker],
                    "getServingNode",
                    "The node that answers: its version, what it offers, its settings, and what the caller's token may \
                     do. It reads no store, so it answers during a store outage too.",
                )
                .response_with::<200, Json<ServingNodeView>, _>(|r| {
                    r.description(
                        "The node that answered. Behind a load balancer the next request may reach another one.",
                    )
                })
            }),
        )
        .api_route(
            "/nodes",
            get_with(handlers::nodes, |op| {
                described(
                    op,
                    &[Read],
                    "listNodes",
                    "Every node with its status, its settings and the number of its running turns.",
                )
                .response::<200, Json<NodeListView>>()
            }),
        )
        .api_route(
            "/nodes/{node}",
            get_with(handlers::node, |op| {
                described(op, &[Read], "getNode", "One node with its status, its settings and its running turns.")
                    .input::<Path<NodePath>>()
                    .response::<200, Json<NodeDetailView>>()
            }),
        )
        .api_route(
            "/workers",
            get_with(handlers::workers, |op| {
                described(
                    op,
                    &[Read],
                    "listWorkers",
                    "Every worker seen in lease requests, with its status, what it says about itself and the number of \
                     its running turns.",
                )
                .response::<200, Json<WorkerListView>>()
            }),
        )
        .api_route(
            "/workers/{worker}",
            get_with(handlers::worker, |op| {
                described(
                    op,
                    &[Read],
                    "getWorker",
                    "One worker with its status, what it says about itself, and its running turns; 404 when no worker \
                     with this id was seen in the last day.",
                )
                .input::<Path<WorkerPath>>()
                .response::<200, Json<WorkerDetailView>>()
            }),
        )
        .api_route(
            "/turns",
            get_with(handlers::list_turns, |op| {
                described(op, &[Read], "listTurns", "The turns running now, optionally of one node or under a prefix.")
                    .input::<Query<TurnsQuery>>()
                    .response::<200, Json<PageView<RunningTurnView>>>()
            }),
        )
        .api_route(
            "/types",
            get_with(handlers::types, |op| {
                described(
                    op,
                    &[Read, Worker],
                    "listTypes",
                    "Every registered type with its JSON Schemas and whether it is paused.",
                )
                .response::<200, Json<TypeListView>>()
            }),
        )
        .api_route("/types/{name}", type_by_name)
        .api_route(
            "/projections",
            get_with(handlers::projections, |op| {
                described(
                    op,
                    &[Read],
                    "listProjections",
                    "Every projection the serving node declares (ADR 0102), in the order declared, with its status on \
                     this node and the version reads serve, and every stored projection it does not declare.",
                )
                .description(
                    "The store does not record which nodes declare a projection: one listed as undeclared here may still \
                     be built by another node.",
                )
                .response::<200, Json<ProjectionListView>>()
            }),
        )
        .api_route("/projections/{name}", projection)
        .api_route(
            "/projections/{name}/schema",
            get_with(handlers::projection_schema, |op| {
                described(
                    op,
                    &[Read],
                    "getProjectionSchema",
                    "The JSON Schema of a row of a projection the serving node declares, and the version it belongs \
                     to: this node's. A page whose version differs holds rows of another version.",
                )
                .input::<Path<ProjectionPath>>()
                .response::<200, Json<ProjectionSchemaView>>()
            }),
        )
        .api_route(
            "/projections/{name}/changes",
            get_with(handlers::projection_changes, |op| {
                described(
                    op,
                    &[Read],
                    "streamProjectionChanges",
                    "Hints of when to read the rows of a projection the serving node declares again, as Server-Sent \
                     Events (ADR 0102), sent by its own runner after the rows that reads serve changed. 404 \
                     no-such-projection for a name it does not declare.",
                )
                .input::<Path<ProjectionPath>>()
                .response::<200, ProjectionEventStream>()
            }),
        )
        .api_route("/watches", watches)
        .api_route(
            "/health",
            get_with(handlers::health, |op| {
                described(op, &[], "getHealth", "Whether the node runs and its store answers.")
                    .response::<200, Json<HealthView>>()
            }),
        )
        .api_route(
            "/openapi.json",
            get_with(handlers::openapi, |op| {
                described(
                    op,
                    &[Read, Worker],
                    "getOpenapiDocument",
                    "The OpenAPI 3.1 document of every described route that this node serves, those of flow runs among \
                     them when the host added them.",
                )
                .response_with::<200, Json<serde_json::Map<String, serde_json::Value>>, _>(|r| {
                    r.description(
                        "The OpenAPI document. A route that the host added without a description is not in it.",
                    )
                })
            }),
        );
    if full { write_routes(router).route("/actors/{type}/{key}", post(handlers::post_actor)) } else { router }
}

/// The routes that change something: only on the full router.
fn write_routes(router: ApiRouter<Arc<Api>>) -> ApiRouter<Arc<Api>> {
    router
        .api_route(
            "/actors/{type}/{key}/messages",
            post_with(handlers::send_message, |op| {
                described(
                    op,
                    &[Worker],
                    "sendMessage",
                    "Sends a message, whose payload must match the registered schema of its message type. Idempotent \
                     on its id. An actor that does not exist is a 404, or is created first when its type is registered \
                     with createOnSend.",
                )
                .input::<(Path<ActorPath>, Json<SendRequest>)>()
                .response_with::<202, Json<SendResponse>, _>(|r| r.description("Accepted."))
                .response_with::<200, Json<SendResponse>, _>(|r| r.description("That id was already accepted."))
            }),
        )
        .api_route(
            "/actors/{type}/{key}/state",
            put_with(handlers::replace_state, |op| {
                described(
                    op,
                    &[Operator],
                    "replaceActorState",
                    "Replaces the state of an existing actor, to repair it. Refused while a turn runs on the actor, and \
                     when its version is not the expected one.",
                )
                .description(
                    "The state must match the registered state schema, as for a create; a node that hosts the type also \
                     decodes it. The schema does not know what a state means: a changed journal of a flow can match and \
                     still break the run. The version goes up by 1. The mailbox, children, labels, pin and paused flag \
                     stay. A busy actor: pause it, wait until its turn ended, read it, replace the state and resume it. \
                     Problems: 404 no-such-instance, 404 no-such-type, 409 turn-running, 409 state-version-changed (its \
                     detail names the version now), 422 invalid-state, 422 invalid-address.",
                )
                .input::<(Path<ActorPath>, Json<ReplaceStateRequest>)>()
                .response_with::<200, Json<ActorView>, _>(|r| r.description("Replaced: the actor as it is now."))
            }),
        )
        .api_route(
            "/actors/{type}/{key}/turn/cancel",
            post_with(handlers::cancel_turn, |op| {
                described(
                    op,
                    &[Operator],
                    "cancelTurn",
                    "Asks the owning node to cancel the running turn, within one heartbeat.",
                )
                .input::<Path<ActorPath>>()
                .response_with::<202, (), _>(|r| r.description("The request is recorded."))
            }),
        )
        .api_route(
            "/types/{name}/pause",
            post_with(handlers::pause_type, |op| {
                no_content(
                    described(
                        op,
                        &[Operator],
                        "pauseType",
                        "Pauses a whole type: no new turn starts on any actor of it, also not on one created later. \
                         Messages queue up and running turns finish. Idempotent. It leaves the paused flag of each \
                         actor as it is. A new version of the contract keeps the pause; removing the type ends it. \
                         Once it answers, no turn of the type starts: it waits for the claims under way, and answers 503 \
                         claim-under-way when one hangs: the type is paused, but that turn may still start; pause it \
                         again to wait again. 404 no-such-type for a type that is not registered.",
                    )
                    .input::<Path<TypePath>>(),
                    "Paused.",
                )
            }),
        )
        .api_route(
            "/types/{name}/resume",
            post_with(handlers::resume_type, |op| {
                no_content(
                    described(
                        op,
                        &[Operator],
                        "resumeType",
                        "Resumes a paused type. Actors that were paused by themselves stay paused. Idempotent. 404 \
                         no-such-type for a type that is not registered.",
                    )
                    .input::<Path<TypePath>>(),
                    "Resumed.",
                )
            }),
        )
        .api_route(
            "/actors/{type}/{key}/mailbox/pause",
            post_with(handlers::pause_mailbox, |op| {
                no_content(
                    described(
                        op,
                        &[Operator],
                        "pauseMailbox",
                        "Pauses an actor: messages queue up, no new turn is started.",
                    )
                    .input::<Path<ActorPath>>(),
                    "Paused.",
                )
            }),
        )
        .api_route(
            "/actors/{type}/{key}/mailbox/resume",
            post_with(handlers::resume_mailbox, |op| {
                no_content(
                    described(op, &[Operator], "resumeMailbox", "Resumes a paused actor.").input::<Path<ActorPath>>(),
                    "Resumed.",
                )
            }),
        )
        .api_route(
            "/actors/{type}/{key}/mailbox/purge",
            post_with(handlers::purge_mailbox, |op| {
                described(
                    op,
                    &[Operator],
                    "purgeMailbox",
                    "Gives outcome purged to every pending message except one being handled; the actor stays.",
                )
                .input::<Path<ActorPath>>()
                .response::<200, Json<PurgeResponse>>()
            }),
        )
        .api_route(
            "/actors/bulk-pause",
            post_with(handlers::bulk_pause_actors, |op| {
                described(
                    op,
                    &[Operator],
                    "bulkPauseActors",
                    "Pauses actors by address or by filter, at most 1000 per call, in one transaction. Actors that are \
                     paused already are skipped, so repeat the call until `more` is false.",
                )
                .description(BULK_PAUSE)
                .input::<Json<BulkActorsRequest>>()
                .response_with::<200, Json<BulkResponse>, _>(|r| r.description("How many were paused."))
            }),
        )
        .api_route(
            "/actors/bulk-resume",
            post_with(handlers::bulk_resume_actors, |op| {
                described(
                    op,
                    &[Operator],
                    "bulkResumeActors",
                    "Resumes paused actors by address or by filter, at most 1000 per call, in one transaction. Repeat \
                     the call until `more` is false.",
                )
                .description(BULK_PAUSE)
                .input::<Json<BulkActorsRequest>>()
                .response_with::<200, Json<BulkResponse>, _>(|r| r.description("How many were resumed."))
            }),
        )
        .api_route(
            "/actors/bulk-delete",
            post_with(handlers::bulk_delete_actors, |op| {
                described(
                    op,
                    &[Operator],
                    "bulkDeleteActors",
                    "Deletes actors by address or by filter, at most 1000 per call and for at most 5 seconds, each with \
                     every descendant and all their mailboxes. Repeat the call until `more` is false.",
                )
                .description(
                    "Each actor goes with its descendants, also those that do not pass the filter, in a transaction of \
                     its own, so a call that fails half way keeps what it did. `affected` counts the actors deleted by \
                     themselves, without the descendants that went with them. List the same filter with `GET /actors` \
                     first to see what goes.",
                )
                .input::<Json<BulkActorsRequest>>()
                .response_with::<200, Json<BulkResponse>, _>(|r| r.description("How many were deleted."))
            }),
        )
        .api_route(
            "/messages/bulk-cancel",
            post_with(handlers::bulk_cancel, |op| {
                described(
                    op,
                    &[Operator],
                    "bulkCancelMessages",
                    "Cancels messages by ids or by filter, at most 1000 per call.",
                )
                .input::<Json<BulkRequest>>()
                .response::<200, Json<BulkResponse>>()
            }),
        )
        .api_route(
            "/messages/bulk-retry",
            post_with(handlers::bulk_retry, |op| {
                described(
                    op,
                    &[Operator],
                    "bulkRetryMessages",
                    "Retries messages by ids or by filter, at most 1000 per call. A filter takes only failures that \
                     were neither retried nor dismissed.",
                )
                .description(
                    "The filter fields mean what they mean on `GET /outcomes`, so a listing with \
                     `status=failed&handled=false` shows what goes. Give `until` the time of that listing to leave out \
                     failures that came after it. Ids also take cancelled, retried and dismissed messages. Not one \
                     transaction: a call that fails half way keeps what it did, and repeating it with the filter sends \
                     nothing twice. With a filter a call stops after 5 seconds with more: true, so repeat it until \
                     more is false, and give until: a copy that fails again is a new failure, so without it that may \
                     never end.",
                )
                .input::<Json<BulkFailuresRequest>>()
                .response::<200, Json<BulkResponse>>()
            }),
        )
        .api_route(
            "/messages/bulk-dismiss",
            post_with(handlers::bulk_dismiss, |op| {
                described(
                    op,
                    &[Operator],
                    "bulkDismissMessages",
                    "Marks failures as handled without a retry, by ids or by filter, at most 1000 per call. A \
                     dismissed failure leaves the open failures of `GET /outcomes` and a bulk retry by filter.",
                )
                .description(
                    "The outcome stays until its retention removes it, so its id still catches duplicates. Ids that \
                     are unknown, not failed or dismissed already are skipped and not counted. There is no undo; a \
                     dismissed message can still be retried by id.",
                )
                .input::<Json<BulkFailuresRequest>>()
                .response_with::<200, Json<BulkResponse>, _>(|r| r.description("How many were dismissed."))
            }),
        )
        .api_route(
            "/messages/{id}/cancel",
            post_with(handlers::cancel_message, |op| {
                no_content(
                    described(op, &[Operator], "cancelMessage", "Cancels a pending message.")
                        .input::<Path<MessagePath>>(),
                    "Cancelled.",
                )
            }),
        )
        .api_route(
            "/messages/{id}/retry",
            post_with(handlers::retry_message, |op| {
                described(
                    op,
                    &[Operator],
                    "retryMessage",
                    "Sends a failed or cancelled message again: a new message with a new id, caused by the original \
                     and otherwise as it was, its sender included. A \
                     target that no longer exists is a 404, or is created first when its type is registered with \
                     createOnSend.",
                )
                .input::<Path<MessagePath>>()
                .response_with::<202, Json<SendResponse>, _>(|r| r.description("Accepted."))
            }),
        )
        .api_route(
            "/leases",
            post_with(handlers::lease_turns, |op| {
                described(
                    op,
                    &[Worker],
                    "leaseTurns",
                    "Leases up to limit due turns of the given types for a trusted worker outside this server (ADR \
                     0040), with every field the worker needs to run them. The server needs no handler for the types; \
                     each type must be registered with exactly the given hash. Core alternatives are 200 results \
                     tagged by result; an empty batch is leased, not a long poll. 503 while this server is stopping.",
                )
                .input::<Json<LeaseTurnsRequest>>()
                .response_with::<200, Json<LeaseTurnsResponse>, _>(|r| r.description("Leased, or a contract mismatch."))
            }),
        )
        .api_route(
            "/leases/renew",
            post_with(handlers::renew_turn, |op| {
                described(
                    op,
                    &[Worker],
                    "renewTurn",
                    "Renews a lease through any server on the store; it never shortens. Reports an operator's cancel \
                     request, or that the lease is lost.",
                )
                .input::<Json<RenewTurnRequest>>()
                .response_with::<200, Json<RenewTurnResponse>, _>(|r| r.description("Renewed, or lease lost."))
            }),
        )
        .api_route(
            "/leases/release",
            post_with(handlers::release_turn, |op| {
                no_content(
                    described(
                        op,
                        &[Worker],
                        "releaseTurn",
                        "Gives a lease back without an outcome; the message is claimable at once. Does nothing when \
                         the epoch is not held, so a repeat is harmless. Never for a turn whose handler ended.",
                    )
                    .input::<Json<ReleaseTurnRequest>>(),
                    "Released, or nothing to release.",
                )
            }),
        )
        .api_route(
            "/leases/complete",
            post_with(handlers::complete_turn, |op| {
                described(
                    op,
                    &[Worker],
                    "completeTurn",
                    "Completes a leased turn with the report of its handler in one fenced commit, through any server \
                     on the store; called once per request, without retry or fallback. A rejected commit applied \
                     nothing: report the returned failure next. A lost lease says nothing about an earlier attempt.",
                )
                .input::<Json<CompleteTurnRequest>>()
                .response_with::<200, Json<CompleteTurnResponse>, _>(|r| {
                    r.description("Completed, rejected, or lease lost.")
                })
            }),
        )
        .api_route(
            "/messages/{id}/deliver-now",
            post_with(handlers::deliver_now, |op| {
                described(
                    op,
                    &[Operator],
                    "deliverMessageNow",
                    "Makes a pending message due now, at a new place in delivery order.",
                )
                .input::<Path<MessagePath>>()
                .response::<200, Json<MessageView>>()
            }),
        )
}

/// What a client should know of a bulk pause and a bulk resume.
const BULK_PAUSE: &str = "A call that changes more than 100 actors sends one `resync` on `GET /changes`, after which every \
    projection checks all its actors. For a whole type use `POST /types/{name}/pause` and `/resume`, which cost one \
    write.";

/// The title of the document.
const TITLE: &str = "Cicada HTTP API";

/// An OpenAPI document without paths, in this version.
pub fn empty_document() -> OpenApi {
    OpenApi {
        info: Info { title: TITLE.to_owned(), version: env!("CARGO_PKG_VERSION").to_owned(), ..Info::default() },
        ..OpenApi::default()
    }
}

/// The routes of `access`, which serve at `GET /openapi.json` their own document merged with those of `others`.
pub(crate) fn router(
    access: Access,
    system: ActorSystem,
    config: ApiConfig,
    others: &[ApiRoutes],
) -> Result<ApiRoutes, DocumentClash> {
    let mut document = empty_document();
    let router = routes(access).finish_api(&mut document);
    let document = settled(secure(document, problem_types::ALL));
    let served = document::merged(&document, others.iter().map(ApiRoutes::document))?;
    let ids = document::operations(&served).filter_map(|(.., operation)| operation["operationId"].as_str());
    let mut operations: Vec<String> = ids.map(str::to_owned).collect();
    operations.sort();
    let api = Arc::new(Api { system, config, document: served, operations });
    Ok(ApiRoutes::new(router.with_state(api), document))
}

/// The OpenAPI document of the full actor API alone, as [`actor_api`](crate::actor_api) serves it.
pub fn openapi_document() -> serde_json::Value {
    let mut document = empty_document();
    let _: Router<Arc<Api>> = routes(Access::Full).finish_api(&mut document);
    settled(secure(document, problem_types::ALL))
}

/// The description of the security scheme `bearer`.
const BEARER_DESCRIPTION: &str = "A bearer token, needed when the server checks tokens. Its scopes decide what it \
                                  reaches: `read` every route that reads, `worker` what a worker or a program that \
                                  starts work needs, `operator` every route. Each operation names the lowest scopes \
                                  that suffice; one of them is enough. A host that mounts the routers itself applies \
                                  its own check.";

/// `document`, whose operations are [`described`], with the token check: the security scheme `bearer`, `security: []` on
/// an open operation, a `401` problem answer on every operation that needs a token and a `403` on those that a token of
/// some scope does not reach, and `types`, the problem types it answers with, as the examples of `Problem.type`.
pub fn secure(document: OpenApi, types: &[&str]) -> serde_json::Value {
    let mut document = serde_json::to_value(&document).expect("an OpenAPI document serializes");
    let problem = |description: &str| {
        json!({
            "description": description,
            "content": {PROBLEM_JSON: {"schema": {"$ref": "#/components/schemas/Problem"}}},
        })
    };
    each_operation(&mut document, |operation| {
        if operation["security"] == json!([{}]) {
            operation["security"] = json!([]);
        }
        let scopes = scopes_of(operation);
        let responses = operation["responses"].as_object_mut().expect("an operation has responses");
        if scopes.is_some() {
            responses.insert("401".to_owned(), problem("No known bearer token."));
        }
        if scopes.is_some_and(|scopes| scopes.len() < Scope::ALL.len()) {
            responses.insert("403".to_owned(), problem("The token's scope does not reach this route."));
        }
    });
    let components = &mut document["components"];
    components["securitySchemes"] =
        json!({BEARER: {"type": "http", "scheme": "bearer", "description": BEARER_DESCRIPTION}});
    let problem_type = &mut components["schemas"]["Problem"]["properties"]["type"];
    problem_type["description"] = json!(
        "A URI identifying the kind of problem; the examples are every type this version returns. A client classifies \
         an error by `type`, and treats an unknown one, which a later version may add, by its HTTP status."
    );
    problem_type["examples"] = json!(types);
    document
}
