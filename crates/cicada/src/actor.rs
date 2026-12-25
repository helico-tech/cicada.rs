//! Actor types: the [`Actor`] trait a user implements, and [`ActorType`], which a node hosts.

use std::any::type_name;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::BoxFuture;
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::address::{ActorAddress, ActorRef, RefBinding, TypeName};
use crate::contract::Contract;
use crate::message::{self, FamilyInfo};
use crate::retry::RetryPolicy;
use crate::runtime::effects::EffectBuffer;
use crate::runtime::limits;
use crate::runtime::resolver::TypeResolver;
use crate::schema;
use crate::store::Claim;
use crate::turn::{HandlerFailure, HandlerResult, Turn, TurnInfo};

/// An actor type: a typed ref bound to a type name and its message family, a state, and one handler for the whole
/// family.
///
/// ```
/// use cicada::prelude::*;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Debug, Clone, Serialize, Deserialize)]
/// struct Counter {
///     id: String,
/// }
///
/// impl ActorRef for Counter {
///     const TYPE: &'static str = "counter";
///     type Message = CounterMsg;
/// }
///
/// #[derive(Debug, Serialize, Deserialize, JsonSchema)]
/// #[serde(tag = "type")]
/// enum CounterMsg {
///     Add { amount: i64 },
///     Reset,
/// }
///
/// #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
/// struct CounterState {
///     total: i64,
/// }
///
/// struct CounterActor;
///
/// impl Actor for CounterActor {
///     type Ref = Counter;
///     type State = CounterState;
///
///     async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult {
///         match message {
///             CounterMsg::Add { amount } => turn.state_mut().total += amount,
///             CounterMsg::Reset => turn.set_state(CounterState::default()),
///         }
///         Ok(())
///     }
/// }
/// ```
///
/// The `match` over the message family replaces a per-message handler registry: the compiler checks that every
/// message is handled. The value implementing the trait carries the actor's dependencies (clients, configuration),
/// shared by all its turns.
///
/// A message that cannot be decoded at delivery (its type name is not one of the family's, or its payload does not
/// fit) ends `failed` with the reason, without a retry; no handler runs for it.
pub trait Actor: Send + Sync + Sized + 'static {
    /// The typed ref; its type name is the type's identity, and its message family is what the handler takes.
    type Ref: ActorRef;
    /// The state of an instance: any type that serde encodes and decodes and schemars describes, stored as JSON. A
    /// state is never `null`: a type whose value encodes to `null` (`()`, a unit struct, a top-level `Option`) fails
    /// every create and every turn that writes it. A type that keeps no data uses [`crate::NoState`].
    type State: Serialize + DeserializeOwned + JsonSchema + Send + Sync + 'static;

    /// The maximum duration of one turn; a longer turn ends as `failed` (`timeout`). `None` uses the node default.
    ///
    /// The timeout (like a lost lease or a node stop) cancels the handler at its next `.await`. A handler blocked in
    /// code that does not yield (blocking I/O, `std::thread::sleep`) runs on until that code returns: the outcome is
    /// the same (`failed(timeout)`, never `done`), but the turn stays taken meanwhile. Run blocking calls with
    /// `tokio::task::spawn_blocking`.
    const MAX_TURN: Option<Duration> = None;

    /// The type's version, 1 to 2³¹−1 (ADR 0100). A node whose version is higher than the registered one replaces the
    /// registered contract at its start; from then on only executors with that contract claim the type's turns, so
    /// older nodes finish their running turn and go on with their other types. A lower version, or the same version
    /// with another contract, fails the start. Raising it is a promise: this code reads every state and message that
    /// older versions of the type stored.
    const VERSION: u32 = 1;

    /// The version of what Cicada writes into the type, such as a flow's journal, 0 to 2³¹−1. A host leaves it at 0.
    const BASE_VERSION: u32 = 0;

    /// The state in which a message creates an instance that does not exist yet (ADR 0118). `None`, the default: such a
    /// message is refused, and every instance is created explicitly.
    ///
    /// ```ignore
    /// fn create_on_send() -> Option<CounterState> {
    ///     Some(CounterState::default())
    /// }
    /// ```
    ///
    /// It applies to every message, from a node, a turn, HTTP or an operator's retry, and the create and the message
    /// are one transaction. The new actor is independent and has no pin and no labels; an explicit create gives it
    /// another state, a parent, a pin or labels. An actor that was deleted, or that stopped, starts a new life at the
    /// next message, so leave this out for a type that ends itself and can still get late messages.
    ///
    /// The state is part of the type's contract: return the same value at every call, without a clock or a random id.
    /// Adding, changing or removing it changes the contract, so it needs a higher [`Self::VERSION`].
    fn create_on_send() -> Option<Self::State> {
        None
    }

    /// The retry policy of a message that carries none of its own (ADR 0119): the author of a handler knows whether it
    /// is safe to run again. By default [`RetryPolicy::none`]: such a message runs once.
    ///
    /// ```ignore
    /// fn retry() -> RetryPolicy {
    ///     RetryPolicy::exponential(5, Duration::from_secs(1), Duration::from_secs(60))
    /// }
    /// ```
    ///
    /// A policy the sender attached ([`SendOptions::retry`](crate::SendOptions::retry)) wins, also
    /// [`RetryPolicy::none`]. The policy covers every other message: of a node, a turn or HTTP, a `Failed` or `Stopped`
    /// notification, and the copy of an operator's retry. It is not stored with the message, so
    /// [`turn.message().retry`](crate::store::Message::retry) stays `None`.
    ///
    /// It is read when the type is hosted, and the code that ran a handler decides with its own. It is no part of the
    /// contract: a change needs no higher [`Self::VERSION`] and holds for messages that already wait.
    fn retry() -> RetryPolicy {
        RetryPolicy::none()
    }

    /// Handles one message. Everything the handler does through `turn` is buffered and committed atomically when it
    /// returns `Ok`; an `Err` discards it and fails the message, which is retried under its retry policy or the type's
    /// ([`Self::retry`]) unless the error is permanent.
    fn handle(
        &self,
        turn: &mut Turn<Self>,
        message: <Self::Ref as ActorRef>::Message,
    ) -> impl Future<Output = HandlerResult> + Send;
}

/// The message family of actor type `A`: the one its ref declares.
type MessageOf<A> = <<A as Actor>::Ref as ActorRef>::Message;

/// An actor definition ready to be hosted by a node: the actor value, owned or shared.
pub struct ActorType<A: Actor> {
    actor: Arc<A>,
}

impl<A: Actor> ActorType<A> {
    /// The type of `actor`.
    pub fn new(actor: A) -> Self {
        Self::shared(Arc::new(actor))
    }

    /// The type of a shared `actor`.
    pub fn shared(actor: Arc<A>) -> Self {
        Self { actor }
    }

    /// The type's name, as declared by its ref.
    pub fn type_name(&self) -> &'static str {
        <A::Ref as ActorRef>::TYPE
    }

    pub(crate) fn into_hosted(self) -> Arc<dyn HostedActor> {
        Arc::new(Hosted { actor: self.actor, analysis: analyse::<A>() })
    }
}

impl<A: Actor> From<A> for ActorType<A> {
    fn from(actor: A) -> Self {
        Self::new(actor)
    }
}

/// How a handler run ended, or why no handler ran.
pub(crate) enum RunEnd {
    Returned,
    /// The message could not be decoded: it ends `failed` with this reason, without a retry.
    Undecodable(String),
    Threw(HandlerFailure),
}

/// What a run produced.
pub(crate) struct RunResult {
    pub end: RunEnd,
    pub effects: EffectBuffer,
    /// The encoded new state, when the handler assigned it.
    pub new_state: Option<Result<Value, String>>,
}

/// Runs a loaded turn with its info and resolver.
pub(crate) type RunTurn = Box<dyn FnOnce(Arc<TurnInfo>, Arc<TypeResolver>) -> BoxFuture<'static, RunResult> + Send>;

/// A loaded turn, ready to run.
pub(crate) struct Loaded {
    pub run: RunTurn,
}

/// A hosted type with its generic parameters erased, as the runtime drives it.
pub(crate) trait HostedActor: Send + Sync {
    fn name(&self) -> &'static str;
    fn problems(&self) -> Vec<String>;
    fn type_name(&self) -> Option<&TypeName>;
    fn contract(&self) -> Option<&Arc<Contract>>;
    fn max_turn(&self) -> Option<Duration>;
    fn retry(&self) -> RetryPolicy;
    fn check_state(&self, state: &Value) -> Result<(), String>;
    fn check_payload(&self, message_type: &str, payload: &Value) -> Result<(), String>;
    fn address_problem(&self, address: &ActorAddress) -> Option<String>;
    fn load(&self, claim: &Claim) -> Result<Loaded, String>;
}

struct Analysis<A: Actor> {
    binding: RefBinding<A::Ref>,
    family: FamilyInfo,
    contract: Arc<Contract>,
    /// Why the type may not watch, or `None` when its family holds `Failed` and `Stopped`.
    watch_problem: Option<String>,
}

struct Hosted<A: Actor> {
    actor: Arc<A>,
    analysis: Result<Analysis<A>, Vec<String>>,
}

/// Checks the type `A` and builds its contract; fails with every problem found.
fn analyse<A: Actor>() -> Result<Analysis<A>, Vec<String>> {
    let mut problems = Vec::new();
    if A::MAX_TURN.is_some_and(|d| d.is_zero()) {
        problems.push("MAX_TURN must be positive".to_owned());
    }
    if let Err(why) = crate::contract::check_versions(A::VERSION, A::BASE_VERSION) {
        problems.push(why);
    }
    let binding = RefBinding::<A::Ref>::new().map_err(|e| problems.push(format!("Ref: {e}"))).ok();
    let family = FamilyInfo::of::<MessageOf<A>>().map_err(|e| problems.push(format!("Messages: {e}"))).ok();
    let state = schema::root_schema::<A::State>();
    let first_state = first_state::<A>().map_err(|e| problems.push(format!("create_on_send: {e}"))).ok().flatten();
    match (binding, family) {
        (Some(binding), Some(family)) if problems.is_empty() => {
            let contract = Arc::new(
                Contract::new(binding.type_name().clone(), state, family.schemas.clone())
                    .with_create_on_send(first_state)
                    .versioned(A::VERSION, A::BASE_VERSION),
            );
            let watch_problem = crate::watch::watcher_problem(&contract);
            Ok(Analysis { binding, family, contract, watch_problem })
        }
        _ => Err(problems),
    }
}

/// The encoded state of [`Actor::create_on_send`], or why no instance could be created with it.
fn first_state<A: Actor>() -> Result<Option<Value>, String> {
    let encoded = || {
        A::create_on_send()
            .map(|state| serde_json::to_value(state).map_err(|e| format!("The state cannot be encoded: {e}")))
            .transpose()
    };
    let Some(state) = encoded()? else { return Ok(None) };
    limits::check_first_state(&state)?;
    decode_state::<A::State>(&state).map_err(|e| format!("The state cannot be decoded again: {e}"))?;
    if encoded()?.as_ref() != Some(&state) {
        return Err(
            "Two calls gave different states; the state must not depend on a clock or a random value".to_owned()
        );
    }
    Ok(Some(state))
}

impl<A: Actor> HostedActor for Hosted<A> {
    fn name(&self) -> &'static str {
        type_name::<A>()
    }

    fn problems(&self) -> Vec<String> {
        match &self.analysis {
            Ok(_) => Vec::new(),
            Err(p) => p.clone(),
        }
    }

    fn type_name(&self) -> Option<&TypeName> {
        self.analysis.as_ref().ok().map(|a| a.binding.type_name())
    }

    fn contract(&self) -> Option<&Arc<Contract>> {
        self.analysis.as_ref().ok().map(|a| &a.contract)
    }

    fn max_turn(&self) -> Option<Duration> {
        A::MAX_TURN
    }

    fn retry(&self) -> RetryPolicy {
        A::retry()
    }

    fn check_state(&self, state: &Value) -> Result<(), String> {
        decode_state::<A::State>(state).map(|_| ())
    }

    fn check_payload(&self, message_type: &str, payload: &Value) -> Result<(), String> {
        let analysis = self.analysis.as_ref().map_err(|p| p.join("; "))?;
        if !analysis.family.accepts(message_type) {
            return Err(format!("Unknown message type '{message_type}'"));
        }
        message::decode::<MessageOf<A>>(message_type, payload).map(|_| ()).map_err(|e| e.to_string())
    }

    fn address_problem(&self, address: &ActorAddress) -> Option<String> {
        let e = self.analysis.as_ref().ok()?.binding.from_address(address).err()?;
        Some(format!("{address} is not an address of {}: {e}", type_name::<A::Ref>()))
    }

    fn load(&self, claim: &Claim) -> Result<Loaded, String> {
        let analysis = self.analysis.as_ref().map_err(|p| p.join("; "))?;
        let state = decode_state::<A::State>(&claim.state).map_err(|e| format!("State cannot be decoded: {e}"))?;
        let self_ref = analysis
            .binding
            .from_address(&claim.actor)
            .map_err(|e| format!("Address cannot be decoded as {}: {e}", type_name::<A::Ref>()))?;
        let decoded: Result<MessageOf<A>, String> = if analysis.family.accepts(&claim.message.message_type) {
            message::decode(&claim.message.message_type, &claim.message.payload).map_err(|e| e.to_string())
        } else {
            Err(format!("Unknown message type '{}'", claim.message.message_type))
        };
        let actor = self.actor.clone();
        let watch_problem = analysis.watch_problem.clone();
        Ok(Loaded {
            run: Box::new(move |info, resolver| {
                Box::pin(async move {
                    let mut turn = Turn::<A>::new(info, self_ref, state, resolver, watch_problem);
                    let end = match decoded {
                        Ok(message) => match AssertUnwindSafe(actor.handle(&mut turn, message)).catch_unwind().await {
                            Ok(Ok(())) => RunEnd::Returned,
                            Ok(Err(e)) => RunEnd::Threw(HandlerFailure::Error(e)),
                            Err(panic) => RunEnd::Threw(HandlerFailure::Panic(panic_message(&*panic))),
                        },
                        Err(reason) => RunEnd::Undecodable(reason),
                    };
                    let (state, assigned, effects) = turn.into_parts();
                    let new_state = assigned.then(|| serde_json::to_value(&state).map_err(|e| e.to_string()));
                    RunResult { end, effects, new_state }
                })
            }),
        })
    }
}

/// Decodes a stored state as `S`.
fn decode_state<S: DeserializeOwned>(state: &Value) -> Result<S, String> {
    S::deserialize(state).map_err(|e| e.to_string())
}

/// The message of a panic payload.
pub(crate) fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = panic.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = panic.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_owned()
    }
}

/// An actor definition that a node cannot host: its ref, its message family, its `MAX_TURN` or its versions are
/// malformed. It holds one reason per fault and prints them joined with "; ".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", .reasons.join("; "))]
pub struct DefinitionError {
    reasons: Vec<String>,
}

impl DefinitionError {
    /// The reasons, one per fault, as a node that hosts the type reports them when it starts.
    pub fn reasons(&self) -> &[String] {
        &self.reasons
    }
}

/// The contract of actor type `A`, as a node hosting it registers it: name, state schema and message schemas.
/// Fails with the type's problems when it is invalid (see [`crate::runtime::StartError`]).
pub fn contract_of<A: Actor>() -> Result<Contract, DefinitionError> {
    analyse::<A>().map(|a| a.contract.as_ref().clone()).map_err(|reasons| DefinitionError { reasons })
}
