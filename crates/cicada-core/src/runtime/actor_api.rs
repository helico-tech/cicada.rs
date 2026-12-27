//! The actor API (ADR 0086), as two object-safe traits: [`ActorCalls`], the calls that the node on the store and an
//! HTTP client both have, and [`ActorApi`], those with what an `App`'s hooks and tasks get besides.

use std::collections::BTreeSet;

use async_trait::async_trait;
use serde_json::Value;

use super::results::{CreateActorResult, OpError, SendResult, WatchResult};
use super::system::ActorSystem;
use crate::address::{ActorAddress, ActorRef, TypeName};
use crate::api::flows::FlowRunView;
use crate::message;
use crate::store::{DeleteResult, MessageId, NodeId, StoreError};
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

/// A failed call of [`ActorCalls`], or of something built on it, such as a wait. Each kind is defined by what failed,
/// the same in every implementation, and carries a detail that says why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ActorApiError {
    /// No registered type matches the address: the type is not registered.
    #[error("no such type: {0}")]
    NoSuchType(String),
    /// The target instance does not exist (its type is registered), and, for a send, its type has no first state
    /// ([`Actor::create_on_send`](crate::Actor::create_on_send)).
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
    /// The time a wait was given ran out before what it waits for happened. The wait itself changed nothing, but
    /// the message of an [`ActorSystem::send_and_wait`] may have been accepted. Only waits, such as that one and the
    /// result of a flow run, give it: a single call that takes too long is `Unavailable`.
    #[error("timed out: {0}")]
    TimedOut(String),
}

impl From<OpError> for ActorApiError {
    /// How the node on the store classifies an [`OpError`]: invalid input and data the store refuses are `Invalid`, an
    /// unavailable store is `Unavailable`, corrupt stored data and a node that cannot start are `Fatal`.
    fn from(e: OpError) -> Self {
        match e {
            OpError::Invalid(why) | OpError::Store(StoreError::Invalid(why)) => ActorApiError::Invalid(why),
            OpError::Store(e @ StoreError::Unavailable(_)) => ActorApiError::Unavailable(e.to_string()),
            OpError::Store(e @ StoreError::Corrupt(_)) => ActorApiError::Fatal(e.to_string()),
            ref stopped @ OpError::DeleteStopped { ref source, .. } => match source {
                StoreError::Invalid(_) => ActorApiError::Invalid(stopped.to_string()),
                StoreError::Unavailable(_) => ActorApiError::Unavailable(stopped.to_string()),
                StoreError::Corrupt(_) => ActorApiError::Fatal(stopped.to_string()),
            },
            OpError::Start(e) => ActorApiError::Fatal(e.to_string()),
        }
    }
}

/// Code that only calls actors takes a `&dyn ActorCalls`: it creates, sends, watches, reads and deletes, the same on
/// a node on the store ([`ActorSystem`]) and over HTTP (`ActorClient` of `cicada-client`). Start-up code of an `App`
/// gets an [`ActorApi`], which has these calls too and converts into `&dyn ActorCalls` by itself.
///
/// Object-safe; the typed `create`, `create_with`, `send`, `send_with` and `delete` are inherent methods of
/// `dyn ActorCalls` and need no import. An existing actor, a stored watch, a repeated send id and a delete of
/// an actor that is not there are success; every refusal is an [`ActorApiError`], so `?` stops on it. The node on the
/// store does not check state and payload against the registered schema; an HTTP implementation goes through the HTTP
/// door, which does (ADR 0026), so for a type the node does not host it is stricter.
///
/// ```
/// # use cicada::prelude::*;
/// use cicada::{ActorApiError, ActorCalls};
/// # #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)] struct Counter { id: String }
/// # impl ActorRef for Counter { const TYPE: &'static str = "counter"; type Message = CounterMsg; }
/// # #[derive(Debug, serde::Serialize, serde::Deserialize, JsonSchema)] #[serde(tag = "type")]
/// # enum CounterMsg { Add { amount: i64 } }
/// # #[derive(Default, serde::Serialize)] struct CounterState { total: i64 }
///
/// /// Runs with a node, `add(&system)`, and with an HTTP client, `add(&client)`.
/// async fn add(actors: &dyn ActorCalls) -> Result<(), ActorApiError> {
///     let counter = Counter { id: "c1".into() };
///     actors.create(&counter, &CounterState::default()).await?;
///     actors.send(&counter, CounterMsg::Add { amount: 1 }).await?;
///     Ok(())
/// }
/// ```
#[async_trait]
pub trait ActorCalls: Send + Sync {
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
    /// An actor that does not exist is `NoSuchInstance`, or is created first when its type has a first state
    /// ([`Actor::create_on_send`](crate::Actor::create_on_send)).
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

    /// The state of the actor at `address` as its last commit left it, or `None` when it does not exist.
    async fn read_state(&self, address: &ActorAddress) -> Result<Option<Value>, ActorApiError>;

    /// Deletes the actor at `address`, every actor its turns created as a child, theirs, and so on, and purges their
    /// mailboxes, in one transaction: `true` when it was deleted, `false` when it does not exist. Their watchers get a
    /// [`Stopped`](crate::Stopped). A running turn of a deleted actor commits nothing, but what it did outside the
    /// store stays.
    async fn delete_actor(&self, address: &ActorAddress) -> Result<bool, ActorApiError>;

    /// The flow run at `address` as the flow routes give it (ADR 0122), for a `FlowHandle` of `cicada-actors`, which
    /// reads the state of the actor when this is `None`. `None` by default, as on a node on the store; over HTTP it is
    /// `None` when the server does not have the routes. A run that does not exist is `NoSuchInstance` then.
    async fn flow_run(&self, address: &ActorAddress) -> Result<Option<FlowRunView>, ActorApiError> {
        let _ = address;
        Ok(None)
    }
}

/// Start-up code of an `App` (`App::on_start` and `App::task` of `cicada-app`) gets an `Arc<dyn ActorApi>`: the calls
/// of [`ActorCalls`] with the node or the worker they run in. Code that only calls actors takes a `&dyn ActorCalls`
/// instead, which `&*api` converts into.
///
/// Object-safe, and the same on a node on the store ([`ActorSystem`]) and in a worker over HTTP. The calls of
/// [`ActorCalls`], and the typed `create`, `create_with`, `send`, `send_with` and `delete` (inherent methods of
/// `dyn ActorApi`), need no import. Work that needs more than these calls takes the node from
/// [`Self::store_node`], which is `None` where there is no store.
pub trait ActorApi: ActorCalls {
    /// The id of the node, or of the worker, that runs the start-up code.
    fn node_id(&self) -> &NodeId;

    /// The names of the types this node or worker hosts.
    fn hosted_types(&self) -> BTreeSet<TypeName>;

    /// The node on the store, for the calls that are not on this trait; `None` by default, where there is no store.
    fn store_node(&self) -> Option<ActorSystem> {
        None
    }
}

impl dyn ActorCalls + '_ {
    /// Creates `r` with `initial_state`; see [`ActorCalls::create_actor_with`].
    pub async fn create<R: ActorRef, S: serde::Serialize + ?Sized>(
        &self,
        r: &R,
        initial_state: &S,
    ) -> Result<bool, ActorApiError> {
        self.create_with(r, initial_state, CreateOptions::default()).await
    }

    /// Creates `r` with `initial_state` and `options`; see [`ActorCalls::create_actor_with`]. A ref or a state that
    /// cannot be encoded is `Invalid`.
    pub async fn create_with<R: ActorRef, S: serde::Serialize + ?Sized>(
        &self,
        r: &R,
        initial_state: &S,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        let address = r.address().map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        let state = serde_json::to_value(initial_state)
            .map_err(|e| not_created(&address, &format!("The initial state cannot be encoded: {e}")))?;
        self.create_actor_with(&address, state, options).await
    }

    /// Sends `msg` to `to`, due now; the compiler checks that `to` accepts it. See [`ActorCalls::send_message`].
    pub async fn send<R: ActorRef>(&self, to: &R, msg: impl Into<R::Message>) -> Result<SendReceipt, ActorApiError> {
        self.send_with(to, msg, SendOptions::default()).await
    }

    /// Sends `msg` to `to` with `options`; see [`ActorCalls::send_message`]. A ref or a message that cannot be encoded
    /// is `Invalid`.
    pub async fn send_with<R: ActorRef>(
        &self,
        to: &R,
        msg: impl Into<R::Message>,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        let address = to.address().map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        let encoded = message::encode(&msg.into()).map_err(|e| refused_message(&address, &e.to_string()))?;
        self.send_message(&address, &encoded.message_type, encoded.payload, options).await
    }

    /// Deletes `r`; see [`ActorCalls::delete_actor`]. A ref that cannot be encoded is `Invalid`.
    pub async fn delete<R: ActorRef>(&self, r: &R) -> Result<bool, ActorApiError> {
        let address = r.address().map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        self.delete_actor(&address).await
    }
}

impl dyn ActorApi + '_ {
    /// Creates `r` with `initial_state`; see [`ActorCalls::create_actor_with`].
    pub async fn create<R: ActorRef, S: serde::Serialize + ?Sized>(
        &self,
        r: &R,
        initial_state: &S,
    ) -> Result<bool, ActorApiError> {
        self.calls().create(r, initial_state).await
    }

    /// Creates `r` with `initial_state` and `options`; see [`ActorCalls::create_actor_with`]. A ref or a state that
    /// cannot be encoded is `Invalid`.
    pub async fn create_with<R: ActorRef, S: serde::Serialize + ?Sized>(
        &self,
        r: &R,
        initial_state: &S,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        self.calls().create_with(r, initial_state, options).await
    }

    /// Sends `msg` to `to`, due now; the compiler checks that `to` accepts it. See [`ActorCalls::send_message`].
    pub async fn send<R: ActorRef>(&self, to: &R, msg: impl Into<R::Message>) -> Result<SendReceipt, ActorApiError> {
        self.calls().send(to, msg).await
    }

    /// Sends `msg` to `to` with `options`; see [`ActorCalls::send_message`]. A ref or a message that cannot be encoded
    /// is `Invalid`.
    pub async fn send_with<R: ActorRef>(
        &self,
        to: &R,
        msg: impl Into<R::Message>,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        self.calls().send_with(to, msg, options).await
    }

    /// Deletes `r`; see [`ActorCalls::delete_actor`]. A ref that cannot be encoded is `Invalid`.
    pub async fn delete<R: ActorRef>(&self, r: &R) -> Result<bool, ActorApiError> {
        self.calls().delete(r).await
    }

    fn calls(&self) -> &(dyn ActorCalls + '_) {
        self
    }
}

/// The node on the store: the unchecked [`ActorSystem::create_actor_with`], [`ActorSystem::send_message`] and
/// [`ActorSystem::set_watch`], their refusals as errors, the state of [`ActorSystem::get_actor`], and
/// [`ActorSystem::delete_actor`].
#[async_trait]
impl ActorCalls for ActorSystem {
    async fn create_actor_with(
        &self,
        address: &ActorAddress,
        state: Value,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        let created = ActorSystem::create_actor_with(self, address, state, options).await;
        match created.map_err(|e| of_actor(e, |why| not_created(address, why)))? {
            CreateActorResult::Created => Ok(true),
            CreateActorResult::Exists(_) => Ok(false),
            CreateActorResult::NoSuchType => Err(no_such_type(address)),
            CreateActorResult::InvalidState(why) | CreateActorResult::InvalidAddress(why) => {
                Err(not_created(address, &why))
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
        let sent = ActorSystem::send_message(self, to, message_type, payload, options).await;
        match sent.map_err(|e| of_actor(e, |why| refused_message(to, why)))? {
            SendResult::Accepted(m) => Ok(SendReceipt { id: m.id, deliver_at: Some(m.deliver_at), duplicate: false }),
            SendResult::Duplicate(m) => Ok(SendReceipt { id, deliver_at: m.map(|m| m.deliver_at), duplicate: true }),
            SendResult::IdConflict(m) => Err(refused_message(
                to,
                &format!("The id {} was already accepted for a '{}' message to {}", m.id, m.message_type, m.to),
            )),
            SendResult::NoSuchInstance => Err(ActorApiError::NoSuchInstance(format!(
                "{to} does not exist: create it first, or let its type do that with `Actor::create_on_send`"
            ))),
            SendResult::NoSuchType => Err(no_such_type(to)),
            SendResult::UnknownType { message_type, type_name } => {
                Err(other_version(to, &format!("The type {type_name} does not accept '{message_type}' messages")))
            }
            SendResult::InvalidPayload { error, .. } => Err(other_version(to, &error)),
        }
    }

    async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> Result<bool, ActorApiError> {
        match self.set_watch(target, watcher).await? {
            WatchResult::Created => Ok(true),
            WatchResult::Exists => Ok(false),
            WatchResult::NoSuchType => Err(no_such_type(watcher)),
            WatchResult::NoSuchInstance => {
                Err(ActorApiError::NoSuchInstance(format!("The watcher {watcher} does not exist: create it first")))
            }
            WatchResult::NotAWatcher(why) => {
                Err(ActorApiError::Invalid(format!("The watcher {watcher} is refused: {why}")))
            }
        }
    }

    async fn read_state(&self, address: &ActorAddress) -> Result<Option<Value>, ActorApiError> {
        Ok(ActorSystem::get_actor(self, address).await?.map(|actor| actor.state))
    }

    async fn delete_actor(&self, address: &ActorAddress) -> Result<bool, ActorApiError> {
        Ok(matches!(ActorSystem::delete_actor(self, address).await?, DeleteResult::Deleted { .. }))
    }
}

/// The node on the store, itself as [`ActorApi::store_node`].
impl ActorApi for ActorSystem {
    fn node_id(&self) -> &NodeId {
        ActorSystem::node_id(self)
    }

    fn hosted_types(&self) -> BTreeSet<TypeName> {
        ActorSystem::hosted_types(self)
    }

    fn store_node(&self) -> Option<ActorSystem> {
        Some(self.clone())
    }
}

fn no_such_type(address: &ActorAddress) -> ActorApiError {
    let name = address.type_name();
    ActorApiError::NoSuchType(format!(
        "No registered type matches {address}: first start a node or a worker that hosts '{name}'"
    ))
}

/// `e` as an [`ActorApiError`], with the text of an invalid request from `named`, which names the actor.
fn of_actor(e: OpError, named: impl FnOnce(&str) -> ActorApiError) -> ActorApiError {
    match e.into() {
        ActorApiError::Invalid(why) => named(&why),
        other => other,
    }
}

fn not_created(address: &ActorAddress, why: &str) -> ActorApiError {
    ActorApiError::Invalid(format!("{address} was not created: {why}"))
}

pub(super) fn refused_message(to: &ActorAddress, why: &str) -> ActorApiError {
    ActorApiError::Invalid(format!("{to} refused the message: {why}"))
}

/// The type of `to` does not take the message: the sender and the registered contract disagree on it.
fn other_version(to: &ActorAddress, why: &str) -> ActorApiError {
    refused_message(to, &format!("{why}: build the sender and the host from the same version of the type"))
}

pub(super) fn no_such_instance(address: &ActorAddress) -> ActorApiError {
    ActorApiError::NoSuchInstance(format!("{address} does not exist"))
}
