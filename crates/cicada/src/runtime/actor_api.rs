//! The actor API of start-up code (ADR 0086): the calls an `App`'s hooks and tasks need, behind one object-safe trait
//! that the node on the store implements and that an HTTP client can implement too.

use std::collections::BTreeSet;

use async_trait::async_trait;
use serde_json::Value;

use super::results::{CreateActorResult, OpError, SendResult, WatchResult};
use super::system::ActorSystem;
use crate::address::{ActorAddress, ActorRef, TypeName};
use crate::message;
use crate::store::{MessageId, NodeId, StoreError};
use crate::time::Timestamp;
use crate::turn::{CreateOptions, SendOptions};
use crate::watch::WatchTarget;

/// Acknowledgement of a send through the [`ActorApi`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendReceipt {
    /// The message id.
    pub id: MessageId,
    /// Effective delivery time (store time); `None` for a duplicate whose original is no longer known.
    pub deliver_at: Option<Timestamp>,
    /// True when the id had already been accepted, e.g. on a retried send; nothing new was enqueued.
    pub duplicate: bool,
}

/// A failed call of an [`ActorApi`]. Each kind is defined by what failed, the same in every implementation, and carries
/// a detail that says why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ActorApiError {
    /// No registered type matches the address: the type is not registered.
    #[error("no such type: {0}")]
    NoSuchType(String),
    /// The target instance does not exist (its type is registered).
    #[error("no such instance: {0}")]
    NoSuchInstance(String),
    /// The request is malformed or refused by a check (payload, schema, limits, a repeated id for another message): the
    /// caller must change it.
    #[error("invalid request: {0}")]
    Invalid(String),
    /// A temporary failure that a retry can fix. A mutation that fails this way may still have applied.
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// A failure that a retry cannot fix and that is not the caller's input: credentials refused, corrupt stored data,
    /// a node that cannot start.
    #[error("fatal: {0}")]
    Fatal(String),
}

impl From<OpError> for ActorApiError {
    /// How the node on the store classifies an [`OpError`]: invalid input and data the store refuses are `Invalid`, an
    /// unavailable store is `Unavailable`, corrupt stored data and a node that cannot start are `Fatal`.
    fn from(e: OpError) -> Self {
        match e {
            OpError::Invalid(why) | OpError::Store(StoreError::Invalid(why)) => ActorApiError::Invalid(why),
            OpError::Store(e @ StoreError::Unavailable(_)) => ActorApiError::Unavailable(e.to_string()),
            OpError::Store(e @ StoreError::Corrupt(_)) => ActorApiError::Fatal(e.to_string()),
            OpError::Start(e) => ActorApiError::Fatal(e.to_string()),
        }
    }
}

/// The calls start-up code (`App::on_start` and `App::task` of `cicada-app`) makes on the actors, the same on a node on
/// the store ([`ActorSystem`]) and over HTTP. Object-safe: hooks get an `Arc<dyn ActorApi>`, whose typed `create`,
/// `create_with`, `send` and `send_with` (inherent methods of `dyn ActorApi`) need no import.
///
/// An existing actor, a stored watch and a repeated send id are success; every refusal is an [`ActorApiError`], so `?`
/// stops on it. The node on the store does not check state and payload against the registered schema; an HTTP
/// implementation goes through the HTTP door, which does (ADR 0026), so for a type the node does not host it is
/// stricter. Work that needs more than these calls takes the node from [`Self::store_node`], which is `None` where there
/// is no store.
#[async_trait]
pub trait ActorApi: Send + Sync {
    /// The id of the node, or of the worker, that runs the start-up code.
    fn node_id(&self) -> &NodeId;

    /// The names of the types this node or worker hosts.
    fn hosted_types(&self) -> BTreeSet<TypeName>;

    /// Creates `address` with its initial `state` and `options`: `true` when it was created, `false` when it existed
    /// and was left untouched.
    async fn create_actor_with(
        &self,
        address: &ActorAddress,
        state: Value,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError>;

    /// Sends a message of `message_type` with `payload` to `to`. A send that repeats an accepted id is a receipt with
    /// [`duplicate`](SendReceipt::duplicate) set; the same id for another target or message type is `Invalid`.
    async fn send_message(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError>;

    /// Sets the watch of `watcher` on `target`: `true` when the watch is new, `false` when it was stored already. The
    /// watcher must exist and its type must declare `Failed` and `Stopped`; the target need not exist.
    async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> Result<bool, ActorApiError>;

    /// The node on the store, for the calls that are not on this trait; `None` by default, where there is no store.
    fn store_node(&self) -> Option<ActorSystem> {
        None
    }
}

impl dyn ActorApi + '_ {
    /// Creates `r` with `initial_state`; see [`ActorApi::create_actor_with`].
    pub async fn create<R: ActorRef, S: serde::Serialize + ?Sized>(
        &self,
        r: &R,
        initial_state: &S,
    ) -> Result<bool, ActorApiError> {
        self.create_with(r, initial_state, CreateOptions::default()).await
    }

    /// Creates `r` with `initial_state` and `options`; see [`ActorApi::create_actor_with`]. A ref or a state that
    /// cannot be encoded is `Invalid`.
    pub async fn create_with<R: ActorRef, S: serde::Serialize + ?Sized>(
        &self,
        r: &R,
        initial_state: &S,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        let address = r.address().map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        let state = serde_json::to_value(initial_state)
            .map_err(|e| ActorApiError::Invalid(format!("The initial state cannot be encoded: {e}")))?;
        self.create_actor_with(&address, state, options).await
    }

    /// Sends `msg` to `to`, due now; the compiler checks that `to` accepts it. See [`ActorApi::send_message`].
    pub async fn send<R: ActorRef>(&self, to: &R, msg: impl Into<R::Message>) -> Result<SendReceipt, ActorApiError> {
        self.send_with(to, msg, SendOptions::default()).await
    }

    /// Sends `msg` to `to` with `options`; see [`ActorApi::send_message`]. A ref or a message that cannot be encoded is
    /// `Invalid`.
    pub async fn send_with<R: ActorRef>(
        &self,
        to: &R,
        msg: impl Into<R::Message>,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        let address = to.address().map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        let encoded = message::encode(&msg.into()).map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        self.send_message(&address, &encoded.message_type, encoded.payload, options).await
    }
}

/// The node on the store: the unchecked [`ActorSystem::create_actor_with`], [`ActorSystem::send_message`] and
/// [`ActorSystem::watch`], their refusals as errors, and itself as [`ActorApi::store_node`].
#[async_trait]
impl ActorApi for ActorSystem {
    fn node_id(&self) -> &NodeId {
        ActorSystem::node_id(self)
    }

    fn hosted_types(&self) -> BTreeSet<TypeName> {
        ActorSystem::hosted_types(self)
    }

    async fn create_actor_with(
        &self,
        address: &ActorAddress,
        state: Value,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        match ActorSystem::create_actor_with(self, address, state, options).await? {
            CreateActorResult::Created => Ok(true),
            CreateActorResult::Exists(_) => Ok(false),
            CreateActorResult::NoSuchType => Err(no_such_type(address)),
            CreateActorResult::InvalidState(why) | CreateActorResult::InvalidAddress(why) => {
                Err(ActorApiError::Invalid(why))
            }
        }
    }

    async fn send_message(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        mut options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        // The id is fixed here, so that a duplicate whose original is no longer known still has it.
        let id = options.id.get_or_insert_with(MessageId::random).clone();
        match ActorSystem::send_message(self, to, message_type, payload, options).await? {
            SendResult::Accepted(m) => Ok(SendReceipt { id: m.id, deliver_at: Some(m.deliver_at), duplicate: false }),
            SendResult::Duplicate(m) => Ok(SendReceipt { id, deliver_at: m.map(|m| m.deliver_at), duplicate: true }),
            SendResult::IdConflict(m) => Err(ActorApiError::Invalid(format!(
                "The id {} was already accepted for a '{}' message to {}",
                m.id, m.message_type, m.to
            ))),
            SendResult::NoSuchInstance => Err(no_such_instance(to)),
            SendResult::NoSuchType => Err(no_such_type(to)),
            SendResult::UnknownType { message_type, type_name } => {
                Err(ActorApiError::Invalid(format!("The type {type_name} does not accept '{message_type}' messages")))
            }
            SendResult::InvalidPayload { error, .. } => Err(ActorApiError::Invalid(error)),
        }
    }

    async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> Result<bool, ActorApiError> {
        match ActorSystem::watch(self, target, watcher).await? {
            WatchResult::Created => Ok(true),
            WatchResult::Exists => Ok(false),
            WatchResult::NoSuchType => Err(no_such_type(watcher)),
            WatchResult::NoSuchInstance => Err(no_such_instance(watcher)),
            WatchResult::NotAWatcher(why) => Err(ActorApiError::Invalid(why)),
        }
    }

    fn store_node(&self) -> Option<ActorSystem> {
        Some(self.clone())
    }
}

fn no_such_type(address: &ActorAddress) -> ActorApiError {
    ActorApiError::NoSuchType(format!("No registered type matches {address}"))
}

fn no_such_instance(address: &ActorAddress) -> ActorApiError {
    ActorApiError::NoSuchInstance(format!("{address} does not exist"))
}
