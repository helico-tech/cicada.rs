//! The Cicada HTTP API as axum routers: [`actor_api`] serves all of it for a node's [`ActorSystem`], [`actor_api_read`]
//! only what reads, and [`actor_health`] a public readiness check. Both API routers serve their OpenAPI 3.1 document at
//! `GET /openapi.json`. [`actor_api_documenting`] merges into it the documents of other routes, each an [`ApiRoutes`],
//! as a node of `App` does; `docs/openapi.json` is that document with the routes of flow runs.
//!
//! | Method and path | Success | Errors |
//! | --- | --- | --- |
//! | `PUT /actors/{type}/{key}` body `{state}` | 201 created, 200 exists | 400 no body or no state, 404 no type, 422 null state, a state that does not match its schema or cannot be decoded, bad address |
//! | `GET /actors/{type}/{key}` | 200 | 404 |
//! | `DELETE /actors/{type}/{key}` | 204 | 404 |
//! | `GET /actors?prefix=&cursor=&limit=` | 200 | |
//! | `GET /actors/states?prefix=&cursor=&limit=` (each actor with its state, one store read per page) | 200 | |
//! | `GET /actors/{type}/{key}/children?cursor=&limit=` (the addresses of the direct children) | 200 | 404 |
//! | `GET /changes?prefix=` (change hints as Server-Sent Events) | 200 `text/event-stream` | |
//! | `POST /actors/{type}/{key}/messages` body `{id?, type, payload, deliverAt or delay, correlationId?, headers?, retry?, retention?}` | 202, 200 duplicate id | 400 invalid retry or retention policy, 404, 409 id taken, 422 unknown type, a payload that does not match its schema or cannot be decoded |
//! | `GET /actors/{type}/{key}/mailbox?cursor=&limit=` | 200 | 404 |
//! | `POST /actors/{type}/{key}/mailbox/pause` | 204 | 404 |
//! | `POST /actors/{type}/{key}/mailbox/resume` | 204 | 404 |
//! | `POST /actors/{type}/{key}/mailbox/purge` | 200 `{purged}` | 404 |
//! | `POST /actors/bulk-pause` body `{addresses}` or `{prefix?, labels?}` (at most 1000 actors in one transaction; ADR 0144) | 200 `{affected, more}` | 400 no selection, two, or an empty one |
//! | `POST /actors/bulk-resume` body as of `bulk-pause` | 200 `{affected, more}` | 400 as `bulk-pause` |
//! | `POST /actors/bulk-delete` body as of `bulk-pause` (at most 1000 actors for at most 5 seconds, each with its descendants in a transaction of its own) | 200 `{affected, more}` | 400 as `bulk-pause` |
//! | `GET /actors/{type}/{key}/turn` | 200 | 404 no running turn |
//! | `POST /actors/{type}/{key}/turn/cancel` | 202 | 404 no running turn |
//! | `GET /messages?prefix=&messageType=&correlationId=&overdue=&cursor=&limit=` | 200 | 400 an `overdue` other than `true` or `false`, a filter that is empty or too long, a cursor of the other order |
//! | `GET /messages/{id}` | 200 | 404 |
//! | `POST /messages/{id}/cancel` | 204 | 404, 409 running or finished |
//! | `POST /messages/{id}/retry` | 202 | 404, 409 not retryable |
//! | `POST /messages/{id}/deliver-now` | 200 | 404, 409 running or finished |
//! | `POST /messages/bulk-cancel` body `{ids? or prefix?, messageType?}` | 200 `{affected, more}` | 400 |
//! | `POST /messages/bulk-retry` body `{ids}` or `{address? or prefix?, messageType?, errorContains?, since?, until?}` over the open failures | 200 `{affected, more}` | 400 no selection or two, a filter that is empty or too long |
//! | `POST /messages/bulk-dismiss` body as of `bulk-retry` | 200 `{affected, more}` | 400 as `bulk-retry` |
//! | `GET /node` (the node that answers, without a read of the store; ADR 0127) | 200 | |
//! | `GET /nodes` | 200 | |
//! | `GET /nodes/{node}` | 200 | 404 |
//! | `GET /workers` (workers seen in lease requests, display only, ADR 0084) | 200 | |
//! | `GET /workers/{worker}` | 200 | 404 |
//! | `GET /turns?node=&prefix=&cursor=&limit=` | 200 | |
//! | `GET /messages/{id}/caused?cursor=&limit=` | 200 | 404 |
//! | `GET /outcomes?address=&prefix=&status=&since=&until=&handled=&messageType=&errorContains=&node=&correlationId=&order=&cursor=&limit=` | 200 | 400 unknown status, an `order` other than `asc` or `desc`, a `handled` other than `true` or `false`, a filter that is empty or too long, `address` with `prefix` |
//! | `GET /stats?prefix=` | 200 `StatsView`: the counts in total and per type | |
//! | `GET /types` | 200 | |
//! | `GET /types/{name}` | 200 | 404 |
//! | `PUT /types/{name}` body `{state, messages, version?, baseVersion?}` (register a contract without hosting the type) | 200 new, equal, or a replacement: a higher version (ADR 0100), or any other on a `dev` node that does not host the type (ADR 0114) | 400 a malformed body, another field or a bad name, 409 another hash is registered and not replaced, 422 an invalid contract |
//! | `DELETE /types/{name}` | 204 | 404, 409 actors of the type exist |
//! | `POST /types/{name}/pause` (every actor of the type, also one created later; ADR 0140) | 204 | 404, 503 `claim-under-way`: the type is paused, but a claim from before the pause hangs, and its turn may still start |
//! | `POST /types/{name}/resume` | 204 | 404 |
//! | `GET /watches?watcher=&target=&cursor=&limit=` | 200 | 400 |
//! | `PUT /watches` body `{target, watcher}` | 201 created, 200 exists | 400, 404 no type or no such watcher, 422 a watcher that does not accept the notifications |
//! | `DELETE /watches?target=&watcher=` | 204 | 400 one of the two is missing, 404 |
//! | `GET /projections` (the projections this node declares, with their status, and the stored ones it does not declare; ADR 0102) | 200 `{items, undeclared}` | |
//! | `GET /projections/{name}?filter=&order=&cursor=&limit=` (rows of the version reads serve) | 200 `{version, complete, items, next}` | 400 a field that is no declared filter, a `filter` without `=`, a field given twice, an `order` other than `asc` or `desc`, a bad cursor, 404 `no-such-projection`, 409 `projection-version-changed` |
//! | `GET /projections/{name}/schema` | 200 `{version, schema}` | 404 `no-such-projection` |
//! | `GET /projections/{name}/changes` (the projection's hints as Server-Sent Events) | 200 `text/event-stream` | 404 `no-such-projection` |
//! | `DELETE /projections/{name}` (every stored version, with its rows) | 200 `{versions}` | 404 `no-such-projection` when no version is stored, 409 `projection-declared` while this node declares it |
//! | `POST /leases` body `{owner, types: {name: hash}, limit}` (lease turns for a trusted worker, ADR 0040) | 200 `{result: "leased", leases}` or `{result: "contractMismatch", type, registered, requested}` | 400, 413, 503 stopping |
//! | `POST /leases/renew` body `{actor, epoch}` | 200 `{result: "renewed", leaseUntil, ttl, cancelRequested}` or `{result: "leaseLost"}` | 400, 413 |
//! | `POST /leases/release` body `{actor, epoch}` | 204, also when nothing was held | 400, 413 |
//! | `POST /leases/complete` body `{actor, epoch, messageId, report}` | 200 `{result: "completed", outcome, cause, version, sent, cancelled}`, `{result: "rejected", failure}` or `{result: "leaseLost"}` | 400, 413 |
//! | `GET /health` | 200 | 503 |
//! | `GET /openapi.json` | 200 | |
//!
//! Every endpoint also answers `400` for a malformed body, path or query parameter, `503` when the store is unavailable
//! (worth retrying) and `500` for an unexpected error, a panic included (a bug; not worth retrying as such). Error
//! bodies are `application/problem+json` ([`cicada::api::Problem`], types in [`cicada::api::problem_types`]) with the
//! request's original path and query as `instance`. The bodies are those of [`cicada::api`].
//!
//! **Request bodies** are strict: an unknown key in the envelope (`{"paylaod": …}`, `{"delayMs": …}`), or inside its
//! `retry` and `retention` policies, is a `400`, so a misspelling is never silently ignored. A body larger than
//! [`ApiConfig::max_request_body_bytes`] (default 1 MiB) is refused with `413`: by its `Content-Length`, or while
//! reading, which stops one byte past the limit.
//!
//! **The schema check** (ADR 0026). The payload of a send and the state of a create or a replace are checked
//! against the registered JSON Schema of their message type or state, on every node, whether or not it hosts the type,
//! and refused with `422 invalid-payload` or `422 invalid-state`; a node that hosts the type then decodes them with
//! serde, with the same answer. It does so only while its contract of the type is the registered one: after a newer one
//! replaced it, the node checks like one that does not host the type (ADR 0121). The detail says which check refused. A
//! refusal by the schema names no place (`Payload of 'Add' does not match the registered schema; GET /types/counter has
//! it`): the check asks only whether the value matches, so a refused request costs time and memory in proportion to its
//! size. Nothing else runs after a refusal, not even the decoder of a node that hosts the type. A send that repeats an
//! id it finds pending or still shown is answered as a repeat first. The check, with the validator `jsonschema` on
//! draft 2020-12, asserts no `format`, loads nothing from outside the schema, and lets through what a schema it cannot
//! compile would check, with a warning once per schema. [`assert_message_sample`] and [`assert_state_sample`] test a
//! sample against both the schema and serde.
//!
//! **Remote turns** (ADR 0040). The four `/leases` routes are on [`actor_api`] only, and are trusted writes: an
//! epoch is a fence, not a secret, so the host's authentication must cover `/leases` and its children (and
//! `PUT /types/{name}`, which a worker registers with). Their bodies ([`cicada::api::leases`]) are stricter than the
//! others: besides unknown keys, a key repeated in any object at any depth (also one spelled with other escapes), a
//! missing body or field, and anything after the object are `400`, before any operation. Core alternatives (a lost
//! lease, a contract mismatch, a rejected commit) are `200` results tagged by `result`, never a problem status, so a
//! proxy's `404` or `409` cannot pass for one. A completion is attempted once per request, with no retry, fallback or
//! release; a whole report must fit [`ApiConfig::max_request_body_bytes`] and every proxy's limit.
//!
//! **The caller.** `GET /node` says what the node knows of the caller: the [`CallerView`](cicada::api::CallerView) in the
//! extensions of the request, which the token check of `App` puts there. Without one it answers `"auth": "host"`. A host
//! with a login of its own can put one in from a layer around these routes.
//!
//! **Paths.** The actor `sync/acme` is `/actors/sync/acme`; its key is written exactly as in the address.
//!
//! **Listings** take `cursor` (the `next` of the previous page) and `limit` (1..[`MAX_PAGE_SIZE`], default 100). A
//! `prefix` is a prefix of the address, such as `sync/` (one type) or `sync/ac`.
//!
//! **Change hints** (ADR 0035). `GET /changes?prefix=` streams the hints of [`cicada::ActorSystem::changes`] as
//! Server-Sent Events: `event: changed` with `data: {"address":"<canonical address>"}` (read that actor again) and
//! `event: resync` with `data: {}` (list the prefix again), the first event a `resync` once the store's source is live.
//! The prefix is the literal one of the listings; other query keys are ignored. No `id` or `retry` field, no replay
//! (`Last-Event-ID` is ignored), and a `: keep-alive` comment after each 15 seconds without output, which says nothing
//! about readiness. The `200` comes at once, with `Cache-Control: no-cache` and `X-Accel-Buffering: no`. Closing the
//! store ends the body without a final event (a request after the close gets an empty `200`, not `503`); stopping the
//! node does not. A host whose graceful shutdown waits for open requests ends these streams itself, e.g. by closing
//! the store in its shutdown future after the node stopped. `GET /projections/{name}/changes` frames the hints of
//! [`cicada::projection::DeclaredProjection::changes`] the same way, with `data: {"source":"<canonical address>"}`
//! on `changed`; its body also ends when the projection's runner stops (after a last `resync`) and when the node
//! stops, and is empty while no runner runs, so a browser's `EventSource` connects again after its delay.
//!
//! **Projections** (ADR 0102). Both routers serve the projections the serving node declares: their filters, schema and
//! status are that node's declaration, while the rows are those of the version reads serve, which another node may
//! have built; a page says its `version`, and `/schema` says its own. `filter` is split at the first `=` and repeats,
//! as `label` does on `GET /actors`. A cursor of a version no longer read is `409 projection-version-changed`: after a
//! newer version completed, and, during a first build, when nodes with different versions each serve their own behind
//! one address; read again from the first page.
//!
//! **Mounting.** The routers have no fallback, so a host can [`Router::nest`] or [`Router::merge`] them, and wraps the
//! API in its own authentication layers:
//!
//! ```no_run
//! # fn example(system: cicada::ActorSystem) {
//! use axum::Router;
//! use cicada_axum::{actor_api, actor_health};
//!
//! let app: Router = Router::new()
//!     .merge(actor_health(system.clone(), "/ready"))   // public readiness probe
//!     .nest("/internal", actor_api(system));           // .layer(your_auth_layer)
//! # }
//! ```

mod changes;
mod document;
mod handlers;
mod limits;
mod lists;
mod problem;
mod request;
mod routes;
mod schema_check;
mod scopes;
#[doc(hidden)]
pub mod support;

use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use cicada::ActorSystem;

pub use document::{ApiRoutes, DocumentClash};
use routes::Access;
pub use routes::openapi_document;
pub use schema_check::{assert_message_sample, assert_state_sample};
pub use scopes::{RouteScopes, Scope};

/// Largest accepted `limit` of a paged listing.
pub const MAX_PAGE_SIZE: usize = 1000;

/// Default largest request body: 1 MiB.
pub const DEFAULT_MAX_REQUEST_BODY_BYTES: usize = 1 << 20;

/// Content type of error bodies (RFC 9457).
pub const PROBLEM_JSON: &str = "application/problem+json";

/// Settings of [`actor_api_with`].
///
/// ```
/// use cicada_axum::ApiConfig;
///
/// let config = ApiConfig { app_version: Some("shop 1.4".into()), ..ApiConfig::default() };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiConfig {
    /// The largest request body accepted; a larger one gets `413`. Positive; default
    /// [`DEFAULT_MAX_REQUEST_BODY_BYTES`].
    pub max_request_body_bytes: usize,
    /// What the program calls its own version: the `appVersion` of `GET /node`. `App` gives the text of `App::version`.
    /// Default `None`.
    pub app_version: Option<String>,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self { max_request_body_bytes: DEFAULT_MAX_REQUEST_BODY_BYTES, app_version: None }
    }
}

pub(crate) struct Api {
    system: ActorSystem,
    config: ApiConfig,
    /// What `GET /openapi.json` answers.
    document: serde_json::Value,
    /// The ids of the operations in `document`, sorted.
    operations: Vec<String>,
}

/// The whole actor HTTP API, served by `system`, with the default [`ApiConfig`]. See the crate documentation.
pub fn actor_api(system: ActorSystem) -> Router {
    actor_api_with(system, ApiConfig::default())
}

/// The whole actor HTTP API, served by `system`, with `config`.
///
/// # Panics
///
/// When `config.max_request_body_bytes` is zero.
pub fn actor_api_with(system: ActorSystem, config: ApiConfig) -> Router {
    actor_api_documenting(system, config, &[]).expect("one document clashes with nothing").into()
}

/// As [`actor_api_with`], with a document at `GET /openapi.json` that also describes `others`: the routes that the host
/// merges next to these. It does not merge them itself, so a host can put a layer of its own on each. `App` does all of
/// this for the routes of `App::routes`.
///
/// ```no_run
/// # fn flow_routes(_: cicada::ActorSystem) -> cicada_axum::ApiRoutes { axum::Router::new().into() }
/// # fn example(system: cicada::ActorSystem) -> Result<axum::Router, cicada_axum::DocumentClash> {
/// use axum::Router;
/// use cicada_axum::{ApiConfig, actor_api_documenting};
///
/// let flows = [flow_routes(system.clone())]; // of cicada-actors
/// let api = actor_api_documenting(system, ApiConfig::default(), &flows)?;
/// Ok(flows.into_iter().fold(Router::from(api), |app, routes| app.merge(routes))) // .layer(your_auth_layer)
/// # }
/// ```
///
/// # Errors
///
/// A [`DocumentClash`] when two of them describe one route, or give one schema name to different schemas.
///
/// # Panics
///
/// When `config.max_request_body_bytes` is zero.
pub fn actor_api_documenting(
    system: ActorSystem,
    config: ApiConfig,
    others: &[ApiRoutes],
) -> Result<ApiRoutes, DocumentClash> {
    assert!(config.max_request_body_bytes > 0, "max_request_body_bytes must be positive");
    routes::router(Access::Full, system, config, others)
}

/// Only the routes of the actor HTTP API that read, served by `system`. It has no route that changes anything, so it is
/// safe to expose more widely than [`actor_api`]; authentication stays the host's.
pub fn actor_api_read(system: ActorSystem) -> Router {
    let routes = routes::router(Access::Read, system, ApiConfig::default(), &[]);
    routes.expect("one document clashes with nothing").into()
}

/// A readiness check at `path` (e.g. `/ready`): `200` with the body of the API's `GET /health` while the node is
/// running and its store is reachable, else `503 unhealthy` (problem+json). Mount it **outside** the host's
/// authentication, so probes (Kubernetes, load balancers) reach it without credentials; it tells only the node id and
/// its life-cycle state.
///
/// Use it as a readiness probe, not as a liveness probe: a store outage makes every node unready, and restarting the
/// nodes would not bring the store back.
pub fn actor_health(system: ActorSystem, path: &str) -> Router {
    let path = if path.starts_with('/') { path.to_owned() } else { format!("/{path}") };
    // The one route of this router reads only the system.
    let api = Api { system, config: ApiConfig::default(), document: serde_json::Value::Null, operations: Vec::new() };
    Router::new().route(&path, get(handlers::health)).with_state(Arc::new(api))
}
