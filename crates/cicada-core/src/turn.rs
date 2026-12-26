//! What a handler sees and does during one turn.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use serde::Serialize;
use serde_json::Value;

use crate::actor::Actor;
use crate::address::{ActorAddress, ActorRef};
use crate::message::{self, MessageFamily};
use crate::observer::SendHeaders;
use crate::retention::Retention;
use crate::retry::RetryPolicy;
use crate::runtime::effects::EffectBuffer;
use crate::runtime::executor::{HostedTypes, checker};
use crate::runtime::limits;
use crate::runtime::resolver::TypeResolver;
use crate::store::{
    ActorCreate, Control, ControlEffect, Delivery, Message, MessageId, NodeId, OutgoingMessage, StoreError,
};
use crate::time::{self, Timestamp};
use crate::watch::{FailureCause, IntoWatchTarget, WatchChange, WatchTarget};

/// The result of a handler.
pub type HandlerResult = Result<(), HandlerError>;

/// A handler failure: an ordinary failure (retried under the retry policy of the message, or else of the actor's type)
/// or a permanent one (the receiver's veto: the message ends `failed` at once, whatever its retry policy).
///
/// Any error converts into an ordinary failure with `?`. Build a permanent one with [`HandlerError::permanent`]
/// (or [`Turn::fail`]): `return Err(turn.fail("declined"))`.
pub struct HandlerError {
    permanent: bool,
    error: anyhow::Error,
}

impl HandlerError {
    /// An ordinary failure with a message.
    pub fn msg(message: impl fmt::Display + fmt::Debug + Send + Sync + 'static) -> Self {
        Self { permanent: false, error: anyhow::Error::msg(message) }
    }

    /// An ordinary failure from any error, including an [`anyhow::Error`].
    pub fn new(error: impl Into<anyhow::Error>) -> Self {
        Self { permanent: false, error: error.into() }
    }

    /// A permanent failure: the message ends `failed` with `reason` now, without retry.
    pub fn permanent(reason: impl fmt::Display + fmt::Debug + Send + Sync + 'static) -> Self {
        Self { permanent: true, error: anyhow::Error::msg(reason) }
    }

    /// A permanent failure caused by `error`; its message and its causes are the reason.
    pub fn permanent_from(error: impl Into<anyhow::Error>) -> Self {
        Self { permanent: true, error: error.into() }
    }

    /// The same failure with `context` in front of its reason: what the code was doing, `charging order 7: card
    /// declined`. The error stays inside as the cause, and a permanent failure stays permanent.
    ///
    /// ```
    /// use cicada::prelude::*;
    ///
    /// let e = HandlerError::permanent("card declined").context("charging order 7");
    /// assert_eq!(e.reason(), "charging order 7: card declined");
    /// assert!(e.is_permanent());
    /// ```
    pub fn context(self, context: impl fmt::Display + Send + Sync + 'static) -> Self {
        Self { permanent: self.permanent, error: self.error.context(context) }
    }

    /// True for a permanent failure.
    pub fn is_permanent(&self) -> bool {
        self.permanent
    }

    /// The underlying error.
    pub fn error(&self) -> &anyhow::Error {
        &self.error
    }

    /// The reason the failure is recorded with: the error's message, then those of its causes, joined by `: `.
    pub fn reason(&self) -> String {
        format!("{:#}", self.error)
    }

    /// True when the chain of causes of the error holds a [`TurnError::Store`] or a [`StoreError`]: a failed store
    /// operation, passed on or wrapped with a context.
    fn holds_store_error(&self) -> bool {
        self.error.chain().any(|e| {
            matches!(e.downcast_ref::<TurnError>(), Some(TurnError::Store(_)))
                || e.downcast_ref::<StoreError>().is_some()
        })
    }
}

impl<E: std::error::Error + Send + Sync + 'static> From<E> for HandlerError {
    fn from(error: E) -> Self {
        Self { permanent: false, error: error.into() }
    }
}

impl fmt::Display for HandlerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason())
    }
}

impl fmt::Debug for HandlerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandlerError").field("permanent", &self.permanent).field("error", &self.error).finish()
    }
}

/// How a handler run failed.
#[derive(Debug)]
pub(crate) enum HandlerFailure {
    /// The handler returned an error.
    Error(HandlerError),
    /// The handler panicked.
    Panic(String),
    /// The handler ran longer than its type's maximum turn duration and was cancelled (or only ended after it, in
    /// code that does not yield).
    Timeout {
        /// The maximum turn duration that was exceeded.
        max_turn: Duration,
    },
}

impl HandlerFailure {
    /// True for a permanent failure (the receiver's veto).
    pub fn is_permanent(&self) -> bool {
        matches!(self, HandlerFailure::Error(e) if e.is_permanent())
    }

    /// Why the message fails when this failure ends it (ADR 0028): `timeout` for a turn past its maximum duration;
    /// `refused` for a permanent failure, whatever it holds; `node` for an error whose chain of causes holds a failed
    /// store operation, which the handler passed on or wrapped; else `handler`.
    pub fn cause(&self) -> FailureCause {
        match self {
            HandlerFailure::Timeout { .. } => FailureCause::Timeout,
            HandlerFailure::Panic(_) => FailureCause::Handler,
            HandlerFailure::Error(e) if e.is_permanent() => FailureCause::Refused,
            HandlerFailure::Error(e) if e.holds_store_error() => FailureCause::Node,
            HandlerFailure::Error(_) => FailureCause::Handler,
        }
    }

    /// The reason the failure is recorded with: the handler's error, `panic: …`, or `timeout`.
    pub fn reason(&self) -> String {
        match self {
            HandlerFailure::Error(e) => e.reason(),
            HandlerFailure::Panic(m) => format!("panic: {m}"),
            HandlerFailure::Timeout { .. } => "timeout".to_owned(),
        }
    }
}

impl fmt::Display for HandlerFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HandlerFailure::Timeout { max_turn, .. } => {
                write!(f, "timeout: the turn exceeded its maximum duration of {}", time::format_duration(*max_turn))
            }
            other => f.write_str(&other.reason()),
        }
    }
}

/// A send, create, cancel, watch or control effect of a handler that was refused when called.
#[derive(Debug, thiserror::Error)]
pub enum TurnError {
    /// A field is out of bounds, contains a NUL character, the value cannot be encoded, a payload or an initial state
    /// is nested deeper than [`MAX_DEPTH`](crate::runtime::limits::MAX_DEPTH), or an initial state is `null`; or a
    /// watch whose target is no target, or of an actor whose type may not watch; or a delete of the turn's own actor,
    /// or of an actor the turn creates already; or a create by address whose type is not registered, or whose address
    /// or state a node that hosts the type cannot read.
    #[error("{0}")]
    Invalid(String),
    /// A send to a raw address was refused: no registered type matches it, or that type does not accept the message
    /// type.
    #[error("{reason}")]
    SendRejected {
        /// The target.
        to: ActorAddress,
        /// The message type name.
        message_type: String,
        /// Why.
        reason: String,
    },
    /// The TypeRegistry could not be read to check a send or a create by address.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Options of a send: delivery time, correlation id, headers, retry and retention policy, and the id.
///
/// ```
/// use std::time::Duration;
/// use cicada::turn::SendOptions;
///
/// let options = SendOptions::new().delay(Duration::from_secs(3600)).correlation_id("run-7");
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SendOptions {
    /// When the message becomes due; now by default.
    pub delivery: Delivery,
    /// Opaque string passed through unchanged.
    pub correlation_id: Option<String>,
    /// Headers passed through unchanged. An observer may add headers to a turn's sends (trace context); a header set
    /// here wins over one of the same name from an observer.
    pub headers: BTreeMap<String, String>,
    /// The new message's retry policy; `None`: that of the receiving type ([`Actor::retry`]), which runs a message once
    /// unless the type says otherwise.
    pub retry: Option<RetryPolicy>,
    /// How long the new message's record is kept once it finished; `None` for the store default.
    pub retention: Option<Retention>,
    /// The message id (the dedup key); a fresh one when `None`.
    pub id: Option<MessageId>,
}

impl SendOptions {
    /// Default options: due now, no policies.
    pub fn new() -> Self {
        Self::default()
    }

    /// Due `delay` after the commit (store time at commit).
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delivery = Delivery::After(delay);
        self
    }

    /// Due at `instant` (clamped to store now). Absolute: count from [`Turn::current_time`] or use a delay to count
    /// from the end of the work.
    pub fn at(mut self, instant: Timestamp) -> Self {
        self.delivery = Delivery::At(instant);
        self
    }

    /// Sets the correlation id.
    pub fn correlation_id(mut self, id: impl Into<String>) -> Self {
        self.correlation_id = Some(id.into());
        self
    }

    /// Adds a header.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// Sets the retry policy. It wins over the one of the receiving type; [`RetryPolicy::none`] is no retry.
    pub fn retry(mut self, policy: RetryPolicy) -> Self {
        self.retry = Some(policy);
        self
    }

    /// Sets the retention policy.
    pub fn retention(mut self, retention: Retention) -> Self {
        self.retention = Some(retention);
        self
    }

    /// Sets the message id.
    pub fn id(mut self, id: MessageId) -> Self {
        self.id = Some(id);
        self
    }
}

/// Options of a create: where the new actor may run (ADR 0052) and its labels (ADR 0098).
///
/// ```
/// use cicada::CreateOptions;
/// use cicada::store::NodeId;
///
/// let options = CreateOptions::new().pinned_to(NodeId::new("host-a").unwrap()).label("repo", "monorepo");
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CreateOptions {
    /// The only claim owner, a node's [`NodeConfig::node_id`](crate::runtime::NodeConfig::node_id) or a worker's
    /// [`WorkerConfig::worker_id`](crate::runtime::WorkerConfig::worker_id), that may run the new actor's turns; any
    /// owner when `None`, the default. At most 200 characters and no NUL. The id need not belong to a running or known
    /// node: the actor's messages wait until an owner with that id polls its type. It is not inherited by children, and
    /// an actor that exists already keeps its own.
    pub pinned_to: Option<NodeId>,
    /// The new actor's own labels, name to value, fixed for its life (ADR 0098); none by default. A name matches
    /// `[a-z][a-z0-9._-]*` and is at most 100 characters, a value is 1 to 100 characters with no control character, and
    /// at most 16 are allowed. A child also has its parent's labels, its own value winning, and at most 16 in all, or
    /// the commit is rejected. An actor that exists already keeps its own. Names starting with `cicada.` are for
    /// Cicada's own actors.
    pub labels: BTreeMap<String, String>,
}

impl CreateOptions {
    /// Default options: not pinned, no labels.
    pub fn new() -> Self {
        Self::default()
    }

    /// Pins the new actor to the claim owner `owner`.
    pub fn pinned_to(mut self, owner: NodeId) -> Self {
        self.pinned_to = Some(owner);
        self
    }

    /// Sets the label `name` of the new actor to `value`, replacing an earlier value of `name`. The create checks it.
    pub fn label(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.labels.insert(name.into(), value.into());
        self
    }

    /// Checks the bounds of the pin and the labels, naming the problem.
    pub(crate) fn check(&self) -> Result<(), String> {
        self.pinned_to.as_ref().map_or(Ok(()), limits::check_pin)?;
        limits::check_labels(&self.labels)
    }
}

/// Checks a delivery's bounds when a send is called.
pub(crate) fn check_delivery(delivery: &Delivery) -> Result<(), TurnError> {
    match *delivery {
        Delivery::Now => Ok(()),
        Delivery::At(t) => Delivery::at(t).map(|_| ()).map_err(|e| TurnError::Invalid(e.0)),
        Delivery::After(d) => Delivery::after(d).map(|_| ()).map_err(|e| TurnError::Invalid(e.0)),
    }
}

/// What the runtime knows of a turn when it runs: the claim, and the headers its observers added for its sends.
#[derive(Debug)]
pub(crate) struct TurnInfo {
    pub(crate) self_address: ActorAddress,
    pub(crate) message: Message,
    /// Store time at the claim.
    pub(crate) now: Timestamp,
    /// The headers of the observers for the sends of the turn: those for timers and those for the others.
    pub(crate) send_headers: SendHeaders,
    /// The local time at which the claim was sent.
    pub(crate) claim_sent: Instant,
    /// The types the node hosts: a create by address checks its address and state against them.
    pub(crate) hosted: HostedTypes,
    /// The claim owner that runs the turn: the node's id, or the worker's.
    pub(crate) node_id: NodeId,
}

impl TurnInfo {
    /// `now` plus the local time that passed since the claim was sent.
    fn current_time(&self) -> Timestamp {
        time::add(self.now, self.claim_sent.elapsed()).unwrap_or(self.now)
    }
}

/// What a handler sees during one turn. Everything it does inside the system is buffered and applied by the turn's
/// single atomic commit; nothing is visible before that.
///
/// Every send checks its envelope when called and fails with [`TurnError::Invalid`] (which the handler can handle)
/// for fields beyond the send limits, for NUL characters and for a payload nested deeper than
/// [`MAX_DEPTH`](crate::runtime::limits::MAX_DEPTH); every create checks its state the same way. A new state beyond
/// these limits ends the turn's message `failed`, with an error that starts with `State cannot be stored:`.
pub struct Turn<A: Actor> {
    pub(crate) info: Arc<TurnInfo>,
    self_ref: A::Ref,
    state: A::State,
    state_assigned: bool,
    pub(crate) effects: EffectBuffer,
    resolver: Arc<TypeResolver>,
    /// Why this actor's type may not watch; `None` when it may.
    watch_problem: Option<String>,
}

impl<A: Actor> Turn<A> {
    pub(crate) fn new(
        info: Arc<TurnInfo>,
        self_ref: A::Ref,
        state: A::State,
        resolver: Arc<TypeResolver>,
        watch_problem: Option<String>,
    ) -> Self {
        Self { info, self_ref, state, state_assigned: false, effects: EffectBuffer::default(), resolver, watch_problem }
    }

    pub(crate) fn into_parts(self) -> (A::State, bool, EffectBuffer) {
        (self.state, self.state_assigned, self.effects)
    }

    /// Own typed ref, read from this instance's name.
    pub fn self_ref(&self) -> &A::Ref {
        &self.self_ref
    }

    /// Own address.
    pub fn self_address(&self) -> &ActorAddress {
        &self.info.self_address
    }

    /// Current state.
    pub fn state(&self) -> &A::State {
        &self.state
    }

    /// Mutable access to the state. Taking it marks the state as written: it is stored at commit and the version is
    /// increased.
    pub fn state_mut(&mut self) -> &mut A::State {
        self.state_assigned = true;
        &mut self.state
    }

    /// Replaces the state; written at commit.
    pub fn set_state(&mut self, state: A::State) {
        self.state_assigned = true;
        self.state = state;
    }

    /// The envelope being handled: `id`, `from`, `message_type`, `attempt`, `failures`, `last_error`, `retry`,
    /// `deliver_at`, `correlation_id`, `headers`. A retried message is the same message, so `id` is a stable
    /// idempotency key for external calls.
    pub fn message(&self) -> &Message {
        &self.info.message
    }

    /// Store time at claim. It does not move while the handler runs.
    pub fn now(&self) -> Timestamp {
        self.info.now
    }

    /// `now` plus the time that passed on this node since the claim (its monotonic clock, so the virtual time in
    /// tests). Use it for absolute times that should count from the end of the work.
    pub fn current_time(&self) -> Timestamp {
        self.info.current_time()
    }

    /// The claim owner running this turn: the [`NodeConfig::node_id`](crate::runtime::NodeConfig::node_id) of a node,
    /// or the [`WorkerConfig::worker_id`](crate::runtime::WorkerConfig::worker_id) of a worker, never the id of the
    /// server a worker leases through. Pass it to [`CreateOptions::pinned_to`] to pin a new actor to this executor.
    pub fn node_id(&self) -> &NodeId {
        &self.info.node_id
    }

    /// Buffers `msg` for `to`, due now. The compiler checks that `to` accepts `msg`; the recipient must exist at
    /// commit, or the whole turn fails, unless its type is [created by a message](Actor::create_on_send): then the
    /// commit creates it. Returns the new message's id.
    pub fn send<R: ActorRef>(&mut self, to: &R, msg: impl Into<R::Message>) -> Result<MessageId, TurnError> {
        self.send_with(to, msg, SendOptions::default())
    }

    /// Buffers `msg` for `to` with `options` (delay or time, correlation id, headers, retry, retention).
    pub fn send_with<R: ActorRef>(
        &mut self,
        to: &R,
        msg: impl Into<R::Message>,
        options: SendOptions,
    ) -> Result<MessageId, TurnError> {
        let address = to.address().map_err(|e| TurnError::Invalid(e.to_string()))?;
        self.buffer(address, &msg.into(), options)
    }

    /// Buffers `msg` for this instance itself, due now.
    pub fn send_self(&mut self, msg: impl Into<<A::Ref as ActorRef>::Message>) -> Result<MessageId, TurnError> {
        self.send_self_with(msg, SendOptions::default())
    }

    /// Buffers `msg` for this instance itself with `options`.
    pub fn send_self_with(
        &mut self,
        msg: impl Into<<A::Ref as ActorRef>::Message>,
        options: SendOptions,
    ) -> Result<MessageId, TurnError> {
        let address = self.info.self_address.clone();
        self.buffer(address, &msg.into(), options)
    }

    /// Buffers `msg` (of any family) for the raw address `to`, such as the sender of the current message. The type name
    /// is checked against the TypeRegistry now, so the handler can handle a [`TurnError::SendRejected`]; the recipient
    /// must exist at commit, as for [`Self::send`].
    pub async fn send_to<M: MessageFamily>(
        &mut self,
        to: &ActorAddress,
        msg: &M,
        options: SendOptions,
    ) -> Result<MessageId, TurnError> {
        let encoded = message::encode(msg).map_err(|e| TurnError::Invalid(e.to_string()))?;
        self.send_raw(to, &encoded.message_type, encoded.payload, options).await
    }

    /// Buffers a message given as type name and JSON payload for `to`. The type name is checked against the
    /// TypeRegistry now; the payload is decoded by the recipient at delivery.
    pub async fn send_raw(
        &mut self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
    ) -> Result<MessageId, TurnError> {
        let id = check_send(message_type, &payload, &options)?;
        let options = self.with_turn_headers(to, options);
        let resolved = self.resolver.check_send(to, message_type).await?;
        // The message may create the actor, so its address is checked as `create_raw` checks it.
        if resolved.contract.create_on_send().is_some()
            && let Some(problem) = checker(&self.info.hosted, &resolved).and_then(|own| own.actor.address_problem(to))
        {
            return Err(TurnError::Invalid(format!("Send to {to}: {problem}")));
        }
        self.push_send(to.clone(), message_type.to_owned(), payload, id.clone(), options);
        Ok(id)
    }

    /// As [`Self::send_raw`], for a message that sends the failed message `original` again with the same target, type
    /// and payload: it keeps the sender of `original`, which the system reads in the store at the commit. When
    /// `original` is no longer kept, or is another message, the sender is this instance. For the crates of Cicada, and
    /// no part of the API.
    #[doc(hidden)]
    pub async fn send_retry_raw(
        &mut self,
        original: &MessageId,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
    ) -> Result<MessageId, TurnError> {
        let id = self.send_raw(to, message_type, payload, options).await?;
        self.effects.retries.insert(id.clone(), original.clone());
        Ok(id)
    }

    /// Buffers an idempotent create of `r` with `initial_state`, as an independent actor: it has no parent, and
    /// removing this instance leaves it. Creates are applied before the turn's sends, so create-then-send in one turn
    /// works. An existing instance is left untouched. A state that encodes to `null` is refused with
    /// [`TurnError::Invalid`]; a type that keeps no data is created with [`crate::NoState`]. Fails with
    /// [`TurnError::Invalid`] too when this turn creates `r` with [`Self::create_child`] already.
    pub fn create<R: ActorRef, S: Serialize + ?Sized>(&mut self, r: &R, initial_state: &S) -> Result<(), TurnError> {
        self.create_with(r, initial_state, CreateOptions::default())
    }

    /// [`Self::create`] with `options`, such as a pin. A pin beyond its bounds fails with [`TurnError::Invalid`]
    /// before anything is buffered, and so does a create of `r` that this turn buffered already with another pin (or
    /// none): the creates of one address in one turn must agree.
    pub fn create_with<R: ActorRef, S: Serialize + ?Sized>(
        &mut self,
        r: &R,
        initial_state: &S,
        options: CreateOptions,
    ) -> Result<(), TurnError> {
        self.buffer_create(r, initial_state, false, options)
    }

    /// Buffers an idempotent create of `r` with `initial_state`, as a child of this instance: its parent is this
    /// instance, for life, and deleting or stopping this instance removes it too, with its own descendants (ADR 0019).
    /// It takes the arguments of [`Self::create`] and is checked the same way, and it is applied before the turn's
    /// sends as well.
    ///
    /// A child of this instance that exists already is left untouched. An actor that exists with another parent, or
    /// with none (created with [`Self::create`] or from outside a turn), is never taken over: the commit is rejected
    /// and the turn's message ends `failed`; so is a create of this instance itself.
    /// Fails with [`TurnError::Invalid`] when this turn creates `r` with [`Self::create`] already.
    pub fn create_child<R: ActorRef, S: Serialize + ?Sized>(
        &mut self,
        r: &R,
        initial_state: &S,
    ) -> Result<(), TurnError> {
        self.create_child_with(r, initial_state, CreateOptions::default())
    }

    /// [`Self::create_child`] with `options`, checked as [`Self::create_with`] checks them. A child is not pinned
    /// because its parent is: pin it to this turn's executor with `CreateOptions::new().pinned_to(turn.node_id().clone())`.
    pub fn create_child_with<R: ActorRef, S: Serialize + ?Sized>(
        &mut self,
        r: &R,
        initial_state: &S,
        options: CreateOptions,
    ) -> Result<(), TurnError> {
        self.buffer_create(r, initial_state, true, options)
    }

    /// Buffers an idempotent create of the actor at `address` with the state `initial_state`, given as JSON, as an
    /// independent actor: [`Self::create`] for an address, for a caller that does not know the type of the actor when
    /// it is compiled, such as a supervisor (ADR 0028). It is applied and checked as [`Self::create`] is, and fails
    /// with [`TurnError::Invalid`] for a state that is `null`.
    ///
    /// The type of the address is looked up in the TypeRegistry at the call: one that is not registered fails with
    /// [`TurnError::Invalid`], and a read of the registry that fails with [`TurnError::Store`], which says nothing of
    /// the address. A node that hosts the type also refuses, with [`TurnError::Invalid`], an address the type cannot
    /// read and a state it cannot decode, as [`ActorSystem::create_actor`](crate::ActorSystem::create_actor) does. A
    /// node that does not host the type, or whose contract of it was replaced (ADR 0121), cannot check either: an actor
    /// created with an address or a state its type cannot read fails every message with the cause `state`.
    pub async fn create_raw(&mut self, address: &ActorAddress, initial_state: Value) -> Result<(), TurnError> {
        self.create_raw_with(address, initial_state, CreateOptions::default()).await
    }

    /// [`Self::create_raw`] with `options`, checked as [`Self::create_with`] checks them.
    pub async fn create_raw_with(
        &mut self,
        address: &ActorAddress,
        initial_state: Value,
        options: CreateOptions,
    ) -> Result<(), TurnError> {
        self.buffer_create_raw(address, initial_state, false, options).await
    }

    /// [`Self::create_raw`] as a child of this instance: [`Self::create_child`] for an address and a state given as
    /// JSON. An actor that exists with another parent, or with none, rejects the commit.
    pub async fn create_child_raw(&mut self, address: &ActorAddress, initial_state: Value) -> Result<(), TurnError> {
        self.create_child_raw_with(address, initial_state, CreateOptions::default()).await
    }

    /// [`Self::create_child_raw`] with `options`, checked as [`Self::create_with`] checks them.
    pub async fn create_child_raw_with(
        &mut self,
        address: &ActorAddress,
        initial_state: Value,
        options: CreateOptions,
    ) -> Result<(), TurnError> {
        self.buffer_create_raw(address, initial_state, true, options).await
    }

    async fn buffer_create_raw(
        &mut self,
        address: &ActorAddress,
        state: Value,
        child: bool,
        options: CreateOptions,
    ) -> Result<(), TurnError> {
        options.check().map_err(TurnError::Invalid)?;
        message::check_not_null("initial state", &state).map_err(TurnError::Invalid)?;
        limits::check_json("initial state", Some(&state)).map_err(TurnError::Invalid)?;
        let Some(registered) = self.resolver.resolve(address).await? else {
            return Err(TurnError::Invalid(format!(
                "Create of {address}: no registered actor type {}",
                address.type_name()
            )));
        };
        if let Some(hosted) = checker(&self.info.hosted, &registered) {
            if let Some(problem) = hosted.actor.address_problem(address) {
                return Err(TurnError::Invalid(format!("Create of {address}: {problem}")));
            }
            if let Err(e) = hosted.actor.check_state(&state) {
                return Err(TurnError::Invalid(format!(
                    "Create of {address}: the initial state cannot be decoded: {e}"
                )));
            }
        }
        self.push_create(address.clone(), state, child, options)
    }

    fn buffer_create<R: ActorRef, S: Serialize + ?Sized>(
        &mut self,
        r: &R,
        initial_state: &S,
        child: bool,
        options: CreateOptions,
    ) -> Result<(), TurnError> {
        options.check().map_err(TurnError::Invalid)?;
        let state = serde_json::to_value(initial_state)
            .map_err(|e| TurnError::Invalid(format!("The initial state cannot be encoded: {e}")))?;
        message::check_not_null("initial state", &state).map_err(TurnError::Invalid)?;
        limits::check_json("initial state", Some(&state)).map_err(TurnError::Invalid)?;
        let address = r.address().map_err(|e| TurnError::Invalid(e.to_string()))?;
        self.push_create(address, state, child, options)
    }

    /// Buffers a create whose state and options were checked; fails when this turn creates `address` the other way, or
    /// with another pin or other labels, already.
    fn push_create(
        &mut self,
        address: ActorAddress,
        state: Value,
        child: bool,
        options: CreateOptions,
    ) -> Result<(), TurnError> {
        let CreateOptions { pinned_to, labels } = options;
        if self.effects.creates.iter().any(|c| c.address == address && c.child != child) {
            let (first, second) = if child { ("create", "create_child") } else { ("create_child", "create") };
            return Err(TurnError::Invalid(format!(
                "{address} is created with {first} in this turn already; {second} of it would disagree"
            )));
        }
        if self.effects.creates.iter().any(|c| c.address == address && c.pinned_to != pinned_to) {
            return Err(TurnError::Invalid(format!(
                "{address} is created with another pin in this turn already; the creates of one actor must agree"
            )));
        }
        if self.effects.creates.iter().any(|c| c.address == address && c.labels != labels) {
            return Err(TurnError::Invalid(format!(
                "{address} is created with other labels in this turn already; the creates of one actor must agree"
            )));
        }
        self.effects.creates.push(ActorCreate { address, state, child, pinned_to, labels });
        Ok(())
    }

    /// Cancels the pending message `id` of this instance at commit (outcome `cancelled`), atomically with the turn's
    /// other effects. An id that is not a pending message of this instance by then is ignored. A message sent earlier
    /// in this turn is not sent at all. Fails for the turn's own message.
    pub fn cancel(&mut self, id: &MessageId) -> Result<(), TurnError> {
        if id == &self.info.message.id {
            return Err(TurnError::Invalid(format!(
                "A turn cannot cancel its own message {id}; end it with the handler's outcome"
            )));
        }
        let before = self.effects.sends.len();
        self.effects.sends.retain(|s| &s.id != id);
        if self.effects.sends.len() == before && !self.effects.cancels.contains(id) {
            self.effects.cancels.push(id.clone());
        }
        Ok(())
    }

    /// Watches `target` from this instance at commit (ADR 0023): a typed ref, an address, a [`WatchTarget`] or its text
    /// (`billing.invoices/acme`, a type prefix such as `billing`, or `*` for every type). From then on the store puts a
    /// [`Failed`](crate::Failed) into this instance's mailbox when a message to a matching actor ends `failed`, and a
    /// [`Stopped`](crate::Stopped) when the watched actor itself goes away; a watch on a type prefix or on every type
    /// tells of failures only. The target need not exist, and the watch survives its delete and re-create. A turn that
    /// is not sure its target is still there, and must learn when it goes, uses [`Self::watch_existing`]: a watch of an
    /// actor that is already gone tells nothing.
    ///
    /// Buffered and applied by the commit before the turn's creates and sends, in the order of the calls; a turn that
    /// fails sets none. Setting a watch that exists changes nothing. Fails with [`TurnError::Invalid`] for a text that
    /// is no target, and when this actor's message family does not declare `Failed(cicada::Failed)` and
    /// `Stopped(cicada::Stopped)`; the turn can go on.
    ///
    /// [`WatchTarget`]: crate::WatchTarget
    pub fn watch(&mut self, target: impl IntoWatchTarget) -> Result<(), TurnError> {
        let target = target.into_watch_target().map_err(|e| TurnError::Invalid(e.to_string()))?;
        if let Some(problem) = &self.watch_problem {
            return Err(TurnError::Invalid(problem.clone()));
        }
        self.effects.watches.push(WatchChange { target, set: true, existing: false });
        Ok(())
    }

    /// Watches the actor `target` from this instance at commit, as [`Self::watch`] does, when the actor exists then
    /// (ADR 0063). When it does not, the commit puts a [`Stopped`](crate::Stopped) of it into this instance's mailbox
    /// instead, with the cause `deleted` and `by` null, as for a delete from outside a turn, and leaves this instance
    /// without a watch of it, a watch an earlier turn set included. So the watcher learns of the actor's end exactly
    /// once, whether it went before the commit or after it. That `Stopped` names the absent actor as `actor` and as
    /// sender, has this turn's message as `causedBy`, and is a notification of this commit; `deleted` with `by` null
    /// therefore also means "not there when the watch was set". A later create of that address is not watched.
    ///
    /// The commit checks the target where it applies the watches, in the order of the calls, before the turn's deletes
    /// and creates: a delete in the same turn finds the watch set and writes its own `Stopped`; an actor created in
    /// the same turn is not there yet and gives a `Stopped`, so watch that one with [`Self::watch`]. This instance
    /// itself is always there. Two calls for one absent actor give one `Stopped`, and an [`Self::unwatch`] after it
    /// leaves no watch.
    ///
    /// `target` is a typed ref, an address or the text of one. Fails with [`TurnError::Invalid`] for a type prefix or
    /// `*`, which have no "absent", for a text that is no target, and when this actor's message family does not declare
    /// `Failed(cicada::Failed)` and `Stopped(cicada::Stopped)`; the turn can go on.
    pub fn watch_existing(&mut self, target: impl IntoWatchTarget) -> Result<(), TurnError> {
        let target = target.into_watch_target().map_err(|e| TurnError::Invalid(e.to_string()))?;
        if !matches!(target, WatchTarget::Actor(_)) {
            return Err(TurnError::Invalid(format!(
                "watch_existing takes one actor, not {target}: a type has no absent instance; use watch"
            )));
        }
        if let Some(problem) = &self.watch_problem {
            return Err(TurnError::Invalid(problem.clone()));
        }
        self.effects.watches.push(WatchChange { target, set: true, existing: true });
        Ok(())
    }

    /// Removes this instance's watch of `target` at commit, in the order of the calls with [`Self::watch`], so the last
    /// call for a target stands. A watch it does not hold is ignored. Fails with [`TurnError::Invalid`] for a text that
    /// is no target.
    pub fn unwatch(&mut self, target: impl IntoWatchTarget) -> Result<(), TurnError> {
        let target = target.into_watch_target().map_err(|e| TurnError::Invalid(e.to_string()))?;
        self.effects.watches.push(WatchChange { target, set: false, existing: false });
        Ok(())
    }

    /// Deletes this instance at commit, with every descendant: the actors it created with [`Self::create_child`],
    /// theirs, and so on, the children of this turn included. Their remaining mailboxes are purged, this turn's sends
    /// to itself and to them included, and a turn running on a descendant commits nothing.
    pub fn stop(&mut self) {
        self.effects.stop = true;
    }

    /// Pauses `actor` at commit, as [`ActorSystem::pause_mailbox`](crate::ActorSystem::pause_mailbox) does from outside
    /// (ADR 0024): its messages queue up, no new turn of it is claimed until it is resumed, and a turn running on it
    /// finishes. Any actor, this one included; one that is not there at commit is left alone, and the commit does not
    /// fail for it.
    ///
    /// Control effects are buffered and applied by the commit together with the turn's other effects, or not at all,
    /// by kind and not in the order of the calls: watches, deletes, creates, purges, pauses and resumes, then sends.
    /// So a turn can create an actor, pause it and send it a message that waits. After a pause and a resume of one
    /// actor the last call stands. Fails with [`TurnError::Invalid`] for a ref that has no address.
    pub fn pause<R: ActorRef>(&mut self, actor: &R) -> Result<(), TurnError> {
        self.control(ControlEffect::Pause, &address_of(actor)?)
    }

    /// [`Self::pause`] of the actor at `actor`, such as the actor of a [`Stopped`](crate::Stopped).
    pub fn pause_at(&mut self, actor: &ActorAddress) -> Result<(), TurnError> {
        self.control(ControlEffect::Pause, actor)
    }

    /// Resumes `actor` at commit, as [`ActorSystem::resume_mailbox`](crate::ActorSystem::resume_mailbox) does: its
    /// turns are claimed again. Applied as [`Self::pause`] is; after a pause and a resume of one actor the last call
    /// stands.
    pub fn resume<R: ActorRef>(&mut self, actor: &R) -> Result<(), TurnError> {
        self.control(ControlEffect::Resume, &address_of(actor)?)
    }

    /// [`Self::resume`] of the actor at `actor`.
    pub fn resume_at(&mut self, actor: &ActorAddress) -> Result<(), TurnError> {
        self.control(ControlEffect::Resume, actor)
    }

    /// Purges the mailbox of `actor` at commit, as [`ActorSystem::purge_mailbox`](crate::ActorSystem::purge_mailbox)
    /// does: every pending message ends `purged`, except one that is being handled, and the actor stays with its state.
    /// Purges come before sends, so a turn can empty a mailbox and put a first message into it. Of this actor, the
    /// message of this turn is the one being handled. Applied as [`Self::pause`] is.
    pub fn purge<R: ActorRef>(&mut self, actor: &R) -> Result<(), TurnError> {
        self.control(ControlEffect::Purge, &address_of(actor)?)
    }

    /// [`Self::purge`] of the actor at `actor`.
    pub fn purge_at(&mut self, actor: &ActorAddress) -> Result<(), TurnError> {
        self.control(ControlEffect::Purge, actor)
    }

    /// Deletes `actor` at commit, as [`ActorSystem::delete_actor`](crate::ActorSystem::delete_actor) does (ADR 0024):
    /// the actor, its mailbox and its descendants go, every pending message ends `purged`, and a turn running on one of
    /// them commits nothing and its message ends `purged`, while what its handler did outside the store stays done.
    /// The watchers of each removed actor get a [`Stopped`](crate::Stopped) with `by` this actor: the cause is
    /// `deleted` for an actor this turn deletes, `parent` for a descendant. Any actor, also one this one did not
    /// create; one that is not there at commit is left alone, and the commit does not fail for it.
    ///
    /// Deletes come before creates, so a delete and then a create of one actor restart it: the new actor is another
    /// life, with the new state, an empty mailbox and no watches of its own, and a handler of the old life may still
    /// run for a moment, committing nothing. A parent restarts its child with [`Self::create_child`]; restarted with
    /// [`Self::create`] by another actor, the child loses its descendants and has no parent. A send to an actor that
    /// is deleted and not created again rejects the commit, as for any absent actor, unless its type is
    /// [created by a message](Actor::create_on_send): then the send starts the new life, with the first state and
    /// without a parent.
    ///
    /// Fails with [`TurnError::Invalid`], and buffers nothing, for a ref that has no address, for this actor (a turn
    /// stops itself with [`Self::stop`]) and after a create of the same actor in this turn (a restart is a delete,
    /// then a create). A delete of an ancestor of this actor rejects the commit, and the turn's message ends `failed`.
    pub fn delete<R: ActorRef>(&mut self, actor: &R) -> Result<(), TurnError> {
        self.control(ControlEffect::Delete, &address_of(actor)?)
    }

    /// [`Self::delete`] of the actor at `actor`, such as the actor of a [`Stopped`](crate::Stopped).
    pub fn delete_at(&mut self, actor: &ActorAddress) -> Result<(), TurnError> {
        self.control(ControlEffect::Delete, actor)
    }

    /// Buffers a control effect: each effect once per actor, and of a pause and a resume of one actor the last.
    fn control(&mut self, effect: ControlEffect, actor: &ActorAddress) -> Result<(), TurnError> {
        if effect == ControlEffect::Delete {
            if actor == &self.info.self_address {
                return Err(TurnError::Invalid(format!(
                    "A turn cannot delete its own actor {actor}; it stops itself with turn.stop()"
                )));
            }
            if self.effects.creates.iter().any(|c| c.address == *actor) {
                return Err(TurnError::Invalid(format!(
                    "{actor} is created in this turn already, and deletes are applied before creates; a restart is a \
                     delete, then a create"
                )));
            }
        }
        let controls = &mut self.effects.controls;
        match effect {
            ControlEffect::Pause | ControlEffect::Resume => controls
                .retain(|c| c.actor != *actor || !matches!(c.effect, ControlEffect::Pause | ControlEffect::Resume)),
            ControlEffect::Purge | ControlEffect::Delete => {
                if controls.iter().any(|c| c.effect == effect && c.actor == *actor) {
                    return Ok(());
                }
            }
        }
        controls.push(Control { effect, actor: actor.clone() });
        Ok(())
    }

    /// A permanent failure with `reason`, for `return Err(turn.fail("declined"))`: the message ends `failed` now,
    /// without retry whatever its retry policy.
    pub fn fail(&self, reason: impl fmt::Display + fmt::Debug + Send + Sync + 'static) -> HandlerError {
        HandlerError::permanent(reason)
    }

    fn buffer<M: MessageFamily>(
        &mut self,
        to: ActorAddress,
        msg: &M,
        options: SendOptions,
    ) -> Result<MessageId, TurnError> {
        let encoded = message::encode(msg).map_err(|e| TurnError::Invalid(e.to_string()))?;
        let id = check_send(&encoded.message_type, &encoded.payload, &options)?;
        let options = self.with_turn_headers(&to, options);
        self.push_send(to, encoded.message_type, encoded.payload, id.clone(), options);
        Ok(id)
    }

    /// Adds the headers that observers set for this turn's sends to a send to `to` whose own headers were checked: those
    /// for timers when it is one (a send to this actor with `At` or `After`), else those for the others. Its own win,
    /// and the rest go in the order of their names as long as the message stays within the most headers it may have.
    /// One that does not fit is left out, with a warning; it never fails the send.
    fn with_turn_headers(&self, to: &ActorAddress, mut options: SendOptions) -> SendOptions {
        let timer = *to == self.info.self_address && !matches!(options.delivery, Delivery::Now);
        for (name, value) in self.info.send_headers.of(timer) {
            if options.headers.contains_key(name) {
                continue;
            }
            if options.headers.len() >= limits::MAX_HEADERS {
                tracing::warn!(
                    actor = %self.info.self_address,
                    message = %self.info.message.id,
                    "The header '{name}' of an observer is left out of a send to {to}: the message has {} headers",
                    limits::MAX_HEADERS
                );
                continue;
            }
            options.headers.insert(name.clone(), value.clone());
        }
        options
    }

    fn push_send(
        &mut self,
        to: ActorAddress,
        message_type: String,
        payload: Value,
        id: MessageId,
        options: SendOptions,
    ) {
        self.effects.sends.push(OutgoingMessage {
            to,
            message_type,
            payload,
            id,
            from: Some(self.info.self_address.clone()),
            delivery: options.delivery,
            correlation_id: options.correlation_id,
            headers: options.headers,
            retry: options.retry,
            caused_by: Some(self.info.message.id.clone()),
            retention: options.retention,
        });
    }
}

/// The address of `actor`; [`TurnError::Invalid`] for a ref that has none.
fn address_of<R: ActorRef>(actor: &R) -> Result<ActorAddress, TurnError> {
    actor.address().map_err(|e| TurnError::Invalid(e.to_string()))
}

/// Checks the envelope of a send when it is called; returns the message's id (the given one, or a fresh one).
fn check_send(message_type: &str, payload: &Value, options: &SendOptions) -> Result<MessageId, TurnError> {
    check_delivery(&options.delivery)?;
    let id = options.id.clone().unwrap_or_else(MessageId::random);
    limits::check_envelope(&id, message_type, payload, options.correlation_id.as_deref(), &options.headers)
        .map_err(TurnError::Invalid)?;
    Ok(id)
}

impl<A: Actor> fmt::Debug for Turn<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Turn").field("self", &self.info.self_address).field("message", &self.info.message.id).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, thiserror::Error)]
    #[error("the request failed")]
    struct RequestFailed(#[source] std::io::Error);

    fn failed() -> RequestFailed {
        RequestFailed(std::io::Error::other("connection refused"))
    }

    #[test]
    fn a_reason_holds_the_causes_whether_permanent_or_not() {
        let text = "the request failed: connection refused";
        assert_eq!(HandlerError::from(failed()).reason(), text);
        assert_eq!(HandlerError::permanent_from(failed()).reason(), text);
    }

    #[test]
    fn a_context_keeps_the_error_and_its_permanence() {
        for (error, permanent) in [(HandlerError::new(failed()), false), (HandlerError::permanent_from(failed()), true)]
        {
            let error = error.context("charging").context("order 7");
            assert_eq!(error.reason(), "order 7: charging: the request failed: connection refused");
            assert_eq!(error.is_permanent(), permanent);
            assert!(error.error().chain().any(|cause| cause.is::<RequestFailed>()), "found along the causes");
        }
        let store = HandlerError::new(StoreError::unavailable("down")).context("loading");
        assert_eq!(HandlerFailure::Error(store).cause(), FailureCause::Node, "the cause stays visible");
    }
}
