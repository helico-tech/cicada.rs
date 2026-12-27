//! The JSON bodies of the HTTP contract, shared by the server routes (`cicada-axum`) and the remote client
//! (`cicada-client`), so the two cannot disagree on the format.
//!
//! Field names and order are part of the HTTP contract; every response field is written, absent values as
//! explicit `null`. Instants are ISO-8601 strings in UTC ([`crate::time::format_instant`]), durations are written
//! as ISO-8601 ([`crate::time::format_duration`]) and read as [`crate::time::serde_duration`] says.
//!
//! Request bodies ([`CreateActorRequest`], [`SendRequest`], [`RegisterTypeRequest`]) decode strictly: an unknown key in the envelope, or inside
//! its `retry` and `retention` policies, is an error, so a misspelling is never silently ignored. Payloads and states
//! inside them are plain JSON and stay lenient. Serialized, they leave absent optional fields out, so a node that does
//! not know a field yet still accepts a request that does not set it.
//!
//! The bodies of the remote turn operations (`/leases`, ADR 0040) are stricter in both directions; see [`leases`].
//! Those of the flow routes (`/flows`, ADR 0122) are in [`flows`], and those of the container routes (`/containers`,
//! ADR 0132) in [`containers`]. Those of the routes of an agent run (`/agent-runs`, ADR 0149) are in [`agents`].

pub mod agents;
pub mod containers;
pub mod flows;
pub mod leases;
mod mappings;

use std::collections::BTreeMap;
use std::time::Duration;

use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::address::ActorAddress;
use crate::retention::Retention;
use crate::retry::RetryPolicy;
use crate::runtime::{BulkSelection, FailureSelection, NodeHealth, NodeSettings, WorkerAbout};
use crate::store::{ActorFilter, ActorSelection, MessageId, NodeId, OutcomesQuery};
use crate::time::{Timestamp, serde_duration, serde_instant};
use crate::watch::WatchTarget;

pub(crate) use leases::Nullable;
pub use leases::{
    ActorCreateView, CompleteTurnRequest, CompleteTurnResponse, ControlEffectView, ControlView, LeaseTurnsRequest,
    LeaseTurnsResponse, ReleaseTurnRequest, RenewTurnRequest, RenewTurnResponse, StateReportView, TurnEffectsView,
    TurnFailureView, TurnLeaseView, TurnMessageView, TurnOutcomeView, TurnReportView, TurnSendView, WatchChangeView,
};

/// A request body whose fields contradict each other, e.g. "Give either deliverAt or delay, not both". The HTTP API
/// answers it with `400` and this text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RequestError(String);

/// Body of `PUT /actors/{type}/{key}`. The state is required: a body without it, or an empty body, is a `400`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateActorRequest {
    /// Initial state; never null. A type that keeps no data takes `{}`. It must match the state schema of the type
    /// (`GET /types/{name}`), or the create is refused with `422 invalid-state`.
    pub state: Value,
    /// Optional claim owner (node or worker id) the new instance is pinned to (ADR 0052): only that owner may run its
    /// turns. At most 200 characters, no NUL; absent or null for none, and left out when none. An instance that exists
    /// already keeps its own pin: read it with `GET /actors/{type}/{key}`.
    #[schemars(length(max = 200))]
    #[serde(rename = "pinnedTo", default, skip_serializing_if = "Option::is_none")]
    pub pinned_to: Option<NodeId>,
    /// Optional labels of the new instance, name to value (ADR 0098): at most 16, a name matching `[a-z][a-z0-9._-]*`
    /// of at most 100 characters, a value of 1 to 100 characters without a control character; `400` otherwise. Absent,
    /// null or `{}` for none, and left out when none. An instance that exists already keeps its own labels.
    #[schemars(with = "Option<BTreeMap<String, String>>")]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "null_as_empty")]
    pub labels: BTreeMap<String, String>,
}

/// A map that may be absent or `null`, both read as empty.
pub(crate) fn null_as_empty<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    Ok(Option::<BTreeMap<String, String>>::deserialize(deserializer)?.unwrap_or_default())
}

/// Response of `PUT /actors/{type}/{key}`: `201` when [`Self::created`], `200` when the instance already existed (unchanged).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CreateActorResponse {
    /// The instance's canonical address.
    pub address: ActorAddress,
    /// True when this request created the instance.
    pub created: bool,
}

/// Body of `PUT /actors/{type}/{key}/state` (ADR 0143).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplaceStateRequest {
    /// The whole new state; never null. It must match the state schema of the type (`GET /types/{name}`), or it is
    /// refused with `422 invalid-state`.
    pub state: Value,
    /// The `version` of the actor as it was read. When the actor has another version, nothing is written and the answer
    /// is `409 state-version-changed`. An actor that was deleted and created again starts at 0, so its version can be
    /// the one you read: compare `createdAt` too when that can happen.
    #[schemars(range(min = 0))]
    pub expected_version: i64,
}

/// Response of `GET /actors/{type}/{key}` and of `PUT /actors/{type}/{key}/state`: an instance snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActorView {
    /// The instance's canonical address.
    pub address: ActorAddress,
    /// The name of the instance's type, e.g. `sync`.
    #[serde(rename = "type")]
    pub type_name: String,
    /// Current state; never null.
    pub state: Value,
    /// How often the state was written: by a turn, or by an operator who replaced it (ADR 0143).
    pub version: i64,
    /// Store time of creation.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub created_at: Timestamp,
    /// True while the mailbox is paused: messages queue up, no new turn is claimed.
    #[serde(default)]
    pub paused: bool,
    /// The actor whose turn created this one as a child; null for an independent actor. Deleting or stopping the
    /// parent removes this actor too.
    #[serde(default)]
    pub parent: Option<ActorAddress>,
    /// The only claim owner (node or worker id) that may run its turns (ADR 0052); null when any may. Its messages wait
    /// while no executor with that id polls its type.
    #[schemars(length(max = 200))]
    #[serde(default)]
    pub pinned_to: Option<NodeId>,
    /// Its labels, name to value (ADR 0098): those of its create and, for a child, its parent's, fixed for its life.
    /// Always written, `{}` for none; a view from an older server, which does not write it, reads as none.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// The store time of the latest commit of a turn of this actor (ADR 0094), a claim-limit failure included, which
    /// runs no handler: when that turn ended. Null before the first, and for a new life of the address. Always written;
    /// a view from an older server, which does not write it, reads as none.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub last_turn_at: Option<Timestamp>,
}

/// One page of a listing (`GET /actors`, `GET /actors/{type}/{key}/children`, `GET /actors/{type}/{key}/mailbox`,
/// `GET /messages`, `GET /outcomes`, `GET /turns`, `GET /watches`).
///
/// Paging: pass [`Self::next`] back as the `cursor` query parameter to get the following page; it is null on the last
/// page. The page size is the `limit` query parameter (1..1000, default 100).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "{T}Page")]
pub struct PageView<T> {
    /// Items of this page, in the listing's order.
    pub items: Vec<T>,
    /// Opaque cursor of the next page, or null when this is the last one.
    pub next: Option<String>,
}

/// The retry policy of a served envelope, read leniently: one this version cannot decode reads as none.
fn lenient_retry<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<RetryPolicy>, D::Error> {
    Ok(Option::<Value>::deserialize(deserializer)?.and_then(|v| RetryPolicy::from_stored(&v, "a served message")))
}

/// The retention policy of a served envelope, read leniently.
fn lenient_retention<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Retention>, D::Error> {
    Ok(Option::<Value>::deserialize(deserializer)?.and_then(|v| Retention::from_stored(&v, "a served message")))
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

/// The version of a type view without one: an older server's, whose types are all at version 1.
fn version_one() -> u32 {
    1
}

/// Body of `POST /actors/{type}/{key}/messages`.
///
/// Delivery time is optional and given either as an absolute [`Self::deliver_at`] or as a relative [`Self::delay`],
/// never both. A delay is an ISO-8601 duration (`"PT5S"`), a short form (`"5s"`) or a whole number of milliseconds; a
/// negative one is `400`. A past `deliverAt` means "now".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendRequest {
    /// Dedup key; generated by the server when absent. Reuse it when retrying a send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<MessageId>,
    /// Message type name, as listed in the target type's contract.
    #[serde(rename = "type")]
    pub message_type: String,
    /// The message's JSON (without type tag). Defaults to `{}`. It must match the schema of its message type
    /// (`GET /types/{name}`), or the send is refused with `422 invalid-payload`.
    #[serde(default = "empty_object")]
    pub payload: Value,
    /// Absolute delivery time.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, skip_serializing_if = "Option::is_none", with = "serde_instant::option")]
    pub deliver_at: Option<Timestamp>,
    /// Relative delivery time: an ISO-8601 duration, a short form such as `5s`, or a whole number of milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "serde_duration::option")]
    #[schemars(schema_with = "crate::retry::optional_duration_schema")]
    pub delay: Option<Duration>,
    /// Opaque string passed through unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    /// Headers passed through unchanged.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// The message's retry policy, e.g. `{"maxAttempts": 4, "backoff": {"kind": "exponential", "initial": "PT1S",
    /// "max": "PT1M"}}`; absent for the policy of the actor's type, which is no retry unless the type says otherwise.
    /// An invalid policy is `400`. Ignored on a duplicate send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<RetryPolicy>,
    /// How long the message's record is kept once it finished, e.g. `{"done": {"kind": "remove"}}`; absent for the
    /// store default. An invalid policy is `400`. Ignored on a duplicate send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
}

impl BulkRequest {
    /// A request for these messages.
    pub fn ids(ids: Vec<MessageId>) -> Self {
        Self { ids: Some(ids), ..Self::default() }
    }

    /// A request for every message under `prefix`, of `message_type` when given.
    pub fn filter(prefix: impl Into<String>, message_type: Option<String>) -> Self {
        Self { ids: None, prefix: Some(prefix.into()), message_type }
    }

    /// The selection this request asks for; fails unless it gives either ids or a filter.
    pub fn selection(&self) -> Result<BulkSelection, RequestError> {
        match (&self.ids, &self.prefix, &self.message_type) {
            (None, None, None) => Err(RequestError("Give either ids or a filter (prefix, messageType)".to_owned())),
            (Some(_), None, None) => Ok(BulkSelection::Ids(self.ids.clone().unwrap_or_default())),
            (Some(_), _, _) => {
                Err(RequestError("Give either ids or a filter (prefix, messageType), not both".to_owned()))
            }
            (None, prefix, message_type) => Ok(BulkSelection::Filter {
                prefix: prefix.clone().unwrap_or_default(),
                message_type: message_type.clone(),
            }),
        }
    }
}

impl BulkFailuresRequest {
    /// A request for these messages.
    pub fn ids(ids: Vec<MessageId>) -> Self {
        Self { ids: Some(ids), ..Self::default() }
    }

    /// A request for the open failures of actors whose address starts with `prefix`; empty for all. Set the other
    /// fields to narrow it.
    pub fn prefix(prefix: impl Into<String>) -> Self {
        Self { prefix: Some(prefix.into()), ..Self::default() }
    }

    /// The selection this request asks for; fails unless it gives either ids or a filter.
    pub fn selection(&self) -> Result<FailureSelection, RequestError> {
        const FILTERS: &str = "address, prefix, messageType, errorContains, since, until";
        let Self { ids, address, prefix, message_type, error_contains, since, until } = self.clone();
        let filtered = address.is_some()
            || prefix.is_some()
            || message_type.is_some()
            || error_contains.is_some()
            || since.is_some()
            || until.is_some();
        match ids {
            Some(_) if filtered => Err(RequestError(format!("Give either ids or a filter ({FILTERS}), not both"))),
            Some(ids) => Ok(FailureSelection::Ids(ids)),
            None if !filtered => Err(RequestError(format!("Give either ids or a filter ({FILTERS})"))),
            None => {
                let mut query = OutcomesQuery::new().prefix(prefix.unwrap_or_default());
                (query.address, query.message_type, query.error_contains) = (address, message_type, error_contains);
                (query.since, query.until) = (since, until);
                Ok(FailureSelection::Matching(query))
            }
        }
    }
}

impl BulkActorsRequest {
    /// A request for these actors.
    pub fn addresses(addresses: impl IntoIterator<Item = ActorAddress>) -> Self {
        Self { addresses: Some(addresses.into_iter().collect()), ..Self::default() }
    }

    /// A request for the actors whose address starts with `prefix`, which is not empty. Add labels to narrow it.
    pub fn prefix(prefix: impl Into<String>) -> Self {
        Self { prefix: Some(prefix.into()), ..Self::default() }
    }

    /// Also requires the label `name` with `value`. [`Self::default`] with a label takes the actors under any address.
    pub fn label(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.labels.get_or_insert_default().insert(name.into(), value.into());
        self
    }

    /// The selection this request asks for; fails unless it gives either addresses or a filter, and when the prefix or
    /// the labels it gives are empty.
    pub fn selection(&self) -> Result<ActorSelection, RequestError> {
        let refused = |why: &str| Err(RequestError(why.to_owned()));
        let Self { addresses, prefix, labels } = self.clone();
        match (addresses, prefix, labels) {
            (None, None, None) => refused("Give either addresses or a filter (prefix, labels)"),
            (Some(addresses), None, None) if addresses.is_empty() => {
                refused("The addresses are empty: give at least one, or a filter (prefix, labels)")
            }
            (Some(addresses), None, None) => Ok(ActorSelection::Addresses(addresses)),
            (Some(_), _, _) => refused("Give either addresses or a filter (prefix, labels), not both"),
            (_, Some(prefix), _) if prefix.is_empty() => {
                refused("The prefix is empty: give one, or leave it out to select by labels alone")
            }
            (_, _, Some(labels)) if labels.is_empty() => {
                refused("The labels are empty: give at least one, or leave them out to select by prefix alone")
            }
            (None, prefix, labels) => {
                let mut filter = ActorFilter::prefix(prefix.unwrap_or_default());
                filter.labels = labels.unwrap_or_default();
                Ok(ActorSelection::Matching(filter))
            }
        }
    }
}

impl SendRequest {
    /// A send of `message_type` with `payload`, due now, without id or policies.
    pub fn new(message_type: impl Into<String>, payload: Value) -> Self {
        Self {
            id: None,
            message_type: message_type.into(),
            payload,
            deliver_at: None,
            delay: None,
            correlation_id: None,
            headers: BTreeMap::new(),
            retry: None,
            retention: None,
        }
    }
}

/// Response of `POST /actors/{type}/{key}/messages`: `202` when accepted, `200` when the id was already accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SendResponse {
    /// The message id.
    pub id: MessageId,
    /// Effective delivery time (store time); null for a duplicate whose original is no longer known.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub deliver_at: Option<Timestamp>,
}

/// A message envelope as served by the mailbox, status and outcome endpoints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageView {
    /// Unique id; the dedup key for sends.
    pub id: MessageId,
    /// The target instance.
    pub to: ActorAddress,
    /// The sending instance, or null for a send from outside an actor.
    pub from: Option<ActorAddress>,
    /// The message type name.
    #[serde(rename = "type")]
    pub message_type: String,
    /// The payload (without type tag).
    pub payload: Value,
    /// Effective delivery time (store time).
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub deliver_at: Timestamp,
    /// Opaque string passed through.
    pub correlation_id: Option<String>,
    /// Headers passed through, such as those an observer adds.
    pub headers: BTreeMap<String, String>,
    /// Store-assigned sequence number; the tie-breaker for equal `deliverAt`.
    pub seq: i64,
    /// Number of claims, including crash recoveries and runs before a reschedule.
    pub attempt: u32,
    /// Number of failed runs that were retried, under [`Self::retry`] or the actor type's policy; 0 when it never failed.
    #[serde(default)]
    pub failures: u32,
    /// Number of lost claims: their turn neither committed nor gave the lease back (their node died, their lease ran
    /// out, or their commit did not get through). The next claim counts it (ADR 0025), or a replace of the actor's state
    /// that comes before it (ADR 0143). A node fails the message at its claim limit. Never goes back; 0 when a view
    /// without it is read.
    #[serde(default)]
    pub lost_claims: u32,
    /// The error of the most recent retried failure, or null.
    #[serde(default)]
    pub last_error: Option<String>,
    /// The retry policy the sender attached, or null: the message follows the policy of its actor's type, which is no
    /// retry unless the type says otherwise. Decoded tolerantly: a policy this version cannot read (e.g. a backoff kind
    /// of a newer node) is null rather than failing the whole response.
    #[serde(default, deserialize_with = "lenient_retry")]
    pub retry: Option<RetryPolicy>,
    /// The id of the message whose turn sent this one, or of the original message in an operator retry.
    /// For a `Stopped` notice, it is the id of the message handled by the turn that stopped or deleted the actor,
    /// removed it with an ancestor, or found it absent through `watch_existing`.
    /// Null for ordinary sends from outside an actor, `Failed` notices, and notices of removals outside a turn.
    #[serde(default)]
    pub caused_by: Option<MessageId>,
    /// How long the sender wants the record kept once the message finished, or null (store default). Decoded
    /// tolerantly like [`Self::retry`].
    #[serde(default, deserialize_with = "lenient_retention")]
    pub retention: Option<Retention>,
    /// True for a notification of a watch (`Failed` or `Stopped`), which only the store writes; a sender cannot set it.
    #[serde(default)]
    pub notification: bool,
}

/// A stored watch (`GET /watches`, `PUT /watches`): `watcher` is told of the events of `target`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WatchView {
    /// What is watched: an address (`type/key`), a type prefix that ends at a dot (`billing` matches `billing` and
    /// `billing.invoices`), or `*` for every type.
    pub target: WatchTarget,
    /// The actor that is told.
    pub watcher: ActorAddress,
}

/// Body of `PUT /watches`. The watcher must exist and its type must declare the messages `Failed` and `Stopped`; the
/// target need not exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WatchRequest {
    /// What to watch: an address, a type prefix or `*`; anything else is `400`.
    pub target: WatchTarget,
    /// The actor to tell.
    pub watcher: ActorAddress,
}

/// A message of a mailbox listing (`GET /actors/{type}/{key}/mailbox`): the envelope and whether it is running.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MailboxMessageView {
    /// The envelope.
    #[serde(flatten)]
    pub message: MessageView,
    /// `running` for the message a turn is handling, otherwise `pending`.
    pub state: MessageState,
}

/// Where a message is in its life cycle, as served by `GET /messages/{id}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MessageState {
    /// Waiting in the mailbox.
    Pending,
    /// A turn is handling it under a valid lease.
    Running,
    /// Handled; effects applied.
    Done,
    /// Ended as failed; see the error.
    Failed,
    /// Cancelled by an administrator.
    Cancelled,
    /// Removed because its instance was stopped or deleted.
    Purged,
}

impl MessageState {
    /// True for the four terminal states.
    pub fn is_finished(self) -> bool {
        !matches!(self, MessageState::Pending | MessageState::Running)
    }
}

/// Response of `GET /messages/{id}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageStatusView {
    /// The message id.
    pub id: MessageId,
    /// Where the message is in its life cycle.
    pub status: MessageState,
    /// Error of a failed message.
    #[serde(default)]
    pub error: Option<String>,
    /// Number of failed runs of this message that were retried under its retry policy or its type's: a `pending`
    /// message with `failures > 0` is waiting for its next attempt.
    #[serde(default)]
    pub failures: u32,
    /// The error of the most recent retried failure, or null.
    #[serde(default)]
    pub last_error: Option<String>,
    /// Store time of the outcome, for finished messages.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub finished_at: Option<Timestamp>,
    /// The node or worker that holds the lease of a running message, or whose turn ended a finished one. Null for a
    /// message that failed at the claim limit: no turn ended it.
    #[serde(default)]
    pub node: Option<String>,
    /// Lease expiry (store time), for running messages.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub lease_until: Option<Timestamp>,
    /// Store time at which the turn that runs or ended the message started: its claim. Null when no turn did. While
    /// nodes older than 0.42.0 still run, a turn that such a node claimed has null, or the start of an earlier turn of
    /// that actor; from the moment that every node is on 0.42.0, each turn that starts has its own.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub started_at: Option<Timestamp>,
    /// The id of the latest copy that an operator's retry sent, or null when there was none. Set on failed and cancelled
    /// messages.
    #[serde(default)]
    pub retried_by: Option<MessageId>,
    /// Store time at which an operator dismissed the failure; null when it was not dismissed.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub dismissed_at: Option<Timestamp>,
    /// The envelope; for finished messages as it left the mailbox.
    pub message: MessageView,
}

/// A turn running now, as listed by `GET /turns` and served by `GET /actors/{type}/{key}/turn`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunningTurnView {
    /// The instance.
    pub actor: ActorAddress,
    /// The message being handled.
    pub message_id: MessageId,
    /// The node holding the lease.
    pub node: NodeId,
    /// Lease expiry (store time).
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub lease_until: Timestamp,
    /// Store time at which the turn that runs now started: its claim. While nodes older than 0.42.0 still run, a turn
    /// that such a node claimed has null, or the start of an earlier turn of that actor; from the moment that every
    /// node is on 0.42.0, each turn that starts has its own.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub started_at: Option<Timestamp>,
    /// True when an operator asked to cancel this turn.
    pub cancel_requested: bool,
}

/// A node, as listed by `GET /nodes`. Display only; leases decide who runs what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NodeView {
    /// The node.
    pub id: NodeId,
    /// The names of the types it hosts; empty for a send-only node.
    pub hosted: Vec<String>,
    /// Store time of its first heartbeat.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub started_at: Timestamp,
    /// Store time of its latest heartbeat.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub last_seen: Timestamp,
    /// `alive` (seen under 30 s ago), `suspect` (under 2 min ago) or `dead`, in the store's clock.
    pub status: NodeHealth,
    /// The number of its turns running now.
    pub running_turns: usize,
    /// The OS host name the node reported, absent when its lookup gave none or an older node wrote the row. It may
    /// identify a machine or container; it is not authenticated and not an identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    /// The version of the `cicada` crate the node was built with, not that of its application.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cicada_version: Option<String>,
    /// The label the node was configured with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The settings the node runs with; absent when an older version wrote the row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<NodeSettings>,
}

/// Response of `GET /nodes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NodeListView {
    /// Every node, by id.
    pub items: Vec<NodeView>,
}

/// A worker, as listed by `GET /workers` (ADR 0084): an owner of accepted lease requests. Display only; leases decide
/// who runs what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkerView {
    /// The worker: the owner its lease requests name.
    pub id: NodeId,
    /// The names of the types of its latest recorded lease request.
    pub hosted: Vec<String>,
    /// Store time of its first recorded lease request.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub first_seen: Timestamp,
    /// Store time of its latest recorded lease request; a serving system records one at most every 10 s.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub last_seen: Timestamp,
    /// `alive` while it holds a valid lease or was seen under 30 s ago, `suspect` (under 2 min ago) or `dead`, in the
    /// store's clock. A worker that is gone reads `alive` until its leases expire.
    pub status: NodeHealth,
    /// The number of valid leases it holds now.
    pub running_turns: usize,
    /// What the worker said about itself (ADR 0139); null for a worker that says nothing.
    #[serde(default)]
    pub about: Option<WorkerAbout>,
}

/// Response of `GET /workers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerListView {
    /// Every worker, by id.
    pub items: Vec<WorkerView>,
}

/// Response of `GET /workers/{worker}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerDetailView {
    /// The worker.
    #[serde(flatten)]
    pub worker: WorkerView,
    /// The turns it runs now, each with its actor, its message and when it started.
    pub turns: Vec<RunningTurnView>,
}

/// Response of `GET /nodes/{node}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NodeDetailView {
    /// The node.
    #[serde(flatten)]
    pub node: NodeView,
    /// Its turns running now.
    pub turns: Vec<RunningTurnView>,
}

/// Response of `GET /node`: the node that answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServingNodeView {
    /// The node; its row is `GET /nodes/{node}`.
    pub id: NodeId,
    /// Life-cycle state of the node's runtime (`STARTED`, …), as in `GET /health`.
    pub state: String,
    /// The version of the `cicada` crate the node was built with.
    pub cicada_version: String,
    /// What the program calls its own version, such as `cicada-server 0.42.0`; null when it says none.
    #[schemars(with = "Nullable<String>")]
    pub app_version: Option<String>,
    /// The label the node was configured with, or null.
    #[schemars(with = "Nullable<String>")]
    pub label: Option<String>,
    /// True for `dev`, the node of one developer: a changed contract replaces the stored one.
    pub dev: bool,
    /// The `operationId` of every operation in this node's `GET /openapi.json`, sorted. Look here before showing an
    /// optional part: `startFlowRun` is there only when the node has the routes of flow runs. It does not depend on the
    /// caller's scope.
    pub operations: Vec<String>,
    /// The names of the projections this node declares, such as `cicada.flow-runs`; their status is `GET /projections`.
    pub projections: Vec<String>,
    /// The largest request body the routes of actors and messages take; a larger one is 413.
    #[schemars(range(min = 1))]
    pub max_request_body_bytes: usize,
    /// The settings this node runs with.
    pub settings: NodeSettings,
    /// Who asks, as far as the node knows.
    pub caller: CallerView,
}

/// What the node knows about the caller of a request.
///
/// The token check of `serve` puts it in the extensions of the request, where `GET /node` reads it. A host that
/// authenticates by itself may put its own there; without one the answer is [`CallerView::default`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "What the node knows about the caller of this request.")]
pub struct CallerView {
    /// How the caller was let in.
    pub auth: CallerAuth,
    /// The scopes of the token; `operator` on an open node, and empty with `host`, unless the host names them.
    pub scopes: Vec<TokenScope>,
    /// The name of the token, as the node logs it with each operator write; null when it has none.
    #[schemars(with = "Nullable<String>")]
    pub name: Option<String>,
}

/// Who let the caller of a request in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CallerAuth {
    /// The node checked a bearer token.
    Tokens,
    /// The node runs without auth, as `dev` does.
    Open,
    /// The program that embeds the node authenticates, and the node does not know the caller.
    #[default]
    Host,
}

/// What a token may reach. A token has one or more scopes; `read` and `worker` do not include each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TokenScope {
    /// The routes that read, with every state and every message: those whose security names `read`.
    Read,
    /// The routes that a worker or a program that starts work needs: those whose security names `worker`.
    Worker,
    /// Every route.
    Operator,
}

impl TokenScope {
    /// Every scope.
    pub const ALL: [Self; 3] = [Self::Read, Self::Worker, Self::Operator];

    /// Its name in the document, in a line of tokens and in JSON.
    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Worker => "worker",
            Self::Operator => "operator",
        }
    }
}

/// Response of `POST /actors/{type}/{key}/mailbox/purge`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PurgeResponse {
    /// The number of messages that received outcome `purged`.
    pub purged: u64,
}

/// Body of `POST /messages/bulk-cancel`: either [`Self::ids`] or a filter, a [`Self::prefix`] and/or a
/// [`Self::message_type`], not both and not neither.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BulkRequest {
    /// The messages to act on, at most 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<MessageId>>,
    /// Only messages of actors whose address starts with this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Only messages of this type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_type: Option<String>,
}

/// Body of `POST /messages/bulk-retry` and `POST /messages/bulk-dismiss`: either `ids` or a filter over the open
/// failures, the failed messages that were neither retried nor dismissed. Not both and not neither, else `400`. A
/// filter is any of the other fields, all of which must match. They mean what they mean on `GET /outcomes`. A field that
/// is `null` is no filter, as if it were left out: a variable that is not set selects more messages, not fewer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BulkFailuresRequest {
    /// The messages to act on, at most 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<MessageId>>,
    /// Only failures of the one actor at this address. Not together with `prefix`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<ActorAddress>,
    /// Only failures of actors whose address starts with this; `order/7` also matches `order/71`. Empty for every
    /// open failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Only messages of this type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_type: Option<String>,
    /// Only messages whose error holds this text, upper and lower case told apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_contains: Option<String>,
    /// Only messages that finished at or after this instant.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, skip_serializing_if = "Option::is_none", with = "serde_instant::option")]
    pub since: Option<Timestamp>,
    /// Only messages that finished before this instant, which is not included.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, skip_serializing_if = "Option::is_none", with = "serde_instant::option")]
    pub until: Option<Timestamp>,
}

/// Body of `POST /actors/bulk-pause`, `POST /actors/bulk-resume` and `POST /actors/bulk-delete` (ADR 0144): either
/// `addresses` or a filter of `prefix` and/or `labels`. Both, neither, and one of them that is empty or `null` are `400`,
/// so that a lost value cannot select more actors. Leave out a field that you do not use.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BulkActorsRequest {
    /// The actors to act on, at most 1000; ones that do not exist are skipped.
    #[schemars(with = "Vec<ActorAddress>", length(min = 1, max = 1000))]
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "not_null")]
    pub addresses: Option<Vec<ActorAddress>>,
    /// Only actors whose address starts with this: `order/` is one type, and `order/7` is also `order/71`. Never empty.
    #[schemars(with = "String", length(min = 1))]
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "not_null")]
    pub prefix: Option<String>,
    /// Only actors with all of these labels, name to value; at least one and at most 16.
    #[schemars(with = "BTreeMap<String, String>", extend("minProperties" = 1, "maxProperties" = 16))]
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "not_null")]
    pub labels: Option<BTreeMap<String, String>>,
}

/// Reads a field that may be left out and must not be `null`: a script that lost a value sends that.
fn not_null<'de, D: Deserializer<'de>, T: Deserialize<'de>>(value: D) -> Result<Option<T>, D::Error> {
    match Option::deserialize(value)? {
        None => Err(D::Error::custom("a filter or the addresses are null; leave out a field that you do not use")),
        given => Ok(given),
    }
}

/// Response of `POST /messages/bulk-cancel`, `POST /messages/bulk-retry`, `POST /messages/bulk-dismiss`, `POST
/// /actors/bulk-pause`, `POST /actors/bulk-resume` and `POST /actors/bulk-delete`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BulkResponse {
    /// How many messages or actors were acted on; ones that were not eligible are not counted.
    pub affected: u64,
    /// True when matches remain beyond the cap of 1000 per call, or when a retry by filter or a delete of actors stopped
    /// after 5 seconds.
    pub more: bool,
}

/// A retained outcome, as listed by `GET /outcomes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OutcomeView {
    /// The message id.
    pub id: MessageId,
    /// The message's target.
    pub actor: ActorAddress,
    /// The terminal status.
    pub status: MessageState,
    /// The error of a failed message.
    pub error: Option<String>,
    /// Store time of the outcome.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub finished_at: Timestamp,
    /// The id of the latest copy that an operator's retry sent, or null when there was none. Set on failed and cancelled
    /// messages.
    #[serde(default)]
    pub retried_by: Option<MessageId>,
    /// Store time at which an operator dismissed the failure; null when it was not dismissed.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub dismissed_at: Option<Timestamp>,
    /// The node or worker whose turn ended the message; null for one cancelled while pending, for a purged one, for one
    /// that failed at the claim limit, and for one of a node before this field.
    #[serde(default)]
    pub node: Option<String>,
    /// Store time at which the turn that ended the message started: its claim. Null when no turn did. While nodes older
    /// than 0.42.0 still run, a turn that such a node claimed has null, or the start of an earlier turn of that actor;
    /// from the moment that every node is on 0.42.0, each turn that starts has its own. The turn took `finishedAt`
    /// minus `startedAt`.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub started_at: Option<Timestamp>,
    /// The envelope as it left the mailbox.
    pub message: MessageView,
}

/// Response of `GET /stats`: what is stored under an address prefix, in total and per type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct StatsView {
    /// The number of actors.
    pub actors: u64,
    /// The number of actors whose mailbox is paused.
    pub paused: u64,
    /// The number of turns running now.
    pub running: u64,
    /// The number of pending messages, including one being handled and delayed ones.
    pub pending: u64,
    /// The number of pending messages whose delivery time has come, including one being handled and those of paused
    /// actors.
    pub due: u64,
    /// The earliest delivery time of a pending message that is due now; null when none is due.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub oldest_due: Option<Timestamp>,
    /// The number of failed outcomes that `GET /outcomes` lists.
    pub failed: u64,
    /// The number of those that were neither retried nor dismissed.
    pub open_failed: u64,
    /// The same counts per type, by name: every type with an actor, a pending message or a failure under the prefix,
    /// also one that is no longer registered.
    pub types: Vec<TypeStatsView>,
}

/// The counts of one type in a [`StatsView`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TypeStatsView {
    /// The type name, e.g. `sync`.
    #[serde(rename = "type")]
    pub type_name: String,
    /// The number of actors.
    pub actors: u64,
    /// The number of actors whose mailbox is paused.
    pub paused: u64,
    /// The number of turns running now.
    pub running: u64,
    /// The number of pending messages, including one being handled and delayed ones.
    pub pending: u64,
    /// The number of pending messages whose delivery time has come, including one being handled and those of paused
    /// actors.
    pub due: u64,
    /// The earliest delivery time of a pending message that is due now; null when none is due.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub oldest_due: Option<Timestamp>,
    /// The number of failed outcomes that `GET /outcomes` lists.
    pub failed: u64,
    /// The number of those that were neither retried nor dismissed.
    pub open_failed: u64,
}

/// A registered type's contract and its pause, as served by `GET /types`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TypeView {
    /// The type's name, e.g. `sync`.
    pub name: String,
    /// The contract hash (`sha256:…`).
    pub hash: String,
    /// JSON Schema of the state.
    pub state: Value,
    /// JSON Schema per message type name.
    pub messages: BTreeMap<String, Value>,
    /// The type's version (ADR 0100); always written, and 1 in a view of a server before 0.34.0.
    #[serde(default = "version_one")]
    #[schemars(range(min = 1))]
    pub version: u32,
    /// The version of what Cicada writes into the type, such as a flow's journal; always written, and 0 in a view of
    /// a server before 0.34.0.
    #[serde(rename = "baseVersion", default)]
    pub base_version: u32,
    /// The state in which a message to an absent instance creates it (ADR 0118); absent when instances are only created
    /// explicitly.
    #[serde(rename = "createOnSend", default, skip_serializing_if = "Option::is_none")]
    pub create_on_send: Option<Value>,
    /// True while the type is paused (ADR 0140): no new turn starts on any of its actors. Always written, and false in a
    /// view of a server before 0.42.0.
    #[serde(default)]
    pub paused: bool,
}

/// Body of `PUT /types/{name}`: the schemas of a contract to register without hosting its type. `state` and `messages`
/// are required; the name comes from the path and the server computes the hash, so neither is a field. `version` and
/// `baseVersion` are optional, 1 and 0 when absent (ADR 0100); a server before 0.34.0 refuses them. `createOnSend` is
/// optional too (ADR 0118); an older server refuses it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisterTypeRequest {
    /// JSON Schema of the state: an object or a boolean.
    pub state: Value,
    /// JSON Schema per message type name, each an object or a boolean; may be empty.
    pub messages: BTreeMap<String, Value>,
    /// The type's version, 1 to 2147483647; 1 when absent. A higher version than the registered one replaces it.
    #[schemars(range(min = 1, max = 2147483647))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    /// The version of what Cicada writes into the type, 0 to 2147483647; 0 when absent.
    #[schemars(range(max = 2147483647))]
    #[serde(rename = "baseVersion", default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<u32>,
    /// The state in which a message to an absent instance creates it (ADR 0118); absent or null when instances are only
    /// created explicitly. It must match the schema `state`.
    #[serde(rename = "createOnSend", default, skip_serializing_if = "Option::is_none")]
    pub create_on_send: Option<Value>,
}

/// Response of `GET /types`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TypeListView {
    /// Every registered type, by name.
    pub items: Vec<TypeView>,
    /// True on a node that replaces a registered contract by another at the same or a lower version, as `dev` does (ADR
    /// 0114): a worker then registers without comparing first. Written only when true; absent means false.
    #[serde(rename = "replacesContracts", default, skip_serializing_if = "std::ops::Not::not")]
    pub replaces_contracts: bool,
}

/// Response of `GET /health` when healthy (`200`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HealthView {
    /// Always `up`; an unhealthy node answers `503` with a problem.
    pub status: String,
    /// This node's id.
    pub node: String,
    /// Life-cycle state of the node's runtime (`STARTED`, …).
    pub state: String,
}

/// A projection the serving node declares (ADR 0102), as listed by `GET /projections`: this node's declaration and
/// status, and the version reads serve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionView {
    /// Its name, e.g. `code-findings`.
    pub name: String,
    /// The version this node declares.
    pub version: u32,
    /// The complete version reads serve, any node's; null while none is complete.
    pub served_version: Option<u32>,
    /// The row fields a read may filter on, as this node declares them.
    pub filters: Vec<String>,
    /// The type names of the actors its rows are made from: those it names, and those the last scan found that it takes
    /// by their contract.
    pub sources: Vec<String>,
    /// `building` (this node's version is not complete yet), `complete` (it is, and served) or `stopped` (a higher
    /// version is complete, so this node writes nothing more). A later version may add states.
    pub state: String,
    /// The actors the last scan of this node found behind.
    pub behind: u64,
    /// The actors whose last try on this node failed.
    pub failing: ProjectionFailingView,
    /// Store time of the end of this node's last scan; null before the first.
    #[schemars(with = "Option<Timestamp>")]
    #[serde(default, with = "serde_instant::option")]
    pub last_scan_at: Option<Timestamp>,
}

/// The failing actors of a [`ProjectionView`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectionFailingView {
    /// How many there are.
    pub count: u64,
    /// Up to 10 of them, in address order.
    pub actors: Vec<FailingActorView>,
}

/// An actor whose rows could not be made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FailingActorView {
    /// The actor.
    pub source: ActorAddress,
    /// Why its last try failed.
    pub error: String,
    /// Store time of its next try, about.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub next_try: Timestamp,
}

/// Response of `GET /projections`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectionListView {
    /// Every projection the serving node declares, in the order declared.
    pub items: Vec<ProjectionView>,
    /// Every projection that is stored and that the serving node does not declare, by name. Delete one with `DELETE
    /// /projections/{name}` once no node declares it.
    pub undeclared: Vec<StoredProjectionView>,
}

/// A stored projection that the serving node does not declare.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StoredProjectionView {
    /// Its name, e.g. `code-findings`.
    pub name: String,
    /// Its stored versions, the lowest first.
    pub versions: Vec<StoredProjectionVersionView>,
}

/// One stored version of a projection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoredProjectionVersionView {
    /// The version number.
    pub version: u32,
    /// True when the version was built completely.
    pub complete: bool,
    /// Store time at which the version was first recorded.
    #[schemars(with = "Timestamp")]
    #[serde(with = "serde_instant")]
    pub created_at: Timestamp,
}

/// A row of a projection, as `GET /projections/{name}` serves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectedRowView {
    /// The actor it was made from.
    pub source: ActorAddress,
    /// Its key, unique within that actor.
    pub key: String,
    /// Its place in the order.
    pub ord: i64,
    /// The row, as `GET /projections/{name}/schema` describes it for that version.
    pub row: Value,
}

/// Response of `GET /projections/{name}`: one page of rows of the version reads serve.
///
/// Paging: pass [`Self::next`] back as the `cursor` query parameter, with the same filters and order. A cursor of a
/// version that is no longer read is `409 projection-version-changed`: read again from the first page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectionRowsView {
    /// The version read: the highest complete one, any node's, or the serving node's while none is complete. Compare
    /// it with the `version` of `GET /projections/{name}/schema` to know whether the schema is this version's.
    pub version: u32,
    /// Whether that version is complete; false while its rows are still being built.
    pub complete: bool,
    /// The rows, by `ord`, then source and key; the reverse with `order=desc`.
    pub items: Vec<ProjectedRowView>,
    /// Opaque cursor of the next page, or null when this is the last one.
    pub next: Option<String>,
}

/// Response of `GET /projections/{name}/schema`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectionSchemaView {
    /// The version the schema belongs to: the one the serving node declares.
    pub version: u32,
    /// The JSON Schema (draft 2020-12) of a row of that version.
    pub schema: Value,
}

/// Response of `DELETE /projections/{name}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoveProjectionResponse {
    /// The number of versions removed, with their rows.
    pub versions: u64,
}

/// An RFC 9457 problem detail, the body of every error response (`application/problem+json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    /// A URI from [`problem_types`] identifying the kind of problem.
    #[serde(rename = "type")]
    pub problem_type: String,
    /// Short, human-readable summary of the kind of problem.
    pub title: String,
    /// The HTTP status code.
    pub status: u16,
    /// Explanation of this occurrence.
    #[serde(default)]
    pub detail: Option<String>,
    /// The request URI (path and query) of this occurrence.
    #[serde(default)]
    pub instance: Option<String>,
}

/// The response header with which `GET /actors` and `GET /actors/states` say that they applied the `label` filter of the
/// request, with the value [`LABEL_FILTER_APPLIED`]. A server before 0.34.0 ignores `label` and lists every actor under
/// the prefix without it, so a client that sent labels treats an answer without it as an error.
pub const LABEL_FILTER_HEADER: &str = "Cicada-Label-Filter";

/// The value of [`LABEL_FILTER_HEADER`].
pub const LABEL_FILTER_APPLIED: &str = "applied";

/// The response header with which `GET /actors` and `GET /actors/states` say that they applied the `paused` filter of
/// the request, with the value `applied`. A server before 0.42.0 ignores `paused` and lists the other actors too, so a
/// client that sent it treats an answer without this header as an error.
pub const PAUSED_FILTER_HEADER: &str = "Cicada-Paused-Filter";

/// The problem `type` URIs the HTTP API uses.
pub mod problem_types {
    /// Defines each constant with its doc comment, and [`ALL`] from the same list, so no constant is missing from it.
    macro_rules! problem_types {
        ($($(#[$doc:meta])+ $name:ident = $uri:literal;)+) => {
            $($(#[$doc])+ pub const $name: &str = $uri;)+
            /// Every problem type of this module, in its order; the OpenAPI document lists them as the examples of
            /// `Problem.type`. A later version may add types: a client treats an unknown one by its HTTP status.
            pub const ALL: &[&str] = &[$($name),+];
        };
    }

    problem_types! {
        /// 400: malformed JSON body (also unknown keys in a request envelope, and in a `/leases` body a key repeated at
        /// any depth), query parameter or path; a delivery time out of range; an envelope field that is too long or
        /// contains a NUL character; an invalid retry policy.
        BAD_REQUEST = "urn:cicada:problem:bad-request";
        /// 401: `serve` checks tokens and the request has no known bearer token: no `Authorization` header, two of
        /// them, another scheme than `Bearer`, a token under 32 characters or an unknown one (ADR 0087).
        UNAUTHORIZED = "urn:cicada:problem:unauthorized";
        /// 403: `serve` checks tokens and the request's token lacks the scope of the route; the detail names the scope
        /// it needs (ADR 0087). Also 403: `serve` runs without auth and the request looks like one of a web page; the
        /// detail names the header (ADR 0112).
        FORBIDDEN = "urn:cicada:problem:forbidden";
        /// 404: no registered type matches the address (create), or no type has this name (remove).
        NO_SUCH_TYPE = "urn:cicada:problem:no-such-type";
        /// 404: the instance does not exist.
        NO_SUCH_INSTANCE = "urn:cicada:problem:no-such-instance";
        /// 404: unknown message id, or its outcome is past retention.
        NO_SUCH_MESSAGE = "urn:cicada:problem:no-such-message";
        /// 404: no node with this id is in the node table.
        NO_SUCH_NODE = "urn:cicada:problem:no-such-node";
        /// 404: no worker with this id is in the worker table: its row goes a day after it was last seen.
        NO_SUCH_WORKER = "urn:cicada:problem:no-such-worker";
        /// 404: the output store of the serving node has no file of the container job, or of the agent run, at this
        /// path (ADR 0141 and 0149).
        NO_SUCH_FILE = "urn:cicada:problem:no-such-file";
        /// 404: no turn is running on the instance (there is no valid lease).
        NO_RUNNING_TURN = "urn:cicada:problem:no-running-turn";
        /// 404: the watch is not stored.
        NO_SUCH_WATCH = "urn:cicada:problem:no-such-watch";
        /// 404: for a read, the serving node declares no projection of this name; for a delete, no version of it is
        /// stored (ADR 0102).
        NO_SUCH_PROJECTION = "urn:cicada:problem:no-such-projection";
        /// 404: route or resource not found.
        NOT_FOUND = "urn:cicada:problem:not-found";
        /// 405: the method is not defined on this path.
        METHOD_NOT_ALLOWED = "urn:cicada:problem:method-not-allowed";
        /// 409: the message is being handled and cannot be cancelled.
        MESSAGE_RUNNING = "urn:cicada:problem:message-running";
        /// 409: a turn runs on the actor, so its state is not replaced (ADR 0143). Pause the actor and wait until the
        /// turn has ended.
        TURN_RUNNING = "urn:cicada:problem:turn-running";
        /// 409: the actor has another version than the one given with its new state, so the state is not replaced (ADR
        /// 0143). The detail names the version it has now: read the actor again.
        STATE_VERSION_CHANGED = "urn:cicada:problem:state-version-changed";
        /// 409: the agent run has not asked for its container yet, so there is nothing to stop (ADR 0149). Try again,
        /// or cancel the run.
        AGENT_RUN_NOT_STARTED = "urn:cicada:problem:agent-run-not-started";
        /// 409: the message already has an outcome.
        MESSAGE_FINISHED = "urn:cicada:problem:message-finished";
        /// 409: the message id was already accepted for a different message (another target or type).
        MESSAGE_ID_CONFLICT = "urn:cicada:problem:message-id-conflict";
        /// 409: the message cannot be retried: it is pending, running, done or purged.
        MESSAGE_NOT_RETRYABLE = "urn:cicada:problem:message-not-retryable";
        /// 409: actors of the type exist, so its registration cannot be removed.
        TYPE_IN_USE = "urn:cicada:problem:type-in-use";
        /// 409: the serving node declares the projection, so it does not remove it (ADR 0102).
        PROJECTION_DECLARED = "urn:cicada:problem:projection-declared";
        /// 409: the type is registered with a different contract hash and the version rule (ADR 0100) refused to
        /// replace it: the version or the base version is lower than the registered one, or both are the same. The
        /// detail names the rule that refused it, the type and both hashes.
        CONTRACT_CONFLICT = "urn:cicada:problem:contract-conflict";
        /// 409: the `cursor` of a projection read is of a version that is no longer read, as a newer one completed, or
        /// as nodes with different versions serve their own while none is complete: read again from the first page.
        PROJECTION_VERSION_CHANGED = "urn:cicada:problem:projection-version-changed";
        /// 409: the serving node reads one version of the projection only, and a node of a newer version of the code has
        /// replaced it: ask a newer node, or upgrade this one. To read again does not help.
        PROJECTION_VERSION_REMOVED = "urn:cicada:problem:projection-version-removed";
        /// 422: the address cannot be an instance of its type: its ref does not accept the name (hosting node).
        INVALID_ADDRESS = "urn:cicada:problem:invalid-address";
        /// 413: the request body is larger than the node accepts.
        REQUEST_TOO_LARGE = "urn:cicada:problem:request-too-large";
        /// 500: an unexpected error in the node; not retryable as such.
        INTERNAL_ERROR = "urn:cicada:problem:internal-error";
        /// 422: the state of a create or a replace is `null`, does not match the registered state schema (every node; the detail
        /// names no place, the same on every node), or matches and cannot be decoded (hosting node); the detail says
        /// which check refused it.
        INVALID_STATE = "urn:cicada:problem:invalid-state";
        /// 422: the target type does not accept this message type name.
        UNKNOWN_MESSAGE_TYPE = "urn:cicada:problem:unknown-message-type";
        /// 422: the payload does not match the registered schema of its message type (every node; the detail names no
        /// place, the same on every node), or matches and cannot be decoded (hosting node); the detail says which check
        /// refused it.
        INVALID_PAYLOAD = "urn:cicada:problem:invalid-payload";
        /// 422: the watcher's type may not watch: its message family does not declare `Failed` and `Stopped` with the
        /// core's types.
        NOT_A_WATCHER = "urn:cicada:problem:not-a-watcher";
        /// 422: a contract to register has a schema that is not an object or a boolean, nested deeper than 120 levels
        /// or with a NUL character, or a message name beyond the send limits.
        INVALID_CONTRACT = "urn:cicada:problem:invalid-contract";
        /// 503: the store is unreachable or failed.
        STORE_UNAVAILABLE = "urn:cicada:problem:store-unavailable";
        /// 503: the type is paused, but a claim from before the pause hangs, so a turn of it may still start. Pause it
        /// again to wait for that claim (ADR 0140).
        CLAIM_UNDER_WAY = "urn:cicada:problem:claim-under-way";
        /// 503: the store of container outputs does not answer or failed (ADR 0138, ADR 0141); or, for the routes
        /// of an agent run, the serving node has none (ADR 0149).
        OUTPUT_STORE_UNAVAILABLE = "urn:cicada:problem:output-store-unavailable";
        /// 503: the container runtime that has the container stopped answering (ADR 0138).
        CONTAINER_RUNTIME_UNAVAILABLE = "urn:cicada:problem:container-runtime-unavailable";
        /// 503: the node is stopping or stopped, or its store is unreachable (`/health`).
        UNHEALTHY = "urn:cicada:problem:unhealthy";
    }
}

#[cfg(test)]
mod tests;
