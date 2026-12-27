use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::Value;

use super::limits;
use super::resolver::RegisteredType;
use crate::address::{ActorAddress, TypeName};
use crate::api::Nullable;
use crate::store::{ActorRecord, Message, MessageId, NodeId, OutcomesQuery, RunningTurn, StoreError};
use crate::time::{Timestamp, serde_duration};

/// Result of creating an instance (`PUT /actors/{type}/{key}`). HTTP: `201`, `200`, `404`, `422`, `422`.
#[allow(clippy::large_enum_variant)] // as the store's `CreateResult`: boxing the record would change the API
#[derive(Debug, Clone, PartialEq)]
#[must_use = "a refusal is a value here, not an error"]
pub enum CreateActorResult {
    /// The instance was created.
    Created,
    /// The instance already existed and was left untouched.
    Exists(ActorRecord),
    /// No registered type matches the address.
    NoSuchType,
    /// The initial state was refused: it is `null` (checked on every node), it does not match the state schema (checked
    /// on every node by the check of [`ActorSystem::create_actor_checked`](super::ActorSystem::create_actor_checked)),
    /// or it matches and cannot be decoded (checked on nodes that host the type with the registered contract). Why.
    InvalidState(String),
    /// The address cannot be an instance of its type, checked on nodes that host the type with the registered contract:
    /// the ref does not accept its name (a singleton accepts only `_`, a ref with a reader of its own may refuse a
    /// name).
    InvalidAddress(String),
}

/// Result of [`ActorSystem::replace_state`](super::ActorSystem::replace_state) (`PUT /actors/{type}/{key}/state`).
/// HTTP: `200`, `404`, `404`, `422`, `422`, `409`, `409`. After every refusal the instance is as it was.
#[allow(clippy::large_enum_variant)] // as `CreateActorResult`
#[derive(Debug, Clone, PartialEq)]
#[must_use = "a refusal is a value here, not an error"]
pub enum ReplaceActorStateResult {
    /// The state was replaced; the instance as it is now.
    Replaced(ActorSnapshot),
    /// No registered type matches the address.
    NoSuchType,
    /// The instance does not exist. A replace creates nothing.
    NoSuchInstance,
    /// The new state was refused, as [`CreateActorResult::InvalidState`] says. Why.
    InvalidState(String),
    /// The address cannot be an instance of its type, as [`CreateActorResult::InvalidAddress`] says.
    InvalidAddress(String),
    /// A turn runs on the instance. Pause it, wait until the turn ended, and read it again.
    TurnRunning,
    /// The instance has another version than the expected one. Read it again before you replace its state.
    VersionChanged {
        /// The version it has now.
        version: i64,
    },
}

/// Why a state is refused before the store is asked, for a create and for a replace.
pub(super) enum StateRefusal {
    NoSuchType,
    InvalidState(String),
    InvalidAddress(String),
}

/// Result of [`ActorSystem::register_contract`](super::ActorSystem::register_contract) (`PUT /types/{name}`). HTTP:
/// `200`, `409`, `422`.
#[derive(Debug, Clone)]
#[must_use = "a refusal is a value here, not an error"]
pub enum RegisterContractResult {
    /// The type is registered: newly, or it already was with the same hash. The stored contract, which keeps the
    /// descriptions it was first registered with.
    Registered(RegisteredType),
    /// The contract has a higher version or base version than the registered one, and none lower: it replaced the
    /// registration (ADR 0100). A system that replaces contracts answers this for any other contract too (ADR 0114).
    /// From now on only executors with this contract claim the type's turns.
    Replaced {
        /// The registration now stored: this contract.
        registered: RegisteredType,
        /// The registration it replaced.
        previous: RegisteredType,
    },
    /// The type is registered with a different hash, which the contract does not replace by the version rule; nothing
    /// changed.
    Conflict {
        /// The registration that stays.
        existing: RegisteredType,
        /// The hash computed for the refused contract.
        requested_hash: String,
        /// Why, naming the rule: a lower version or base version, or another contract at the same versions; or, on a
        /// system that replaces contracts, that it hosts the type itself.
        reason: String,
    },
    /// The contract cannot be registered: a schema that is not an object or a boolean, nested deeper than
    /// [`MAX_SCHEMA_DEPTH`](super::limits::MAX_SCHEMA_DEPTH) or with a NUL character, or a message name beyond the send
    /// limits. Nothing was written. Why.
    InvalidContract(String),
}

/// Result of setting a watch from outside a turn (`PUT /watches`). HTTP: `201`, `200`, `404`, `404`, `422`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a refusal is a value here, not an error"]
pub enum WatchResult {
    /// The watch was stored.
    Created,
    /// The watch was stored already; nothing changed.
    Exists,
    /// No registered type matches the watcher.
    NoSuchType,
    /// The watcher does not exist.
    NoSuchInstance,
    /// The watcher's type may not watch: its message family does not declare `Failed(cicada::Failed)` and
    /// `Stopped(cicada::Stopped)`. Why.
    NotAWatcher(String),
}

/// Result of a send from outside an actor (`POST /actors/{type}/{key}/messages`).
/// HTTP: `202`, `200`, `409`, `404`, `404`, `422`, `422`.
#[derive(Debug, Clone, PartialEq)]
#[must_use = "a refusal is a value here, not an error"]
pub enum SendResult {
    /// The message was enqueued, with its store-assigned `seq` and effective `deliver_at`.
    Accepted(Message),
    /// A message with this id was already accepted (within the retention window); nothing was enqueued. The envelope
    /// of that message, when it is still known.
    Duplicate(Option<Message>),
    /// The id was already accepted for a *different* message (another target or type); nothing was enqueued.
    IdConflict(Message),
    /// The target's type is registered and has no first state
    /// ([`Actor::create_on_send`](crate::Actor::create_on_send)), and the target instance does not exist.
    NoSuchInstance,
    /// No registered type matches the target, whether or not an instance of it exists.
    NoSuchType,
    /// The target's type does not accept the message type name.
    UnknownType {
        /// The refused type name.
        message_type: String,
        /// The target's type.
        type_name: TypeName,
    },
    /// The payload does not match the schema of its message type (checked on every node by the check of
    /// [`ActorSystem::send_message_checked`](super::ActorSystem::send_message_checked)), or this node hosts the
    /// target's type with the registered contract and could not decode it.
    InvalidPayload {
        /// The type name.
        message_type: String,
        /// Why: "Payload of 'Add' does not match the registered schema; GET /types/counter has it" on every node, or,
        /// for a payload that matches, "Payload of 'Add' cannot be decoded: …" on a node that hosts the type.
        error: String,
    },
}

/// Snapshot of an instance, as served by `GET /actors/{type}/{key}`.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorSnapshot {
    /// The instance.
    pub address: ActorAddress,
    /// Its state.
    pub state: Value,
    /// Its version.
    pub version: i64,
    /// Store time of creation.
    pub created_at: Timestamp,
    /// True while the mailbox is paused.
    pub paused: bool,
    /// The actor whose turn created this one as a child (`Turn::create_child`); `None` for an independent actor.
    pub parent: Option<ActorAddress>,
    /// The only claim owner that may run its turns ([`CreateOptions`](crate::CreateOptions)); `None` for any.
    pub pinned_to: Option<NodeId>,
    /// Its labels, name to value (ADR 0098): those of its create and, for a child, its parent's, fixed for its life.
    /// Empty for none.
    pub labels: BTreeMap<String, String>,
    /// The store time of the latest commit of a turn of this actor (ADR 0094), a claim-limit failure included, which
    /// runs no handler: when that turn ended. `None` before the first, and for a new life of the address.
    pub last_turn_at: Option<Timestamp>,
}

/// How long ago a node or a worker last reported itself, in the store's clock; display only. A worker's status has one
/// more rule ([`WorkerInfo::status`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NodeHealth {
    /// Last seen less than 30 s ago.
    Alive,
    /// Last seen less than 2 min ago.
    Suspect,
    /// Last seen 2 min ago or more.
    Dead,
}

/// The settings of a node that explain what an operator sees. They are fixed when the node starts.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NodeSettings {
    /// The kind of store: `sqlite`, `postgres` or `memory`.
    #[schemars(example = &"sqlite", example = &"postgres", example = &"memory")]
    pub store: String,
    /// The most turns the node runs at once; compare it with `runningTurns`.
    #[schemars(range(min = 1))]
    pub concurrency: usize,
    /// How long a lease lasts: a turn whose node died is claimed again after at most this long; an ISO-8601 duration.
    #[schemars(with = "String", example = &"PT30S")]
    #[serde(with = "serde_duration")]
    pub lease_ttl: Duration,
    /// How often a running turn renews its lease, and so the longest time until it sees a cancel request; an ISO-8601
    /// duration.
    #[schemars(with = "String", example = &"PT10S")]
    #[serde(with = "serde_duration")]
    pub heartbeat_interval: Duration,
    /// The longest a turn may take when its type sets no limit; an ISO-8601 duration.
    #[schemars(with = "String", example = &"PT15M")]
    #[serde(with = "serde_duration")]
    pub default_max_turn: Duration,
    /// After this many lost claims a message ends `failed`; null for no limit. It should be the same on every node.
    #[schemars(with = "Nullable<std::num::NonZeroU32>")]
    pub max_lost_claims: Option<u32>,
    /// How long the outcome of a message is kept when the message sets no retention of its own, and how long an id
    /// deduplicates; an ISO-8601 duration.
    #[schemars(with = "String", example = &"PT168H")]
    #[serde(with = "serde_duration")]
    pub outcome_retention: Duration,
    /// How long running turns may take to finish when the node stops; an ISO-8601 duration.
    #[schemars(with = "String", example = &"PT30S")]
    #[serde(with = "serde_duration")]
    pub shutdown_grace_period: Duration,
}

/// One node as `ActorSystem::nodes` reports it: its row, its health from the store's clock, its running turns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeInfo {
    /// The node.
    pub id: NodeId,
    /// The names of the types it hosts; empty for a send-only node.
    pub hosted: Vec<TypeName>,
    /// Store time of its first heartbeat.
    pub started_at: Timestamp,
    /// Store time of its latest heartbeat.
    pub last_seen: Timestamp,
    /// The OS host name its latest heartbeat reported (ADR 0048); `None` when the lookup gave no usable name or an older
    /// node wrote the row. It may identify a machine or container; it is not an authenticated fact or an identity.
    pub hostname: Option<String>,
    /// The version of the `cicada` crate the node was built with, not that of its application.
    pub cicada_version: Option<String>,
    /// [`NodeConfig::label`](super::NodeConfig::label) of the node.
    pub label: Option<String>,
    /// The settings it runs with; `None` when a node before 0.42.0 wrote the row.
    pub settings: Option<NodeSettings>,
    /// Alive, suspect or dead, from the age of [`Self::last_seen`] at store now.
    pub status: NodeHealth,
    /// Its turns running now.
    pub running_turns: Vec<RunningTurn>,
}

/// What a worker says about itself in its lease requests (ADR 0139). Display only: nothing proves it, and no decision
/// reads it. Every field is optional. A text has no NUL.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(deny_unknown_fields)]
pub struct WorkerAbout {
    /// A label the worker was started with, such as `scans`; at most 200 characters.
    #[schemars(length(max = 200))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The host name of its machine or container; at most 255 characters. It is not authenticated and not an identity.
    #[schemars(length(max = 255))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    /// What runs it, with its version, such as `node 26.15.1`, `bun 1.5.0` or `rust`; at most 100 characters.
    #[schemars(length(max = 100))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    /// The version of the Cicada package or crate it uses, not that of its application; at most 100 characters.
    #[schemars(length(max = 100))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_version: Option<String>,
    /// The version of its application, when it was given one; at most 100 characters.
    #[schemars(length(max = 100))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    /// The most turns it runs at once; compare it with `runningTurns`.
    #[schemars(range(min = 1))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<u32>,
}

impl WorkerAbout {
    /// The longest app version, in characters.
    pub(crate) const MAX_APP_VERSION: usize = 100;

    /// Why a system refuses it, if it does: a text that is too long or has a NUL, which PostgreSQL cannot store, or a
    /// concurrency of 0.
    pub(crate) fn problem(&self) -> Option<String> {
        [
            ("about.label", &self.label, limits::MAX_ID_LENGTH),
            ("about.hostname", &self.hostname, 255),
            ("about.runtime", &self.runtime, 100),
            ("about.clientVersion", &self.client_version, 100),
            ("about.appVersion", &self.app_version, Self::MAX_APP_VERSION),
        ]
        .into_iter()
        .find_map(|(name, text, max)| limits::text_problem(name, text.as_deref()?, max))
        .or_else(|| (self.concurrency == Some(0)).then(|| "about.concurrency must be at least 1".to_owned()))
    }
}

/// One worker as `ActorSystem::workers` reports it (ADR 0084): its row, written from its accepted lease requests, its
/// health from the store's clock, and its count of running turns. Display only: the worker list grants no authority to
/// claim, move or fence actors; leases decide who runs what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerInfo {
    /// The worker: the owner its lease requests name.
    pub id: NodeId,
    /// The names of the types of its latest recorded lease request.
    pub hosted: Vec<TypeName>,
    /// Store time of its first recorded lease request since it last had no row.
    pub first_seen: Timestamp,
    /// Store time of its latest recorded lease request. A serving system records one at most every 10 s, so this lags
    /// a polling worker by up to that.
    pub last_seen: Timestamp,
    /// [`NodeHealth::Alive`] while it holds a lease valid at store now, whatever [`Self::last_seen`] says, as a worker
    /// whose turns fill it sends no lease request and renewals name no owner; otherwise from the age of
    /// [`Self::last_seen`] at store now, as for nodes: alive under 30 s, suspect under 2 min, else dead. A worker that
    /// is gone reads alive until its leases expire.
    pub status: NodeHealth,
    /// How many leases valid at store now it holds; a lease owner equal to a node id counts for both.
    pub running_turns: usize,
    /// What it said about itself in its latest recorded lease request; `None` for a worker that says nothing.
    pub about: Option<WorkerAbout>,
}

/// One worker with its running turns, as `ActorSystem::worker` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerDetail {
    /// The worker.
    pub worker: WorkerInfo,
    /// Its turns running now, as many as [`WorkerInfo::running_turns`] says.
    pub turns: Vec<RunningTurn>,
}

/// One message of a mailbox listing.
#[derive(Debug, Clone, PartialEq)]
pub struct MailboxEntry {
    /// The message.
    pub message: Message,
    /// True when a turn is handling this message; approximate, like any listing of running work.
    pub running: bool,
}

/// Result of [`super::ActorSystem::retry_message`]. HTTP: `202`, `404`, `404`, `409`, `409`.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
#[must_use = "a refusal is a value here, not an error"]
pub enum RetryResult {
    /// A new message with a new id was enqueued.
    Accepted(Message),
    /// The id is unknown, removed or past retention.
    NotFound,
    /// The target instance no longer exists, and its type has no first state
    /// ([`Actor::create_on_send`](crate::Actor::create_on_send)); with one, the retry creates it.
    NoSuchInstance(ActorAddress),
    /// The message is pending, running, done or purged; only `failed` and `cancelled` messages can be retried.
    NotRetryable {
        /// The message's current state, e.g. `running`.
        state: String,
    },
    /// The stored payload is nested deeper than [`MAX_DEPTH`](super::limits::MAX_DEPTH): it was written before the
    /// limit (ADR 0029), or it is a `Failed` notification about a payload at the limit. Nothing was enqueued. Why: "The
    /// payload is nested deeper than 64 levels".
    TooDeep(String),
}

/// Which messages a bulk action applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BulkSelection {
    /// These messages, at most [`super::BULK_LIMIT`].
    Ids(Vec<MessageId>),
    /// Every message under the address prefix (empty: all), of one message type when given.
    Filter {
        /// A prefix of the address.
        prefix: String,
        /// Only messages of this type name.
        message_type: Option<String>,
    },
}

/// Which failed messages a bulk retry or a bulk dismissal applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // one per call: a box would only make the caller write it
pub enum FailureSelection {
    /// These messages, at most [`super::BULK_LIMIT`].
    Ids(Vec<MessageId>),
    /// The open failures that the query takes: those that were neither retried nor dismissed.
    /// [`ActorSystem::outcomes`](super::ActorSystem::outcomes) with the same query, the status `failed` and
    /// `handled(false)` lists them. A query without a filter takes them all; one with another status, or with
    /// `handled(true)`, is refused. Its order, cursor and limit are not used: the oldest go first.
    Matching(OutcomesQuery),
}

/// What a bulk action did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BulkResult {
    /// How many messages or actors were acted on; ones that were not eligible are not counted.
    pub affected: u64,
    /// True when matches remain beyond the cap of [`super::BULK_LIMIT`], or can remain beyond what a retry by filter or
    /// a delete did in [`super::BULK_TIME`].
    pub more: bool,
}

/// A turn leased by [`ActorSystem::lease_turns`](super::ActorSystem::lease_turns) for a caller that runs it outside
/// this system (ADR 0037): the claim the store granted and the TTL it was granted for. The caller owns its lease once it
/// has it: it renews it with [`renew_turn`](super::ActorSystem::renew_turn) and gives it back with
/// [`release_turn`](super::ActorSystem::release_turn); dropping a `TurnLease` does nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnLease {
    /// The leased actor.
    pub actor: ActorAddress,
    /// The fencing token of the lease; renew and release name the lease by the actor and this epoch.
    pub epoch: i64,
    /// The head message, with `attempt` already incremented for this lease and its `lost_claims`.
    pub message: Message,
    /// The actor's state.
    pub state: Value,
    /// The actor's version.
    pub version: i64,
    /// Store time at the claim; the handler's `now`.
    pub claimed_at: Timestamp,
    /// Store time at which the lease expires unless renewed. For display and the handler's clock, not for a deadline:
    /// store time is not the caller's clock.
    pub lease_until: Timestamp,
    /// The TTL the serving system asked the store for. The caller's conservative deadline is its monotonic time when it
    /// sent the request plus this TTL, less the smaller of a tenth of it and one second.
    pub ttl: Duration,
}

/// Result of [`ActorSystem::lease_turns`](super::ActorSystem::lease_turns).
#[derive(Debug, Clone, PartialEq)]
pub enum LeaseTurnsResult {
    /// The leased turns, at most the limit asked for. Empty when nothing was due, and also when every claim was filtered
    /// by the claim limit or arrived too late to hand out.
    Leased(Vec<TurnLease>),
    /// A selected type is not registered with the requested hash; nothing was claimed. The first such type in type
    /// name order.
    ContractMismatch {
        /// The type.
        type_name: TypeName,
        /// The registered hash, or `None` when the type is not registered.
        registered: Option<String>,
        /// The hash the caller asked for.
        requested: String,
    },
}

/// Result of [`ActorSystem::renew_turn`](super::ActorSystem::renew_turn).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewTurnResult {
    /// The lease is extended.
    Renewed {
        /// Store time at which the lease now expires: the later of its expiry before and store now plus `ttl`, so it
        /// can be later than this renewal asked for.
        lease_until: Timestamp,
        /// The TTL the serving system asked the store for.
        ttl: Duration,
        /// An operator asked to cancel this turn ([`ActorSystem::cancel_turn`](super::ActorSystem::cancel_turn)). The
        /// lease is extended all the same; the request ends nothing by itself.
        cancel_requested: bool,
    },
    /// The epoch is no longer current or its lease was released, completed or deleted: the turn must be abandoned.
    LeaseLost,
}

/// A failed operation of [`super::ActorSystem`].
#[derive(Debug, thiserror::Error)]
pub enum OpError {
    /// The request is invalid: a field out of bounds, a NUL character, a payload or a state nested deeper than
    /// [`MAX_DEPTH`](super::limits::MAX_DEPTH), a delivery time out of range, a bad cursor. HTTP `400`.
    #[error("{0}")]
    Invalid(String),
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A [bulk delete](super::ActorSystem::bulk_delete_actors) stopped at an actor that the store could not delete, with
    /// the work done so far kept. HTTP answers as for [`Self::Store`], and names both in the detail.
    #[error("Actors deleted: {deleted}. The delete of {address} then failed: {source}")]
    DeleteStopped {
        /// The actor whose delete failed. It and its descendants are still there.
        address: ActorAddress,
        /// How many actors the call had deleted before it.
        deleted: u64,
        /// Why it failed.
        source: StoreError,
    },
    /// The node could not initialize (an invalid hosted type or a contract conflict).
    #[error(transparent)]
    Start(#[from] super::StartError),
}
