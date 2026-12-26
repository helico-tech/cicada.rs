//! Durable flows (ADR 0031, ADR 0044): a multi-step job written as ordinary async code. Each run is one actor that
//! replays the results its journal holds and executes one new step, sleep, send, request or wait per turn, saving it
//! and arming the next `Continue` in the same commit; a parallel step runs all its calls in that one turn and saves an
//! entry for each; a sleep's `Continue` is due at its saved wake time, a send's or a request's create and message
//! commit with its entry, and a wait for replies that have not come parks the run with no `Continue` until a `Reply`
//! turn closes it, or, with a deadline, arms a `Continue` due then that closes it as timed out. A wait names one
//! request or joins up to 100, for all their replies or the first. A `Cancel` stops a running run's main code in one
//! turn of its own: it cancels the armed `Continue`, marks the run cancelling and arms a cleanup `Continue`, keeping
//! its progress; the cleanup, [`Flow::on_cancel`], then runs over a journal of its own with the same helpers, and only
//! its success marks the run cancelled. Before it, the runner stops the work of the requests that name a message for
//! that ([`Target::on_cancel`], ADR 0116). A run ends done with the output [`Flow::run`] returns, cancelled, or failed
//! (ADR 0080): an error of the flow code that is permanent, or on the last attempt of its `Continue`, stops the main
//! code as a `Cancel` does, and the cleanup that follows ends the run failed with the reason. The final error of a step
//! is saved and given to the flow, which handles it or ends with it (ADR 0113). A `Signal` brings a named value from
//! outside: the run keeps it, and the next wait for that name takes it into its entry (ADR 0113). A run started with
//! `Start` and a reply route sends its caller one [`FlowOutcome`] after it ends, in a turn of its own (ADR 0081).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::{Future, pending, poll_fn};
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;
use std::time::Duration;

use cicada::contract::Contract;
use cicada::message::EncodedMessage;
use cicada::prelude::*;
use cicada::runtime::{ActorApiError, ActorCalls};
use cicada::store::NodeId;
use cicada::time::{self, MAX_DELAY, MAX_INSTANT, Timestamp};
use cicada::turn::TurnError;
use futures::future::{OptionFuture, join, join_all};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::reply::send_encoded_reply;
use crate::supervisor::retry_policy;
use crate::{EncodeError, ReplyRoute, StoredMessage};

#[cfg(feature = "http")]
mod bulk;
mod handle;
#[cfg(feature = "http")]
mod list;
#[cfg(feature = "http")]
mod look;
mod pools;
#[cfg(feature = "http")]
mod routes;
#[cfg(feature = "http")]
mod timeline;

pub use handle::FlowHandle;
#[cfg(feature = "http")]
pub use routes::flow_routes;

/// The most entries a journal may hold.
const MAX_ENTRIES: usize = 1_000;
/// The most replies a run keeps: one per request, of at most 2000 sends.
const MAX_REPLIES: usize = 2_000;
/// The most requests a wait names.
const MAX_WAIT_REQUESTS: usize = 100;
/// The most calls of one parallel step.
const MAX_CALLS: usize = 100;
/// The longest step id, in characters.
const MAX_ID_LENGTH: usize = 100;
/// The longest id of a parallel step, whose entries add `:0` through `:99` to it.
const MAX_CALLS_ID_LENGTH: usize = MAX_ID_LENGTH - ":99".len();
/// The deepest result: the state, the journal and the entry add three levels to the core's 64.
const MAX_RESULT_DEPTH: usize = 61;
/// The deepest output: one level less than a result, for the outcome that wraps it in a reply.
const MAX_OUTPUT_DEPTH: usize = MAX_RESULT_DEPTH - 1;
/// The longest id of a request whose cleanup saves an entry with the suffix `:cancel`.
const MAX_CANCEL_ID_LENGTH: usize = MAX_ID_LENGTH - ":cancel".len();
/// The deepest payload of an `on_cancel` message: one level less than a result, for the message that holds it.
const MAX_ON_CANCEL_DEPTH: usize = MAX_RESULT_DEPTH - 1;
/// What the reason of a run starts with whose cleanup failed after a `Cancel`.
const CLEANUP_REASON: &str = "cleanup: ";
/// The longest failure reason, in characters.
const MAX_REASON: usize = 1_000;
/// The most signals a run keeps until a wait takes them.
const MAX_SIGNALS: usize = 100;
/// The largest value of a signal, in bytes of its JSON.
const MAX_SIGNAL_BYTES: usize = 64 * 1024;
/// The most bytes of JSON the values of all kept signals have together: every turn writes them with the state.
const MAX_SIGNALS_BYTES: usize = 1024 * 1024;

/// The version of Cicada's part of every flow's contract (ADR 0100): its messages, and its state besides the host's
/// input and output, such as the journal. It is the base version of each flow type, next to the host's
/// [`Flow::VERSION`]. Cicada raises it in the release that changes that part, so such a release does not ask any host
/// to raise its own number; a host never needs to. 0 since base versions exist (0.34.0), which kept every flow's hash;
/// 1 since 0.35.0, which added [`FlowMsg::Remove`] and [`FlowState::removes_at`] (ADR 0101); 2 since 0.37.0, which
/// added [`FlowState::ended_at`] (ADR 0106); 3 since 0.41.0, which added [`JournalEntry::StepFailed`],
/// [`FlowState::tries`], [`FlowMsg::Signal`], [`FlowState::signals`], [`JournalEntry::Signal`], [`FlowMsg::Retry`],
/// [`FlowState::main_failed`], [`FlowState::failed_step`], [`FlowState::retries`] and [`FlowReply::retry`] (ADR 0113),
/// and the message of [`Target::on_cancel`] in [`JournalEntry::Send`] (ADR 0116). Each raise reads every flow state
/// saved since 0.17.
pub const FLOW_VERSION: u32 = 3;

/// Whether `contract` is a flow's: it takes a `Continue`, and its state has an input and a journal.
pub(crate) fn is_flow(contract: &Contract) -> bool {
    let fields = &contract.state_schema()["properties"];
    contract.accepts("Continue") && !fields["input"].is_null() && fields["journal"].is_object()
}

/// A flow: a host-named actor type whose runs execute [`Flow::run`] one step at a time.
///
/// `run` is replayed from the top on every execution, so the code outside step closures must be deterministic and
/// free of external effects: it may only decide which step comes next from the input and earlier results; a log line
/// under `!step.replaying()` ([`Step::replaying`]) is the exception, written once per run, at least once. Each
/// closure executes at least once; it receives a stable idempotency key, `<run address>/<step id>`. A changed step
/// order, id or result type can break the replay of running runs without changing the contract: drain them first, or
/// give the new code a new type name.
///
/// ```
/// use cicada::prelude::*;
/// use cicada_actors::{Flow, FlowRun, Step};
///
/// # async fn create_account(user: &str, key: &str) -> Result<String, std::io::Error> { Ok(format!("a-{user}")) }
/// # async fn send_welcome(account: &str, key: &str) -> Result<(), std::io::Error> { Ok(()) }
/// /// No Clone and no Debug: a flow holds its clients.
/// struct Onboarding;
///
/// impl Flow for Onboarding {
///     const TYPE: &'static str = "onboarding";
///     type Input = String;
///     /// The account: saved with the run once it is done.
///     type Output = String;
///
///     async fn run(&self, step: &mut Step, user: String) -> Result<String, HandlerError> {
///         let account: String = step.run("account", |key| async move { create_account(&user, &key).await }).await?;
///         let welcome = account.clone();
///         step.run("welcome", |key| async move { send_welcome(&welcome, &key).await }).await?;
///         Ok(account)
///     }
/// }
///
/// let run = FlowRun::<Onboarding>::named("u1");
/// assert_eq!(run.address()?.as_str(), "onboarding/u1");
/// assert_eq!(format!("{:?}", run.clone()), r#"FlowRun("onboarding/u1")"#);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait Flow: Send + Sync + 'static {
    /// The type name of the runs, chosen by the host; unlike the fixed names of the other actors of this crate.
    const TYPE: &'static str;
    /// The version of the host's part of the type, 1 to 2³¹−1: [`Actor::VERSION`] of the flow type, with the rule
    /// written there. Raise it when [`Flow::Input`] or [`Flow::Output`] changes, so that a node with the new code takes
    /// the type over; Cicada's part has its own number, [`FLOW_VERSION`].
    const VERSION: u32 = 1;
    /// The input of a run, fixed at its create; its schema is part of the contract.
    type Input: Serialize + DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static;
    /// What a run returns, saved in its state once it is done (ADR 0080); its schema is part of the contract. `()` for
    /// a flow without a result.
    type Output: Serialize + DeserializeOwned + JsonSchema + Send + Sync + 'static;

    /// The retry policy of every `Continue` the runner sends itself, and so of every step without a policy of its own
    /// ([`Step::run_with`]) and of a send's check of the registry; by default the crate's shared policy (7 attempts,
    /// exponential from 1 s to 32 s). A message of [`Step::send`] has none.
    fn retry() -> RetryPolicy {
        retry_policy()
    }

    /// How long an ended run stays before it removes itself (ADR 0101); by default `None`: it stays until it is
    /// deleted. One time for every end: done, cancelled or failed. It takes `&self`, so a host reads it from its
    /// settings.
    ///
    /// The time starts once the run's caller has its outcome: the turn that sends the outcome to an actor route, or
    /// the turn that ends a run without a route, sends the run a [`FlowMsg::Remove`] due at that turn's time plus the
    /// keep, and saves that instant as [`FlowState::removes_at`]. The saved instant decides: a later change of the
    /// keep affects only runs that end afterwards. A run that runs or cleans up arms nothing, and neither does a run a
    /// flow requested ([`Step::request_flow`]): its caller may still send it `Cancel`, and a child goes with its
    /// caller, so a saved run whose route belongs to a flow (`reply.run` set) has no removal either. A keep that would
    /// end after `MAX_INSTANT` arms nothing. A run that ended before 0.35.0 has no removal: delete it, unless its route
    /// belongs to a flow.
    ///
    /// The run goes with its children and their mailboxes, at once and without their cleanup: a run cancels or waits
    /// for what it started before it ends. Once it is gone, its key starts a new run, whose step keys repeat the old
    /// ones ([`FlowRun::key`]).
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step};
    ///
    /// struct Report {
    ///     /// From the host's settings, such as 30 days.
    ///     keep: Duration,
    /// }
    ///
    /// impl Flow for Report {
    ///     const TYPE: &'static str = "report";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     fn keep(&self) -> Option<Duration> {
    ///         Some(self.keep)
    ///     }
    ///
    ///     async fn run(&self, step: &mut Step, _day: String) -> HandlerResult {
    ///         step.run("render", |_key| async { Ok::<_, HandlerError>(()) }).await
    ///     }
    /// }
    ///
    /// assert_eq!(Report { keep: Duration::from_secs(30 * 86_400) }.keep(), Some(Duration::from_secs(2_592_000)));
    /// ```
    fn keep(&self) -> Option<Duration> {
        None
    }

    /// The flow's code. It calls [`Step::run`] for each external step, [`Step::all`] or [`Step::both`] for calls that
    /// run side by side, [`Step::sleep`] for each durable sleep, [`Step::send`] for each message to an actor,
    /// [`Step::request`] for each message that a reply answers, and [`Step::wait`] or [`Step::wait_timeout`] for that
    /// reply, or a join such as [`Step::wait_all`] or [`Step::wait_first`] for several, and [`Step::signal`] for a
    /// value that somebody outside sends, and passes their errors on with `?`; it returns the output once every step is
    /// done. The output is saved with the run, which is then done; one that does not encode, holds a NUL or is more
    /// than 60 levels deep fails the turn for good and leaves the run running.
    ///
    /// An error this code returns fails the turn while the `Continue`'s retry policy allows another attempt. When it is
    /// permanent, or on the last attempt (`failures + 1` reaching the policy's attempts, or at once for a `Continue`
    /// without a policy), that turn succeeds instead: it keeps the error's text as the run's `failure`, marks the run
    /// cancelling and arms the cleanup, as a `Cancel` does, and the cleanup that follows ends the run failed. So does,
    /// at once, the final error of a step ([`Step::run`]) that this code passes on, as it is or as a cause
    /// ([`std::error::Error::source`]) of an error of its own. The runner's own refusals (a replay that does not match,
    /// a value that cannot be saved, misuse), a failure to apply an entry, a killed turn and a panic fail the turn,
    /// never reach this code and leave the run in its phase, for a public `Continue` after the fix.
    ///
    /// Where a helper starts something new or has to wait, this future is dropped at that `await`: what follows runs in
    /// a later turn, which replays this code from the top.
    fn run(
        &self,
        step: &mut Step,
        input: Self::Input,
    ) -> impl Future<Output = Result<Self::Output, HandlerError>> + Send;

    /// The cleanup of a cancelled or failed run: it runs only after a `Cancel` reached the run while it was running, or
    /// after the main code failed for good, never after [`Flow::run`] returned `Ok`, and by default does nothing. The
    /// `Cancel` turn, or the turn of the main code's last failure, marks the run cancelling and arms a cleanup
    /// `Continue` without calling this; that `Continue`, with [`Flow::retry`], calls it with a clone of the saved
    /// input, and only a return of `Ok` after it replayed every saved cleanup entry, with no new entry, marks the run
    /// cancelled, or failed when its main code failed. Main code never runs again, unless this cleanup saved no entry
    /// and somebody retries the failed run ([`FlowMsg::Retry`]): a flow whose failed runs should be retried has a
    /// cleanup that does nothing after a failure ([`Cleanup::failure`]), or none.
    ///
    /// Before it, the cleanup stops the work of each main request that has a message of [`Target::on_cancel`] and waits
    /// for its reply; those entries come first in the cleanup journal, and this code does nothing for them.
    ///
    /// It is replayed like `run`, over a journal of its own: `cleanup` dereferences to a [`Step`] whose ids are a
    /// namespace of their own and whose step keys are `<run address>/cancel/<id>`, and the same rules hold (one new
    /// entry per turn, the first latch wins, 1000 entries at most). Its lookups ([`Cleanup::main_result`],
    /// [`Cleanup::main_request`], [`Cleanup::main_reply`], [`Cleanup::main_key`], [`Cleanup::main_journal`]) read the
    /// main journal, which stays as it was; its waits may also name a main request that no closed main wait names. An
    /// error of this code keeps the run cancelling with its cleanup progress while the `Continue`'s retry policy allows
    /// another attempt; when it is permanent, on the last attempt or a step's final error, which this code may handle
    /// as main code does, the run ends failed at once, with `cleanup: ` and the error's text as its reason, after the
    /// main code's reason and `; ` when that failed first. A refusal of the runner keeps the run cancelling: a public
    /// `Continue` recovers it; a second `Cancel` does not.
    ///
    /// A missing main result does not prove that its effect did not happen: a step can act and fail before its result
    /// is saved. Release what a step may have made by its stable key ([`Cleanup::main_key`]), with an owner that
    /// resolves a late create. Every host and worker of the type must run this same code before it is relied on: a
    /// release before 0.18.5, or code with the default, marks the run cancelled with no cleanup, although the contract
    /// is the same.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Cleanup, Flow, Step};
    ///
    /// # async fn reserve(key: &str) -> Result<(), std::io::Error> { Ok(()) }
    /// # async fn release(key: &str) -> Result<(), std::io::Error> { Ok(()) }
    /// struct Job;
    ///
    /// impl Flow for Job {
    ///     const TYPE: &'static str = "job";
    ///     type Input = String;
    ///
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, _name: String) -> HandlerResult {
    ///         step.run("reserve", |key| async move { reserve(&key).await }).await?;
    ///         step.run("work", |_key| async { Ok::<_, HandlerError>(()) }).await
    ///     }
    ///
    ///     async fn on_cancel(&self, cleanup: &mut Cleanup, _name: String) -> HandlerResult {
    ///         // By the reservation's own key, also when its result was never saved.
    ///         let reserved = cleanup.main_key("reserve")?;
    ///         cleanup.run("release", |_key| async move { release(&reserved).await }).await
    ///     }
    /// }
    /// ```
    fn on_cancel(&self, cleanup: &mut Cleanup, input: Self::Input) -> impl Future<Output = HandlerResult> + Send {
        let _ = (cleanup, input);
        async { Ok(()) }
    }
}

/// A run of the flow `F`, `<F::TYPE>/<key>`: a typed ref whose one string is the key. It needs no `Clone` or `Debug`
/// of `F`.
#[derive(Serialize, Deserialize)]
#[serde(transparent, bound = "")]
pub struct FlowRun<F> {
    /// The key of the run; never reused for another job while the run exists, as its step keys would repeat. Once the
    /// run was deleted, or removed itself after its [`Flow::keep`], the key starts a new run with the same step keys:
    /// a caller that may ask twice after that remembers what it asked, or never repeats a key.
    pub key: String,
    #[serde(skip)]
    flow: PhantomData<fn() -> F>,
}

impl<F> FlowRun<F> {
    /// The run keyed `key`.
    pub fn named(key: impl Into<String>) -> Self {
        Self { key: key.into(), flow: PhantomData }
    }
}

impl<F: Flow> FlowRun<F> {
    /// The initial state of a run of `input`, typed by the flow: [`FlowState::new`] with the flow's output type, so a
    /// state of another output type does not compile. Create the run with it, then send it a `Continue`; or let
    /// [`Self::start`] or [`Self::start_in`] do both.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, FlowRun, FlowState, Step};
    ///
    /// struct Count;
    ///
    /// impl Flow for Count {
    ///     const TYPE: &'static str = "count";
    ///     type Input = String;
    ///     type Output = u32;
    ///
    ///     async fn run(&self, _step: &mut Step, text: String) -> Result<u32, HandlerError> {
    ///         Ok(text.len() as u32)
    ///     }
    /// }
    ///
    /// let state: FlowState<String, u32> = FlowRun::<Count>::initial("abc".to_owned());
    /// assert_eq!(state, FlowState::new("abc".to_owned()));
    /// ```
    pub fn initial(input: F::Input) -> FlowState<F::Input, F::Output> {
        FlowState::new(input)
    }

    /// Starts this run of `input` from code outside a turn, with a node (`&system`), an HTTP client (`&client`) or the
    /// `ActorApi` of an `App` hook (`&*api`): creates it with [`Self::initial`], sends it [`FlowMsg::Continue`], and
    /// returns its [`FlowHandle`], which awaits the result, reads the status and cancels.
    ///
    /// A run that exists is not an error: the handle attaches to it, and [`FlowHandle::created`] is `false`. Safe to
    /// repeat while the run exists: a create keeps an existing run and its input, and an ended run ignores the
    /// `Continue`; once the run is gone, after a delete or its [`Flow::keep`], a call creates a new run that starts
    /// from its first step. But a `Continue` to a running run re-arms it, and the fresh `Continue` counts its failed
    /// attempts from zero: a host that calls this at every boot of a crash loop restarts that count each time;
    /// [`Self::handle`] attaches without a `Continue`. A refusal is the [`ActorApiError`] of the create or the send;
    /// when the create succeeds and the send fails, the run exists without a `Continue`, and a later call starts it.
    ///
    /// [`FlowMsg::start`] is the other start: it also asks for the run's [`FlowOutcome`] through a reply route.
    ///
    /// ```
    /// # use std::time::Duration;
    /// # use cicada::prelude::*;
    /// # use cicada_actors::{Flow, FlowActor, FlowOutcome, FlowRun, Step};
    /// # use cicada_test::TestActors;
    /// struct Welcome;
    ///
    /// impl Flow for Welcome {
    ///     const TYPE: &'static str = "welcome";
    ///     type Input = String;
    ///     type Output = String;
    ///
    ///     async fn run(&self, step: &mut Step, user: String) -> Result<String, HandlerError> {
    ///         step.run("mail", |_key| async move { Ok::<_, HandlerError>(format!("mail-{user}")) }).await
    ///     }
    /// }
    ///
    /// # #[tokio::main(flavor = "current_thread", start_paused = true)]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let test = TestActors::builder().with(|node| node.host(FlowActor::new(Welcome))).build().await?;
    /// # let system = test.system();
    /// let run = FlowRun::<Welcome>::named("u1").start(system, "u1".to_owned()).await?;
    /// assert!(run.created());
    /// # test.run_until_idle().await;
    /// let outcome = run.result(Duration::from_secs(30)).await?;
    /// assert!(matches!(outcome, FlowOutcome::FlowDone { output, .. } if output == "mail-u1"));
    ///
    /// let again = FlowRun::<Welcome>::named("u1").start(system, "u1".to_owned()).await?;
    /// assert!(!again.created(), "existed: kept as it was");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn start<'a>(
        &self,
        api: &'a dyn ActorCalls,
        input: F::Input,
    ) -> Result<FlowHandle<'a, F>, ActorApiError> {
        let created = api.create(self, &Self::initial(input)).await?;
        api.send(self, FlowMsg::Continue).await?;
        Ok(FlowHandle::new(api, self.clone(), created))
    }

    /// A [`FlowHandle`] for this run, which somebody else started: it awaits, reads or cancels the run through `api`.
    /// This makes no call, so it does not say whether the run exists; the first call of the handle does.
    pub fn handle<'a>(&self, api: &'a dyn ActorCalls) -> FlowHandle<'a, F> {
        FlowHandle::new(api, self.clone(), false)
    }

    /// Starts this run of `input` from an actor's turn: buffers its create with [`Self::initial`] and a
    /// [`FlowMsg::Continue`], which commit with the turn, and returns the id of the `Continue`. The run is independent
    /// (a create, not a child create): it outlives the actor that starts it. A turn cannot tell whether the create
    /// found the run; repeating is safe while the run exists and re-arms a running run, as [`Self::start`] says.
    /// [`Self::start_child_in`] starts it as the actor's child instead, with the actor as its caller.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada_actors::{Flow, FlowRun, Step};
    /// # struct Welcome;
    /// # impl Flow for Welcome {
    /// #     const TYPE: &'static str = "welcome";
    /// #     type Input = String;
    /// #     type Output = ();
    /// #     async fn run(&self, _step: &mut Step, _user: String) -> HandlerResult { Ok(()) }
    /// # }
    /// fn sign_up<A: Actor>(turn: &mut Turn<A>, user: &str) -> HandlerResult {
    ///     FlowRun::<Welcome>::named(user).start_in(turn, user.to_owned())?;
    ///     Ok(())
    /// }
    /// ```
    pub fn start_in<A: Actor>(&self, turn: &mut Turn<A>, input: F::Input) -> Result<MessageId, TurnError> {
        turn.create(self, &Self::initial(input))?;
        turn.send(self, FlowMsg::Continue)
    }

    /// Starts this run of `input` as a child of the turn's actor, with the actor as its caller: buffers a child create
    /// with [`Self::initial`] and a [`FlowMsg::start`] whose route is the actor, without a correlation id, which commit
    /// with the turn, and returns the id of the `Start`. Deleting the actor deletes the run. The run sends its
    /// [`FlowOutcome`] to the actor once it ends, as a message of the actor's family, which holds the variants
    /// `FlowDone`, `FlowCancelled` and `FlowFailed`, checked when the outcome is sent. When somebody retries the failed
    /// run, the actor gets the outcome of that retry too, after the failure. The outcome carries no correlation id, so
    /// the actor tells its runs apart with [`FlowOutcome::run`]. Repeating is safe while the run exists: a child that
    /// exists keeps its state, and the same route only restarts it, as [`FlowMsg::Start`] says. A run that exists with
    /// another parent, or with none, rejects the commit. [`FlowMsg::start`] with an actor route of its own sets a
    /// correlation id.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, FlowRun, Step};
    /// use serde::{Deserialize, Serialize};
    ///
    /// struct Verify;
    ///
    /// impl Flow for Verify {
    ///     const TYPE: &'static str = "verify";
    ///     type Input = String;
    ///     type Output = u32;
    ///
    ///     async fn run(&self, step: &mut Step, build: String) -> Result<u32, HandlerError> {
    ///         step.run("check", |_key| async move { Ok::<_, HandlerError>(build.len() as u32) }).await
    ///     }
    /// }
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Ticket(String);
    ///
    /// impl ActorRef for Ticket {
    ///     const TYPE: &'static str = "tickets";
    ///     type Message = TicketMsg;
    /// }
    ///
    /// /// The ticket's own command and the three outcome variants of `FlowOutcome<u32>`.
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum TicketMsg {
    ///     Verify { build: String },
    ///     FlowDone { run: ActorAddress, output: u32 },
    ///     FlowCancelled { run: ActorAddress },
    ///     FlowFailed { run: ActorAddress, reason: String },
    /// }
    ///
    /// #[derive(Default, Serialize, Deserialize, JsonSchema)]
    /// struct Checks {
    ///     passed: Vec<(String, u32)>,
    /// }
    ///
    /// struct TicketActor;
    ///
    /// impl Actor for TicketActor {
    ///     type Ref = Ticket;
    ///     type State = Checks;
    ///
    ///     async fn handle(&self, turn: &mut Turn<Self>, message: TicketMsg) -> HandlerResult {
    ///         match message {
    ///             TicketMsg::Verify { build } => {
    ///                 FlowRun::<Verify>::named(build.clone()).start_child_in(turn, build)?;
    ///             }
    ///             TicketMsg::FlowDone { run, output } => turn.state_mut().passed.push((run.to_string(), output)),
    ///             TicketMsg::FlowCancelled { .. } | TicketMsg::FlowFailed { .. } => {}
    ///         }
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub fn start_child_in<A: Actor>(&self, turn: &mut Turn<A>, input: F::Input) -> Result<MessageId, TurnError> {
        turn.create_child(self, &Self::initial(input))?;
        let route = ReplyRoute::<FlowOutcome<F::Output>>::actor(turn.self_address().clone());
        turn.send(self, FlowMsg::start(route))
    }
}

impl<F> Clone for FlowRun<F> {
    fn clone(&self) -> Self {
        Self::named(self.key.clone())
    }
}

impl<F: Flow> fmt::Debug for FlowRun<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.address() {
            Ok(address) => f.debug_tuple("FlowRun").field(&address.as_str()).finish(),
            Err(_) => f.debug_tuple("FlowRun").field(&self.key).finish(),
        }
    }
}

impl<F: Flow> ActorRef for FlowRun<F> {
    const TYPE: &'static str = F::TYPE;
    type Message = FlowMsg;
}

/// The messages of a [`FlowRun`]. A host or a worker of 0.18.3 or earlier refuses `Cancel` for good, and one of 0.18.4
/// marks the run cancelled without its cleanup, although the contract is the same (ADR 0044): upgrade every host and
/// worker of a flow type before sending it. `Reply` is what [`ReplyTo::send`] sends; a host or a worker of 0.18.0
/// refuses it for good, so upgrade them all before a flow requests. `Remove` is what a run sends itself after its
/// [`Flow::keep`] (ADR 0101); a host or a worker of 0.34 or earlier does not know it.
///
/// A host cancels a run with [`FlowHandle::cancel`], which sends it `Cancel`, and awaits its end with
/// [`FlowHandle::result`]: the `Cancel` marks it cancelling, and the cleanup's own turns mark it cancelled.
///
/// ```
/// # use std::time::Duration;
/// # use cicada::prelude::*;
/// # use cicada_actors::{Flow, FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus, Step};
/// # use cicada_test::TestActors;
/// struct Nightly;
///
/// impl Flow for Nightly {
///     const TYPE: &'static str = "nightly";
///     type Input = String;
///     type Output = ();
///
///     async fn run(&self, step: &mut Step, _input: String) -> HandlerResult {
///         step.sleep("wait", Duration::from_secs(3600)).await?;
///         step.run("report", |_key| async { Ok::<_, HandlerError>(()) }).await
///     }
/// }
///
/// # #[tokio::main(flavor = "current_thread", start_paused = true)]
/// # async fn main() {
/// let test = TestActors::builder().with(|node| node.host(FlowActor::new(Nightly))).build().await.unwrap();
/// let run = FlowRun::<Nightly>::named("n1");
/// test.create(&run, &FlowState::<_>::new("n1".to_owned())).await;
/// test.send(&run, FlowMsg::Continue).await;
/// test.run_until_idle().await; // the run sleeps, its `Continue` armed for the wake time
///
/// test.send(&run, FlowMsg::Cancel).await; // queued: the run is not cancelled yet
/// test.run_until_idle().await; // the cancel, then the default cleanup in a turn of its own
/// let state: FlowState<String> = test.state(&run).await;
/// assert_eq!((state.status, state.armed), (FlowStatus::Cancelled, None));
/// assert_eq!(state.journal.len(), 1, "the saved sleep stays");
/// assert!(test.pending(&run).await.is_empty(), "the timer is cancelled");
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
pub enum FlowMsg {
    /// Starts or recovers a running or cancelling run; a done, cancelled or failed run ignores it, unless it has a saved
    /// route whose outcome is not sent yet: then it sends the outcome (ADR 0081). Sent by a host, it
    /// cancels the armed continuation and arms a fresh one with the flow's retry policy, without running flow code; the
    /// armed one replays the flow, or its cleanup once the run is cancelling, and executes its next step.
    Continue,
    /// The reply of a target to a request of the run, sent with [`ReplyTo::send`]. The run keeps the first one from the
    /// request's target and ignores any other, without running flow code; a cancelling run closes only a cleanup wait
    /// with it. A grant of a permit or placement pool for a request the run did not make, such as one of a deleted run
    /// at the same address, or that the pool answered `cancelled` before, is given back to the pool with a `Release`,
    /// also by an ended run. An ended run that cannot be retried gives back a late grant for its own request too.
    Reply {
        /// The id of the request's message, saved with its send entry.
        request: MessageId,
        /// The reply's JSON, `null` included; required, so a missing value is not `null`.
        value: Value,
    },
    /// Stops a running run's main code, without running flow code: in its turn's one commit it cancels the armed
    /// `Continue`, marks the run cancelling and arms a cleanup `Continue` with the flow's retry policy and its own
    /// correlation id, keeping the input, the journal and the replies; a cancelling, done, cancelled or failed run
    /// ignores it, writing nothing. It waits for the turn before it in the mailbox and does not undo effects already
    /// made; the cleanup, [`Flow::on_cancel`], runs in later turns and marks the run cancelled when it succeeds.
    /// Sending it only queues it: read the run's status to learn that it was cancelled.
    Cancel,
    /// Starts the run as a host `Continue` does, and asks for its [`FlowOutcome`] through `reply` once it ends (ADR
    /// 0081); build it with [`FlowMsg::start`], or from a flow with [`Step::request_flow`]. A run has one caller: it
    /// saves the first route, an actor route without a correlation id with this message's, and a later `Start` with
    /// the same route changes nothing but the restart, while one with another route fails for good. On a running or
    /// cancelling run it then cancels the armed `Continue` and arms a fresh one; on a done, cancelled or failed run
    /// without a saved route it saves the route and sends the outcome in its own turn. A run that failed, sent its
    /// outcome and is then retried ([`FlowMsg::Retry`]) sends a second one at its new end: an actor gets both, and a
    /// flow keeps the first, as its wait is decided, until it is retried itself. A host or a worker of 0.26 or
    /// earlier refuses it: upgrade them all before sending it.
    Start {
        /// Where the outcome goes: a flow's request or an actor; the wire is the same whatever the output type.
        reply: ReplyRoute<FlowOutcome<Value>>,
    },
    /// Runs a failed run again from where it failed (ADR 0113); [`FlowHandle::retry`] sends it. The journal keeps what
    /// worked: the run goes back to [`FlowState::failed_step`], drops that entry and the failed steps and waits after
    /// it, and calls the step again with the key it had and all its attempts. Without a failed step to go back to, it
    /// keeps the whole journal and runs the flow's code again. The replies and the signals of the waits it drops stay
    /// for the new ones. This turn runs no flow code; it marks the run running, counts the retry in
    /// [`FlowState::retries`] and arms a `Continue`. At its new end the run sends its outcome again.
    ///
    /// A run of [`Step::request_flow`] that failed runs again too, from where it failed itself, unless a wait that
    /// stays in the journal has its failure. When the replay reaches such a request, a turn of its own sends the create
    /// and the `Start` again, and then a `Retry`. So a run that was deleted meanwhile starts again at its first step.
    ///
    /// It fails for good, and changes nothing of the run, when the run has not failed, when it was cancelled and its
    /// cleanup failed, when its main code saved anything but a failed step or a wait after [`FlowState::failed_step`],
    /// when its cleanup saved any entry, that of a [`Target::on_cancel`] included, as those may have undone earlier
    /// steps, and when the signals of the dropped waits are more than the run can keep. Its outcome has the reason.
    ///
    /// A `Retry` from the flow that requested the run never fails for that: the flow waits for an answer. A run that
    /// runs already answers with its end, one that is done or was cancelled sends its outcome again, and a failed one
    /// that cannot be retried sends [`FlowOutcome::FlowFailed`] with that reason before its own.
    Retry,
    /// Tells a running or cancelling run something from outside, under a name (ADR 0113); build it with
    /// [`FlowMsg::signal`], or send it with [`FlowHandle::signal`]. It runs no flow code: the run keeps the value in
    /// [`FlowState::signals`], also before its first `Continue`, and the next [`Step::signal`] of that name takes it. A
    /// run that waits for the name now gets a `Continue` due now, in place of a deadline's.
    ///
    /// It fails for good, and changes nothing of the run, when the run has ended, when the name is no valid step id,
    /// when the value holds a NUL, is more than 61 levels deep or more than 64 KiB of JSON, and when the run would keep
    /// more than 100 signals or 1 MiB of JSON in all of them. Its outcome has the reason.
    Signal {
        /// The name a wait of the flow asks for: 1 through 100 characters of `A-Za-z0-9._~-:`.
        #[schemars(length(min = 1, max = 100), regex(pattern = r"^[A-Za-z0-9._~:-]+$"))]
        name: String,
        /// The signal's JSON, `null` included; required, so a missing value is not `null`.
        value: Value,
    },
    /// Removes the ended run (ADR 0101): the run sends it to itself at [`FlowState::removes_at`], once its caller has
    /// its outcome, when its flow has a [`Flow::keep`]. When `removes_at` is set and the turn's time is at or after it,
    /// it stops the run ([`Turn::stop`]) with its descendants and their mailboxes, without their cleanup, and their
    /// watchers get `Stopped`; otherwise, on a running or cancelling run, before its time, or on a run that never armed
    /// one, it changes nothing. A host or a worker of 0.34 or earlier does not know it: upgrade them all first.
    Remove,
}

impl FlowMsg {
    /// A `Start` with `route`, typed by the flow's output `O`: a [`ReplyTo`] of a flow's request, or an actor route.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{FlowMsg, FlowOutcome, ReplyRoute};
    ///
    /// // In an actor's turn: create the run, then start it with the caller's address and its own correlation id.
    /// let me = ActorAddress::parse("tickets/t1")?;
    /// let start = FlowMsg::start(ReplyRoute::<FlowOutcome<u32>>::actor(me).correlation("review-1"));
    /// assert_eq!(serde_json::to_value(&start)?, serde_json::json!({
    ///     "type": "Start", "reply": {"actor": "tickets/t1", "correlation": "review-1"}}));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn start<O>(route: impl Into<ReplyRoute<FlowOutcome<O>>>) -> Self {
        Self::Start { reply: route.into().retype() }
    }

    /// A `Signal` of `value` under `name`, for a run that takes it with [`Step::signal`]: to send from an actor's turn,
    /// or with a message id of the caller's own, so that a call that is tried again counts once.
    /// [`FlowHandle::signal`] is the short way. A `value` that does not encode, holds a NUL, is more than 61 levels
    /// deep or more than 64 KiB of JSON, and a `name` that is no valid step id, are [`TurnError::Invalid`].
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::FlowMsg;
    ///
    /// let signal = FlowMsg::signal("approval", &serde_json::json!({"ok": true}))?;
    /// assert_eq!(serde_json::to_value(&signal)?, serde_json::json!({
    ///     "type": "Signal", "name": "approval", "value": {"ok": true}}));
    /// assert!(FlowMsg::signal("the approval", &true).is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn signal<T: Serialize + ?Sized>(name: impl Into<String>, value: &T) -> Result<Self, TurnError> {
        let name = name.into();
        let value = serde_json::to_value(value)
            .map_err(|e| TurnError::Invalid(format!("the signal `{name}` does not encode: {e}")))?;
        check_signal(&name, &value).map_err(TurnError::Invalid)?;
        Ok(Self::Signal { name, value })
    }
}

/// How a run started with [`FlowMsg::Start`] ended, sent to its caller once per end (ADR 0081): `{"type": "FlowDone",
/// "run": "verify/v1", "output": 7}`, `{"type": "FlowCancelled", "run": ...}` or `{"type": "FlowFailed", "run": ...,
/// "reason": "..."}`. A failed run that somebody retries ends again, so its caller gets a second outcome. `run` is the
/// run's address. A flow caller waits for it as the reply of [`Step::request_flow`]; an actor caller gets it as a
/// message, so its family holds variants of these names and fields, which is checked when the outcome is sent and
/// decoded on delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", bound(serialize = "O: Serialize", deserialize = "O: DeserializeOwned"))]
pub enum FlowOutcome<O> {
    /// The run is done with the output its code returned.
    FlowDone {
        /// The run's address.
        run: ActorAddress,
        /// The saved output.
        output: O,
    },
    /// The run was cancelled and its cleanup succeeded.
    FlowCancelled {
        /// The run's address.
        run: ActorAddress,
    },
    /// The run failed: its main code or its cleanup failed for good.
    FlowFailed {
        /// The run's address.
        run: ActorAddress,
        /// The run's saved `failure`.
        reason: String,
    },
}

impl<O> FlowOutcome<O> {
    /// The address of the run the outcome comes from, of every variant: an actor that starts several runs tells their
    /// outcomes apart with it.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::FlowOutcome;
    ///
    /// let run = ActorAddress::parse("verify/v1")?;
    /// let outcome: FlowOutcome<u32> = FlowOutcome::FlowCancelled { run: run.clone() };
    /// assert_eq!(outcome.run(), &run);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn run(&self) -> &ActorAddress {
        match self {
            FlowOutcome::FlowDone { run, .. }
            | FlowOutcome::FlowCancelled { run }
            | FlowOutcome::FlowFailed { run, .. } => run,
        }
    }
}

/// The phase of a run (ADR 0044): its main code runs while it is running, its cleanup while it is cancelling.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FlowStatus {
    /// Steps remain, or the flow has not yet returned.
    #[default]
    Running,
    /// A run that took `Cancel` while running, or whose main code failed for good, and whose cleanup,
    /// [`Flow::on_cancel`], has not yet succeeded.
    Cancelling,
    /// The flow returned its output after replaying every saved entry; the run keeps its state, the output included,
    /// until it is deleted or removes itself ([`Flow::keep`]), and ignores `Continue`, `Reply` and `Cancel`, except to
    /// send its outcome to a caller.
    Done,
    /// A run ended by `Cancel` whose cleanup succeeded; it keeps its state until it is deleted or removes itself, and
    /// ignores `Continue`, `Reply` and `Cancel`, except to send its outcome to a caller.
    Cancelled,
    /// A run whose main code failed for good and whose cleanup then succeeded, or whose cleanup failed for good
    /// (ADR 0080); its `failure` says why. It keeps its state until it is deleted or removes itself, and ignores
    /// `Continue` and `Cancel`, except to send its outcome to a caller. [`FlowHandle::retry`] runs it again from where
    /// it failed. That is refused when it was cancelled, when it saved anything but a failed step or a wait after its
    /// [`FlowState::failed_step`], and when its cleanup saved something. A run that can be retried keeps the replies to
    /// its requests.
    Failed,
}

impl FlowStatus {
    /// The status as the wire names it.
    fn name(self) -> &'static str {
        match self {
            FlowStatus::Running => "running",
            FlowStatus::Cancelling => "cancelling",
            FlowStatus::Done => "done",
            FlowStatus::Cancelled => "cancelled",
            FlowStatus::Failed => "failed",
        }
    }

    /// Whether the run has ended.
    #[cfg(feature = "http")]
    fn is_ended(self) -> bool {
        matches!(self, FlowStatus::Done | FlowStatus::Cancelled | FlowStatus::Failed)
    }
}

/// How a send entry created its target before its message: as an independent actor or as a child of the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CreateKind {
    /// Created with no parent, as [`Turn::create_raw`] does: an actor that exists already is left untouched.
    Independent,
    /// Created as a child of the run, as [`Turn::create_child_raw`] does: an actor owned elsewhere rejects the commit.
    Child,
}

/// Whether a wait needs every listed reply or the first one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WaitMode {
    /// Every request's reply.
    All,
    /// The first accepted reply of any request.
    First,
}

/// How a wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WaitOutcome {
    /// The replies it needed arrived.
    Received,
    /// Its deadline passed first.
    TimedOut,
}

/// A reply a run kept for a request of one of its send entries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlowReply {
    /// The id of the request's message.
    pub request: MessageId,
    /// The reply's JSON, `null` included; required, so a missing value is not `null`.
    pub value: Value,
    /// Whether the reply is the failure of a run that a retry of this one runs again (ADR 0113): the next turn that
    /// reaches the request drops the reply and sends the request once more. Absent: false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
}

/// A signal a run keeps until a wait for its name takes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlowSignal {
    /// The name a wait asks for.
    #[schemars(length(min = 1, max = 100), regex(pattern = r"^[A-Za-z0-9._~:-]+$"))]
    pub name: String,
    /// The signal's JSON, `null` included; required, so a missing value is not `null`.
    pub value: Value,
}

/// One saved entry of a journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum JournalEntry {
    /// The saved result of a step.
    Step {
        /// The step id: 1 through 100 characters of `A-Za-z0-9._~-:`, unique in its journal.
        #[schemars(length(min = 1, max = 100), regex(pattern = r"^[A-Za-z0-9._~:-]+$"))]
        id: String,
        /// The JSON result of its closure, `null` included.
        result: Value,
        /// The store time at the claim of the turn that saved this entry, or that closed it for a wait (ADR 0093);
        /// absent: none, as on an entry saved before 0.32.0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Timestamp>,
    },
    /// A step whose closure failed for good (ADR 0113): with a permanent error, or on its last attempt. Replay returns
    /// the error to the flow without calling the closure.
    StepFailed {
        /// The step id, from the same namespace as the ids of the steps that succeeded.
        #[schemars(length(min = 1, max = 100), regex(pattern = r"^[A-Za-z0-9._~:-]+$"))]
        id: String,
        /// The text of the closure's last error, without NUL and cut at 1000 characters.
        #[schemars(length(max = 1000))]
        error: String,
        /// Whether that error was permanent; false: an ordinary error on the last attempt.
        permanent: bool,
        /// The store time at the claim of the turn that saved this entry (ADR 0093); absent: none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Timestamp>,
    },
    /// A durable sleep of [`Step::sleep`] until a store time: the flow goes on in the first turn at or after it.
    Sleep {
        /// The sleep id, from the same namespace as the step ids.
        #[schemars(length(min = 1, max = 100), regex(pattern = r"^[A-Za-z0-9._~:-]+$"))]
        id: String,
        /// When the sleep ends; at most `MAX_INSTANT`.
        until: Timestamp,
        /// The store time at the claim of the turn that saved this entry, or that closed it for a wait (ADR 0093);
        /// absent: none, as on an entry saved before 0.32.0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Timestamp>,
    },
    /// A message of [`Step::send`], enqueued in the commit that saved this entry, after the create of its target if
    /// any. Neither the message nor the initial state is saved.
    #[serde(rename_all = "camelCase")]
    Send {
        /// The send id, from the same namespace as the step ids.
        #[schemars(length(min = 1, max = 100), regex(pattern = r"^[A-Za-z0-9._~:-]+$"))]
        id: String,
        /// Where the message went.
        to: ActorAddress,
        /// The id of the message; unique among the sends of both journals.
        message: MessageId,
        /// How the target was created in the same commit; absent or null: not created.
        #[serde(default)]
        create: Option<CreateKind>,
        /// Whether the message is a request of [`Step::request`] that a reply answers; absent: false.
        #[serde(default)]
        reply: bool,
        /// The message of [`Target::on_cancel`], which the run's cleanup sends to `to` when the request has no reply
        /// by then (ADR 0116); absent: none, as on every plain send.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_cancel: Option<StoredMessage>,
        /// The store time at the claim of the turn that saved this entry, or that closed it for a wait (ADR 0093);
        /// absent: none, as on an entry saved before 0.32.0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Timestamp>,
    },
    /// A wait for the replies of earlier requests: one request, or a join of several or of mode first, without or
    /// with a deadline. Its saved selection, not the replies kept later, is what replay returns.
    #[serde(rename_all = "camelCase")]
    Wait {
        /// The wait id, from the same namespace as the step ids.
        #[schemars(length(min = 1, max = 100), regex(pattern = r"^[A-Za-z0-9._~:-]+$"))]
        id: String,
        /// The message ids of the requests it waits for: 1 through 100, unique.
        #[schemars(length(min = 1, max = 100))]
        requests: Vec<MessageId>,
        /// Every reply or the first one.
        mode: WaitMode,
        /// Its deadline; absent or null: none. At most `MAX_INSTANT`.
        #[serde(default)]
        until: Option<Timestamp>,
        /// How it ended; absent or null: it is open.
        #[serde(default)]
        outcome: Option<WaitOutcome>,
        /// The requests whose replies it selected, in the order of `requests`; absent: none. At most 100.
        #[serde(default)]
        #[schemars(length(max = 100))]
        received: Vec<MessageId>,
        /// The store time at the claim of the turn that saved this entry, or that closed it for a wait (ADR 0093);
        /// absent: none, as on an entry saved before 0.32.0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Timestamp>,
    },
    /// A wait of [`Step::signal`] or [`Step::signal_timeout`] for a signal from outside (ADR 0113). It holds the value
    /// it took, which replay returns.
    Signal {
        /// The name of the signal, from the same namespace as the step ids; other signal entries may have it too.
        #[schemars(length(min = 1, max = 100), regex(pattern = r"^[A-Za-z0-9._~:-]+$"))]
        id: String,
        /// Its deadline; absent or null: none. At most `MAX_INSTANT`.
        #[serde(default)]
        until: Option<Timestamp>,
        /// How it ended; absent or null: it is open.
        #[serde(default)]
        outcome: Option<WaitOutcome>,
        /// The JSON of the signal it took; absent: null, and always while it is open or when it timed out.
        #[serde(default, skip_serializing_if = "Value::is_null")]
        value: Value,
        /// Why the last signal of this name was dropped, as its value did not decode as the type the flow asks for,
        /// without NUL and cut at 1000 characters; absent: none was, or the wait took a later one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(max = 1000))]
        dropped: Option<String>,
        /// The store time at the claim of the turn that saved this entry, or that closed it (ADR 0093); absent: none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Timestamp>,
    },
}

impl JournalEntry {
    /// The id of the entry: for a signal its name, which several entries may have.
    pub fn id(&self) -> &str {
        match self {
            JournalEntry::Step { id, .. }
            | JournalEntry::StepFailed { id, .. }
            | JournalEntry::Sleep { id, .. }
            | JournalEntry::Send { id, .. }
            | JournalEntry::Wait { id, .. }
            | JournalEntry::Signal { id, .. } => id,
        }
    }

    /// The store time at the claim of the turn that saved the entry, or, for a closed wait, of the turn that closed it
    /// (ADR 0093): `None` for an entry saved before 0.32.0, or built without one.
    pub fn at(&self) -> Option<Timestamp> {
        match self {
            JournalEntry::Step { at, .. }
            | JournalEntry::StepFailed { at, .. }
            | JournalEntry::Sleep { at, .. }
            | JournalEntry::Send { at, .. }
            | JournalEntry::Wait { at, .. }
            | JournalEntry::Signal { at, .. } => *at,
        }
    }

    /// Sets the time of the entry: the claim time of the turn that saves or closes it.
    fn stamp(&mut self, time: Timestamp) {
        match self {
            JournalEntry::Step { at, .. }
            | JournalEntry::StepFailed { at, .. }
            | JournalEntry::Sleep { at, .. }
            | JournalEntry::Send { at, .. }
            | JournalEntry::Wait { at, .. }
            | JournalEntry::Signal { at, .. } => *at = Some(time),
        }
    }

    /// The kind in messages: a send that awaits a reply is a request, and a failed step is a step.
    fn kind(&self) -> &'static str {
        match self {
            JournalEntry::Step { .. } | JournalEntry::StepFailed { .. } => "step",
            JournalEntry::Sleep { .. } => "sleep",
            JournalEntry::Send { reply: false, .. } => "send",
            JournalEntry::Send { reply: true, .. } => "request",
            JournalEntry::Wait { .. } => "wait",
            JournalEntry::Signal { .. } => "signal",
        }
    }
}

/// The state of a run: its input, the journal of saved results, its status, the id of its armed `Continue`, the
/// replies it kept, the journal of its cleanup, how it ended: the output `O` of a done run, or the reason of a failed
/// one, and the caller's reply route with whether the outcome was sent.
///
/// On the wire: `{"input":{"user":"u1"},"journal":[{"kind":"step","id":"account","result":"a1"}],
/// "status":"running","armed":"m1","replies":[],"cleanup":[]}`; `journal`, `status`, `armed`, `replies` and `cleanup`
/// default to empty, running, null, empty and empty, so a state of an earlier release decodes. `output` and `failure`
/// are written only when set (ADR 0080): a done run's output, `null` included, and the reason of a failed run, or of
/// one cancelling after its main code failed. A done run reads an absent `output` as `null`. `reply` and `replied` are
/// written only when set too (ADR 0081): the route saved by the first [`FlowMsg::Start`], and `true` once the outcome
/// was sent through it. `rerun` is written only when true (ADR 0092), and a state without it reads false; `tries` is
/// written only when not zero, and `signals`, the signals no wait has taken yet, only when there are some (ADR 0113).
/// An ended run keeps those it did not take. `mainFailed` and `failedStep`, on a run whose main code failed, and
/// `retries` are written only when set too (ADR 0113). `removesAt`, when an ended run removes itself, is written only
/// when set (ADR 0101), and so is `endedAt`, when the run ended (ADR 0106). Each entry of both journals holds `at`, the
/// store time of the turn that saved it, or that closed it for a wait, such as
/// `{"kind":"step","id":"account","result":"a1","at":"2026-12-08T10:00:00Z"}`; it is written only when set, and an
/// entry saved before 0.32.0 reads `None` and writes back without it (ADR 0093). Replay and the checks never read it. A
/// decoded state is checked (ADR 0044): each journal holds at most 1000 entries with valid ids, unique but for signals
/// of one name, at most 100 kept signals with valid names, sleeps and deadlines end at most at `MAX_INSTANT`, send
/// message ids are unique across both journals, waits and replies name earlier requests consistently, at most 2000
/// replies, the status agrees with `armed`, `cleanup` and any open wait, only a done run has an output, only a failed
/// run, which always has one, or a cancelling run has a reason, only a run whose main code failed has a failed step,
/// which is one of its journal, only a run with a route has replied, an ended run has an armed `Continue` only while
/// its route waits for the outcome, and only an ended run has a removal time or an end time. The schema describes field
/// types, presence, lengths, patterns and names; the checks across fields are typed checks, not part of it. A journal
/// given at the create is trusted as progress: replay checks its order and result types against the flow's code, not
/// whether its effects happened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(
    rename_all = "camelCase",
    try_from = "RawState<I, O>",
    bound(serialize = "I: Serialize, O: Serialize", deserialize = "I: DeserializeOwned, O: DeserializeOwned")
)]
pub struct FlowState<I, O = ()> {
    /// The input of the run.
    pub input: I,
    /// The saved entries, in the order the flow reached them.
    pub journal: Vec<JournalEntry>,
    /// The phase of the run.
    pub status: FlowStatus,
    /// The `Continue` that executes the next step, or that sends an ended run's outcome; none before the start, after
    /// recovery is needed, and once ended without an outcome to send.
    pub armed: Option<MessageId>,
    /// The replies kept for requests of either journal.
    pub replies: Vec<FlowReply>,
    /// The entries of the cleanup of a cancelled or failed run; empty while running and once done.
    pub cleanup: Vec<JournalEntry>,
    /// The output of a done run; `None` on every other run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<O>,
    /// Why the run failed: the main code's error, `cleanup: ` and the cleanup's, or both joined by `; `, without NUL
    /// and cut at 1000 characters; also on a run cancelling after its main code failed, and `None` on every other run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// Where the outcome goes: the route of the first [`FlowMsg::Start`], with its correlation id when an actor route
    /// had none; `None` for a run started without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<ReplyRoute<FlowOutcome<Value>>>,
    /// Whether the outcome was sent through `reply`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub replied: bool,
    /// Whether the next new step of the active journal may have run before without a commit (ADR 0092): set by a turn
    /// that re-arms the run in place of an armed `Continue`, commits [`Self::tries`] or retries the run, set to
    /// [`Step::may_have_run`] by one that runs flow code, saves nothing and arms again (a sleep or a deadline not due),
    /// and cleared by one that saves an entry, closes a wait, parks, cancels, fails the main code for good or ends the
    /// run. [`Step::may_have_run`] reads it. Any value is valid: a wrong `true` only sends a step down its slower path.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rerun: bool,
    /// How often the unfinished step at the end of the active journal was tried in turns that committed (ADR 0113): one
    /// with a retry policy of its own ([`Step::run_with`]), or a parallel one of which some calls were saved. It counts
    /// toward the attempts that are left, as such a turn arms a fresh `Continue`. Zero when no such step is unfinished,
    /// and after a public `Continue`, which resets the attempts. Any value is valid.
    #[serde(skip_serializing_if = "is_zero")]
    pub tries: u32,
    /// The signals the run keeps until a wait for their name takes them, oldest first (ADR 0113): at most 100, and 1
    /// MiB of JSON in all. Those nobody took stay with the ended run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub signals: Vec<FlowSignal>,
    /// When the ended run removes itself (ADR 0101): the time of the turn that armed its [`FlowMsg::Remove`] plus
    /// [`Flow::keep`], saved once, so a later change of the keep does not move it. `None` on a running or cancelling
    /// run, on a run whose flow has no keep or whose caller is a flow, and on a run that ended before 0.35.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removes_at: Option<Timestamp>,
    /// When the run ended (ADR 0106): the store time of the turn that marked it done, cancelled or failed, saved once,
    /// so a later turn of the ended run does not move it. `None` on a running or cancelling run and on a run that ended
    /// before 0.37.0, its last turn on an older node during the upgrade included.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
    /// Whether it was the main code of the failed run that failed, and not only the cleanup of a cancelled one (ADR
    /// 0113): a cancelled run is never retried. False on every other run, and on a run that failed before 0.41.0, whose
    /// `failure` tells it: one that does not start with `cleanup: ` is of the main code.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub main_failed: bool,
    /// The step a retry of the run goes back to (ADR 0113): the entry of the main journal whose error ended the main
    /// code. When that ended with an error of its own, it is the first failed one of the failed steps and waits at the
    /// end of the journal; a wait is a failed one when it got a [`FlowOutcome::FlowFailed`]. `None` when something else
    /// ended it, on a run whose main code did not fail, and on one that failed before 0.41.0, which saved no failed
    /// step: its retry runs the step again as well.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_step: Option<String>,
    /// How often the run was retried after a failure ([`FlowMsg::Retry`]).
    #[serde(skip_serializing_if = "is_zero")]
    pub retries: u32,
}

/// The wire form of a [`FlowState`], unchecked: its schema is the contract's.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", bound(deserialize = "I: DeserializeOwned"))]
struct RawState<I, O> {
    /// The input of the run.
    input: I,
    /// The saved entries, in the order the flow reached them; at most 1000, with ids unique but for signals
    /// of one name; absent: none.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    journal: Vec<JournalEntry>,
    /// Running, cancelling, done, cancelled or failed; absent: running.
    #[serde(default)]
    status: FlowStatus,
    /// The id of the armed `Continue`; absent or null when none is armed, and on a done, cancelled or failed run
    /// unless its outcome is still to be sent.
    #[serde(default)]
    armed: Option<MessageId>,
    /// The replies kept for requests, one per request; at most 2000; absent: none.
    #[serde(default)]
    #[schemars(length(max = 2000))]
    replies: Vec<FlowReply>,
    /// The cleanup's entries, with ids of their own, unique but for signals of one name; at most 1000; absent: none.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    cleanup: Vec<JournalEntry>,
    /// The output of a done run, `null` included; absent on every other run, and read as `null` on a done one.
    #[serde(default)]
    #[schemars(with = "O")]
    output: Option<Value>,
    /// Why a failed run failed, or a cancelling one's main code: at most 1000 characters; absent on every other run.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    failure: Option<String>,
    /// Where the outcome goes once the run ends: the route of the first `Start`; absent or null: none.
    #[serde(default)]
    reply: Option<ReplyRoute<FlowOutcome<Value>>>,
    /// Whether the outcome was sent, only with a `reply`; absent: false.
    #[serde(default)]
    replied: bool,
    /// Whether the next new step may have run before without a commit; absent: false.
    #[serde(default)]
    rerun: bool,
    /// How often the unfinished step was tried in turns that committed: one with a retry policy of its own, or a
    /// parallel one of which some calls were saved; absent: 0.
    #[serde(default)]
    tries: u32,
    /// The signals no wait has taken yet, oldest first; at most 100; absent: none.
    #[serde(default)]
    #[schemars(length(max = 100))]
    signals: Vec<FlowSignal>,
    /// When the ended run removes itself; absent or null: never, and always on a running or cancelling run.
    #[serde(default)]
    removes_at: Option<Timestamp>,
    /// When the run ended; absent or null: on a running or cancelling run, and on a run that ended before 0.37.0.
    #[serde(default)]
    ended_at: Option<Timestamp>,
    /// Whether the main code of a failed run failed, and not only the cleanup of a cancelled one; absent: false, or on
    /// a run that failed before 0.41.0.
    #[serde(default)]
    main_failed: bool,
    /// The id of the `stepFailed` entry of the journal that a retry goes back to, or of the wait that got a failed run;
    /// absent or null: none, and always on a run whose main code did not fail.
    #[serde(default)]
    failed_step: Option<String>,
    /// How often the run was retried after a failure; absent: 0.
    #[serde(default)]
    retries: u32,
    #[serde(skip)]
    output_type: PhantomData<fn() -> O>,
}

impl<I, O: DeserializeOwned> TryFrom<RawState<I, O>> for FlowState<I, O> {
    type Error = String;

    fn try_from(raw: RawState<I, O>) -> Result<Self, String> {
        let output = match (raw.status, raw.output) {
            (FlowStatus::Done, output) => Some(
                O::deserialize(output.unwrap_or(Value::Null))
                    .map_err(|e| format!("the output of the done run does not decode: {e}"))?,
            ),
            (_, None) => None,
            (_, Some(_)) => return Err("only a done run has an output".to_owned()),
        };
        let state = Self {
            input: raw.input,
            journal: raw.journal,
            status: raw.status,
            armed: raw.armed,
            replies: raw.replies,
            cleanup: raw.cleanup,
            output,
            failure: raw.failure,
            reply: raw.reply,
            replied: raw.replied,
            rerun: raw.rerun,
            tries: raw.tries,
            signals: raw.signals,
            removes_at: raw.removes_at,
            ended_at: raw.ended_at,
            main_failed: raw.main_failed,
            failed_step: raw.failed_step,
            retries: raw.retries,
        };
        state.check()?;
        Ok(state)
    }
}

impl<I, O> FlowState<I, O> {
    /// A run of `input` that has saved nothing, is running and has no armed continuation: create it, then send it a
    /// `Continue`. `O` is the flow's output type, `()` for a flow without a result: pin it when nothing else does.
    ///
    /// ```
    /// use cicada_actors::FlowState;
    ///
    /// let state: FlowState<_> = FlowState::new(serde_json::json!({"user": "u1"}));
    /// assert_eq!(serde_json::to_value(&state)?, serde_json::json!({
    ///     "input": {"user": "u1"}, "journal": [], "status": "running", "armed": null, "replies": [], "cleanup": []}));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn new(input: I) -> Self {
        Self {
            input,
            journal: Vec::new(),
            status: FlowStatus::Running,
            armed: None,
            replies: Vec::new(),
            cleanup: Vec::new(),
            output: None,
            failure: None,
            reply: None,
            replied: false,
            rerun: false,
            tries: 0,
            signals: Vec::new(),
            removes_at: None,
            ended_at: None,
            main_failed: false,
            failed_step: None,
            retries: 0,
        }
    }

    /// The saved result of the step `id` of the main journal as a `T`: `None` when no step of that id is saved (a sleep
    /// or a send is no step) or when it failed ([`JournalEntry::StepFailed`]), and `Some(Err(..))` when it does not
    /// decode as a `T`.
    ///
    /// ```
    /// use cicada_actors::FlowState;
    ///
    /// let state: FlowState<String> = serde_json::from_value(serde_json::json!({"input": "u1",
    ///     "journal": [{"kind": "step", "id": "account", "result": "a1"}]}))?;
    /// assert_eq!(state.result::<String>("account").unwrap()?, "a1");
    /// assert!(state.result::<u32>("account").unwrap().is_err());
    /// assert!(state.result::<String>("welcome").is_none());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn result<T: DeserializeOwned>(&self, id: &str) -> Option<Result<T, serde_json::Error>> {
        self.journal.iter().find_map(|entry| match entry {
            JournalEntry::Step { id: saved, result, .. } if saved == id => Some(T::deserialize(result)),
            _ => None,
        })
    }

    /// The time of the entry `id` of the main journal, of any kind (ADR 0093): the store time of the turn that saved
    /// it, or that closed it for a wait. `None` when the main journal holds no entry `id`, or when that entry was saved
    /// before 0.32.0; [`FlowState::journal`] tells the two apart. The first one, when a flow waited for the signal `id`
    /// more than once. A host reads a run's progress from it without a step that records the clock.
    ///
    /// ```
    /// use cicada_actors::FlowState;
    ///
    /// let state: FlowState<String> = serde_json::from_value(serde_json::json!({"input": "u1", "journal": [
    ///     {"kind": "step", "id": "account", "result": "a1", "at": "2026-12-08T10:00:00Z"},
    ///     {"kind": "step", "id": "welcome", "result": null}]}))?;
    /// assert_eq!(state.at("account"), Some("2026-12-08T10:00:00Z".parse()?));
    /// assert_eq!(state.at("welcome"), None, "saved by an earlier release");
    /// assert_eq!(state.at("absent"), None);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn at(&self, id: &str) -> Option<Timestamp> {
        self.journal.iter().find(|entry| entry.id() == id)?.at()
    }

    /// The kept reply to the request `id` of the main journal as a `T`, once a closed wait of either journal selected
    /// it: a cleanup wait on a main request counts. `None` for an id that names no request of the main journal, and
    /// while no closed wait selected the request: no wait yet, an open wait, a reply kept before its wait, the loser of a
    /// first wait, or a request whose reply a timed-out wait did not get. `Some(Err(..))` when the reply does not decode
    /// as a `T`. Like replay, it returns the selection, not a reply kept later.
    ///
    /// ```
    /// use cicada_actors::FlowState;
    ///
    /// let state: FlowState<String> = serde_json::from_value(serde_json::json!({"input": "u1",
    ///     "journal": [
    ///         {"kind": "send", "id": "a", "to": "jobs/j1", "message": "m1", "reply": true},
    ///         {"kind": "send", "id": "b", "to": "jobs/j2", "message": "m2", "reply": true},
    ///         {"kind": "wait", "id": "first", "requests": ["m1", "m2"], "mode": "first", "outcome": "received",
    ///          "received": ["m2"]}],
    ///     "replies": [{"request": "m2", "value": "two"}, {"request": "m1", "value": "one"}]}))?;
    /// assert_eq!(state.selected_reply::<String>("b").unwrap()?, "two");
    /// assert!(state.selected_reply::<String>("a").is_none(), "kept after the wait chose b");
    /// assert!(state.selected_reply::<u32>("b").unwrap().is_err());
    /// assert!(state.selected_reply::<String>("first").is_none(), "a wait is no request");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn selected_reply<T: DeserializeOwned>(&self, id: &str) -> Option<Result<T, serde_json::Error>> {
        let request = self.journal.iter().find_map(|entry| match entry {
            JournalEntry::Send { id: saved, message, reply: true, .. } if saved == id => Some(message),
            _ => None,
        })?;
        let selected = |entry: &JournalEntry| matches!(entry, JournalEntry::Wait { outcome: Some(_), received, .. } if received.contains(request));
        if !self.journal.iter().chain(&self.cleanup).any(selected) {
            return None;
        }
        let reply = self.replies.iter().find(|reply| reply.request == *request)?;
        Some(T::deserialize(&reply.value))
    }

    /// The wait the run is parked in or waits out: the last entry of the main journal while the run is running, or of
    /// the cleanup journal while it is cancelling, when it is a wait or a signal without an outcome, with or without a
    /// deadline. `None` otherwise, also for the interrupted main wait of a cancelling or ended run. Its
    /// [`JournalEntry::id`] and [`JournalEntry::at`] say which wait and since when.
    ///
    /// ```
    /// use cicada_actors::FlowState;
    ///
    /// let mut state: FlowState<String> = serde_json::from_value(serde_json::json!({"input": "u1", "journal": [
    ///     {"kind": "send", "id": "ask", "to": "jobs/j1", "message": "m1", "reply": true},
    ///     {"kind": "wait", "id": "permitted", "requests": ["m1"], "mode": "all", "at": "2026-12-08T10:00:00Z"}]}))?;
    /// let open = state.open_wait().expect("parked");
    /// assert_eq!((open.id(), open.at()), ("permitted", Some("2026-12-08T10:00:00Z".parse()?)));
    /// state.status = cicada_actors::FlowStatus::Cancelling;
    /// assert!(state.open_wait().is_none(), "the interrupted main wait is not the one the run waits in");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn open_wait(&self) -> Option<&JournalEntry> {
        let journal = match self.status {
            FlowStatus::Running => &self.journal,
            FlowStatus::Cancelling => &self.cleanup,
            FlowStatus::Done | FlowStatus::Cancelled | FlowStatus::Failed => return None,
        };
        journal.last().filter(|entry| {
            matches!(entry, JournalEntry::Wait { outcome: None, .. } | JournalEntry::Signal { outcome: None, .. })
        })
    }

    /// The outcome of the ended run at `run`, as the run's reply route gets it (see [`FlowMsg::Start`]): done with
    /// its output, cancelled, or failed with its reason. `None` while the run is running or cancelling, and for a done
    /// state without an output, which a checked state never is. It borrows the output, so a client that read the
    /// state, or the host, learns how a run ended without decoding the reply's JSON.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{FlowOutcome, FlowState, FlowStatus};
    ///
    /// let run = ActorAddress::parse("count/c1")?;
    /// let mut state: FlowState<String, u32> = FlowState::new("abc".to_owned());
    /// assert_eq!(state.outcome(&run), None, "running");
    /// (state.status, state.output) = (FlowStatus::Done, Some(3));
    /// assert_eq!(state.outcome(&run), Some(FlowOutcome::FlowDone { run: run.clone(), output: &3 }));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn outcome(&self, run: &ActorAddress) -> Option<FlowOutcome<&O>> {
        outcome(self.status, run, self.output.as_ref(), self.failure.as_deref())
    }

    /// Why the run at `run`, when it failed, cannot be retried; `None` on every other run and on one that can.
    pub(crate) fn not_retryable(&self, run: &ActorAddress) -> Option<String> {
        if self.status == FlowStatus::Failed { self.retry_refusal(run) } else { None }
    }

    /// Why the run at `run` cannot be retried; `None` when it can: its main code failed, nothing but failed steps and
    /// waits was saved after its `failed_step`, nor anything by its cleanup, and the run has room for the signals that
    /// those waits took. So a retry drops only failed steps and waits.
    fn retry_refusal(&self, run: &ActorAddress) -> Option<String> {
        if let Some(refusal) = not_failed(self.status, run) {
            return Some(refusal);
        }
        // Before 0.41.0 only the reason tells, and one that starts so may be the main code's own.
        let cancelled = !self.main_failed && self.failure.as_deref().is_none_or(|why| why.starts_with(CLEANUP_REASON));
        if cancelled {
            return Some(format!(
                "{run} was cancelled, and its cleanup failed; a cancelled run does not go on: start a new run under \
                 another key"
            ));
        }
        let dropped = self.goes_back().map_or(&[][..], |from| &self.journal[from..]);
        let went_on = || {
            let entry = dropped.iter().find(|entry| !without_effect(entry))?;
            Some(format!("it went on after `{}` failed (`{}`)", dropped[0].id(), entry.id()))
        };
        let cleaned = || self.cleanup.first().map(|entry| format!("its cleanup ran (`{}`)", entry.id()));
        let undone = went_on().or_else(cleaned).map(|why| format!("{why} and may have undone earlier steps"));
        let signals = self.signals.len() + dropped.iter().filter_map(taken_signal).count();
        let full = (signals > MAX_SIGNALS)
            .then(|| format!("it would keep {signals} signals that no wait has taken, and the most is {MAX_SIGNALS}"));
        let why = undone.or(full)?;
        Some(format!("{run} cannot be retried: {why}; start a new run under another key"))
    }

    /// The place in the main journal of the failed step `id`, or of the wait `id` that got a failed run.
    fn failed_at(&self, id: &str) -> Option<usize> {
        self.journal.iter().position(|entry| entry.id() == id && self.is_failed(entry))
    }

    /// The first failed entry of those at the end of the main journal that had no effect of their own: what an error in
    /// the flow's own words is about.
    fn failed_at_the_end(&self) -> Option<usize> {
        let from = self.journal.iter().rposition(|entry| !without_effect(entry)).map_or(0, |last| last + 1);
        Some(from + self.journal[from..].iter().position(|entry| self.is_failed(entry))?)
    }

    /// Where a retry of the failed run cuts the main journal; `None`: nowhere. For a run that failed on a release that
    /// saved no `failed_step`, the journal tells.
    fn goes_back(&self) -> Option<usize> {
        match &self.failed_step {
            Some(step) => self.failed_at(step),
            None => self.failed_at_the_end(),
        }
    }

    /// Whether `entry` of the main journal is a failure: a failed step, or a wait that selected the failure of a run.
    fn is_failed(&self, entry: &JournalEntry) -> bool {
        match entry {
            JournalEntry::StepFailed { .. } => true,
            JournalEntry::Wait { received, .. } => {
                self.replies.iter().any(|reply| received.contains(&reply.request) && self.is_failed_run(reply))
            }
            _ => false,
        }
    }

    /// Whether `reply` is the [`FlowOutcome::FlowFailed`] of the run that its request went to.
    fn is_failed_run(&self, reply: &FlowReply) -> bool {
        reply.value["type"] == "FlowFailed"
            && asked(self, &reply.request).is_some_and(|run| reply.value["run"] == run.as_str())
    }

    /// Cuts the main journal at `from` for a retry, and keeps what closed the waits that go: their replies stay, and
    /// the signals they took come back, before those that came later.
    fn cut(&mut self, from: usize) {
        let dropped = self.journal.split_off(from);
        self.signals.splice(0..0, dropped.iter().filter_map(taken_signal));
    }

    /// Marks the replies whose runs a retry runs again: every failed run that no closed wait of the main journal has
    /// decided on.
    fn mark_failed_runs(&mut self) {
        let failed = |reply: &FlowReply| self.is_failed_run(reply) && !decided_on(&self.journal, &reply.request);
        let failed: Vec<bool> = self.replies.iter().map(failed).collect();
        self.replies.iter_mut().zip(failed).for_each(|(reply, failed)| reply.retry = failed);
    }

    /// The typed checks of ADR 0044, beyond what the schema says.
    fn check(&self) -> Result<(), String> {
        if self.replies.len() > MAX_REPLIES {
            return Err(format!("a run keeps at most {MAX_REPLIES} replies, had {}", self.replies.len()));
        }
        if self.signals.len() > MAX_SIGNALS {
            return Err(format!("a run keeps at most {MAX_SIGNALS} signals, had {}", self.signals.len()));
        }
        self.signals.iter().try_for_each(|signal| check_id(&signal.name))?;
        let mut messages = HashSet::new();
        let mut sends = HashMap::new();
        for (phase, journal) in [(Phase::Main, &self.journal), (Phase::Cleanup, &self.cleanup)] {
            check_entries(phase, journal, &mut messages, &mut sends)?;
        }
        let mut replied = HashSet::new();
        for reply in &self.replies {
            if !replied.insert(&reply.request) {
                return Err(format!("the run keeps two replies to {}", reply.request));
            }
        }
        let main = check_waits(Phase::Main, &self.journal, &sends, &replied, None)?;
        let cleanup = check_waits(Phase::Cleanup, &self.cleanup, &sends, &replied, Some(&main))?;
        if let Some(reply) = self.replies.iter().find(|r| !sends.get(&r.request).is_some_and(|at| at.reply)) {
            return Err(format!("the reply to {} names no request of the run", reply.request));
        }
        let open = |waits: &Waits| waits.open.is_some();
        let ended = matches!(self.status, FlowStatus::Done | FlowStatus::Cancelled | FlowStatus::Failed);
        if self.replied && self.reply.is_none() {
            return Err("only a run with a reply route has replied".to_owned());
        }
        if !ended && self.removes_at.is_some() {
            return Err(format!("only an ended run has a removal time, not a {} one", self.status.name()));
        }
        if !ended && self.ended_at.is_some() {
            return Err(format!("only an ended run has an end time, not a {} one", self.status.name()));
        }
        if self.main_failed && self.status != FlowStatus::Failed {
            return Err(format!("only a failed run has `mainFailed`, not a {} one", self.status.name()));
        }
        if let Some(step) = &self.failed_step {
            if !self.main_failed && (self.status != FlowStatus::Cancelling || self.failure.is_none()) {
                return Err("only a run whose main code failed has a failed step".to_owned());
            }
            if self.failed_at(step).is_none() {
                return Err(format!(
                    "the failed step `{step}` is no failed step of the journal, nor a wait that got a failed run"
                ));
            }
        }
        if ended && self.armed.is_some() && (self.reply.is_none() || self.replied) {
            return Err(format!(
                "a {} run has an armed continuation only while its outcome is to be sent",
                self.status.name()
            ));
        }
        match self.status {
            FlowStatus::Done if self.output.is_none() => Err("a done run has an output".to_owned()),
            FlowStatus::Running | FlowStatus::Cancelling | FlowStatus::Cancelled if self.output.is_some() => {
                Err("only a done run has an output".to_owned())
            }
            FlowStatus::Failed if self.failure.is_none() => Err("a failed run has a reason".to_owned()),
            FlowStatus::Running | FlowStatus::Done | FlowStatus::Cancelled if self.failure.is_some() => {
                Err("only a failed or cancelling run has a failure reason".to_owned())
            }
            FlowStatus::Running if !self.cleanup.is_empty() => Err("a running run has no cleanup entries".to_owned()),
            FlowStatus::Done if !self.cleanup.is_empty() => Err("a done run has no cleanup entries".to_owned()),
            FlowStatus::Done if open(&main) => Err("a done run has no open wait".to_owned()),
            FlowStatus::Cancelled if open(&cleanup) => Err("a cancelled run has no open cleanup wait".to_owned()),
            _ => Ok(()),
        }
    }
}

/// Why the run at `run` cannot be retried when its `status` already says so: it has not failed.
fn not_failed(status: FlowStatus, run: &ActorAddress) -> Option<String> {
    (status != FlowStatus::Failed).then(|| format!("{run} is {}; only a failed run can be retried", status.name()))
}

/// Whether a retry may drop `entry` with a failed one before it: another failed step, or a wait that ended, which did
/// nothing outside the run.
fn without_effect(entry: &JournalEntry) -> bool {
    matches!(
        entry,
        JournalEntry::StepFailed { .. }
            | JournalEntry::Wait { outcome: Some(_), .. }
            | JournalEntry::Signal { outcome: Some(_), .. }
    )
}

/// The signal that the wait `entry` took, if it is one that did.
fn taken_signal(entry: &JournalEntry) -> Option<FlowSignal> {
    match entry {
        JournalEntry::Signal { id, outcome: Some(WaitOutcome::Received), value, .. } => {
            Some(FlowSignal { name: id.clone(), value: value.clone() })
        }
        _ => None,
    }
}

/// Whether a closed wait of `journal` names `request`.
fn decided_on(journal: &[JournalEntry], request: &MessageId) -> bool {
    journal.iter().any(
        |entry| matches!(entry, JournalEntry::Wait { requests, outcome: Some(_), .. } if requests.contains(request)),
    )
}

/// Whether `tries` is left out of the wire.
fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The journal of a run's main code, or of its cleanup: two namespaces of ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Main,
    Cleanup,
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Phase::Main => "the journal",
            Phase::Cleanup => "the cleanup journal",
        })
    }
}

/// Where a send entry is: its phase, its place in that journal and whether it is a request.
#[derive(Debug, Clone, Copy)]
struct SendAt {
    phase: Phase,
    index: usize,
    reply: bool,
}

/// The waits of one journal: the requests each wait names, with whether that wait is closed, and the open wait.
#[derive(Debug, Default)]
struct Waits<'s> {
    requests: HashMap<&'s MessageId, bool>,
    open: Option<&'s str>,
}

/// Checks the count, ids, times and send message ids of one journal, and notes where each send is.
fn check_entries<'s>(
    phase: Phase,
    journal: &'s [JournalEntry],
    messages: &mut HashSet<&'s MessageId>,
    sends: &mut HashMap<&'s MessageId, SendAt>,
) -> Result<(), String> {
    if journal.len() > MAX_ENTRIES {
        return Err(format!("{phase} holds at most {MAX_ENTRIES} entries, had {}", journal.len()));
    }
    let late = |what: &str, id: &str| format!("{what} `{id}` must not end after {}", time::format_instant(MAX_INSTANT));
    let mut ids = HashMap::new();
    for (index, entry) in journal.iter().enumerate() {
        check_id(entry.id())?;
        if repeats(ids.insert(entry.id(), entry.kind()), entry.kind()) {
            return Err(format!("{phase} holds the id `{}` twice", entry.id()));
        }
        match entry {
            JournalEntry::Sleep { id, until, .. } if *until > MAX_INSTANT => return Err(late("sleep", id)),
            JournalEntry::Wait { id, until: Some(until), .. } if *until > MAX_INSTANT => return Err(late("wait", id)),
            JournalEntry::Signal { id, until: Some(until), .. } if *until > MAX_INSTANT => {
                return Err(late("signal", id));
            }
            JournalEntry::Send { id, reply: false, on_cancel: Some(_), .. } => {
                return Err(format!("send `{id}` has an `onCancel` message, which only a request takes"));
            }
            JournalEntry::Send { id, message, reply, .. } => {
                if !messages.insert(message) {
                    return Err(format!("send `{id}` repeats the message id {message} of another send"));
                }
                sends.insert(message, SendAt { phase, index, reply: *reply });
            }
            _ => {}
        }
    }
    Ok(())
}

/// Checks the waits of one journal (ADR 0044): requests, their reuse, the open wait and each saved selection. A
/// cleanup wait may also name a main request that no closed main wait names; one that an open main wait names is the
/// interrupted wait's request, which only a cancelling or cancelled run has, as only those have cleanup entries.
fn check_waits<'s>(
    phase: Phase,
    journal: &'s [JournalEntry],
    sends: &HashMap<&'s MessageId, SendAt>,
    replied: &HashSet<&'s MessageId>,
    main: Option<&Waits<'s>>,
) -> Result<Waits<'s>, String> {
    let mut waits = Waits::default();
    for (index, entry) in journal.iter().enumerate() {
        if let Some(open) = waits.open {
            return Err(format!(
                "{} `{}` of {phase} follows the open wait `{open}`, which must be the last entry",
                entry.kind(),
                entry.id()
            ));
        }
        if let JournalEntry::Signal { id, until, outcome, value, .. } = entry {
            match outcome {
                Some(WaitOutcome::Received) => {}
                _ if !value.is_null() => return Err(format!("signal `{id}` of {phase} has a value it did not take")),
                Some(WaitOutcome::TimedOut) if until.is_none() => {
                    return Err(format!("signal `{id}` of {phase} timed out with no deadline"));
                }
                Some(WaitOutcome::TimedOut) => {}
                None => waits.open = Some(id),
            }
            continue;
        }
        let JournalEntry::Wait { id, requests, mode, until, outcome, received, .. } = entry else {
            continue;
        };
        let refuse = |problem: String| Err(format!("wait `{id}` of {phase} {problem}"));
        if requests.is_empty() || requests.len() > MAX_WAIT_REQUESTS {
            return refuse(format!("names 1 through {MAX_WAIT_REQUESTS} requests, had {}", requests.len()));
        }
        if received.len() > MAX_WAIT_REQUESTS {
            return refuse(format!("selects at most {MAX_WAIT_REQUESTS} replies, had {}", received.len()));
        }
        let mut listed = HashSet::new();
        for request in requests {
            if !listed.insert(request) {
                return refuse(format!("names the request {request} twice"));
            }
            let earlier = match sends.get(request) {
                Some(at) if !at.reply => false,
                Some(at) if at.phase == phase => at.index < index,
                Some(_) => main.is_some_and(|main| main.requests.get(request) != Some(&true)),
                None => false,
            };
            if !earlier {
                let what = match (main, sends.get(request)) {
                    (Some(_), Some(at)) if at.reply && at.phase == Phase::Main => "a request a closed main wait names",
                    _ => "no earlier request of its journal",
                };
                return refuse(format!("names {request}, {what}"));
            }
            if waits.requests.insert(request, outcome.is_some()).is_some() {
                return refuse(format!("names the request {request} of another wait"));
            }
        }
        if outcome.is_none() {
            if !received.is_empty() {
                return refuse("is open but selects replies".to_owned());
            }
            waits.open = Some(id);
            continue;
        }
        let mut positions = Vec::with_capacity(received.len());
        for request in received {
            match requests.iter().position(|r| r == request) {
                Some(at) if positions.last().is_none_or(|last| *last < at) => positions.push(at),
                Some(_) => return refuse("selects replies out of the order of its requests, or twice".to_owned()),
                None => return refuse(format!("selects {request}, which it does not name")),
            }
            if !replied.contains(request) {
                return refuse(format!("selects {request}, whose reply the run does not keep"));
            }
        }
        let fits = match (outcome, mode) {
            (Some(WaitOutcome::Received), WaitMode::All) => received.len() == requests.len(),
            (Some(WaitOutcome::Received), WaitMode::First) => received.len() == 1,
            (Some(WaitOutcome::TimedOut), _) if until.is_none() => return refuse("timed out with no deadline".into()),
            (Some(WaitOutcome::TimedOut), WaitMode::All) => received.len() < requests.len(),
            (Some(WaitOutcome::TimedOut), WaitMode::First) => received.is_empty(),
            (None, _) => unreachable!("an open wait went on above"),
        };
        if !fits {
            return refuse(format!(
                "selects {} of {} replies, which its outcome and mode do not allow",
                received.len(),
                requests.len()
            ));
        }
    }
    Ok(waits)
}

/// Whether an entry of `kind` may not have its id because an entry of the kind `before` has it: an id names one entry,
/// but a flow may wait for a signal of one name many times.
fn repeats(before: Option<&str>, kind: &str) -> bool {
    before.is_some_and(|before| (before, kind) != ("signal", "signal"))
}

/// Checks a signal before it is sent or kept: its name, and its value like a result, at most [`MAX_SIGNAL_BYTES`] long.
/// Returns the bytes of its JSON.
fn check_signal(name: &str, value: &Value) -> Result<usize, String> {
    check_id(name).map_err(|e| format!("the name of a signal is like a step id, and {e}"))?;
    check_result(value).map_err(|problem| format!("the signal `{name}` cannot be kept: {problem}"))?;
    let bytes = json_bytes(value);
    if bytes > MAX_SIGNAL_BYTES {
        return Err(format!(
            "the signal `{name}` is {bytes} bytes of JSON, and a run takes at most {MAX_SIGNAL_BYTES}: send where the \
             data is, not the data"
        ));
    }
    Ok(bytes)
}

/// The length of the JSON of `value`.
fn json_bytes(value: &Value) -> usize {
    value.to_string().len()
}

/// Checks a step id: 1 through 100 characters of `A-Za-z0-9._~-:`.
fn check_id(id: &str) -> Result<(), String> {
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '-' | ':');
    if id.is_empty() || id.len() > MAX_ID_LENGTH || !id.chars().all(valid) {
        return Err(format!("a step id is 1 through {MAX_ID_LENGTH} characters of A-Za-z0-9._~-:, was {id:?}"));
    }
    Ok(())
}

/// Where a [`Step::send`] goes: a borrowed ref, and for a send that creates its target first, the borrowed initial
/// state and whether the target is independent or a child of the run. It converts and serializes nothing: a send does
/// that only for a new entry, never on replay.
///
/// A plain `&ref` converts into a target that exists already; [`Target::create`] and [`Target::child`] create it in the
/// same commit, before the message, by the rules of [`Turn::create_raw`] and [`Turn::create_child_raw`], pinned to a
/// node with [`Target::pinned_to`] and labelled with [`Target::label`]. For a request, [`Target::on_cancel`] names the
/// message that stops the target's work when the run is cancelled.
pub struct Target<'a, R, S: ?Sized = ()> {
    actor: &'a R,
    create: Option<(&'a S, CreateKind)>,
    options: CreateOptions,
    on_cancel: Option<Result<StoredMessage, EncodeError>>,
}

impl<'a, R> Target<'a, R> {
    /// The actor `actor`, which must exist when the send commits, unless its type is
    /// [created by a message](cicada::Actor::create_on_send); the same as `&actor`.
    pub fn existing(actor: &'a R) -> Self {
        Self { actor, create: None, options: CreateOptions::new(), on_cancel: None }
    }
}

impl<'a, R, S: ?Sized> Target<'a, R, S> {
    /// The actor `actor`, created as an independent actor with `state` in the same commit; an actor that exists already
    /// keeps its state. The state is still checked for `null`, a NUL character and its depth.
    pub fn create(actor: &'a R, state: &'a S) -> Self {
        Self::created(actor, state, CreateKind::Independent)
    }

    /// The actor `actor`, created as a child of the run with `state` in the same commit: deleting the run removes it. A
    /// child of the run that exists already keeps its state; an actor that exists with another parent, or with none,
    /// rejects the commit.
    pub fn child(actor: &'a R, state: &'a S) -> Self {
        Self::created(actor, state, CreateKind::Child)
    }

    fn created(actor: &'a R, state: &'a S, kind: CreateKind) -> Self {
        Self { actor, create: Some((state, kind)), options: CreateOptions::new(), on_cancel: None }
    }

    /// This target, with the message that stops its work when the run does not go on (ADR 0116). It is for a request:
    /// the message is saved with it, and the run sends it by itself, so no [`Flow::on_cancel`] has to.
    ///
    /// When the run is cancelled, or its main code fails for good, the cleanup sends the message to each such request
    /// that has no reply by then, under the id `{id}:cancel`. Then it waits for the reply of each, under `{id}:wait`,
    /// and only then runs [`Flow::on_cancel`]. Each entry is saved in the cleanup journal, so the message goes out
    /// once, also when a node stops in between.
    ///
    /// - The target must answer **the first request** when it ends because of this message. The wait has no deadline: a
    ///   target that never answers leaves the run `cancelling`.
    /// - A request with a reply gets no message, whether the main code used the reply or not. One whose main wait
    ///   timed out, or that lost a [`Step::wait_first`], gets the message, but the run does not wait for its end.
    /// - A run that ends `done` sends nothing, and neither does a run that is deleted.
    /// - The cleanup's own code cannot wait for the request again, or use the ids above, as [`Cleanup::cancel_flow`]
    ///   of the same request would.
    /// - A target that is gone rejects the send, as any send to a missing actor: the run stays `cancelling`. A target
    ///   whose type is [created by a message](cicada::Actor::create_on_send) is created again and gets it.
    ///
    /// The message has no reply route, and it is encoded here, on every replay too. A plain [`Step::send`] with one, a
    /// request id over 93 characters, and a message that does not encode or cannot be saved fail the turn for good,
    /// with nothing sent.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, ReplyTo, Step, Target};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Job(String);
    ///
    /// impl ActorRef for Job {
    ///     const TYPE: &'static str = "jobs";
    ///     type Message = JobMsg;
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum JobMsg {
    ///     /// Answers through `reply` when the job ends, however it ends.
    ///     Start { reply: ReplyTo<String> },
    ///     Stop,
    /// }
    ///
    /// struct Build;
    ///
    /// impl Flow for Build {
    ///     const TYPE: &'static str = "build";
    ///     type Input = String;
    ///     type Output = String;
    ///
    ///     async fn run(&self, step: &mut Step, name: String) -> Result<String, HandlerError> {
    ///         let job = Job(name);
    ///         let target = Target::child(&job, &NoState {}).on_cancel(JobMsg::Stop);
    ///         let build = step.request("build", target, |reply| JobMsg::Start { reply }).await?;
    ///         step.wait("built", &build).await
    ///     }
    /// }
    /// ```
    pub fn on_cancel(mut self, message: impl Into<R::Message>) -> Self
    where
        R: ActorRef,
    {
        self.on_cancel = Some(StoredMessage::for_ref(self.actor, message));
        self
    }

    /// This target, created pinned to the claim owner `node` (ADR 0052): chain it after [`Target::create`] or
    /// [`Target::child`], as `Target::child(&job, &initial).pinned_to(node)`. Only the owner with that id runs the new
    /// actor's turns, as with [`CreateOptions::pinned_to`].
    ///
    /// A pin is fixed at the create: an actor that exists already keeps its own pin, or none, and a target the send
    /// does not create, such as [`Target::existing`], fails the turn permanently. A pin over 200 characters or with a
    /// NUL fails the turn permanently at the commit, also when the target exists. The pin is not saved in the journal,
    /// as the initial state is not: replay creates nothing and does not check it.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada::store::NodeId;
    /// use cicada_actors::{Flow, Step, Target};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Job(String);
    ///
    /// impl ActorRef for Job {
    ///     const TYPE: &'static str = "jobs";
    ///     type Message = JobMsg;
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum JobMsg {
    ///     Start,
    /// }
    ///
    /// /// A job to run on the node a placement pool granted.
    /// #[derive(Clone, Serialize, Deserialize, JsonSchema)]
    /// struct Placed {
    ///     job: String,
    ///     node: String,
    /// }
    ///
    /// struct RunOnNode;
    ///
    /// impl Flow for RunOnNode {
    ///     const TYPE: &'static str = "run-on-node";
    ///     type Input = Placed;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, placed: Placed) -> HandlerResult {
    ///         let node = NodeId::new(placed.node).map_err(HandlerError::permanent)?;
    ///         let job = Job(placed.job);
    ///         // Creates the job as a child of the run, pinned to `node`, and starts it there.
    ///         step.send("start", Target::child(&job, &NoState {}).pinned_to(node), JobMsg::Start).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub fn pinned_to(mut self, node: NodeId) -> Self {
        self.options = self.options.pinned_to(node);
        self
    }

    /// This target, created with the label `name` set to `value` (ADR 0098): chain it after [`Target::create`] or
    /// [`Target::child`], as `Target::child(&run, &initial).label("finding", id)`, once per label, like
    /// [`CreateOptions::label`]. A child of the run also has the run's labels, its own value winning.
    ///
    /// Labels are fixed at the create: an actor that exists already keeps its own, and a target the send does not
    /// create, such as [`Target::existing`], fails the turn permanently. Labels beyond their bounds (a name outside
    /// `[a-z][a-z0-9._-]*` or over 100 characters, a value empty, over 100 characters or with a control character, more
    /// than 16) fail the turn permanently at the commit, also when the target exists. They are not saved in the journal,
    /// as the pin is not: replay creates nothing and does not check them.
    pub fn label(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.options = self.options.label(name, value);
        self
    }
}

impl<'a, R> From<&'a R> for Target<'a, R> {
    fn from(actor: &'a R) -> Self {
        Self::existing(actor)
    }
}

impl<R, S: ?Sized> fmt::Debug for Target<'_, R, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Target")
            .field("create", &self.create.map(|(_, kind)| kind))
            .field("options", &self.options)
            .field("on_cancel", &self.on_cancel)
            .finish_non_exhaustive()
    }
}

/// A request of [`Step::request`]: the id of its message, typed by the reply `T` that [`Step::wait`] or a join decodes.
/// It has no public constructor and is not serialized: a flow gets it from `Step::request` on every execution. A clone
/// is cheap, so named handles go into the array or `Vec` a join borrows.
pub struct Request<T> {
    id: MessageId,
    reply: PhantomData<fn() -> T>,
}

impl<T> Request<T> {
    fn new(id: MessageId) -> Self {
        Self { id, reply: PhantomData }
    }

    /// The id of the request's message, saved with its send entry and named by its reply.
    pub fn id(&self) -> &MessageId {
        &self.id
    }
}

impl<T> Clone for Request<T> {
    fn clone(&self) -> Self {
        Self::new(self.id.clone())
    }
}

impl<T> fmt::Debug for Request<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Request").field(&self.id.as_str()).finish()
    }
}

/// How a wait with a deadline ended, as committed in its journal entry, or one slot of [`Step::wait_all_timeout`]: data
/// to branch on, also when `T` is an `Option`. A timeout is no error, so the flow's retry policy never sees it.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Waited<T> {
    /// The target's reply, decoded.
    Received(T),
    /// The deadline passed before the reply was handled; the target is not stopped and may still be working.
    TimedOut,
}

/// Where a target sends the reply `T` to a request of a flow: the run's address and the request's message id. A field
/// `reply: ReplyTo<JobResult>` of the target's message carries it and types the flow's [`Request`].
///
/// On the wire `{"run": "build/b1", "request": "m1"}`, whatever `T` is: both fields are required, unknown fields are
/// ignored and the schema is the same for every `T`. It is a route, not an identity: the run accepts a reply only
/// from the actor its request went to.
#[derive(Serialize, Deserialize)]
#[serde(bound = "")]
pub struct ReplyTo<T> {
    /// The run that waits for the reply.
    pub run: ActorAddress,
    /// The id of the request's message.
    pub request: MessageId,
    #[serde(skip)]
    reply: PhantomData<fn() -> T>,
}

impl<T> ReplyTo<T> {
    pub(crate) fn new(run: ActorAddress, request: MessageId) -> Self {
        Self { run, request, reply: PhantomData }
    }
}

impl<T: Serialize> ReplyTo<T> {
    /// Sends `value` to the run as `FlowMsg::Reply` in the target's turn: it commits with the turn's other effects or
    /// not at all.
    ///
    /// The value is encoded and checked now: one that does not encode, holds a NUL or is more than 61 arrays and objects
    /// deep returns [`TurnError::Invalid`] and buffers nothing. The future borrows only `turn`. The reply is due now,
    /// carries the turn's correlation id, the observers' headers and the default retention, and has no retry policy
    /// of its own; a raw send's errors come back unchanged. A run that does not exist at commit rejects the whole commit
    /// of the target's turn, as for any send. The run keeps only the first reply that comes from its request's target.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::ReplyTo;
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Job(String);
    ///
    /// impl ActorRef for Job {
    ///     const TYPE: &'static str = "jobs";
    ///     type Message = JobMsg;
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum JobMsg {
    ///     Start { size: u32, reply: ReplyTo<u32> },
    /// }
    ///
    /// struct JobActor;
    ///
    /// impl Actor for JobActor {
    ///     type Ref = Job;
    ///     type State = NoState;
    ///
    ///     async fn handle(&self, turn: &mut Turn<Self>, message: JobMsg) -> HandlerResult {
    ///         let JobMsg::Start { size, reply } = message;
    ///         reply.send(turn, &(size * 2)).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub fn send<'t, A: Actor>(
        &self,
        turn: &'t mut Turn<A>,
        value: &T,
    ) -> impl Future<Output = Result<MessageId, TurnError>> + Send + use<'t, A, T> {
        send_encoded_reply(turn, self.encode(value), None)
    }

    /// The run and the encoded `Reply` of `value`, checked.
    pub(crate) fn encode(&self, value: &T) -> Result<(ActorAddress, cicada::message::EncodedMessage), TurnError> {
        let request = &self.request;
        let value = serde_json::to_value(value)
            .map_err(|e| TurnError::Invalid(format!("the reply to request {request} does not encode: {e}")))?;
        check_result(&value).map_err(|problem| {
            TurnError::Invalid(format!("the reply to request {request} cannot be sent: {problem}"))
        })?;
        let encoded = cicada::message::encode(&FlowMsg::Reply { request: request.clone(), value })
            .map_err(|e| TurnError::Invalid(format!("the reply to request {request} does not encode: {e}")))?;
        Ok((self.run.clone(), encoded))
    }
}

impl<T> Clone for ReplyTo<T> {
    fn clone(&self) -> Self {
        Self::new(self.run.clone(), self.request.clone())
    }
}

impl<T> fmt::Debug for ReplyTo<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReplyTo").field("run", &self.run.as_str()).field("request", &self.request.as_str()).finish()
    }
}

impl<T> PartialEq for ReplyTo<T> {
    fn eq(&self, other: &Self) -> bool {
        self.run == other.run && self.request == other.request
    }
}

impl<T> Eq for ReplyTo<T> {}

/// Where a target sends the reply to a request of a flow: the run that waits and the id of the request's message. The
/// schema of every [`ReplyTo`], whatever its reply type.
#[derive(JsonSchema)]
#[schemars(rename = "ReplyTo")]
#[allow(dead_code)]
struct ReplyToSchema {
    /// The run that waits for the reply.
    run: ActorAddress,
    /// The id of the request's message.
    request: MessageId,
}

impl<T> JsonSchema for ReplyTo<T> {
    fn schema_name() -> Cow<'static, str> {
        "ReplyTo".into()
    }

    fn schema_id() -> Cow<'static, str> {
        concat!(module_path!(), "::ReplyTo").into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        ReplyToSchema::json_schema(generator)
    }
}

/// The actor effects of a new send entry, applied by the runner in the commit that saves the entry.
struct Outbox {
    message_type: String,
    payload: Value,
    /// The initial state of a create; the entry says which kind.
    state: Option<Value>,
    /// The options of a create, its pin and labels; not saved, as the state is not.
    options: CreateOptions,
    /// The retry policy of the message, which only a pool step sets.
    retry: Option<RetryPolicy>,
}

/// What the first new entry, the first sleep not yet due, the first open wait, or the first misuse, of an execution
/// decided. It wins over what the flow returns.
enum Latch {
    /// A step's closure was invoked and has not finished, a send's or a request's arguments are being converted, a
    /// wait's saved reply is being decoded, or a cleanup's lookup decodes a saved main value: of the entry with this id;
    /// if this is left, the closure's future was dropped, or the closure, a conversion or a decoder panicked.
    InProgress(&'static str, String),
    /// A new entry to save with the next continuation, which a sleep's wake time delays and an open wait leaves out,
    /// and a send's or a request's actor effects.
    New(JournalEntry, Option<Box<Outbox>>),
    /// A saved request to send again with its actor effects: a retry runs its target, a failed run, again.
    Again(JournalEntry, Box<Outbox>),
    /// A saved sleep whose wake time has not come, or a saved open wait whose deadline has not come and whose reply has
    /// not: the next continuation is due then, and nothing is saved.
    Waiting(Timestamp),
    /// The saved open wait at this index of the journal, closed with this outcome and selection: received when the run
    /// keeps enough replies, timed out with the kept ones when its deadline has passed without them. Close it and arm
    /// now.
    Close(usize, WaitOutcome, Vec<MessageId>),
    /// The saved open signal wait at this index of the journal, as it goes on or ended: closed, arm now; open, wait for
    /// its deadline or park, as for a new one, with why it dropped a signal, if it did.
    Signal(usize, JournalEntry),
    /// A saved open wait without a deadline whose replies have not come: no continuation is armed, and nothing is saved.
    Parked,
    /// The calls of a parallel step that ran in this execution, in list order, each with its encoded result or its
    /// error, and the step's own retry policy; or the one call of a single step, when it failed.
    Calls(Vec<(String, Result<Value, HandlerError>)>, Option<RetryPolicy>),
    /// A replay or result that cannot be saved; refused for good.
    Permanent(String),
}

/// The error of an execution whose latch decides the turn: what the runner uses in place of what a dropped flow would
/// have returned, and what a lookup of [`Cleanup`], which cannot wait, returns once something was latched.
#[derive(Debug)]
struct Suspend;

impl fmt::Display for Suspend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("this turn of the flow is decided already; pass this error on with `?`")
    }
}

impl std::error::Error for Suspend {}

/// The saved error of a failed step, as [`Step::run`] returns it inside a [`HandlerError`]: the runner finds it along
/// the causes of what the flow returns, and does not try the turn again for it.
#[derive(Debug)]
struct StepError {
    /// The id of its entry in the journal.
    id: String,
    error: String,
}

impl StepError {
    /// The error of a failed step in the chain of causes of `error`.
    fn of(error: &HandlerError) -> Option<&Self> {
        error.error().chain().find_map(|cause| cause.downcast_ref())
    }
}

impl fmt::Display for StepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.error)
    }
}

impl std::error::Error for StepError {}

/// The saved error of the failed step `id`, as the flow gets it.
fn step_error(id: String, error: String, permanent: bool) -> HandlerError {
    let error = StepError { id, error };
    if permanent { HandlerError::permanent_from(error) } else { HandlerError::new(error) }
}

/// Runs `flow` until it returns, or until a helper of its [`Step`] set `decided`: then the turn is decided, and `flow`
/// is dropped where it stands, so its code never sees a suspension.
async fn drive<T>(
    decided: Arc<AtomicBool>,
    flow: impl Future<Output = Result<T, HandlerError>>,
) -> Result<T, HandlerError> {
    let mut flow = pin!(flow);
    poll_fn(|cx| match flow.as_mut().poll(cx) {
        Poll::Pending if decided.load(Ordering::Relaxed) => Poll::Ready(Err(HandlerError::new(Suspend))),
        polled => polled,
    })
    .await
}

/// What the journal holds of a parallel step.
enum Calls {
    /// The results of every call, in list order.
    Saved(Vec<Value>),
    /// The indexes of the calls to run now.
    Missing(Vec<usize>),
}

/// How one call of a parallel step ended: its step id, and its result encoded for the journal, the reason why that
/// cannot be saved, or the error of its closure.
type Called = (String, Result<Result<Value, String>, HandlerError>);

/// The id of call `index` of the parallel step `id`.
fn call_id(id: &str, index: usize) -> String {
    format!("{id}:{index}")
}

/// Runs one call of a step.
async fn call_one<T, E, K: ?Sized, C, Fut>(id: String, key: String, call: C) -> Called
where
    T: Serialize,
    E: StepFailure<K>,
    C: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    let result = call(key).await.map(|value| encode(&id, &value)).map_err(StepFailure::into_failure);
    (id, result)
}

/// An error that the closure of a step may return ([`Step::run`]): any [`std::error::Error`], a [`HandlerError`], an
/// `anyhow::Error`, a boxed error, a `String` or a `&'static str`. Give an error type of your own
/// `impl std::error::Error`; you do not implement this trait.
///
/// Only a [`HandlerError`] can be permanent: every other error is tried again under the step's retry policy.
///
/// `Kind` only tells the implementations apart; the compiler finds it.
#[diagnostic::on_unimplemented(
    message = "a step cannot fail with `{Self}`",
    label = "this step's closure returns the error `{Self}`",
    note = "implement `std::error::Error` for the type, or turn it into a text: `.map_err(|e| e.to_string())`",
    note = "for an error that must not be tried again, return `HandlerError::permanent(..)`"
)]
pub trait StepFailure<Kind: ?Sized> {
    /// The error as the failure of the step, with its causes.
    fn into_failure(self) -> HandlerError;
}

// One impl per kind: a blanket impl next to `String` or `anyhow::Error` needs another `Kind` to be allowed. The impls
// are explicit, as the compiler lists them when a closure names no error type.
impl StepFailure<Self> for HandlerError {
    fn into_failure(self) -> HandlerError {
        self
    }
}

impl<E: std::error::Error + Send + Sync + 'static> StepFailure<dyn std::error::Error> for E {
    fn into_failure(self) -> HandlerError {
        HandlerError::new(self)
    }
}

impl StepFailure<Self> for anyhow::Error {
    fn into_failure(self) -> HandlerError {
        HandlerError::new(self)
    }
}

impl StepFailure<Self> for Box<dyn std::error::Error + Send + Sync> {
    fn into_failure(self) -> HandlerError {
        HandlerError::new(anyhow::Error::from_boxed(self))
    }
}

impl StepFailure<Self> for String {
    fn into_failure(self) -> HandlerError {
        HandlerError::msg(self)
    }
}

impl StepFailure<Self> for &'static str {
    fn into_failure(self) -> HandlerError {
        HandlerError::msg(self)
    }
}

/// Options of a step: [`Step::run_with`], [`Step::all_with`] and [`Step::both_with`] take them.
///
/// ```
/// use std::time::Duration;
///
/// use cicada::prelude::*;
/// use cicada_actors::StepOptions;
///
/// let options = StepOptions::new().retry(RetryPolicy::fixed(3, Duration::from_secs(5)));
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepOptions {
    /// The step's own retry policy; `None`: that of the flow, [`Flow::retry`].
    pub retry: Option<RetryPolicy>,
}

impl StepOptions {
    /// Default options: the flow's retry policy.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the step's own retry policy.
    pub fn retry(mut self, policy: RetryPolicy) -> Self {
        self.retry = Some(policy);
        self
    }
}

/// The steps of one execution of a flow: it replays saved results, elapsed sleeps, saved sends and requests, closed
/// waits and taken signals in journal order and executes at most one new step, sleep, send, request, wait or signal. A
/// flow sees it only through [`Flow::run`], or through the [`Cleanup`] of [`Flow::on_cancel`], which replays the
/// cleanup journal; it gives no access to the turn: a send's effects are buffered by the runner.
pub struct Step {
    journal: Vec<JournalEntry>,
    cursor: usize,
    /// The ids the code called so far, with the kind of the last call.
    seen: HashMap<String, &'static str>,
    /// The signals the run keeps, oldest first; a wait takes them out, and the turn saves what is left.
    signals: Vec<FlowSignal>,
    /// The replies the run keeps, by request, in the order they were accepted.
    replies: Vec<(MessageId, Value)>,
    /// The saved requests that this execution sends again: those whose reply has the mark [`FlowReply::retry`].
    again: HashSet<MessageId>,
    /// The run's address: where replies go, and what a send may not target.
    address: ActorAddress,
    /// What a step key starts with: the run's address, or `<run address>/cancel` for the cleanup.
    prefix: String,
    /// The fixed main journal, for the cleanup only.
    main: Option<Vec<JournalEntry>>,
    /// Store time at the claim: what a sleep counts from and is compared with.
    now: Timestamp,
    /// Whether this execution's new step may have run before: see [`Step::may_have_run`].
    may_have_run: bool,
    latch: Option<Latch>,
    /// Set by a helper that has nothing more to give the flow: the latch decides the turn. See [`drive`].
    decided: Arc<AtomicBool>,
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Step")
            .field("run", &self.address.as_str())
            .field("cursor", &self.cursor)
            .finish_non_exhaustive()
    }
}

impl Step {
    /// The main code's steps over `journal`.
    fn new(journal: Vec<JournalEntry>, address: &ActorAddress, now: Timestamp) -> Self {
        Self {
            journal,
            cursor: 0,
            seen: HashMap::new(),
            signals: Vec::new(),
            replies: Vec::new(),
            again: HashSet::new(),
            address: address.clone(),
            prefix: address.as_str().to_owned(),
            main: None,
            now,
            may_have_run: false,
            latch: None,
            decided: Arc::default(),
        }
    }

    /// The cleanup's steps over `cleanup`, with the fixed `main` journal for its lookups and waits.
    fn cleanup(cleanup: Vec<JournalEntry>, main: Vec<JournalEntry>, address: &ActorAddress, now: Timestamp) -> Self {
        Self { prefix: format!("{address}/cancel"), main: Some(main), ..Self::new(cleanup, address, now) }
    }

    /// Whether this point of the flow was reached before: true while the journal holds saved entries ahead of it, or
    /// once a refused lookup of a [`Cleanup`] decided this turn, so that nothing after it is committed. Over a
    /// [`Cleanup`] it reads the cleanup journal.
    ///
    /// Code guarded by `!step.replaying()` runs once per point of a run, in the turn that first reaches it: a log line
    /// such as "run started" that should not repeat on every replay. Two rules:
    ///
    /// - **At least once.** A turn that fails before its commit, such as a step closure's retryable error, runs the
    ///   code again in its retry. Never put an effect that must not repeat here: use [`Step::run`].
    /// - **Never control flow.** Calling a helper only under `!replaying()`, or branching on it, makes the next replay
    ///   miss the journal, and the run fails for good.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step};
    ///
    /// struct Build;
    ///
    /// # async fn fetch(_repo: String) -> Result<String, std::io::Error> { Ok("abc123".to_owned()) }
    /// impl Flow for Build {
    ///     const TYPE: &'static str = "build";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, repo: String) -> HandlerResult {
    ///         if !step.replaying() {
    ///             tracing::info!(%repo, "run started");
    ///         }
    ///         let commit: String = step.run("fetch", |_key| fetch(repo)).await?;
    ///         if !step.replaying() {
    ///             tracing::info!(%commit, "repo fetched");
    ///         }
    ///         step.run("note", |_key| async { Ok::<_, HandlerError>(()) }).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub fn replaying(&self) -> bool {
        self.latch.is_some() || self.cursor < self.journal.len()
    }

    /// Whether the delivery running this execution may have run its new step before, without a commit (ADR 0092): true
    /// when the armed `Continue` was claimed before (a retried error, a lost claim, a lease given back) or the run's
    /// state holds [`FlowState::rerun`] (a re-arm replaced an armed `Continue` that may have run, such as a public
    /// `Continue`, an operator retry or a redrive after a turn that failed for good, or a turn committed the attempt of
    /// a step with a policy of its own, or saved a part of a parallel step and left calls that failed, or somebody
    /// retried the failed run). It is the same for the whole execution and speaks of its one new step, and so of every
    /// call of a parallel step, as replayed steps do not call their closures; over a [`Cleanup`] it speaks of the
    /// cleanup's new step.
    ///
    /// Within one life of a run it is never false when an earlier execution reached the same new step and did not
    /// commit; it may be true when nothing ran. A step that finds or creates something in another system uses it to
    /// look harder before it creates: when it is true and nothing is found, the earlier create may still be on its way.
    /// It cannot see a new life of the run (deleted and created again, as a supervisor restart does: an empty journal
    /// and the same keys), nor a run created with saved progress unless that state sets `rerun`.
    ///
    /// Read it before [`Step::run`] and move it into the closure, which cannot reach the `Step`. **Never branch flow
    /// code on it**: as with [`Step::replaying`], a helper called on one side only makes the next replay miss the
    /// journal, and the run fails for good.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step};
    ///
    /// struct Review;
    ///
    /// /// A note on a merge request, found by the marker it carries.
    /// async fn find_note(_marker: &str) -> Result<Option<String>, HandlerError> { Ok(None) }
    /// async fn create_note(_marker: &str) -> Result<String, HandlerError> { Ok("note-1".to_owned()) }
    ///
    /// impl Flow for Review {
    ///     const TYPE: &'static str = "review";
    ///     type Input = ();
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, _input: ()) -> HandlerResult {
    ///         let unsure = step.may_have_run();
    ///         let _note: String = step.run("note", |key| async move {
    ///             if let Some(note) = find_note(&key).await? {
    ///                 return Ok(note);
    ///             }
    ///             if unsure {
    ///                 // An earlier create may not be listed yet: wait out its request timeout and the list's delay.
    ///                 tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    ///                 if let Some(note) = find_note(&key).await? {
    ///                     return Ok(note);
    ///                 }
    ///             }
    ///             create_note(&key).await
    ///         }).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub fn may_have_run(&self) -> bool {
        self.may_have_run
    }

    /// The run's address, `<flow type>/<key>`, in main code and, through [`Cleanup`]'s `Deref`, in its cleanup: the
    /// start of every idempotency key of the run, so a flow need not parse it out of a key.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step};
    ///
    /// struct Report;
    ///
    /// impl Flow for Report {
    ///     const TYPE: &'static str = "report";
    ///     type Input = ();
    ///     type Output = String;
    ///
    ///     async fn run(&self, step: &mut Step, _input: ()) -> Result<String, HandlerError> {
    ///         // "report/r1" for the run `FlowRun::<Report>::named("r1")`.
    ///         Ok(step.address().to_string())
    ///     }
    /// }
    /// ```
    pub fn address(&self) -> &ActorAddress {
        &self.address
    }

    /// The route a target answers `request` through, as [`Step::request`] gave it to the message it built: for a later
    /// message about the same request, such as the `Withdraw` of a pool
    /// ([`PermitsMsg::acquire_with`](crate::PermitsMsg::acquire_with) shows one).
    pub fn reply_to<T>(&self, request: &Request<T>) -> ReplyTo<T> {
        ReplyTo::new(self.address.clone(), request.id.clone())
    }

    /// Ends this execution: the latch decides the turn, and the runner drops the flow here. Never returns.
    async fn suspend<T>(&self) -> T {
        self.decided.store(true, Ordering::Relaxed);
        pending().await
    }

    /// Latches `latch` and ends this execution.
    async fn decided<T>(&mut self, latch: Latch) -> T {
        self.latch = Some(latch);
        self.suspend().await
    }

    /// The value of a lookup that cannot wait; an error of it was latched, and ends this execution.
    async fn looked_up<T>(&self, found: Result<T, HandlerError>) -> T {
        match found {
            Ok(value) => value,
            Err(_) => self.suspend().await,
        }
    }

    /// The step `id`. When the journal holds its result, returns it decoded as a `T` without calling `call`.
    /// Otherwise calls `call` with the idempotency key `<run address>/<id>`, or `<run address>/cancel/<id>` in the
    /// cleanup, and saves its result and the next continuation in this turn's commit; that turn runs nothing after the
    /// step, and the next one returns the saved result here.
    ///
    /// **The closure returns the error of its call as it is**, whatever its type ([`StepFailure`]). A step that is one
    /// call needs no error type:
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada_actors::Step;
    /// # struct Payments;
    /// # impl Payments {
    /// #     async fn charge(&self, _order: u32, key: String) -> Result<String, std::io::Error> { Ok(key) }
    /// # }
    /// # async fn pay(step: &mut Step, payments: &Payments, order: u32) -> HandlerResult {
    /// let receipt: String = step.run("charge", |key| payments.charge(order, key)).await?;
    /// # let _ = receipt;
    /// # Ok(()) }
    /// ```
    ///
    /// A body with several `?` names the error type where it ends, `Ok::<_, HandlerError>(value)`:
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada_actors::Step;
    /// # async fn read(_path: &str) -> Result<Vec<u8>, std::io::Error> { Ok(b"3".to_vec()) }
    /// # async fn count(step: &mut Step, path: &str) -> HandlerResult {
    /// let rows: u32 = step.run("count", |_key| async move {
    ///     let text = String::from_utf8(read(path).await?)?;
    ///     Ok::<_, HandlerError>(text.trim().parse()?)
    /// }).await?;
    /// # let _ = rows;
    /// # Ok(()) }
    /// ```
    ///
    /// Without that name the compiler stops at an `Ok` with E0283, "type annotations needed", as a `?` can convert to
    /// many error types: write `Ok::<_, HandlerError>(value)` where the body ends. A body that also returns a
    /// `HandlerError::permanent(..)` has named it already.
    ///
    /// **An `Err` is the step's final error** (ADR 0113). A closure's error fails the turn, and the closure is tried
    /// again, while the flow's retry policy allows another attempt; every step has the attempts of [`Flow::retry`] for
    /// itself, or of a policy of its own ([`Step::run_with`]). Only a [`HandlerError`] can be permanent. A permanent
    /// error, or the one of the last attempt, is saved in place of a result and returned here, now and on every replay:
    /// [`HandlerError::is_permanent`] says which it was, and its text is that of the closure's error, cut at 1000
    /// characters. Only the text is saved, not the error's type: a business outcome to branch on is better a successful
    /// `T`, such as a `Result<T, String>`. Handle the error and go on, or pass it on with `?`, which ends the main code
    /// (see [`Flow::run`]); [`HandlerError::context`] puts a text in front of it. A failed step may still have acted: a
    /// charge that timed out may have gone through.
    ///
    /// A result that does not encode, holds a NUL or is more than 61 levels deep, a step id that is invalid or
    /// repeated, a step that does not match the saved entry at its place, a saved result that does not decode as a `T`,
    /// and a new step after 1000 entries fail the turn for good, and the flow never sees them. A future of this call
    /// dropped while its closure runs (a timeout around it, a `select!`), or a panic caught around it, fails the turn
    /// for good too: put a timeout inside the closure.
    ///
    /// The closure runs at least once per point of a run: again after a turn that did not commit. An effect that
    /// finds or creates something in another system reads [`Step::may_have_run`] before this call and moves it into
    /// the closure, to look harder before it creates when an earlier attempt's create may not show yet.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step};
    ///
    /// struct Pay;
    ///
    /// impl Flow for Pay {
    ///     const TYPE: &'static str = "pay";
    ///     type Input = u64;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, cents: u64) -> HandlerResult {
    ///         // An outage is retried by the flow's policy; a declined card is permanent, and comes at once.
    ///         let charged: Result<String, HandlerError> = step.run("charge", |key| async move {
    ///             if cents == 0 { Err(HandlerError::permanent("card declined")) } else { Ok(key) }
    ///         }).await;
    ///         match charged {
    ///             Ok(_receipt) => Ok(()),
    ///             Err(e) if e.is_permanent() => step.run("notify-declined", |_key| async move {
    ///                 tracing::info!(why = %e, "no charge"); // "card declined"
    ///                 Ok::<_, HandlerError>(())
    ///             }).await,
    ///             Err(e) => Err(e), // still down after the last attempt: the run fails
    ///         }
    ///     }
    /// }
    /// ```
    pub async fn run<T, E, K: ?Sized, C, Fut>(&mut self, id: &str, call: C) -> Result<T, HandlerError>
    where
        T: Serialize + DeserializeOwned + Send,
        E: StepFailure<K>,
        C: FnOnce(String) -> Fut + Send,
        Fut: Future<Output = Result<T, E>> + Send,
    {
        self.run_with(id, StepOptions::new(), call).await
    }

    /// [`Step::run`] with options: a retry policy for this step alone, in place of [`Flow::retry`].
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step, StepOptions};
    ///
    /// struct Notify;
    ///
    /// # async fn post(url: String, _key: String) -> Result<(), std::io::Error> { let _ = url; Ok(()) }
    /// impl Flow for Notify {
    ///     const TYPE: &'static str = "notify";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, url: String) -> HandlerResult {
    ///         let three_times = StepOptions::new().retry(RetryPolicy::fixed(3, Duration::from_secs(5)));
    ///         step.run_with("webhook", three_times, |key| post(url, key)).await
    ///     }
    /// }
    /// ```
    ///
    /// The policy covers the errors that the closure returns. The code gives it at every attempt, and the run does not
    /// save it, so a changed policy holds for running runs too. An error with an attempt left does not fail the turn:
    /// the turn counts the attempt in [`FlowState::tries`], logs a warning and arms the next `Continue` after the
    /// policy's pause. A panic, a turn past its maximum duration and a node that stopped fail or lose the turn, and the
    /// flow's policy or the next claim runs it again, also under [`RetryPolicy::none`]: only the idempotency key keeps
    /// a call from acting twice. A panic and a turn past its maximum count as attempts of the step. A closure that
    /// blocks its thread past the maximum and then returns is not tried again: the turn fails for good, and the run
    /// stays `running` with nothing armed. Run blocking code in `tokio::task::spawn_blocking`.
    pub async fn run_with<T, E, K: ?Sized, C, Fut>(
        &mut self,
        id: &str,
        options: StepOptions,
        call: C,
    ) -> Result<T, HandlerError>
    where
        T: Serialize + DeserializeOwned + Send,
        E: StepFailure<K>,
        C: FnOnce(String) -> Fut + Send,
        Fut: Future<Output = Result<T, E>> + Send,
    {
        if self.latch.is_some() {
            return self.suspend().await;
        }
        match self.replay(id, "step") {
            Err(reason) => return self.decided(Latch::Permanent(reason)).await,
            Ok(Some(JournalEntry::Step { result, .. })) => return Ok(self.saved_result(id, &result).await),
            Ok(Some(JournalEntry::StepFailed { id, error, permanent, .. })) => {
                return Err(step_error(id, error, permanent));
            }
            Ok(Some(_)) => unreachable!("replay matches the kind"),
            Ok(None) => {}
        }
        if let Err(reason) = self.room(id, "step") {
            return self.decided(Latch::Permanent(reason)).await;
        }
        self.latch = Some(Latch::InProgress("step", id.to_owned()));
        match call_one(id.to_owned(), self.key(id), call).await {
            (id, Ok(Ok(result))) => self.decided(Latch::New(JournalEntry::Step { id, result, at: None }, None)).await,
            called => self.end_calls(vec![called], options).await,
        }
    }

    /// Several calls side by side, in one turn: the parallel step `id`. Call `i` of the list is a step of its own, with
    /// the id `<id>:<i>`, the idempotency key `<run address>/<id>:<i>` and an entry in the journal; the values come back
    /// in the order of the list. An empty list returns at once and saves nothing. [`Step::both`] takes two calls of
    /// different types.
    ///
    /// The turn waits until every call has ended, and then saves them in its one commit. **A node that stops while a
    /// call still runs saves none of them:** the next turn calls all of them again, with the same keys. So a call that
    /// must not act twice needs its key, and a call too costly to repeat belongs in a flow of its own: start each with
    /// [`Step::request_flow`] and join them with [`Step::wait_all`], which saves each as it ends.
    ///
    /// **An `Err` is the final error of a call**, as [`Step::run`] returns it: of the first call in the list that failed
    /// for good. Every call has the attempts of [`Flow::retry`] for itself, and a call that returns an error never stops
    /// one that runs:
    ///
    /// - a call that fails for good, with a permanent error or on its last attempt, is saved as failed with the calls
    ///   that succeeded, and the step is over: no other call is tried again;
    /// - when some calls end and others fail with an attempt left, the ended ones are saved and only the others are
    ///   called again, after the policy's pause;
    /// - when all fail with an attempt left, the turn fails and is tried again.
    ///
    /// A panic in a call is no such error: it fails the turn at once, drops the calls that still run and saves none.
    ///
    /// To get the outcome of every call, let the closure return `Ok` of a `Result<T, String>`.
    ///
    /// The turn's maximum duration, 15 minutes by default, covers all the calls together, and a turn that exceeds it
    /// saves none: give each call a timeout inside its closure, which makes a slow call a failed one. The calls share
    /// one task, so a closure that blocks its thread blocks the others too.
    ///
    /// The list must be the same, in the same order, on every replay: build it from a `Vec` or a `BTreeMap`, never from
    /// a `HashMap`. More than 100 calls, an id longer than 97 characters and more entries than the journal has room for
    /// (1000) fail the turn for good before any call runs; the other refusals are those of [`Step::run`]. For more
    /// calls, or fewer at a time, split the list and give each part its own id.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step};
    ///
    /// struct Crawl;
    ///
    /// # async fn fetch(url: String, _key: String) -> Result<usize, HandlerError> { Ok(url.len()) }
    /// impl Flow for Crawl {
    ///     const TYPE: &'static str = "crawl";
    ///     type Input = Vec<String>;
    ///     type Output = usize;
    ///
    ///     async fn run(&self, step: &mut Step, urls: Vec<String>) -> Result<usize, HandlerError> {
    ///         let calls = urls.iter().map(|url| move |key: String| fetch(url.clone(), key));
    ///         let sizes: Vec<usize> = step.all("fetch", calls).await?;
    ///         Ok(sizes.iter().sum())
    ///     }
    /// }
    /// ```
    pub async fn all<T, E, K: ?Sized, I, C, Fut>(&mut self, id: &str, calls: I) -> Result<Vec<T>, HandlerError>
    where
        T: Serialize + DeserializeOwned + Send,
        E: StepFailure<K>,
        I: IntoIterator<Item = C> + Send,
        C: FnOnce(String) -> Fut + Send,
        Fut: Future<Output = Result<T, E>> + Send,
    {
        self.all_with(id, StepOptions::new(), calls).await
    }

    /// [`Step::all`] with options: every call has the attempts of [`StepOptions::retry`] for itself, by the rules of
    /// [`Step::run_with`].
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use cicada::prelude::*;
    /// use cicada_actors::{Step, StepOptions};
    ///
    /// # async fn fetch(url: String, _key: String) -> Result<usize, std::io::Error> { Ok(url.len()) }
    /// async fn sizes(step: &mut Step, urls: &[String]) -> Result<Vec<usize>, HandlerError> {
    ///     let twice = StepOptions::new().retry(RetryPolicy::fixed(2, Duration::from_secs(1)));
    ///     let calls = urls.iter().map(|url| move |key| fetch(url.clone(), key));
    ///     step.all_with("fetch", twice, calls).await
    /// }
    /// ```
    pub async fn all_with<T, E, K: ?Sized, I, C, Fut>(
        &mut self,
        id: &str,
        options: StepOptions,
        calls: I,
    ) -> Result<Vec<T>, HandlerError>
    where
        T: Serialize + DeserializeOwned + Send,
        E: StepFailure<K>,
        I: IntoIterator<Item = C> + Send,
        C: FnOnce(String) -> Fut + Send,
        Fut: Future<Output = Result<T, E>> + Send,
    {
        let calls: Vec<C> = calls.into_iter().collect();
        match self.begin_calls(id, calls.len()).await? {
            Calls::Saved(results) => {
                let mut values = Vec::with_capacity(results.len());
                for (index, result) in results.iter().enumerate() {
                    values.push(self.saved_result(&call_id(id, index), result).await);
                }
                Ok(values)
            }
            Calls::Missing(missing) => {
                let running: Vec<_> = calls
                    .into_iter()
                    .enumerate()
                    .filter(|(index, _)| missing.contains(index))
                    .map(|(index, call)| call_one(call_id(id, index), self.key(&call_id(id, index)), call))
                    .collect();
                let called = join_all(running).await;
                self.end_calls(called, options).await
            }
        }
    }

    /// Two calls of different types side by side, in one turn: [`Step::all`] for a list of two, with its rules. They are
    /// the steps `<id>:0` and `<id>:1`.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step};
    ///
    /// struct Welcome;
    ///
    /// # async fn load_name(id: u32, _key: &str) -> Result<String, HandlerError> { Ok(format!("user {id}")) }
    /// # async fn count_orders(_id: u32, _key: &str) -> Result<usize, HandlerError> { Ok(2) }
    /// impl Flow for Welcome {
    ///     const TYPE: &'static str = "welcome";
    ///     type Input = u32;
    ///     type Output = String;
    ///
    ///     async fn run(&self, step: &mut Step, id: u32) -> Result<String, HandlerError> {
    ///         let (name, orders) = step
    ///             .both("load", |key| async move { load_name(id, &key).await }, |key| async move {
    ///                 count_orders(id, &key).await
    ///             })
    ///             .await?;
    ///         Ok(format!("{name} has {orders} orders"))
    ///     }
    /// }
    /// ```
    pub async fn both<A, B, ErrA, ErrB, KindA: ?Sized, KindB: ?Sized, CallA, CallB, FutA, FutB>(
        &mut self,
        id: &str,
        first: CallA,
        second: CallB,
    ) -> Result<(A, B), HandlerError>
    where
        A: Serialize + DeserializeOwned + Send,
        B: Serialize + DeserializeOwned + Send,
        ErrA: StepFailure<KindA>,
        ErrB: StepFailure<KindB>,
        CallA: FnOnce(String) -> FutA + Send,
        CallB: FnOnce(String) -> FutB + Send,
        FutA: Future<Output = Result<A, ErrA>> + Send,
        FutB: Future<Output = Result<B, ErrB>> + Send,
    {
        self.both_with(id, StepOptions::new(), first, second).await
    }

    /// [`Step::both`] with options: each of the two calls has the attempts of [`StepOptions::retry`] for itself, by the
    /// rules of [`Step::run_with`].
    pub async fn both_with<A, B, ErrA, ErrB, KindA: ?Sized, KindB: ?Sized, CallA, CallB, FutA, FutB>(
        &mut self,
        id: &str,
        options: StepOptions,
        first: CallA,
        second: CallB,
    ) -> Result<(A, B), HandlerError>
    where
        A: Serialize + DeserializeOwned + Send,
        B: Serialize + DeserializeOwned + Send,
        ErrA: StepFailure<KindA>,
        ErrB: StepFailure<KindB>,
        CallA: FnOnce(String) -> FutA + Send,
        CallB: FnOnce(String) -> FutB + Send,
        FutA: Future<Output = Result<A, ErrA>> + Send,
        FutB: Future<Output = Result<B, ErrB>> + Send,
    {
        let (id_a, id_b) = (call_id(id, 0), call_id(id, 1));
        match self.begin_calls(id, 2).await? {
            Calls::Saved(results) => {
                Ok((self.saved_result(&id_a, &results[0]).await, self.saved_result(&id_b, &results[1]).await))
            }
            Calls::Missing(missing) => {
                let (key_a, key_b) = (self.key(&id_a), self.key(&id_b));
                let a = missing.contains(&0).then(|| call_one(id_a, key_a, first));
                let b = missing.contains(&1).then(|| call_one(id_b, key_b, second));
                let (a, b) = join(OptionFuture::from(a), OptionFuture::from(b)).await;
                self.end_calls(a.into_iter().chain(b).collect(), options).await
            }
        }
    }

    /// Matches the parallel step `id` of `count` calls against the journal: every result, the error of the first
    /// call in the list that failed for good, or the calls to run now, which are latched as in progress.
    async fn begin_calls(&mut self, id: &str, count: usize) -> Result<Calls, HandlerError> {
        self.check_helper_id("a parallel step", id, MAX_CALLS_ID_LENGTH).await?;
        match self.match_calls(id, count) {
            Err(reason) => self.decided(Latch::Permanent(reason)).await,
            Ok(found) => {
                if let Ok(Calls::Missing(_)) = &found {
                    self.latch = Some(Latch::InProgress("step", id.to_owned()));
                }
                found
            }
        }
    }

    /// [`Step::begin_calls`] without its latches; the outer error is a refusal. The entries of the calls are together,
    /// in the order in which turns saved them; a failed one ends the step, with some calls left without an entry.
    fn match_calls(&mut self, id: &str, count: usize) -> Result<Result<Calls, HandlerError>, String> {
        if count > MAX_CALLS {
            return Err(format!("step `{id}` has {count} calls, at most {MAX_CALLS} run at once"));
        }
        let ids: Vec<String> = (0..count).map(|index| call_id(id, index)).collect();
        if let Some(twice) = ids.iter().find(|id| self.seen.insert((*id).clone(), "step").is_some()) {
            return Err(format!("the flow calls the id `{twice}` twice"));
        }
        let mut saved: Vec<Option<JournalEntry>> = vec![None; count];
        while let Some(entry) = self.journal.get(self.cursor).filter(|entry| entry.kind() == "step") {
            let Some(index) = ids.iter().position(|id| id == entry.id()) else { break };
            saved[index] = Some(entry.clone());
            self.cursor += 1;
        }
        let failed = saved.iter().flatten().find_map(|entry| match entry {
            JournalEntry::StepFailed { id, error, permanent, .. } => {
                Some(step_error(id.clone(), error.clone(), *permanent))
            }
            _ => None,
        });
        if let Some(error) = failed {
            return Ok(Err(error));
        }
        let missing: Vec<usize> = (0..count).filter(|index| saved[*index].is_none()).collect();
        let Some(first) = missing.first() else {
            let results = saved.into_iter().flatten().filter_map(|entry| match entry {
                JournalEntry::Step { result, .. } => Some(result),
                _ => None,
            });
            return Ok(Ok(Calls::Saved(results.collect())));
        };
        if let Some(other) = self.journal.get(self.cursor) {
            return Err(self.mismatch(&ids[*first], "step", other));
        }
        if self.journal.len() + missing.len() > MAX_ENTRIES {
            return Err(format!(
                "step `{id}` would add {} entries to a journal of {} that holds at most {MAX_ENTRIES}",
                missing.len(),
                self.journal.len()
            ));
        }
        Ok(Ok(Calls::Missing(missing)))
    }

    /// Latches how the calls of a step ended, and ends this execution.
    async fn end_calls<T>(&mut self, called: Vec<Called>, options: StepOptions) -> T {
        let ended: Result<Vec<_>, String> = called
            .into_iter()
            .map(|(id, result)| match result {
                Ok(encoded) => encoded.map(|value| (id, Ok(value))),
                Err(e) => Ok((id, Err(e))),
            })
            .collect();
        self.decided(ended.map_or_else(Latch::Permanent, |called| Latch::Calls(called, options.retry))).await
    }

    /// The idempotency key of the step `id`.
    fn key(&self, id: &str) -> String {
        format!("{}/{id}", self.prefix)
    }

    /// The saved result of the step `id` as a `T`; one that does not decode fails the turn for good.
    async fn saved_result<T: DeserializeOwned>(&mut self, id: &str, result: &Value) -> T {
        match T::deserialize(result) {
            Ok(value) => value,
            Err(e) => {
                let reason = format!("the saved result of step `{id}` does not decode as the type asked for: {e}");
                self.decided(Latch::Permanent(reason)).await
            }
        }
    }

    /// The durable sleep `id`: the flow continues once store time reaches a wake time saved in the journal, and no
    /// handler stays open meanwhile.
    ///
    /// The first time, it saves the wake time, the claim's store time plus `duration` rounded up to microseconds, and
    /// suspends the flow: the commit arms the next `Continue` due then. A zero duration saves and suspends as well, so
    /// every new sleep is a commit. On replay it returns `Ok(())` once store time has reached the saved wake time;
    /// before that it suspends again and arms a `Continue` due at the same time, saving nothing, so an early `Continue`,
    /// retry, redrive or deliver-now cannot shorten the sleep. Replay ignores `duration`: the saved time decides, also
    /// when the code changed it. The wake time is a lower bound: a paused run, an outage or a cancelled continuation
    /// makes it later, and a late wake does not sleep again; a run whose continuation was cancelled, purged or failed
    /// waits for a public `Continue`.
    ///
    /// Sleep ids share the namespace and the limit of 1000 entries of the step ids. A new sleep longer than
    /// [`MAX_DELAY`], or that would end after [`MAX_INSTANT`], an invalid or repeated id, a saved entry at its place that
    /// is not this sleep, and a new sleep after 1000 entries fail the turn for good. These
    /// never reach the flow's code.
    ///
    /// ```
    /// use std::time::Duration;
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step};
    ///
    /// struct Reminder;
    ///
    /// impl Flow for Reminder {
    ///     const TYPE: &'static str = "reminder";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, user: String) -> HandlerResult {
    ///         step.run("signed-up", |_key| async { Ok::<_, HandlerError>(()) }).await?;
    ///         step.sleep("cool-off", Duration::from_secs(24 * 3600)).await?;
    ///         step.run("remind", |key| async move { Ok::<_, HandlerError>(format!("{user}: {key}")) }).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub async fn sleep(&mut self, id: &str, duration: Duration) -> HandlerResult {
        if self.latch.is_some() {
            return self.suspend().await;
        }
        let latch = match self.replay(id, "sleep") {
            Err(reason) => Latch::Permanent(reason),
            Ok(Some(JournalEntry::Sleep { until, .. })) if self.now >= until => return Ok(()),
            Ok(Some(JournalEntry::Sleep { until, .. })) => Latch::Waiting(until),
            Ok(Some(_)) => unreachable!("replay matches the kind"),
            Ok(None) => match self.room(id, "sleep").and_then(|()| wake_time("sleep", id, self.now, duration)) {
                Ok(until) => Latch::New(JournalEntry::Sleep { id: id.to_owned(), until, at: None }, None),
                Err(reason) => Latch::Permanent(reason),
            },
        };
        self.decided(latch).await
    }

    /// The send `id`: `message` for `to`, with an optional create of the target first. When the journal holds this
    /// send, returns `Ok(())` and does nothing else. Otherwise it prepares the send, and the runner commits the create,
    /// the message, the send entry and the next continuation together; what follows runs in the next turn.
    ///
    /// `to` is a `&ref` of an actor that exists, or a [`Target::create`] or [`Target::child`]. The message is due now,
    /// carries the correlation id of the executing `Continue` and has no retry policy of its own: a failure of the
    /// target's handler follows the policy of the target's type ([`Actor::retry`]), one attempt unless it says
    /// otherwise, whatever the flow's policy, and saved progress stays. A send enqueues its message once per committed
    /// entry; the target executes it under the ordinary at-least-once rules, and the flow learns nothing of its
    /// outcome.
    ///
    /// Replay compares the id and the kind only. It never converts `to` or `message`, computes an address or serializes
    /// the message or the state: the saved entry says where the message went, also when the code now names another
    /// target. The code that builds the arguments still runs on every replay, so it must be deterministic and free of
    /// effects, and dropping them runs their ordinary `Drop`.
    ///
    /// A target that is the run itself, or has no address, a message or a state that does not encode, an invalid or
    /// repeated id, a saved entry at its place that is not this send (a request included), and a new send after 1000
    /// entries fail the turn for good. When the send commits, the core checks the rest: a type that is not registered
    /// or does not accept the message, or an initial state that is `null`, holds a NUL or is too deep, fails the turn
    /// for good, also when the target exists already; a failed read of the type registry is an ordinary failure of
    /// cause `node`, retried by the flow's policy; a target that does not exist, unless its type is
    /// [created by a message](cicada::Actor::create_on_send), or a child create of an actor owned elsewhere, rejects
    /// the commit, and the run waits for a public `Continue`. A panic while the arguments are
    /// converted or encoded, if caught, fails the turn for good.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step, Target};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Job(String);
    ///
    /// impl ActorRef for Job {
    ///     const TYPE: &'static str = "jobs";
    ///     type Message = JobMsg;
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum JobMsg {
    ///     Start { size: u32 },
    ///     Stop,
    /// }
    ///
    /// #[derive(Serialize)]
    /// struct JobState {
    ///     size: u32,
    /// }
    ///
    /// struct Build;
    ///
    /// impl Flow for Build {
    ///     const TYPE: &'static str = "build";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, name: String) -> HandlerResult {
    ///         let job = Job(name);
    ///         // Creates the job as a child of the run and starts it, in the commit that saves the entry.
    ///         step.send("start", Target::child(&job, &JobState { size: 3 }), JobMsg::Start { size: 3 }).await?;
    ///         step.run("wait-for-it", |_key| async { Ok::<_, HandlerError>(()) }).await?;
    ///         step.send("stop", &job, JobMsg::Stop).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub async fn send<'a, R, S>(
        &mut self,
        id: &str,
        to: impl Into<Target<'a, R, S>> + Send,
        message: impl Into<R::Message> + Send,
    ) -> HandlerResult
    where
        R: ActorRef + Sync + 'a,
        S: Serialize + Sync + ?Sized + 'a,
    {
        if self.latch.is_some() {
            return self.suspend().await;
        }
        match self.replay(id, "send") {
            Err(reason) => return self.decided(Latch::Permanent(reason)).await,
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {}
        }
        if let Err(reason) = self.room(id, "send") {
            return self.decided(Latch::Permanent(reason)).await;
        }
        self.latch = Some(Latch::InProgress("send", id.to_owned()));
        let latch = match self.prepare(id, "send", to, MessageId::random(), |_| message.into()) {
            Ok((entry, outbox)) => Latch::New(entry, Some(Box::new(outbox))),
            Err(reason) => Latch::Permanent(reason),
        };
        self.decided(latch).await
    }

    /// The request `id`: a send whose message `build` makes from a [`ReplyTo`] route, so that its target can reply with
    /// a `T`, which [`Step::wait`] returns. When the journal holds this request, returns its [`Request`] and does
    /// nothing else. Otherwise it prepares the send like [`Step::send`], with a fresh message id that the route names,
    /// and the runner commits the create, the message, the request entry and the next continuation together; what
    /// follows runs in the next turn.
    ///
    /// The route is `{run, request}`: the run's address and the id of the request's message. The run keeps the first
    /// reply that comes from the request's target, also before the flow waits for it, and ignores every other `Reply`.
    /// Replay compares the id and the kind only: a request is not a send. It never converts `to`, calls `build` or
    /// serializes the message or the state. Everything else is as for [`Step::send`]: the message has no retry policy
    /// of its own, carries the executing `Continue`'s correlation id, and its target, message and state are checked the
    /// same way; a caught panic in `build` fails the turn for good like one in a conversion.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, ReplyTo, Step, Target};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Job(String);
    ///
    /// impl ActorRef for Job {
    ///     const TYPE: &'static str = "jobs";
    ///     type Message = JobMsg;
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum JobMsg {
    ///     Start { size: u32, reply: ReplyTo<JobResult> },
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// struct JobResult {
    ///     artifact: String,
    /// }
    ///
    /// struct Build;
    ///
    /// impl Flow for Build {
    ///     const TYPE: &'static str = "build";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, name: String) -> HandlerResult {
    ///         let job = Job(name);
    ///         let start = Target::child(&job, &NoState {});
    ///         let request = step.request("start", start, |reply| JobMsg::Start { size: 3, reply }).await?;
    ///         let done = step.wait("done", &request).await?;
    ///         step.run("publish", |_key| async move { Ok::<_, HandlerError>(done.artifact) }).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub async fn request<'a, R, S, T, B>(
        &mut self,
        id: &str,
        to: impl Into<Target<'a, R, S>> + Send,
        build: B,
    ) -> Result<Request<T>, HandlerError>
    where
        R: ActorRef + Sync + 'a,
        S: Serialize + Sync + ?Sized + 'a,
        B: FnOnce(ReplyTo<T>) -> R::Message + Send,
    {
        self.request_with(id, to, None, build).await
    }

    /// [`Step::request`] whose message has the retry policy `retry`.
    async fn request_with<'a, R, S, T, B>(
        &mut self,
        id: &str,
        to: impl Into<Target<'a, R, S>> + Send,
        retry: Option<RetryPolicy>,
        build: B,
    ) -> Result<Request<T>, HandlerError>
    where
        R: ActorRef + Sync + 'a,
        S: Serialize + Sync + ?Sized + 'a,
        B: FnOnce(ReplyTo<T>) -> R::Message + Send,
    {
        if self.latch.is_some() {
            return self.suspend().await;
        }
        let saved = match self.replay(id, "request") {
            Err(reason) => return self.decided(Latch::Permanent(reason)).await,
            Ok(Some(JournalEntry::Send { message, .. })) if !self.again.contains(&message) => {
                return Ok(Request::new(message));
            }
            Ok(Some(JournalEntry::Send { message, to, .. })) => Some((message, to)),
            Ok(Some(_)) => unreachable!("replay matches the kind"),
            Ok(None) => None,
        };
        if let Some(reason) = self.room(id, "request").err().filter(|_| saved.is_none()) {
            return self.decided(Latch::Permanent(reason)).await;
        }
        self.latch = Some(Latch::InProgress("request", id.to_owned()));
        let run = self.address.clone();
        // Sent again, the request keeps its id, which the target's reply names.
        let request = saved.as_ref().map_or_else(MessageId::random, |(message, _)| message.clone());
        let prepared = self.prepare(id, "request", to, request, |message| build(ReplyTo::new(run, message.clone())));
        let latch = match (prepared, saved) {
            (Err(reason), _) => Latch::Permanent(reason),
            (Ok((entry, outbox)), None) => Latch::New(entry, Some(Box::new(Outbox { retry, ..outbox }))),
            (Ok((entry, outbox)), Some((_, before))) => match &entry {
                JournalEntry::Send { to, .. } if *to != before => Latch::Permanent(format!(
                    "request `{id}` went to {before}, which failed, and the code now names {to}: changed flow code \
                     cannot replay this run"
                )),
                _ => Latch::Again(entry, Box::new(Outbox { retry, ..outbox })),
            },
        };
        self.decided(latch).await
    }

    /// The request `id` that starts the run of the flow `F` at `to` with [`FlowMsg::Start`] and this request as its
    /// reply route (ADR 0081): [`Step::wait`] or a join then returns the run's [`FlowOutcome`], typed by `F::Output`.
    /// It is [`Step::request`] in every other way. The target is usually [`Target::child`] with the run's initial state,
    /// so the run and its `Start` commit with the request entry and deleting the caller removes the run; with
    /// [`Target::create`], a run that exists already keeps its state. A run has one caller: a run that saved another
    /// route refuses this `Start` for good, and the wait stays open.
    ///
    /// The failure of the run is the reply, and a flow that waited for it ignores its end after somebody retried it.
    /// When this flow fails right after that wait, [`FlowHandle::retry`] on this flow runs both again: this one goes
    /// back to the wait, and the other to where it failed ([`FlowMsg::Retry`]). `to` is then built again and must name
    /// the same run.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, FlowOutcome, FlowRun, FlowState, Step, Target};
    ///
    /// struct Verify;
    ///
    /// impl Flow for Verify {
    ///     const TYPE: &'static str = "delivery.verify";
    ///     type Input = String;
    ///     type Output = u32;
    ///
    ///     async fn run(&self, step: &mut Step, build: String) -> Result<u32, HandlerError> {
    ///         step.run("check", |_key| async move { Ok::<_, HandlerError>(build.len() as u32) }).await
    ///     }
    /// }
    ///
    /// struct Delivery;
    ///
    /// impl Flow for Delivery {
    ///     const TYPE: &'static str = "delivery";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, build: String) -> HandlerResult {
    ///         let run = FlowRun::<Verify>::named(format!("{build}-verify"));
    ///         let initial = FlowState::new(build);
    ///         let verify = step.request_flow::<Verify>("verify", Target::child(&run, &initial)).await?;
    ///         match step.wait("verified", &verify).await? {
    ///             FlowOutcome::FlowDone { output, .. } => {
    ///                 step.run("publish", |_key| async move { Ok::<_, HandlerError>(output) }).await?
    ///             }
    ///             FlowOutcome::FlowCancelled { .. } => return Err(HandlerError::permanent("verify was cancelled")),
    ///             FlowOutcome::FlowFailed { reason, .. } => return Err(HandlerError::permanent(reason)),
    ///         };
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub async fn request_flow<'a, F: Flow>(
        &mut self,
        id: &str,
        to: Target<'a, FlowRun<F>, FlowState<F::Input, F::Output>>,
    ) -> Result<Request<FlowOutcome<F::Output>>, HandlerError> {
        self.request(id, to, |reply: ReplyTo<FlowOutcome<F::Output>>| FlowMsg::start(reply)).await
    }

    /// The wait `id` for the reply to `request`: returns the reply decoded as a `T` once the journal holds this wait
    /// closed with it. Otherwise it saves the wait and suspends the flow, and no handler stays open meanwhile.
    ///
    /// A new wait whose reply the run keeps already (it came early) saves the wait closed and arms the next `Continue`,
    /// which returns the value; one whose reply has not come saves the wait open and arms nothing, and the run is
    /// parked: the `Reply` turn that brings the reply closes the wait and arms the `Continue`, with the reply's
    /// correlation id. Either way the value reaches the code after the wait only in a later execution, once the
    /// outcome is committed. A parked run sends no polling message; a public `Continue` replays it and parks it again,
    /// saving nothing. The wait has no timeout: a target that fails or is deleted without replying leaves the run
    /// parked; [`Step::wait_timeout`] gives up at a deadline.
    ///
    /// The request must be one of this run's earlier requests that no other wait names; in the cleanup, a request of
    /// the cleanup or a main request that no closed main wait names (see [`Cleanup`]). Wait ids share the namespace
    /// and the limit of 1000 entries of the step ids. Another request, an invalid or repeated id, a saved entry at its
    /// place that is not this wait (a wait for other requests or of mode first, or a wait with a deadline, which only
    /// the timed helpers replay, included), and a new wait after 1000 entries fail the turn for good. A saved reply that
    /// does not decode as a `T` fails it for good and keeps the outcome: fix the code and send a public `Continue`. A
    /// panic in a custom `Deserialize`, if caught, fails it for good too.
    ///
    /// A wait for one request is the [`Step::wait_all`] of that one request: the two save the same entry and replay
    /// each other's.
    pub async fn wait<T: DeserializeOwned + Send>(
        &mut self,
        id: &str,
        request: &Request<T>,
    ) -> Result<T, HandlerError> {
        let closed = self.decide(id, "Step::wait", &[request.id()], WaitMode::All, None).await?;
        match self.decode::<T>(id, closed).await? {
            (WaitOutcome::Received, mut values) if values.len() == 1 => Ok(values.remove(0).1),
            _ => self.decided(Latch::Permanent(format!("wait `{id}` is saved timed out without a deadline"))).await,
        }
    }

    /// The wait `id` for the reply to `request`, which gives up at a deadline: returns [`Waited::Received`] with the
    /// reply decoded as a `T`, or [`Waited::TimedOut`], once the journal holds this wait closed with that outcome.
    /// Otherwise it saves the wait or its decision and suspends the flow. A timeout is
    /// data to branch on, not an error.
    ///
    /// The deadline is saved with the new wait: the store time of the claim of the turn that creates the wait, plus
    /// `timeout` rounded up to microseconds; not the time of the request's turn. Replay uses the saved deadline and
    /// ignores `timeout`, also when the code changed it. A new wait whose reply came early saves itself closed as
    /// received and arms the next `Continue` due now, also for a zero timeout; one whose reply has not come saves itself
    /// open and arms a `Continue` due at the deadline, and no handler stays open meanwhile. A new wait never times out
    /// in its own turn: a zero timeout commits it open first.
    ///
    /// The outcome is decided once and committed before any later code runs. A `Reply` turn that brings the reply
    /// closes the wait as received, cancels the deadline's `Continue` and arms one due now with the reply's correlation
    /// id, without reading the clock: a reply handled before the timeout is decided wins, also after the deadline. A
    /// `Continue` that executes the flow at or after the deadline with no reply kept closes the wait as timed out,
    /// keeping its own correlation id; one before the deadline arms a `Continue` due at the same deadline and saves
    /// nothing, so a poke, a retry or a deliver-now cannot shorten it. Which of a reply and the deadline's `Continue`
    /// wins is the order in which the run's mailbox handles them. Once committed the outcome never changes: a later
    /// reply is ignored, and a retry of a later step replays the same outcome without asking again. A timeout stops
    /// nothing of the target's work and cleans nothing up. The deadline is a lower bound: a pause, an outage or a
    /// delayed commit makes the timeout later, and a run whose deadline `Continue` was cancelled, purged or failed stays
    /// open, with no polling, until a reply or a public `Continue`.
    ///
    /// A `timeout` longer than [`MAX_DELAY`], or a deadline after [`MAX_INSTANT`], fails the turn for good, checked
    /// before an early reply is used. A saved wait without a deadline, which only the untimed helpers replay, and every
    /// misuse of `wait` fail it for good as they fail `wait`; so do the decoding failures of a received reply, which
    /// keep the outcome. A timed wait for one request is the [`Step::wait_all_timeout`] of that one request. Upgrade
    /// every host and worker of the flow type before a flow waits with a deadline: an older release refuses the reply
    /// to such a wait for good, although the contract is the same.
    ///
    /// ```
    /// use std::time::Duration;
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, ReplyTo, Step, Target, Waited};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Job(String);
    ///
    /// impl ActorRef for Job {
    ///     const TYPE: &'static str = "jobs";
    ///     type Message = JobMsg;
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum JobMsg {
    ///     Start { reply: ReplyTo<String> },
    /// }
    ///
    /// struct Build;
    ///
    /// impl Flow for Build {
    ///     const TYPE: &'static str = "build";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, name: String) -> HandlerResult {
    ///         let job = Job(name);
    ///         let start = Target::child(&job, &NoState {});
    ///         let request = step.request("start", start, |reply| JobMsg::Start { reply }).await?;
    ///         match step.wait_timeout("done", &request, Duration::from_secs(3600)).await? {
    ///             Waited::Received(artifact) => {
    ///                 step.run("publish", |_key| async move { Ok::<_, HandlerError>(artifact) }).await?
    ///             }
    ///             Waited::TimedOut => {
    ///                 step.run("report-stuck", |key| async move { Ok::<_, HandlerError>(key) }).await?
    ///             }
    ///         };
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub async fn wait_timeout<T: DeserializeOwned + Send>(
        &mut self,
        id: &str,
        request: &Request<T>,
        timeout: Duration,
    ) -> Result<Waited<T>, HandlerError> {
        let closed = self.decide(id, "Step::wait_timeout", &[request.id()], WaitMode::All, Some(timeout)).await?;
        Ok(match self.decode::<T>(id, closed).await? {
            (WaitOutcome::Received, mut values) if values.len() == 1 => Waited::Received(values.remove(0).1),
            _ => Waited::TimedOut,
        })
    }

    /// The join `id` that waits for the replies to every one of `requests`: returns them decoded as `T`s, in the order
    /// of `requests`, once the journal holds this wait closed with all of them. Otherwise it saves the wait or its
    /// decision and suspends the flow. One wait entry holds the whole join, so 100 requests and their join take 101
    /// entries of the journal.
    ///
    /// `requests` is a borrowed slice of 1 through 100 distinct earlier requests of this run that no other wait names;
    /// a `Vec` or an array of handles works, cloned from named ones when need be, and an enum gives replies of several
    /// shapes one type `T`. The helper neither sorts nor deduplicates it: its positions are the positions of the result,
    /// and replay compares the saved list with it in order. Replies are kept as they come, before the wait too. A new
    /// join whose replies are all kept commits closed and arms the next `Continue`; otherwise it commits open and the
    /// run parks, sending nothing. Each `Reply` turn keeps its value; the one that brings the last missing reply closes
    /// the join and arms a `Continue` due now with its correlation id, without flow code; the earlier ones leave
    /// `armed` as it was. The values reach the code after the join only in a later execution, once the outcome is
    /// committed, and only those are decoded, in request order.
    ///
    /// An empty list, 101 handles, a handle given twice, an unknown request or one another wait names, a saved entry at
    /// its place for other requests, another order, mode first or a deadline, and every misuse of [`Step::wait`] fail the
    /// turn for good, as do the decoding failures of a saved reply, which keep the outcome. A join of one request is
    /// the [`Step::wait`] of that request. Upgrade every host and worker of the flow type before a flow joins more than
    /// one request: 0.18.2 refuses a reply to such a wait for good, although the contract is the same.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, ReplyTo, Step, Target};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Job(String);
    ///
    /// impl ActorRef for Job {
    ///     const TYPE: &'static str = "jobs";
    ///     type Message = JobMsg;
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum JobMsg {
    ///     Build { target: String, reply: ReplyTo<String> },
    /// }
    ///
    /// struct Release;
    ///
    /// impl Flow for Release {
    ///     const TYPE: &'static str = "release";
    ///     type Input = Vec<String>;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, targets: Vec<String>) -> HandlerResult {
    ///         let mut builds = Vec::new();
    ///         for target in &targets {
    ///             let job = Job(target.clone());
    ///             let build = |reply| JobMsg::Build { target: target.clone(), reply };
    ///             builds.push(step.request(&format!("build-{target}"), Target::child(&job, &NoState {}), build).await?);
    ///         }
    ///         // One artifact per target, in the order of `targets`, whichever build finished first.
    ///         let artifacts = step.wait_all("built", &builds).await?;
    ///         step.run("publish", |_key| async move { Ok::<_, HandlerError>(artifacts) }).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub async fn wait_all<T: DeserializeOwned + Send>(
        &mut self,
        id: &str,
        requests: &[Request<T>],
    ) -> Result<Vec<T>, HandlerError> {
        let asked: Vec<&MessageId> = requests.iter().map(Request::id).collect();
        let closed = self.decide(id, "Step::wait_all", &asked, WaitMode::All, None).await?;
        match self.decode::<T>(id, closed).await? {
            (WaitOutcome::Received, values) if values.len() == asked.len() => {
                Ok(values.into_iter().map(|(_, value)| value).collect())
            }
            _ => self.decided(Latch::Permanent(format!("wait `{id}` is saved timed out without a deadline"))).await,
        }
    }

    /// The join `id` that waits for the replies to every one of `requests` until a deadline: returns one slot per
    /// request, in the order of `requests`, once the journal holds this wait closed: [`Waited::Received`] with the
    /// decoded reply, or [`Waited::TimedOut`] for a request whose reply had not come when the join timed out. Every
    /// slot is `Received` when all replies came in time; at least one `TimedOut` means the join timed out, and the
    /// other slots keep the replies that had come. Otherwise it saves the wait or its decision and suspends the flow.
    ///
    /// The deadline is saved and replayed as for [`Step::wait_timeout`], checked before any early reply is used, and a
    /// reply that does not complete the join changes neither the deadline nor its `Continue`. The last missing reply
    /// closes the join as received and cancels the deadline's `Continue`; an execution at or after the deadline that
    /// finds replies missing closes it as timed out with the replies kept then, before code after the join runs; a
    /// zero timeout commits the join open first. The rules of [`Step::wait_all`] apply to `requests`, and a saved
    /// entry without a deadline does not replay here. A timeout stops none of the targets.
    ///
    /// ```
    /// use std::time::Duration;
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, ReplyTo, Step, Waited};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Probe(String);
    ///
    /// impl ActorRef for Probe {
    ///     const TYPE: &'static str = "probes";
    ///     type Message = ProbeMsg;
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum ProbeMsg {
    ///     Check { reply: ReplyTo<bool> },
    /// }
    ///
    /// struct Health;
    ///
    /// impl Flow for Health {
    ///     const TYPE: &'static str = "health";
    ///     type Input = (String, String);
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, (east, west): (String, String)) -> HandlerResult {
    ///         let east = step.request("east", &Probe(east), |reply| ProbeMsg::Check { reply }).await?;
    ///         let west = step.request("west", &Probe(west), |reply| ProbeMsg::Check { reply }).await?;
    ///         let slots = step.wait_all_timeout("checked", &[east, west], Duration::from_secs(60)).await?;
    ///         // [Received(true), TimedOut]: east answered in time, west did not and may still be working.
    ///         let silent: Vec<usize> = (0..slots.len()).filter(|&i| slots[i] == Waited::TimedOut).collect();
    ///         step.run("report", |_key| async move { Ok::<_, HandlerError>(silent) }).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub async fn wait_all_timeout<T: DeserializeOwned + Send>(
        &mut self,
        id: &str,
        requests: &[Request<T>],
        timeout: Duration,
    ) -> Result<Vec<Waited<T>>, HandlerError> {
        let asked: Vec<&MessageId> = requests.iter().map(Request::id).collect();
        let closed = self.decide(id, "Step::wait_all_timeout", &asked, WaitMode::All, Some(timeout)).await?;
        let (_, values) = self.decode::<T>(id, closed).await?;
        let mut slots: Vec<Waited<T>> = asked.iter().map(|_| Waited::TimedOut).collect();
        for (at, value) in values {
            slots[at] = Waited::Received(value);
        }
        Ok(slots)
    }

    /// The join `id` that waits for the first reply to any of `requests`: returns the position of the winning request
    /// in `requests` and its reply decoded as a `T`, once the journal holds this wait closed. Otherwise it saves the
    /// wait or its decision and suspends the flow.
    ///
    /// The winner is the listed request whose reply the run accepted first, in the order its replies are kept, also
    /// when several replies came before the wait: not the first in `requests`. A `Reply` turn that brings a reply to
    /// any listed request closes the join and arms a `Continue` due now with its correlation id, without flow code.
    /// Once committed the winner never changes. Closing the join closes every listed request: a later reply to a losing
    /// one is ignored, the losing targets are not stopped and keep working, and no later wait can name those requests;
    /// send new work to clean up after them. Only the winner's reply is decoded. A first wait of one request is still a
    /// first wait, which [`Step::wait`] does not replay. The rules of [`Step::wait_all`] apply to `requests`.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, ReplyTo, Step};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Clone, Serialize, Deserialize)]
    /// struct Supplier(String);
    ///
    /// impl ActorRef for Supplier {
    ///     const TYPE: &'static str = "suppliers";
    ///     type Message = SupplierMsg;
    /// }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// #[serde(tag = "type")]
    /// enum SupplierMsg {
    ///     Quote { item: String, reply: ReplyTo<u64> },
    /// }
    ///
    /// struct Buy;
    ///
    /// impl Flow for Buy {
    ///     const TYPE: &'static str = "buy";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, item: String) -> HandlerResult {
    ///         let suppliers = [Supplier("acme".into()), Supplier("globex".into())];
    ///         let mut quotes = Vec::new();
    ///         for supplier in &suppliers {
    ///             let quote = |reply| SupplierMsg::Quote { item: item.clone(), reply };
    ///             quotes.push(step.request(&format!("quote-{}", supplier.0), supplier, quote).await?);
    ///         }
    ///         let (winner, cents) = step.wait_first("quoted", &quotes).await?;
    ///         let chosen = suppliers[winner].0.clone();
    ///         step.run("order", |_key| async move { Ok::<_, HandlerError>((chosen, cents)) }).await?;
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub async fn wait_first<T: DeserializeOwned + Send>(
        &mut self,
        id: &str,
        requests: &[Request<T>],
    ) -> Result<(usize, T), HandlerError> {
        let asked: Vec<&MessageId> = requests.iter().map(Request::id).collect();
        let closed = self.decide(id, "Step::wait_first", &asked, WaitMode::First, None).await?;
        match self.decode::<T>(id, closed).await? {
            (WaitOutcome::Received, mut values) if values.len() == 1 => Ok(values.remove(0)),
            _ => self.decided(Latch::Permanent(format!("wait `{id}` is saved timed out without a deadline"))).await,
        }
    }

    /// The join `id` that waits for the first reply to any of `requests` until a deadline: returns
    /// [`Waited::Received`] with the position of the winning request and its decoded reply, as [`Step::wait_first`]
    /// chooses them, or [`Waited::TimedOut`], with no winner, when no listed reply was handled before an execution at or
    /// after the deadline. The deadline is saved and replayed as for [`Step::wait_timeout`], and the rules of
    /// [`Step::wait_first`] apply. A timeout closes every listed request and stops none of the targets.
    pub async fn wait_first_timeout<T: DeserializeOwned + Send>(
        &mut self,
        id: &str,
        requests: &[Request<T>],
        timeout: Duration,
    ) -> Result<Waited<(usize, T)>, HandlerError> {
        let asked: Vec<&MessageId> = requests.iter().map(Request::id).collect();
        let closed = self.decide(id, "Step::wait_first_timeout", &asked, WaitMode::First, Some(timeout)).await?;
        Ok(match self.decode::<T>(id, closed).await? {
            (WaitOutcome::Received, mut values) if values.len() == 1 => Waited::Received(values.remove(0)),
            _ => Waited::TimedOut,
        })
    }

    /// Waits for the signal `name` from outside, such as a person's approval, and returns its value as a `T`
    /// (ADR 0113). Somebody sends it with [`FlowHandle::signal`], or as [`FlowMsg::signal`]. A run that
    /// waits is parked: nothing polls and no handler stays open.
    ///
    /// The run keeps a signal that comes before the wait, and the wait returns it at once. Several signals of one name
    /// are taken in the order they came, one for each wait. The same `name` may be waited for again, also in a loop; it
    /// may not be the id of a step, sleep, send, request or other wait of the flow. The wait saves the value it took,
    /// so every replay returns the same one.
    ///
    /// **A signal that does not decode as a `T` is dropped**, and the wait goes on: a typing error of the sender does
    /// not end the run, and the right signal may still come. The reason is logged as a warning and kept in the open
    /// entry ([`JournalEntry::Signal`], `dropped`) until the wait takes a value.
    ///
    /// The wait has no timeout; [`Step::signal_timeout`] gives up at a deadline. A cleanup may wait for a signal too,
    /// and takes one that the main code did not. A saved value that does not decode, after a change of `T`, and every
    /// misuse, such as an invalid name or a saved entry at its place that is not this wait, fail the turn for good, and
    /// the flow never sees them.
    ///
    /// ```
    /// use std::time::Duration;
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, FlowActor, FlowOutcome, FlowRun, Step};
    /// use serde::{Deserialize, Serialize};
    ///
    /// #[derive(Serialize, Deserialize)]
    /// struct Approval {
    ///     ok: bool,
    /// }
    ///
    /// struct Purchase;
    ///
    /// impl Flow for Purchase {
    ///     const TYPE: &'static str = "purchase";
    ///     type Input = String;
    ///     type Output = bool;
    ///
    ///     async fn run(&self, step: &mut Step, _item: String) -> Result<bool, HandlerError> {
    ///         let approval: Approval = step.signal("approval").await?;
    ///         Ok(approval.ok)
    ///     }
    /// }
    ///
    /// # #[tokio::main(flavor = "current_thread", start_paused = true)]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let test = cicada_test::TestActors::builder().with(|node| node.host(FlowActor::new(Purchase))).build().await?;
    /// # let system = test.system();
    /// let run = FlowRun::<Purchase>::named("p1").start(system, "a chair".to_owned()).await?;
    /// run.signal("approval", &Approval { ok: true }).await?;
    /// # test.run_until_idle().await;
    /// let outcome = run.result(Duration::from_secs(30)).await?;
    /// assert!(matches!(outcome, FlowOutcome::FlowDone { output: true, .. }));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn signal<T: DeserializeOwned + Send>(&mut self, name: &str) -> Result<T, HandlerError> {
        match self.take_signal(name, None).await? {
            Waited::Received(value) => Ok(value),
            Waited::TimedOut => {
                let reason = format!("signal `{name}` is saved timed out without a deadline");
                self.decided(Latch::Permanent(reason)).await
            }
        }
    }

    /// Waits for the signal `name` as [`Step::signal`] does, until a deadline: returns [`Waited::Received`] with the
    /// value, or [`Waited::TimedOut`], which is data to branch on and no error.
    ///
    /// The deadline is the store time of the turn that reaches the wait plus `timeout`, saved once: replay ignores
    /// `timeout`, also when the code changed it. A signal the run keeps wins over a deadline that has passed. One that
    /// comes after the timeout was decided stays for the next wait of its name. The limits of a `timeout` are those of
    /// [`Step::wait_timeout`]. A saved wait without a deadline does not replay here, nor one with a deadline in
    /// [`Step::signal`].
    pub async fn signal_timeout<T: DeserializeOwned + Send>(
        &mut self,
        name: &str,
        timeout: Duration,
    ) -> Result<Waited<T>, HandlerError> {
        self.take_signal(name, Some(timeout)).await
    }

    /// Replays the saved signal wait `id`, or takes the oldest kept signal of that name that decodes as a `T`, or
    /// waits.
    async fn take_signal<T: DeserializeOwned>(
        &mut self,
        id: &str,
        timeout: Option<Duration>,
    ) -> Result<Waited<T>, HandlerError> {
        if self.latch.is_some() {
            return self.suspend().await;
        }
        let saved = match self.replay(id, "signal") {
            Err(reason) => return self.decided(Latch::Permanent(reason)).await,
            Ok(saved) => saved,
        };
        let new = saved.is_none();
        let (until, before) = match saved {
            Some(JournalEntry::Signal { until, .. }) if until.is_some() != timeout.is_some() => {
                let (saved, code) = if until.is_some() { ("with", "without") } else { ("without", "with") };
                let reason = format!(
                    "signal `{id}` is saved {saved} a deadline, but the code waits {code} a timeout there: changed flow \
                     code cannot replay this run"
                );
                return self.decided(Latch::Permanent(reason)).await;
            }
            Some(JournalEntry::Signal { outcome: Some(WaitOutcome::TimedOut), .. }) => return Ok(Waited::TimedOut),
            Some(JournalEntry::Signal { outcome: Some(WaitOutcome::Received), value, .. }) => {
                self.latch = Some(Latch::InProgress("signal", id.to_owned()));
                return match T::deserialize(&value) {
                    Ok(value) => {
                        self.latch = None;
                        Ok(Waited::Received(value))
                    }
                    Err(e) => {
                        let reason = format!(
                            "the saved value of signal `{id}` does not decode as the type asked for: {e}; it stays \
                             saved: fix the code and send a public Continue"
                        );
                        self.decided(Latch::Permanent(reason)).await
                    }
                };
            }
            Some(JournalEntry::Signal { until, dropped, at, .. }) => (until, Some((dropped, at))),
            Some(_) => unreachable!("replay matches the kind"),
            None => {
                let until = self
                    .room(id, "signal")
                    .and_then(|()| timeout.map(|timeout| wake_time("signal", id, self.now, timeout)).transpose());
                match until {
                    Ok(until) => (until, None),
                    Err(reason) => return self.decided(Latch::Permanent(reason)).await,
                }
            }
        };
        let (mut dropped, at) = before.unwrap_or_default();
        self.latch = Some(Latch::InProgress("signal", id.to_owned()));
        let mut taken = None;
        while let Some(index) = self.signals.iter().position(|signal| signal.name == id) {
            let FlowSignal { value, .. } = self.signals.remove(index);
            match T::deserialize(&value) {
                Ok(_) => {
                    taken = Some(value);
                    break;
                }
                Err(e) => {
                    let why = format!("the signal does not decode as the type the flow asks for: {e}");
                    tracing::warn!("Signal `{id}` of {} is dropped: {why}", self.address);
                    dropped = Some(reason(&why));
                }
            }
        }
        let outcome = match &taken {
            Some(_) => Some(WaitOutcome::Received),
            // As for a wait, a new one never times out in its own turn.
            None if !new && until.is_some_and(|until| self.now >= until) => Some(WaitOutcome::TimedOut),
            None => None,
        };
        let entry = JournalEntry::Signal {
            id: id.to_owned(),
            until,
            outcome,
            dropped: dropped.filter(|_| taken.is_none()),
            value: taken.unwrap_or_default(),
            at,
        };
        self.decided(if new { Latch::New(entry, None) } else { Latch::Signal(self.cursor - 1, entry) }).await
    }

    /// The wait engine of every wait helper (ADR 0044): replays the saved wait `id` of `mode` for the requests `asked`,
    /// with a deadline when it has a `timeout`, or latches its new entry, its decision, its re-armed deadline or its
    /// parking. Returns only a committed decision; `helper` names the caller in diagnostics.
    async fn decide(
        &mut self,
        id: &str,
        helper: &str,
        asked: &[&MessageId],
        mode: WaitMode,
        timeout: Option<Duration>,
    ) -> Result<Closed, HandlerError> {
        if self.latch.is_some() {
            return self.suspend().await;
        }
        let saved = match self.replay(id, "wait") {
            Err(reason) => return self.decided(Latch::Permanent(reason)).await,
            Ok(saved) => saved,
        };
        let Some(JournalEntry::Wait { requests, mode: saved_mode, until, outcome, received, .. }) = saved else {
            let latch = match self.new_wait(id, asked, mode, timeout) {
                Ok(entry) => Latch::New(entry, None),
                Err(reason) => Latch::Permanent(reason),
            };
            return self.decided(latch).await;
        };
        if saved_mode != mode || requests.len() != asked.len() || requests.iter().zip(asked).any(|(s, a)| s != *a) {
            let saved: Vec<&MessageId> = requests.iter().collect();
            return self
                .decided(Latch::Permanent(format!(
                    "wait `{id}` is saved for {}, not for {}",
                    listed(&saved, saved_mode),
                    listed(asked, mode)
                )))
                .await;
        }
        match (until, timeout) {
            (Some(_), None) => {
                return self.decided(Latch::Permanent(format!(
                    "wait `{id}` is saved with a deadline, which {helper} cannot replay: the code called a wait with a \
                     timeout there"
                ))).await;
            }
            (None, Some(_)) => {
                return self
                    .decided(Latch::Permanent(format!(
                        "wait `{id}` is saved without a deadline, which {helper} cannot replay: the code called a wait \
                     without a timeout there"
                    )))
                    .await;
            }
            _ => {}
        }
        if let Some(outcome) = outcome {
            let mut selected = Vec::with_capacity(received.len());
            for request in &received {
                let (Some(at), Some(value)) = (requests.iter().position(|r| r == request), self.reply(request)) else {
                    return self
                        .decided(Latch::Permanent(format!(
                            "wait `{id}` is saved closed without the reply to {request}"
                        )))
                        .await;
                };
                selected.push((at, request.clone(), value.clone()));
            }
            return Ok(Closed { outcome, selected });
        }
        let index = self.cursor - 1;
        let accepted = self.accepted();
        let latch = match select(&requests, mode, &accepted) {
            Some(received) => Latch::Close(index, WaitOutcome::Received, received),
            None => match until {
                Some(until) if self.now >= until => {
                    Latch::Close(index, WaitOutcome::TimedOut, timed_out(&requests, mode, &accepted))
                }
                Some(until) => Latch::Waiting(until),
                None => Latch::Parked,
            },
        };
        self.decided(latch).await
    }

    /// Decodes the selected replies of the committed decision of wait `id` as `T`s, in request order, under the
    /// in-progress marker, which stays if a decoder panics and is caught; returns the outcome and each value with its
    /// position in the request list.
    async fn decode<T: DeserializeOwned>(
        &mut self,
        id: &str,
        closed: Closed,
    ) -> Result<(WaitOutcome, Vec<(usize, T)>), HandlerError> {
        self.latch = Some(Latch::InProgress("wait", id.to_owned()));
        let mut values = Vec::with_capacity(closed.selected.len());
        for (at, request, value) in closed.selected {
            match T::deserialize(&value) {
                Ok(value) => values.push((at, value)),
                Err(e) => {
                    return self
                        .decided(Latch::Permanent(format!(
                            "the saved reply of wait `{id}` does not decode as the type asked for, at position {at} \
                         (request {request}): {e}; the outcome stays saved: fix the code and send a public Continue"
                        )))
                        .await;
                }
            }
        }
        self.latch = None;
        Ok((closed.outcome, values))
    }

    /// The entry of a new wait `id` of `mode` for `asked`: checked for room, its list, its requests and, when it has a
    /// `timeout`, its deadline, in that order and before an early reply is used; closed as received when the run keeps
    /// enough replies.
    fn new_wait(
        &self,
        id: &str,
        asked: &[&MessageId],
        mode: WaitMode,
        timeout: Option<Duration>,
    ) -> Result<JournalEntry, String> {
        self.room(id, "wait")?;
        if asked.is_empty() || asked.len() > MAX_WAIT_REQUESTS {
            return Err(format!("wait `{id}` names 1 through {MAX_WAIT_REQUESTS} requests, had {}", asked.len()));
        }
        let mut listed = HashSet::new();
        if let Some(twice) = asked.iter().find(|request| !listed.insert(**request)) {
            return Err(format!("wait `{id}` names the request {twice} twice"));
        }
        self.unused(id, asked)?;
        let until = timeout.map(|timeout| wake_time("wait", id, self.now, timeout)).transpose()?;
        let requests: Vec<MessageId> = asked.iter().map(|request| (*request).clone()).collect();
        let selected = select(&requests, mode, &self.accepted());
        Ok(JournalEntry::Wait {
            id: id.to_owned(),
            requests,
            mode,
            until,
            outcome: selected.is_some().then_some(WaitOutcome::Received),
            received: selected.unwrap_or_default(),
            at: None,
        })
    }

    /// Checks that a new wait `id` names only earlier requests of the journal that no other wait of it names; in the
    /// cleanup also main requests that no closed main wait names, an interrupted open one's included (ADR 0044).
    fn unused(&self, id: &str, asked: &[&MessageId]) -> Result<(), String> {
        let mut known = HashSet::new();
        let mut waited = HashMap::new();
        for entry in &self.journal {
            match entry {
                JournalEntry::Send { message, reply: true, .. } => {
                    known.insert(message);
                }
                JournalEntry::Wait { id: other, requests, .. } => {
                    waited.extend(requests.iter().map(|request| (request, other.as_str())));
                }
                _ => {}
            }
        }
        let mut closed = HashMap::new();
        for entry in self.main.iter().flatten() {
            match entry {
                JournalEntry::Send { message, reply: true, .. } => {
                    known.insert(message);
                }
                JournalEntry::Wait { id: other, requests, outcome: Some(_), .. } => {
                    closed.extend(requests.iter().map(|request| (request, other.as_str())));
                }
                _ => {}
            }
        }
        for request in asked {
            if !known.contains(request) {
                let journals = if self.main.is_some() { "the cleanup or main journal" } else { "the journal" };
                return Err(format!("wait `{id}` names {request}, no earlier request of {journals}"));
            }
            if let Some(other) = closed.get(request) {
                return Err(format!(
                    "wait `{id}` names the request {request}, which the closed main wait `{other}` names: a later \
                     reply to it is ignored, so the cleanup needs a new request"
                ));
            }
            if let Some(other) = waited.get(request) {
                return Err(format!("wait `{id}` names the request {request} of the wait `{other}`"));
            }
        }
        Ok(())
    }

    /// The kept reply to `request`.
    fn reply(&self, request: &MessageId) -> Option<&Value> {
        self.replies.iter().find_map(|(kept, value)| (kept == request).then_some(value))
    }

    /// The requests of the kept replies, in the order they were accepted.
    fn accepted(&self) -> Vec<&MessageId> {
        self.replies.iter().map(|(request, _)| request).collect()
    }
    /// Converts and encodes the send or request `message`, in the order of ADR 0044: the target and its address, the
    /// message `make` builds for that id, then the initial state. A panic here leaves the entry's
    /// in-progress latch.
    fn prepare<'a, R, S>(
        &self,
        id: &str,
        kind: &str,
        to: impl Into<Target<'a, R, S>>,
        message: MessageId,
        make: impl FnOnce(&MessageId) -> R::Message,
    ) -> Result<(JournalEntry, Outbox), String>
    where
        R: ActorRef + 'a,
        S: Serialize + ?Sized + 'a,
    {
        let target = to.into();
        let address = target.actor.address().map_err(|e| format!("the target of {kind} `{id}` has no address: {e}"))?;
        if address == self.address {
            return Err(format!("{kind} `{id}` names the run itself, {address}; a flow sends nothing to itself"));
        }
        if target.create.is_none() {
            if target.options.pinned_to.is_some() {
                return Err(format!("{kind} `{id}` pins a target it does not create"));
            }
            if !target.options.labels.is_empty() {
                return Err(format!("{kind} `{id}` labels a target it does not create"));
            }
        }
        let on_cancel = target.on_cancel.map(|stop| check_on_cancel(id, kind, stop)).transpose()?;
        let encoded = cicada::message::encode(&make(&message))
            .map_err(|e| format!("the message of {kind} `{id}` does not encode: {e}"))?;
        let state = match target.create {
            None => None,
            Some((state, _)) => Some(
                serde_json::to_value(state)
                    .map_err(|e| format!("the initial state of {kind} `{id}` does not encode: {e}"))?,
            ),
        };
        let entry = JournalEntry::Send {
            id: id.to_owned(),
            to: address,
            message,
            create: target.create.map(|(_, kind)| kind),
            reply: kind == "request",
            on_cancel,
            at: None,
        };
        let options = target.options;
        let (message_type, payload) = (encoded.message_type, encoded.payload);
        Ok((entry, Outbox { message_type, payload, state, options, retry: None }))
    }

    /// Checks that the journal has room for the new entry `id`.
    fn room(&self, id: &str, kind: &str) -> Result<(), String> {
        if self.journal.len() >= MAX_ENTRIES {
            return Err(format!(
                "{kind} `{id}` would be entry {} of a journal that holds at most {MAX_ENTRIES}",
                MAX_ENTRIES + 1
            ));
        }
        Ok(())
    }

    /// Matches a call of `id` of `kind` against the next saved entry: that entry, or none at the end of the journal.
    fn replay(&mut self, id: &str, kind: &'static str) -> Result<Option<JournalEntry>, String> {
        check_id(id)?;
        if repeats(self.seen.insert(id.to_owned(), kind), kind) {
            return Err(format!("the flow calls the id `{id}` twice"));
        }
        let Some(entry) = self.journal.get(self.cursor) else {
            return Ok(None);
        };
        match entry {
            saved if saved.kind() == kind && saved.id() == id => {
                let saved = saved.clone();
                self.cursor += 1;
                Ok(Some(saved))
            }
            other => Err(self.mismatch(id, kind, other)),
        }
    }

    /// Why a call of `id` of `kind` does not match `saved`, the next entry of the journal.
    fn mismatch(&self, id: &str, kind: &str, saved: &JournalEntry) -> String {
        format!(
            "the flow calls {kind} `{id}` where its journal holds {} `{}` at entry {}: {}",
            saved.kind(),
            saved.id(),
            self.cursor + 1,
            unreplayable(saved)
        )
    }

    /// Latches a permanent refusal and returns the suspension.
    fn refuse(&mut self, reason: String) -> HandlerError {
        self.latch = Some(Latch::Permanent(reason));
        HandlerError::new(Suspend)
    }

    /// Checks the id of a `helper` that saves its entries under the id with fixed suffixes: after the latch, a valid
    /// step id of at most `most` characters, so that every suffixed id fits; a refusal fails the turn for good.
    async fn check_helper_id(&mut self, helper: &str, id: &str, most: usize) -> Result<(), HandlerError> {
        if self.latch.is_some() {
            return self.suspend().await;
        }
        if let Err(reason) = check_id(id) {
            return self.decided(Latch::Permanent(format!("{helper}: {reason}"))).await;
        }
        if id.len() > most {
            return self
                .decided(Latch::Permanent(format!(
                    "{helper} saves entries under `{id}` with suffixes, so its id is at most {most} characters, was {}",
                    id.len()
                )))
                .await;
        }
        Ok(())
    }

    /// The send `id` of the message `make` encodes to the actor at `to`, which must exist when it commits, unless its
    /// type is created by a message:
    /// [`Step::send`] by address, for a helper whose target comes from a saved entry. It replays as a send does and
    /// calls `make` only for a new entry; a target that is the run and a message that does not encode fail the turn
    /// for good. The message has the retry policy `retry`.
    async fn send_to(
        &mut self,
        id: &str,
        to: &ActorAddress,
        retry: Option<RetryPolicy>,
        make: impl FnOnce() -> Result<cicada::message::EncodedMessage, String>,
    ) -> HandlerResult {
        if self.latch.is_some() {
            return self.suspend().await;
        }
        match self.replay(id, "send") {
            Err(reason) => return self.decided(Latch::Permanent(reason)).await,
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {}
        }
        if let Err(reason) = self.room(id, "send") {
            return self.decided(Latch::Permanent(reason)).await;
        }
        if *to == self.address {
            return self
                .decided(Latch::Permanent(format!(
                    "send `{id}` names the run itself, {to}; a flow sends nothing to itself"
                )))
                .await;
        }
        let encoded = match make() {
            Ok(encoded) => encoded,
            Err(reason) => {
                return self
                    .decided(Latch::Permanent(format!("the message of send `{id}` does not encode: {reason}")))
                    .await;
            }
        };
        let entry = JournalEntry::Send {
            id: id.to_owned(),
            to: to.clone(),
            message: MessageId::random(),
            create: None,
            reply: false,
            on_cancel: None,
            at: None,
        };
        let outbox = Outbox {
            message_type: encoded.message_type,
            payload: encoded.payload,
            state: None,
            options: CreateOptions::new(),
            retry,
        };
        self.decided(Latch::New(entry, Some(Box::new(outbox)))).await
    }
}

/// The steps of one execution of a cancelled run's cleanup, [`Flow::on_cancel`]: a [`Step`] over the cleanup journal,
/// through `Deref` and `DerefMut`, with lookups of the main journal, which stays as it was when the run was cancelled.
///
/// The cleanup's ids are a namespace of their own, apart from the main code's, and its step keys are
/// `<run address>/cancel/<id>`; a request's route and the check that a send does not target the run use the run's own
/// address. Its waits may name its own earlier requests and main requests that no closed main wait names, the
/// requests of an interrupted open main wait and requests the main code never waited for included, mixed in one
/// join; each in one cleanup wait only. A request a closed main wait names, a first wait's loser included, needs a new
/// cleanup request. While the run is cancelling, a reply closes only a cleanup wait: the main journal never changes.
///
/// The lookups consume no id and leave the replay where it was, so they may repeat, in any order. Like the helpers,
/// an invalid id, an entry of another kind and a decoding failure fail the turn for good, but a lookup returns that
/// error: pass it on with `?`. When it is caught, the turn still fails, and later lookups and helpers do nothing.
///
/// ```
/// use cicada::prelude::*;
/// use cicada_actors::{Cleanup, Flow, MainReply, ReplyTo, Step};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Serialize, Deserialize)]
/// struct Job(String);
///
/// impl ActorRef for Job {
///     const TYPE: &'static str = "jobs";
///     type Message = JobMsg;
/// }
///
/// #[derive(Serialize, Deserialize, JsonSchema)]
/// #[serde(tag = "type")]
/// enum JobMsg {
///     Start { reply: ReplyTo<String> },
///     Stop { reply: ReplyTo<()> },
/// }
///
/// struct Build;
///
/// impl Flow for Build {
///     const TYPE: &'static str = "build";
///     type Input = String;
///     type Output = ();
///
///     async fn run(&self, step: &mut Step, name: String) -> HandlerResult {
///         let start = step.request("start", &Job(name), |reply| JobMsg::Start { reply }).await?;
///         let artifact = step.wait("built", &start).await?;
///         step.run("publish", |_key| async move { Ok::<_, HandlerError>(artifact) }).await?;
///         Ok(())
///     }
///
///     async fn on_cancel(&self, cleanup: &mut Cleanup, name: String) -> HandlerResult {
///         let Some(start) = cleanup.main_request::<String>("start")? else {
///             return Ok(()); // the job was never started
///         };
///         if let MainReply::Replied(_artifact) = cleanup.main_reply(&start)? {
///             return Ok(()); // the job finished, and the main code decided on it
///         }
///         let stop = cleanup.request("stop", &Job(name), |reply| JobMsg::Stop { reply }).await?;
///         cleanup.wait("stopped", &stop).await
///     }
/// }
/// ```
pub struct Cleanup {
    step: Step,
    /// A copy of the run's `failure` when the cleanup started.
    failure: Option<String>,
}

impl Deref for Cleanup {
    type Target = Step;

    fn deref(&self) -> &Step {
        &self.step
    }
}

impl DerefMut for Cleanup {
    fn deref_mut(&mut self) -> &mut Step {
        &mut self.step
    }
}

impl fmt::Debug for Cleanup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cleanup")
            .field("run", &self.step.address.as_str())
            .field("cursor", &self.step.cursor)
            .finish_non_exhaustive()
    }
}

/// What [`Cleanup::main_reply`] knows of a main request: decided by the main journal alone, so the answer stays the
/// same through the whole cleanup, whatever replies come meanwhile.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainReply<T> {
    /// No closed main wait names the request, also when its reply was kept early or a cleanup wait closed it since: the
    /// main code never decided on it. A cleanup wait that names the request decides on it durably.
    Open,
    /// A closed main wait names the request and the run keeps its reply, decoded: the winner of the wait, or a reply
    /// that came before the wait closed, a first wait's loser included.
    Replied(T),
    /// A closed main wait names the request and the run keeps no reply to it: a timed-out wait, or a first wait's
    /// loser that had not replied.
    Closed,
}

impl Cleanup {
    /// Why the cleanup runs: the run's failure reason when its main code failed for good (see [`Flow::run`]), and
    /// `None` when a `Cancel` stopped it; an error the main code handled is not one. The runner keeps the reason before
    /// the cleanup starts, so it is the same in every turn of the cleanup; an error of the cleanup itself ends the run
    /// at once and is never seen here.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Cleanup, Flow, Step};
    ///
    /// struct Deploy;
    ///
    /// impl Flow for Deploy {
    ///     const TYPE: &'static str = "deploy";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, _app: String) -> HandlerResult {
    ///         step.run("roll-out", |_key| async { Err(HandlerError::permanent("health check failed")) }).await
    ///     }
    ///
    ///     async fn on_cancel(&self, cleanup: &mut Cleanup, _app: String) -> HandlerResult {
    ///         let why = cleanup.failure().unwrap_or("cancelled").to_owned();
    ///         cleanup.run("notify", |_key| async move {
    ///             tracing::warn!(%why, "deploy rolled back");
    ///             Ok::<_, HandlerError>(())
    ///         }).await
    ///     }
    /// }
    /// ```
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// The idempotency key the main step `id` had, or would have had: `<run address>/<id>`, also when the main journal
    /// holds no entry of that id, as a step can act and fail before its result is saved. Checks only the id's syntax:
    /// an invalid id fails the turn for good.
    pub fn main_key(&mut self, id: &str) -> Result<String, HandlerError> {
        self.main_entry(id, "main_key")?;
        Ok(format!("{}/{id}", self.step.address))
    }

    /// The saved result of the main step `id` decoded as a `T`, or `None` when the main journal holds no entry of that
    /// id, or the step failed ([`JournalEntry::StepFailed`], whose error [`Cleanup::main_journal`] shows). `None` does
    /// not prove that the step's effect did not happen: release by [`Cleanup::main_key`]. An entry of
    /// another kind (a sleep, a send, a request or a wait), an invalid id and a result that does not decode as a `T`
    /// fail the turn for good, as does a panic of a custom `Deserialize`, if caught.
    pub fn main_result<T: DeserializeOwned>(&mut self, id: &str) -> Result<Option<T>, HandlerError> {
        let Some(entry) = self.main_entry(id, "main_result")? else {
            return Ok(None);
        };
        let result = match entry {
            JournalEntry::Step { result, .. } => result,
            JournalEntry::StepFailed { .. } => return Ok(None),
            entry => {
                return Err(self.step.refuse(format!(
                    "main_result asks for the step `{id}`, but the main journal holds {} `{id}`",
                    entry.kind()
                )));
            }
        };
        self.step.latch = Some(Latch::InProgress("lookup", id.to_owned()));
        match T::deserialize(&result) {
            Ok(value) => {
                self.step.latch = None;
                Ok(Some(value))
            }
            Err(e) => Err(self.step.refuse(format!(
                "the saved result of main step `{id}` does not decode as the type asked for: {e}; it stays saved: fix \
                 the code and send a public Continue"
            ))),
        }
    }

    /// The main request `id`, as [`Step::request`] returned it, for [`Cleanup::main_reply`] or a cleanup wait; `None`
    /// when the main journal holds no entry of that id: its send did not commit. An entry of another kind, a plain
    /// send included, and an invalid id fail the turn for good. `T` types the reply, as at the request.
    pub fn main_request<T>(&mut self, id: &str) -> Result<Option<Request<T>>, HandlerError> {
        match self.main_entry(id, "main_request")? {
            None => Ok(None),
            Some(JournalEntry::Send { message, reply: true, .. }) => Ok(Some(Request::new(message))),
            Some(entry) => Err(self.step.refuse(format!(
                "main_request asks for the request `{id}`, but the main journal holds {} `{id}`",
                entry.kind()
            ))),
        }
    }

    /// What the main journal decided on `request`, a request of the main journal: [`MainReply::Open`] when no closed
    /// main wait names it, else [`MainReply::Replied`] with its kept reply decoded as a `T`, or [`MainReply::Closed`]
    /// without one. The answer never changes during the cleanup: a reply that comes meanwhile, or a cleanup wait that
    /// closes the request, leaves it `Open`; await an open request with a cleanup wait. A request of the cleanup, one
    /// that is no request of the run and a reply that does not decode as a `T` fail the turn for good, as does a panic
    /// of a custom `Deserialize`, if caught.
    pub fn main_reply<T: DeserializeOwned>(&mut self, request: &Request<T>) -> Result<MainReply<T>, HandlerError> {
        if self.step.latch.is_some() {
            return Err(HandlerError::new(Suspend));
        }
        let asked = request.id();
        let main = self.main_journal();
        let send = main.iter().find_map(|entry| match entry {
            JournalEntry::Send { id, message, reply: true, .. } if message == asked => Some(id.clone()),
            _ => None,
        });
        let closed = main.iter().any(
            |entry| matches!(entry, JournalEntry::Wait { requests, outcome: Some(_), .. } if requests.contains(asked)),
        );
        let Some(id) = send else {
            let reason = format!("main_reply was given {asked}, which is no request of the main journal");
            return Err(self.step.refuse(reason));
        };
        if !closed {
            return Ok(MainReply::Open);
        }
        let Some(value) = self.step.reply(asked).cloned() else {
            return Ok(MainReply::Closed);
        };
        self.step.latch = Some(Latch::InProgress("lookup", id.clone()));
        match T::deserialize(&value) {
            Ok(value) => {
                self.step.latch = None;
                Ok(MainReply::Replied(value))
            }
            Err(e) => Err(self.step.refuse(format!(
                "the kept reply to main request `{id}` does not decode as the type asked for: {e}; it stays saved: fix \
                 the code and send a public Continue"
            ))),
        }
    }

    /// Cancels the child run that the main request `id` of [`Step::request_flow`] started, and waits up to `timeout`
    /// for its end, deciding by the main journal alone. It returns:
    ///
    /// - `None`, sending nothing, when the main journal holds no entry `id`: the run was cancelled before the request,
    ///   and no child run was asked for;
    /// - `Some(Received(outcome))`, sending nothing, when a closed main wait selected or kept the child's outcome: the
    ///   child ended, the loser of a first wait whose outcome came before the wait closed included;
    /// - when no closed main wait names the request: a [`FlowMsg::Cancel`] to the child under `{id}:cancel`, then a
    ///   [`Step::wait_timeout`] on the main request under `{id}:wait`, which returns `Some(Received(outcome))` with any
    ///   of the three outcomes (a child that ended first ignores the `Cancel`), or `Some(TimedOut)`;
    /// - when a closed main wait names the request without its outcome (the main wait timed out, or lost a first
    ///   join): the `Cancel` under `{id}:cancel`, then `Some(TimedOut)` without a wait, as the cleanup cannot wait on
    ///   that request.
    ///
    /// Only a child of this run is cancelled: a main entry `id` that is no request, or a request whose send did not
    /// create its target as a child of the run ([`Target::child`]), fails the turn for good with nothing sent, as a run
    /// created with [`Target::create`] or found existing may have another caller. So does an invalid `id` or one over
    /// 93 characters, so that `{id}:cancel` fits. The child's `Cancel` runs its cleanup, whose outcome then closes this
    /// wait. On a timeout the child goes on, and its late outcome is dropped. A child deleted by hand makes the
    /// `Cancel`'s commit fail, as any send to a missing actor. The cleanup ids it saves are stored in saved journals
    /// and never change.
    ///
    /// A parent's own `Cancel` stops no child whose request has no [`Target::on_cancel`]; deleting the parent deletes a
    /// child at once, which then runs no cleanup.
    ///
    /// ```
    /// use std::time::Duration;
    /// use cicada::prelude::*;
    /// use cicada_actors::{Cleanup, Flow, FlowOutcome, FlowRun, FlowState, Step, Target, Waited};
    ///
    /// struct Verify;
    ///
    /// impl Flow for Verify {
    ///     const TYPE: &'static str = "verify";
    ///     type Input = String;
    ///     type Output = u32;
    ///
    ///     async fn run(&self, step: &mut Step, build: String) -> Result<u32, HandlerError> {
    ///         step.run("check", |_key| async move { Ok::<_, HandlerError>(build.len() as u32) }).await
    ///     }
    /// }
    ///
    /// struct Delivery;
    ///
    /// impl Flow for Delivery {
    ///     const TYPE: &'static str = "delivery";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, build: String) -> HandlerResult {
    ///         let run = FlowRun::<Verify>::named(format!("{build}-verify"));
    ///         let initial = FlowState::new(build);
    ///         let verify = step.request_flow::<Verify>("verify", Target::child(&run, &initial)).await?;
    ///         step.wait("verified", &verify).await?;
    ///         Ok(())
    ///     }
    ///
    ///     async fn on_cancel(&self, cleanup: &mut Cleanup, _build: String) -> HandlerResult {
    ///         match cleanup.cancel_flow::<u32>("verify", Duration::from_secs(300)).await? {
    ///             None => {}                                          // never started
    ///             Some(Waited::Received(FlowOutcome::FlowDone { .. })) => {} // it ended first
    ///             Some(Waited::Received(_)) => {}                     // cancelled, or failed
    ///             Some(Waited::TimedOut) => {}                        // still running: it goes on
    ///         }
    ///         Ok(())
    ///     }
    /// }
    /// ```
    pub async fn cancel_flow<O: DeserializeOwned + Send>(
        &mut self,
        id: &str,
        timeout: Duration,
    ) -> Result<Option<Waited<FlowOutcome<O>>>, HandlerError> {
        self.step.check_helper_id("cancel_flow", id, MAX_CANCEL_ID_LENGTH).await?;
        let entry = self.main_entry(id, "cancel_flow");
        let Some(entry) = self.step.looked_up(entry).await else {
            return Ok(None);
        };
        let (to, message) =
            match entry {
                JournalEntry::Send { to, message, reply: true, create: Some(CreateKind::Child), .. } => (to, message),
                JournalEntry::Send { to, reply: true, .. } => {
                    return self
                        .step
                        .decided(Latch::Permanent(format!(
                            "cancel_flow `{id}` cancels only a run its request created as a child of this run, but the \
                     request `{id}` did not create {to} as one: it may have another caller"
                        )))
                        .await;
                }
                other => {
                    return self.step.decided(Latch::Permanent(format!(
                    "cancel_flow `{id}` cancels the run of a main request, but the main journal holds {} `{id}`",
                    other.kind()
                ))).await;
                }
            };
        let request = Request::<FlowOutcome<O>>::new(message);
        let cancel = || cicada::message::encode(&FlowMsg::Cancel).map_err(|e| e.to_string());
        let reply = self.main_reply(&request);
        match self.step.looked_up(reply).await {
            MainReply::Replied(outcome) => Ok(Some(Waited::Received(outcome))),
            MainReply::Open => {
                self.step.send_to(&format!("{id}:cancel"), &to, None, cancel).await?;
                Ok(Some(self.step.wait_timeout(&format!("{id}:wait"), &request, timeout).await?))
            }
            MainReply::Closed => {
                self.step.send_to(&format!("{id}:cancel"), &to, None, cancel).await?;
                Ok(Some(Waited::TimedOut))
            }
        }
    }

    /// Stops the work of the main requests with a [`Target::on_cancel`] message (ADR 0116), before the flow's own
    /// cleanup: sends each its message under `{id}:cancel`, then waits for the reply of each that no closed main wait
    /// names, under `{id}:wait`. A request that has a reply when its turn comes gets nothing; one whose message is
    /// saved already goes on, so a reply that comes later changes no replay.
    async fn stop_requests(&mut self) -> HandlerResult {
        let mut stopped = Vec::new();
        for entry in self.main_journal().to_vec() {
            let JournalEntry::Send { id, to, message, on_cancel: Some(stop), .. } = entry else {
                continue;
            };
            let cancel = format!("{id}:cancel");
            let sent = self.step.journal.iter().any(|entry| entry.id() == cancel);
            if !sent && self.step.reply(&message).is_some() {
                continue;
            }
            let stop = EncodedMessage { message_type: stop.message_type, payload: stop.payload };
            self.step.send_to(&cancel, &to, None, || Ok(stop)).await?;
            stopped.push((id, Request::<Value>::new(message)));
        }
        for (id, request) in stopped {
            let reply = self.main_reply(&request);
            if let MainReply::Open = self.step.looked_up(reply).await {
                self.step.wait(&format!("{id}:wait"), &request).await?;
            }
        }
        Ok(())
    }

    /// The main journal's saved entries, as they were when the run was cancelled: raw data, step values and send
    /// destinations included, with no lookup's protection and no replies. Code that decodes them is ordinary replayed
    /// code: a caught error or panic there does not stop the cleanup from succeeding, as it does for the typed lookups.
    pub fn main_journal(&self) -> &[JournalEntry] {
        self.step.main.as_deref().unwrap_or_default()
    }

    /// The main entry `id`, if any, after the latch and the id's syntax are checked; `lookup` names the caller.
    fn main_entry(&mut self, id: &str, lookup: &str) -> Result<Option<JournalEntry>, HandlerError> {
        if self.step.latch.is_some() {
            return Err(HandlerError::new(Suspend));
        }
        if let Err(reason) = check_id(id) {
            return Err(self.step.refuse(format!("{lookup}: {reason}")));
        }
        Ok(self.main_journal().iter().find(|entry| entry.id() == id).cloned())
    }
}

/// The wake time of a new sleep, or the deadline of a new wait, of `kind`: `now + duration`, rounded up to
/// microseconds; the duration at most [`MAX_DELAY`] and the time at most [`MAX_INSTANT`].
fn wake_time(kind: &str, id: &str, now: Timestamp, duration: Duration) -> Result<Timestamp, String> {
    if duration > MAX_DELAY {
        return Err(format!(
            "{kind} `{id}` lasts {}, longer than the most a {kind} may last, {}",
            time::format_duration(duration),
            time::format_duration(MAX_DELAY)
        ));
    }
    let until = time::add(now, duration).map(time::ceil).map_err(|e| format!("{kind} `{id}` cannot end: {e}"))?;
    if until > MAX_INSTANT {
        return Err(format!(
            "{kind} `{id}` would end at {}, after {}",
            time::format_instant(until),
            time::format_instant(MAX_INSTANT)
        ));
    }
    Ok(until)
}

/// The message `stop` of [`Target::on_cancel`], checked before the entry `id` that holds it is saved.
fn check_on_cancel(id: &str, kind: &str, stop: Result<StoredMessage, EncodeError>) -> Result<StoredMessage, String> {
    if kind != "request" {
        return Err(format!("{kind} `{id}` has an `on_cancel` message, which only a request takes"));
    }
    if id.len() > MAX_CANCEL_ID_LENGTH {
        return Err(format!(
            "a cancel saves the entry `{id}:cancel`, so the id of a request with an `on_cancel` message is at most \
             {MAX_CANCEL_ID_LENGTH} characters, was {}",
            id.len()
        ));
    }
    let stop = stop.map_err(|e| format!("the `on_cancel` message of {kind} `{id}` does not encode: {e}"))?;
    check_depth(&stop.payload, 0, MAX_ON_CANCEL_DEPTH)
        .map_err(|problem| format!("the `on_cancel` message of {kind} `{id}` cannot be saved: {problem}"))?;
    Ok(stop)
}

/// Encodes a new result and checks it the way the core checks a state, with the three levels the state adds.
fn encode<T: Serialize>(id: &str, value: &T) -> Result<Value, String> {
    let result = serde_json::to_value(value).map_err(|e| format!("the result of step `{id}` does not encode: {e}"))?;
    check_result(&result).map_err(|problem| format!("the result of step `{id}` cannot be saved: {problem}"))?;
    Ok(result)
}

/// Checks an output before it is saved like a result, but at most [`MAX_OUTPUT_DEPTH`] levels deep (ADR 0080).
fn check_output<O: Serialize>(output: &O) -> Result<(), String> {
    let value = serde_json::to_value(output).map_err(|e| format!("the output of the run does not encode: {e}"))?;
    check_depth(&value, 0, MAX_OUTPUT_DEPTH)
        .map_err(|problem| format!("the output of the run cannot be saved: {problem}"))
}

/// Checks that no string or key holds a NUL and that `value` is at most [`MAX_RESULT_DEPTH`] containers deep.
fn check_result(value: &Value) -> Result<(), String> {
    check_depth(value, 0, MAX_RESULT_DEPTH)
}

/// Checks that no string or key holds a NUL and that `value`, at `depth`, is at most `most` containers deep; it stops
/// at the first level beyond, so its recursion is bounded.
fn check_depth(value: &Value, depth: usize, most: usize) -> Result<(), String> {
    let deeper = || format!("it is more than {most} arrays and objects deep");
    match value {
        Value::String(s) if s.contains('\0') => Err("a string holds a NUL character".to_owned()),
        Value::Array(items) => {
            if depth >= most {
                return Err(deeper());
            }
            items.iter().try_for_each(|item| check_depth(item, depth + 1, most))
        }
        Value::Object(map) => {
            if depth >= most {
                return Err(deeper());
            }
            map.iter().try_for_each(|(key, item)| {
                if key.contains('\0') {
                    return Err("a key holds a NUL character".to_owned());
                }
                check_depth(item, depth + 1, most)
            })
        }
        _ => Ok(()),
    }
}

/// A failure reason that can always be stored: NUL replaced by U+FFFD, and cut at [`MAX_REASON`] characters on a
/// character boundary, ending in `…` when cut.
fn reason(text: &str) -> String {
    let text = text.replace('\0', "\u{FFFD}");
    if text.chars().count() <= MAX_REASON {
        return text;
    }
    let mut cut: String = text.chars().take(MAX_REASON - 1).collect();
    cut.push('…');
    cut
}

/// The reason of a run whose cleanup failed after its main code: `<main>; cleanup: <error>`, cut like [`reason`], but
/// the main reason first, so that the cleanup's part stays visible: the main reason shrinks to the room the cleanup's
/// part leaves, down to `…`, and only then is the cleanup's part cut.
fn joined_reason(main: &str, cleanup: &str) -> String {
    let tail = format!("; cleanup: {cleanup}").replace('\0', "\u{FFFD}");
    let room = MAX_REASON.saturating_sub(tail.chars().count());
    if main.chars().count() <= room {
        return reason(&format!("{main}{tail}"));
    }
    let mut head: String = main.chars().take(room.saturating_sub(1)).collect();
    head.push('…');
    reason(&format!("{head}{tail}"))
}

/// The runner of the flow `F`: each run is one actor of type `F::TYPE`, hosted like any other.
///
/// A public `Continue` to a running or cancelling run cancels its armed continuation, if any, and arms a fresh one due
/// now with `F::retry()` and its own correlation id, without running flow code; so a host starts a run, or recovers one
/// whose continuation was cancelled, purged or failed, with a `Continue`, and a poke resets the attempts. When it
/// replaces an armed continuation, which may have run the next new step, it sets [`FlowState::rerun`] (ADR 0092); with
/// nothing armed it keeps it. Only the armed `Continue` executes the flow: it replays the journal, and the first new
/// step's result commits with the next armed `Continue`, which keeps the correlation id. A new sleep commits with an
/// armed `Continue` due at its wake time, and a replayed sleep not yet due arms one due at that same time and saves
/// nothing but the mark: `rerun` becomes the execution's [`Step::may_have_run`]. A new send or request commits its
/// create, its message and its entry with the next armed `Continue`. A new wait for which the run keeps enough replies
/// (every one of an all wait, any one of a first wait) commits closed with the next armed `Continue`; one without them
/// commits open and clears `armed`, and a replayed open wait clears it again, and `rerun`, saving nothing else. A new
/// wait with a deadline and too few replies commits open with an armed `Continue` due at its deadline; replayed before
/// the deadline, it arms one due then and saves nothing but the mark, as a sleep does; replayed at or after it with too
/// few replies kept, it commits timed out, selecting the kept replies of an all wait, with the next armed `Continue`,
/// due now; a replayed open wait for which the run keeps enough replies commits received the same way, deadline or not.
/// A flow that returns its output after replaying every entry saves it, marks the run done and clears `armed`; a done,
/// cancelled or failed run ignores `Continue`, except to send its outcome, and keeps its state until it is deleted or
/// removes itself. An execution that fails commits nothing; its message follows its retry policy, and its watchers are
/// told as for any actor. The flow code's own error is the exception (ADR 0080): when it is permanent or on the last
/// attempt, the turn succeeds, keeps the reason in `failure` and starts the cleanup as a `Cancel` does, so no watcher
/// is told and the run ends failed after its cleanup; the node logs a warning with the run, the step and the reason.
/// The error of a step's closure comes first (ADR 0113): when it is permanent or on the last attempt, the turn succeeds
/// and saves the failed step with the next armed `Continue`, which gives the error to the flow code; when that passes
/// it on, as it is or as a cause, the run ends without another attempt. The runner installs no watch.
///
/// A step with a retry policy of its own ([`Step::run_with`]) does not fail the turn while that policy allows another
/// attempt, as the executing `Continue` has the flow's: the turn succeeds, sets `rerun`, counts the attempt in
/// [`FlowState::tries`] and arms a `Continue` due after the policy's pause. Each attempt that fails in a turn that
/// succeeds, the last one of any step included, is a warning in the log.
///
/// The calls of a parallel step ([`Step::all`], [`Step::both`]) run in one turn, which saves an entry for each call
/// that ended, in one commit with the next armed `Continue` (ADR 0113). When some calls ended and the others failed
/// with an attempt left, that `Continue` is due after the policy's pause and calls only the others, whose attempts so
/// far `tries` keeps, as a fresh `Continue` counts from zero. A public `Continue` sets it to zero.
///
/// A `Reply` runs no flow code. A running or cancelling run ignores it, writing nothing, unless it names a request of
/// the run, comes from the address the request went to, and its request has no kept reply and no closed wait; only then
/// is its value checked (no NUL, at most 61 levels deep, or it fails for good) and kept, after the replies kept before
/// it. When the open wait at the end of the journal names its request and now has enough replies, the same commit
/// closes that wait as received with its selection (every request in request order, or the listed request accepted
/// earliest), deadline or not: it decides without the clock and only records its claim time as the wait's `at` (ADR
/// 0093). It cancels the armed continuation, if any (a deadline's), and arms a fresh one due now with `F::retry()` and
/// the reply's correlation id; otherwise `armed` stays, also for a partial reply of a join. A failed run
/// that can still be retried keeps a reply by the same checks, but for the closed waits that a retry drops, and arms
/// nothing; every other ended run ignores it. One
/// exception holds: a `granted` answer of a permit or placement pool that the run will never use is answered with a
/// `Release` of that grant, which the pool would otherwise keep. In a run of any status that is one to a request the
/// run did not make, such as one of a deleted run at the same address, or that the pool answered `cancelled` before; in
/// an ended run that cannot be retried, also the first one to a request of its own.
///
/// A `Signal` runs no flow code. A running or cancelling run keeps it in [`FlowState::signals`], whatever it does now,
/// or refuses it as [`FlowMsg::Signal`] says. When the open wait at the end of the journal is for its name, the same
/// commit arms a fresh `Continue` due now with the signal's correlation id in place of the armed one, if any (a
/// deadline's). The execution of that `Continue` takes the oldest kept signal of the name that decodes as the flow's
/// type, also after the deadline: it moves the value into the wait's entry and arms the next `Continue`, whose
/// execution returns it. One that does not decode is dropped, with the reason in the open entry and in the log, and the
/// wait goes on. A done, cancelled or failed run refuses every signal and keeps those it did not take.
///
/// A `Cancel` runs no flow code either. To a running run it cancels the armed continuation, unless that is the `Cancel`
/// itself, marks the run cancelling and arms a cleanup `Continue` due now with `F::retry()` and its own correlation id,
/// in one commit; the input, both journals, the replies and an open wait stay as they were, and it sends nothing else.
/// It does not preempt a turn already running, which may commit first. A cancelling, done, cancelled or failed run
/// ignores it, writing nothing.
///
/// A cancelling run executes its cleanup, [`Flow::on_cancel`], in place of the flow: the phase comes from the saved
/// status, never from where a `Continue` came from, so no `Continue` runs main code once the `Cancel` committed. The
/// cleanup first sends the messages of [`Target::on_cancel`] and waits for their replies, each as an entry of its own.
/// A public `Continue` normalizes as above, and the armed one replays the cleanup journal and saves its first new entry
/// there, by the rules above; a cleanup that returns `Ok` after replaying every cleanup entry marks the run cancelled,
/// or failed when its main code failed, and clears `armed`, in a turn of its own. A cleanup error that is permanent or
/// on the last attempt marks the run failed at once. A `Reply` to a cancelling run passes the same checks, closed waits
/// of both journals included, and closes only the open wait at the end of the cleanup journal; the main journal never
/// changes.
///
/// A `Retry` runs a failed run again (ADR 0113), without flow code: in one commit it cuts the main journal at
/// [`FlowState::failed_step`], which drops only failed steps and closed waits, puts the signals of those waits back
/// before the kept ones, clears the failure, the end time, the removal time and the mark of a sent outcome, sets
/// [`FlowState::rerun`], counts [`FlowState::retries`] and arms a `Continue` due now in place of the armed one, if any
/// (an outcome not sent yet). The calls of a parallel step that succeeded are saved before those that failed, so the
/// cut keeps them. A run that has not failed, one that was cancelled, one that saved anything but a failed step or a
/// wait after its [`FlowState::failed_step`], one whose cleanup saved an entry and one without room for those signals
/// refuse it for good, unchanged.
///
/// The `Retry` also marks each kept [`FlowOutcome::FlowFailed`] of a requested run that no wait left in the journal has
/// decided on ([`FlowReply::retry`]). An execution whose replay reaches such a request commits its create and its
/// message again, under a fresh message id but with the route of the saved request, then a `Retry` to the target with
/// a retry policy, drops the reply and arms the next `Continue`, saving no entry. A run that gets a `Retry` from the
/// flow of its saved route answers through that route in place of a refusal: a failed one that can go on goes on, a
/// running or cancelling one ignores the message, as its end is still to come, and any other sends its outcome again, a
/// failed one with the refusal before its reason.
///
/// A `Start` saves its route as [`FlowMsg::Start`] says and then acts as a public `Continue`. The turn that ends a run
/// with a saved route (done, cancelled or failed) arms a `Continue` in place of clearing `armed`; that `Continue`, or any
/// other that reaches the ended run while its outcome is not sent, sends the [`FlowOutcome`] through the route in a
/// turn of its own, with the route's correlation id or else its own, marks it sent, clears `armed` and cancels an armed
/// `Continue` other than itself. A send that fails, such as one to a caller that was deleted, fails that turn only: the
/// run stays ended, its watchers are told as for any message, and a later public `Continue` sends it again. A run
/// without a route sends nothing.
///
/// A flow with a [`Flow::keep`] arms the run's removal (ADR 0101): the turn that sends the outcome to an actor route,
/// or the turn that ends a run without a route, also sends the run a [`FlowMsg::Remove`] due at the turn's time plus
/// the keep, with `F::retry()`, and saves that instant as `removes_at`; a run with a flow's route, a run that has
/// `removes_at` already, and a keep that would end after `MAX_INSTANT` arm nothing. A `Remove` runs no flow code: on an
/// ended run with `removes_at` at or before the turn's time it stops the run ([`Turn::stop`]), deleting it with its
/// descendants and their mailboxes in the turn's commit, so their watchers get `Stopped`; otherwise it writes
/// nothing. A `Continue` never arms a removal, so a run that ended before 0.35.0 stays until it is deleted.
///
/// A host or a worker of 0.18.3 or earlier refuses `Cancel` for good, and one of 0.18.4 marks the run cancelled
/// without its cleanup, or refuses the messages of a cancelling run for good: upgrade every host and worker of a flow
/// type before sending it. A host or a worker of 0.18.1 refuses the reply to a wait with a deadline, and one of 0.18.2
/// the reply to a join of several requests or of mode first, for good, although the contract is the same: upgrade them
/// all before a flow waits that way.
pub struct FlowActor<F> {
    flow: F,
}

impl<F: Flow> FlowActor<F> {
    /// The runner of `flow`.
    pub fn new(flow: F) -> Self {
        Self { flow }
    }
}

impl<F: Flow> Actor for FlowActor<F> {
    type Ref = FlowRun<F>;
    type State = FlowState<F::Input, F::Output>;
    const VERSION: u32 = F::VERSION;
    const BASE_VERSION: u32 = FLOW_VERSION;

    async fn handle(&self, turn: &mut Turn<Self>, message: FlowMsg) -> HandlerResult {
        let saved = match &message {
            FlowMsg::Start { reply } => save_route(turn, reply.clone())?,
            _ => false,
        };
        let phase = match turn.state().status {
            FlowStatus::Running => Phase::Main,
            FlowStatus::Cancelling => Phase::Cleanup,
            FlowStatus::Done | FlowStatus::Cancelled | FlowStatus::Failed => {
                return match message {
                    FlowMsg::Signal { .. } => Err(HandlerError::permanent(format!(
                        "the run {} is {} and takes no more signals",
                        turn.self_address(),
                        turn.state().status.name()
                    ))),
                    FlowMsg::Continue => send_outcome(turn, self.flow.keep(), None).await,
                    FlowMsg::Start { .. } if saved => send_outcome(turn, self.flow.keep(), None).await,
                    FlowMsg::Remove => remove(turn),
                    FlowMsg::Retry if from_caller(turn) => answer_retry(turn, self.flow.keep()).await,
                    FlowMsg::Retry => retry(turn),
                    FlowMsg::Reply { request, value } => accept_ended(turn, request, value).await,
                    FlowMsg::Start { .. } | FlowMsg::Cancel => Ok(()),
                };
            }
        };
        match message {
            FlowMsg::Continue | FlowMsg::Start { .. } => {}
            FlowMsg::Reply { request, value } => return accept::<F>(turn, phase, request, value).await,
            FlowMsg::Signal { name, value } => return keep_signal::<F>(turn, phase, name, value),
            FlowMsg::Cancel if phase == Phase::Main => return cancel::<F>(turn),
            // Somebody retried it first, or this `Retry` came with the `Start` that created it: its end is the answer.
            FlowMsg::Retry if from_caller(turn) => return Ok(()),
            FlowMsg::Retry => return retry(turn),
            FlowMsg::Cancel | FlowMsg::Remove => return Ok(()),
        }
        if turn.state().armed.as_ref() != Some(&turn.message().id) {
            if let Some(old) = turn.state().armed.clone() {
                turn.cancel(&old)?;
                // The replaced `Continue` may have run the next new step without a commit (ADR 0092).
                turn.state_mut().rerun = true;
            }
            turn.state_mut().tries = 0;
            return arm(turn, None);
        }
        let state = turn.state();
        let may_have_run = turn.message().attempt > 1 || state.rerun;
        let replies = state.replies.iter().map(|r| (r.request.clone(), r.value.clone())).collect();
        let (step, returned) = match phase {
            Phase::Main => {
                let mut step = Step::new(state.journal.clone(), turn.self_address(), turn.now());
                step.replies = replies;
                step.again = state.replies.iter().filter(|r| r.retry).map(|r| r.request.clone()).collect();
                step.signals = state.signals.clone();
                step.may_have_run = may_have_run;
                let returned =
                    drive(step.decided.clone(), self.flow.run(&mut step, state.input.clone())).await.map(Some);
                (step, returned)
            }
            Phase::Cleanup => {
                let step = Step::cleanup(state.cleanup.clone(), state.journal.clone(), turn.self_address(), turn.now());
                let failure = state.failure.clone();
                let mut cleanup =
                    Cleanup { step: Step { replies, signals: state.signals.clone(), may_have_run, ..step }, failure };
                let decided = cleanup.step.decided.clone();
                let whole = async {
                    cleanup.stop_requests().await?;
                    self.flow.on_cancel(&mut cleanup, state.input.clone()).await
                };
                let returned = drive(decided, whole).await.map(|()| None);
                (cleanup.step, returned)
            }
        };
        settle(turn, phase, step, returned, || self.flow.keep()).await
    }
}

/// How the run at `run` ended by its saved `status`, `output` and `failure`; `None` while it runs or cancels.
fn outcome<O>(
    status: FlowStatus,
    run: &ActorAddress,
    output: Option<O>,
    failure: Option<&str>,
) -> Option<FlowOutcome<O>> {
    let run = run.clone();
    match status {
        FlowStatus::Running | FlowStatus::Cancelling => None,
        FlowStatus::Done => output.map(|output| FlowOutcome::FlowDone { run, output }),
        FlowStatus::Cancelled => Some(FlowOutcome::FlowCancelled { run }),
        FlowStatus::Failed => Some(FlowOutcome::FlowFailed { run, reason: failure.unwrap_or_default().to_owned() }),
    }
}

/// The journal of `phase`.
fn active<I, O>(state: &mut FlowState<I, O>, phase: Phase) -> &mut Vec<JournalEntry> {
    match phase {
        Phase::Main => &mut state.journal,
        Phase::Cleanup => &mut state.cleanup,
    }
}

/// Commits what one execution of `phase` decided: its latch, or, when it returned `Ok` with every saved entry replayed,
/// done with the main code's output, and cancelled, or failed after a failed main code, for the cleanup. The flow
/// code's error goes to [`fail`].
async fn settle<F: Flow>(
    turn: &mut Turn<FlowActor<F>>,
    phase: Phase,
    mut step: Step,
    returned: Result<Option<F::Output>, HandlerError>,
    keep: impl FnOnce() -> Option<Duration>,
) -> HandlerResult {
    match step.latch.take() {
        Some(Latch::InProgress("step", id)) => Err(HandlerError::permanent(format!(
            "step `{id}` was abandoned while its closure ran (its future was dropped, or it panicked); a timeout \
             belongs inside the closure"
        ))),
        Some(Latch::InProgress("wait", id)) => Err(HandlerError::permanent(format!(
            "wait `{id}` panicked while its saved reply was decoded, and the flow caught the panic; the outcome \
             stays saved"
        ))),
        Some(Latch::InProgress("signal", id)) => Err(HandlerError::permanent(format!(
            "signal `{id}` panicked while its value was decoded, and the flow caught the panic; the signal stays saved"
        ))),
        Some(Latch::InProgress("lookup", id)) => Err(HandlerError::permanent(format!(
            "the lookup of main entry `{id}` panicked while its saved value was decoded, and the cleanup caught the \
             panic; the value stays saved"
        ))),
        Some(Latch::InProgress(kind, id)) => Err(HandlerError::permanent(format!(
            "{kind} `{id}` panicked while its target, message or initial state was converted, built or encoded, \
             and the flow caught the panic"
        ))),
        Some(Latch::Calls(called, retry)) => settle_calls(turn, phase, called, retry.as_ref()),
        Some(Latch::Permanent(reason)) => Err(HandlerError::permanent(reason)),
        Some(Latch::New(mut entry, outbox)) => {
            entry.stamp(turn.now());
            let (wake, park) = match &entry {
                JournalEntry::Sleep { until, .. } => (Some(*until), false),
                JournalEntry::Wait { outcome: None, until, .. } | JournalEntry::Signal { outcome: None, until, .. } => {
                    (*until, until.is_none())
                }
                _ => (None, false),
            };
            if let Some(outbox) = outbox {
                apply(turn, &entry, *outbox, false).await?;
            }
            let state = turn.state_mut();
            state.signals = step.signals;
            active(state, phase).push(entry);
            progressed(state);
            if park {
                state.armed = None;
                return Ok(());
            }
            arm(turn, wake)
        }
        Some(Latch::Again(entry, outbox)) => {
            apply(turn, &entry, *outbox, true).await?;
            let JournalEntry::Send { to, message, .. } = entry else {
                unreachable!("only a request is sent again");
            };
            tracing::info!("The flow run {} asks {to} to go on", turn.self_address());
            let state = turn.state_mut();
            state.replies.retain(|reply| reply.request != message);
            // No entry is saved, so the next new step is the same one.
            state.rerun = step.may_have_run;
            arm(turn, None)
        }
        Some(Latch::Waiting(until)) => {
            // Nothing is saved, so the next new step is the same one: pass on what this execution knew of it.
            turn.state_mut().rerun = step.may_have_run;
            arm(turn, Some(until))
        }
        Some(Latch::Close(index, outcome, selected)) => {
            let now = turn.now();
            let state = turn.state_mut();
            close(&mut active(state, phase)[index], outcome, selected, now);
            progressed(state);
            arm(turn, None)
        }
        Some(Latch::Signal(index, mut entry)) => {
            let wake = match &entry {
                JournalEntry::Signal { outcome: None, until, .. } => Some(*until),
                _ => None,
            };
            if wake.is_none() {
                entry.stamp(turn.now());
            }
            let state = turn.state_mut();
            state.signals = step.signals;
            active(state, phase)[index] = entry;
            match wake {
                None => {
                    progressed(state);
                    arm(turn, None)
                }
                Some(None) => {
                    progressed(state);
                    state.armed = None;
                    Ok(())
                }
                Some(until) => {
                    state.rerun = step.may_have_run;
                    arm(turn, until)
                }
            }
        }
        Some(Latch::Parked) => {
            let state = turn.state_mut();
            state.armed = None;
            progressed(state);
            Ok(())
        }
        None => {
            let output = match returned {
                Ok(output) => output,
                Err(e) => return fail(turn, phase, e, keep),
            };
            if step.cursor < step.journal.len() {
                let next = &step.journal[step.cursor];
                let code = match phase {
                    Phase::Main => "flow",
                    Phase::Cleanup => "cleanup",
                };
                return Err(HandlerError::permanent(format!(
                    "the {code} returned before reaching its saved {} `{}`: {}",
                    next.kind(),
                    next.id(),
                    unreplayable(next)
                )));
            }
            if let Some(output) = &output {
                check_output(output).map_err(HandlerError::permanent)?;
            }
            let state = turn.state_mut();
            state.status = match phase {
                Phase::Main => FlowStatus::Done,
                Phase::Cleanup if state.failure.is_some() => FlowStatus::Failed,
                Phase::Cleanup => FlowStatus::Cancelled,
            };
            state.main_failed = state.status == FlowStatus::Failed;
            state.output = output;
            ended(turn, keep())
        }
    }
}

/// Commits what the calls of a step did (ADR 0113); a single step is one call. A final error ends the step: it is saved
/// with the results, no call is tried again, and the next turn gives it to the flow, which handles it or ends with it.
/// Otherwise the results are saved, and the calls that failed are tried again after the pause of `own`, the step's
/// policy, or the flow's, with their attempts so far kept in `tries`. Without any result a step under the flow's policy
/// fails the turn, whose `Continue` has that policy; under a policy of its own the turn saves the attempt alone.
fn settle_calls<F: Flow>(
    turn: &mut Turn<FlowActor<F>>,
    phase: Phase,
    called: Vec<(String, Result<Value, HandlerError>)>,
    own: Option<&RetryPolicy>,
) -> HandlerResult {
    let now = turn.now();
    let before = turn.state().tries;
    let mut entries = Vec::new();
    // Saved after the results, so that a retry of the run keeps those and drops the calls that failed.
    let mut last = Vec::new();
    let mut failed: Vec<(String, HandlerError, Option<Duration>)> = Vec::new();
    for (id, result) in called {
        match result {
            Ok(result) => entries.push(JournalEntry::Step { id, result, at: Some(now) }),
            Err(e) => {
                let pause = next_try(turn, before, own, &e);
                if pause.is_none() {
                    let (error, permanent) = (reason(&e.reason()), e.is_permanent());
                    last.push(JournalEntry::StepFailed { id: id.clone(), error, permanent, at: Some(now) });
                }
                failed.push((id, e, pause));
            }
        }
    }
    entries.append(&mut last);
    if entries.is_empty() && own.is_none() {
        let (_, error, _) = failed.swap_remove(0);
        return Err(error);
    }
    let over = failed.iter().any(|(_, _, pause)| pause.is_none());
    let tries = tried(turn, before);
    for (id, error, pause) in &failed {
        let next = match pause {
            None => "for good".to_owned(),
            Some(_) if over => "and is not tried again, as another call failed for good".to_owned(),
            Some(pause) => format!("and is tried again in {}", time::format_duration(*pause)),
        };
        // The turn succeeds, so nothing else tells of the failure.
        let why = one_line(&error.reason());
        tracing::warn!("Step `{id}` of {} failed at attempt {tries} {next}: {why}", turn.self_address());
    }
    let state = turn.state_mut();
    active(state, phase).extend(entries);
    progressed(state);
    let Some(pause) = failed.first().and_then(|(_, _, pause)| *pause).filter(|_| !over) else {
        return arm(turn, None);
    };
    // The calls that are left ran in this turn without an entry (ADR 0092).
    state.rerun = true;
    state.tries = tries;
    let due = time::add(turn.current_time(), pause).map(time::ceil).map_err(HandlerError::permanent_from)?;
    arm(turn, Some(due))
}

/// Notes that the turn saved progress: the next new step has not run before, and has all its attempts.
fn progressed<I, O>(state: &mut FlowState<I, O>) {
    state.rerun = false;
    state.tries = 0;
}

/// Finishes the turn that ended the run: it saves the turn's time as `ended_at` when none is saved (ADR 0106), clears
/// `rerun`, arms the `Continue` that sends the outcome when a route is saved (ADR 0081), and otherwise clears `armed`
/// and arms the removal after `keep` (ADR 0101). The outcome is never sent in this commit: a send to a missing actor
/// can reject it, and the run would never end.
fn ended<F: Flow>(turn: &mut Turn<FlowActor<F>>, keep: Option<Duration>) -> HandlerResult {
    let now = turn.now();
    let state = turn.state_mut();
    state.ended_at.get_or_insert(now);
    progressed(state);
    if turn.state().reply.is_some() {
        return arm(turn, None);
    }
    turn.state_mut().armed = None;
    arm_removal(turn, keep)
}

/// Arms the removal of the ended run (ADR 0101): sends it a [`FlowMsg::Remove`] due at the turn's time plus `keep`,
/// with the flow's retry policy, and saves that instant as `removes_at`. Nothing without a keep, with `removes_at` saved
/// already, or for a keep that would end after `MAX_INSTANT`.
fn arm_removal<F: Flow>(turn: &mut Turn<FlowActor<F>>, keep: Option<Duration>) -> HandlerResult {
    if turn.state().removes_at.is_some() {
        return Ok(());
    }
    let now = turn.now();
    let Some(at) = keep.and_then(|keep| time::add(now, keep).ok()).map(time::ceil).filter(|at| *at <= MAX_INSTANT)
    else {
        return Ok(());
    };
    let options = SendOptions::new().at(at).retry(F::retry());
    turn.send_self_with(FlowMsg::Remove, options).map_err(HandlerError::permanent_from)?;
    turn.state_mut().removes_at = Some(at);
    Ok(())
}

/// Handles a `Remove` to an ended run (ADR 0101): stops the run, with its descendants and their mailboxes, when its
/// `removes_at` is set and the turn's time is at or after it; writes nothing otherwise.
fn remove<F: Flow>(turn: &mut Turn<FlowActor<F>>) -> HandlerResult {
    if turn.state().removes_at.is_some_and(|at| turn.now() >= at) {
        turn.stop();
    }
    Ok(())
}

/// Saves the route of a `Start` when the run has none, an actor route without a correlation id with the `Start`'s:
/// true when it saved it now. The same route again is no change; another one fails the turn for good, as a run has one
/// caller.
fn save_route<F: Flow>(
    turn: &mut Turn<FlowActor<F>>,
    route: ReplyRoute<FlowOutcome<Value>>,
) -> Result<bool, HandlerError> {
    let route = match route {
        ReplyRoute::Actor { to, correlation: None } => {
            ReplyRoute::Actor { to, correlation: turn.message().correlation_id.clone() }
        }
        route => route,
    };
    match &turn.state().reply {
        None => {
            turn.state_mut().reply = Some(route);
            Ok(true)
        }
        Some(saved) if *saved == route => Ok(false),
        Some(saved) => Err(HandlerError::permanent(format!(
            "the run {} has a caller already, {}; a run has one caller, so this start to {} is refused",
            turn.self_address(),
            route_text(saved),
            route_text(&route)
        ))),
    }
}

/// A route as its wire shows it, for diagnostics.
fn route_text(route: &ReplyRoute<FlowOutcome<Value>>) -> String {
    serde_json::to_string(route).unwrap_or_else(|_| format!("{route:?}"))
}

/// Sends an ended run's outcome through its saved route, when it has not been sent, marks it sent and clears `armed`,
/// cancelling an armed `Continue` other than this message (ADR 0081), and arms the removal after `keep` unless the route
/// is a flow's (ADR 0101). A send that fails leaves the run as it was, for a later `Continue`. With a `refusal`, why
/// the run cannot be retried, the reason of a failed run starts with it.
async fn send_outcome<F: Flow>(
    turn: &mut Turn<FlowActor<F>>,
    keep: Option<Duration>,
    refusal: Option<String>,
) -> HandlerResult {
    let state = turn.state();
    let Some(route) = state.reply.clone().filter(|_| !state.replied) else {
        return Ok(());
    };
    let outcome = state
        .outcome(turn.self_address())
        .ok_or_else(|| HandlerError::permanent(format!("the {} run has no outcome to send", state.status.name())))?;
    let outcome = match outcome {
        FlowOutcome::FlowDone { run, output } => {
            let output = serde_json::to_value(output).map_err(|e| {
                HandlerError::permanent(format!("the output of the run does not encode for its outcome: {e}"))
            })?;
            FlowOutcome::FlowDone { run, output }
        }
        FlowOutcome::FlowCancelled { run } => FlowOutcome::FlowCancelled { run },
        FlowOutcome::FlowFailed { run, reason: failure } => {
            let failure =
                refusal.map(|refusal| reason(&format!("{refusal}; it failed with: {failure}"))).unwrap_or(failure);
            FlowOutcome::FlowFailed { run, reason: failure }
        }
    };
    route.send(turn, &outcome).await.map_err(|e| match e {
        TurnError::Store(_) => HandlerError::new(e),
        e => HandlerError::permanent(format!("the outcome of the run cannot be sent to {}: {e}", route_text(&route))),
    })?;
    if let Some(old) = turn.state().armed.clone().filter(|old| *old != turn.message().id) {
        turn.cancel(&old)?;
    }
    let state = turn.state_mut();
    state.replied = true;
    state.armed = None;
    match route {
        // A flow caller may still send its child `Cancel` from its cleanup; a child goes with its caller.
        ReplyRoute::Flow(_) => Ok(()),
        ReplyRoute::Actor { .. } => arm_removal(turn, keep),
    }
}

/// The pause before another attempt after `error` of this turn, whose work was tried `before` times in turns that
/// committed; `None` when the error is final (ADR 0080): it is permanent, the executing `Continue` has no retry policy,
/// or this was the last attempt, as the core counts (`failures + 1`). `own` is the step's policy, which goes before the
/// `Continue`'s. It is the one place where the policy decides, for each call of a step and for the flow code.
fn next_try<F: Flow>(
    turn: &Turn<FlowActor<F>>,
    before: u32,
    own: Option<&RetryPolicy>,
    error: &HandlerError,
) -> Option<Duration> {
    let policy = own.or(turn.message().retry.as_ref()).filter(|_| !error.is_permanent())?;
    let tried = tried(turn, before);
    policy.retries_after(tried).then(|| policy.backoff().delay(tried))
}

/// The attempts so far, this turn's included: `before` in turns that committed, and those of its `Continue`.
fn tried<F: Flow>(turn: &Turn<FlowActor<F>>, before: u32) -> u32 {
    before.saturating_add(turn.message().failures).saturating_add(1)
}

/// Handles an error that the flow code returned in `phase` (ADR 0080): it fails the turn while another attempt may
/// follow (see [`next_try`]). When none does, or when the error is or was caused by the saved error of a failed step,
/// whose attempts are used up (ADR 0113), the turn succeeds instead: a main error is kept as the reason, with the step
/// a retry goes back to, and starts the cleanup as a `Cancel` does, and a cleanup error marks the run failed at once.
/// As the turn succeeds, no log of failed turns shows it, so this logs a warning.
fn fail<F: Flow>(
    turn: &mut Turn<FlowActor<F>>,
    phase: Phase,
    error: HandlerError,
    keep: impl FnOnce() -> Option<Duration>,
) -> HandlerResult {
    let step = StepError::of(&error).map(|step| step.id.clone());
    if next_try(turn, 0, None, &error).is_some() && step.is_none() {
        return Err(error);
    }
    let run = turn.self_address().clone();
    let why = error.reason();
    let logged = one_line(&why);
    let state = turn.state_mut();
    match phase {
        Phase::Main => {
            // An error of the flow's own code right after failed steps, or waits for failed runs, is about those.
            let at = match &step {
                Some(step) => state.failed_at(step),
                None => state.failed_at_the_end(),
            };
            let at = at.map(|at| &state.journal[at]);
            tracing::warn!("The flow run {run} failed{}: {logged}", at_entry(at));
            state.failed_step = at.map(|entry| entry.id().to_owned());
            state.failure = Some(reason(&why));
            cancel::<F>(turn)
        }
        Phase::Cleanup => {
            let at = step.map(|step| format!(" at step `{step}`")).unwrap_or_default();
            tracing::warn!("The cleanup of the flow run {run} failed{at}: {logged}");
            state.main_failed = state.failure.is_some();
            state.failure = Some(match &state.failure {
                Some(main) => joined_reason(main, &why),
                None => reason(&format!("{CLEANUP_REASON}{why}")),
            });
            state.status = FlowStatus::Failed;
            ended(turn, keep())
        }
    }
}

/// Where a run failed, for a log line: ` at step `ship``.
fn at_entry(entry: Option<&JournalEntry>) -> String {
    entry.map(|entry| format!(" at {} `{}`", entry.kind(), entry.id())).unwrap_or_default()
}

/// `reason` on one line, for the log.
fn one_line(reason: &str) -> String {
    reason.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether the turn's message comes from the flow that waits for the end of this run.
fn from_caller<F: Flow>(turn: &Turn<FlowActor<F>>) -> bool {
    matches!(&turn.state().reply, Some(ReplyRoute::Flow(caller)) if turn.message().from.as_ref() == Some(&caller.run))
}

/// Handles the `Retry` of the caller, a flow that was retried itself, to an ended run (ADR 0113). The run goes on when
/// it can, and its new end is the answer. Otherwise it sends its end again: a run that somebody else retried has one
/// that the caller does not know, and a failed one says why it cannot be retried.
async fn answer_retry<F: Flow>(turn: &mut Turn<FlowActor<F>>, keep: Option<Duration>) -> HandlerResult {
    let Some(refusal) = turn.state().retry_refusal(turn.self_address()) else {
        return retry(turn);
    };
    turn.state_mut().replied = false;
    send_outcome(turn, keep, Some(refusal)).await
}

/// Handles a `Retry` (ADR 0113), without flow code: a failed run that can be retried goes back to its `failed_step`, or
/// keeps its whole journal without one, marks the failed runs it waits for, which it runs again when it reaches their
/// requests, forgets its failure and its end, and gets a fresh `Continue` in place of the armed one, if any (an outcome
/// not sent yet). Every other run refuses it for good and is unchanged.
fn retry<F: Flow>(turn: &mut Turn<FlowActor<F>>) -> HandlerResult {
    let run = turn.self_address().clone();
    if let Some(refusal) = turn.state().retry_refusal(&run) {
        return Err(HandlerError::permanent(refusal));
    }
    if let Some(old) = turn.state().armed.clone() {
        turn.cancel(&old)?;
    }
    let state = turn.state_mut();
    let from = state.goes_back();
    let at = from.map(|from| at_entry(state.journal.get(from)));
    if let Some(from) = from {
        state.cut(from);
    }
    state.mark_failed_runs();
    state.failed_step = None;
    state.status = FlowStatus::Running;
    state.failure = None;
    state.main_failed = false;
    state.replied = false;
    state.removes_at = None;
    state.ended_at = None;
    state.retries = state.retries.saturating_add(1);
    // The failed step ran before and may have acted (ADR 0092).
    (state.rerun, state.tries) = (true, 0);
    let retries = state.retries;
    let at = at.unwrap_or_else(|| " after its last saved entry".to_owned());
    tracing::info!("The flow run {run} goes on{at}, retry {retries}");
    arm(turn, None)
}

/// The target of the request `request` of the run, in either journal; `None` for a request the run did not make.
fn asked<'s, I, O>(state: &'s FlowState<I, O>, request: &MessageId) -> Option<&'s ActorAddress> {
    state.journal.iter().chain(&state.cleanup).find_map(|entry| match entry {
        JournalEntry::Send { to, message, reply: true, .. } if message == request => Some(to),
        _ => None,
    })
}

/// Whether the run has no use for a reply to `request`, so that a pool's grant in it goes back: it did not make the
/// request, or it keeps the pool's `cancelled` for it, and an operator retried the request since (ADR 0111).
fn unwanted<I, O>(state: &FlowState<I, O>, request: &MessageId) -> bool {
    asked(state, request).is_none_or(|target| {
        state.replies.iter().any(|r| r.request == *request && pools::is_cancelled(target, &r.value))
    })
}

/// Whether the reply in this turn is one the run keeps for `request`: it comes from the request's target, and it is the
/// first, before a wait of the cleanup or of the first `until` entries of the main journal decided on the request.
fn eligible<F: Flow>(turn: &Turn<FlowActor<F>>, request: &MessageId, until: usize) -> bool {
    let state = turn.state();
    asked(state, request).is_some_and(|target| turn.message().from.as_ref() == Some(target))
        && !state.replies.iter().any(|r| r.request == *request)
        && !decided_on(&state.journal[..until], request)
        && !decided_on(&state.cleanup, request)
}

/// Handles a `Reply` to an ended run, without flow code. A failed run that can still be retried keeps it, as a running
/// one does (ADR 0113): its wait may come after the retry, also a second time, when the retry drops the closed one.
/// Every other run ignores it, but gives a pool's grant back that it did not know of, as nobody will use it.
async fn accept_ended<F: Flow>(turn: &mut Turn<FlowActor<F>>, request: MessageId, value: Value) -> HandlerResult {
    let state = turn.state();
    if !unwanted(state, &request) && state.retry_refusal(turn.self_address()).is_none() {
        let kept = state.goes_back().unwrap_or(state.journal.len());
        return if eligible(turn, &request, kept) { keep_reply(turn, &request, value) } else { Ok(()) };
    }
    if unwanted(state, &request) || !state.replies.iter().any(|r| r.request == request) {
        return pools::return_grant(turn, &value).await;
    }
    Ok(())
}

/// Handles a `Reply` to a running or cancelling run, without flow code (ADR 0044): the checks that ignore it come before
/// the check of its value, closed waits of both journals included, and nothing is written unless it is kept. Only the
/// open wait at the end of the journal of `phase` can close. A pool's grant for a request the run did not make, or got
/// `cancelled` for, goes back to the pool.
async fn accept<F: Flow>(
    turn: &mut Turn<FlowActor<F>>,
    phase: Phase,
    request: MessageId,
    value: Value,
) -> HandlerResult {
    if unwanted(turn.state(), &request) {
        return pools::return_grant(turn, &value).await;
    }
    if !eligible(turn, &request, turn.state().journal.len()) {
        return Ok(());
    }
    keep_reply(turn, &request, value)?;
    let current = turn.message().id.clone();
    let now = turn.now();
    let state = turn.state_mut();
    let accepted: Vec<&MessageId> = state.replies.iter().map(|r| &r.request).collect();
    let journal = match phase {
        Phase::Main => &state.journal,
        Phase::Cleanup => &state.cleanup,
    };
    let selected = match journal.last() {
        Some(JournalEntry::Wait { requests, mode, outcome: None, .. }) if requests.contains(&request) => {
            select(requests, *mode, &accepted)
        }
        _ => None, // no open wait names it, or a partial reply of a join: its deadline and armed continuation stay
    };
    let Some(selected) = selected else {
        return Ok(());
    };
    close(active(state, phase).last_mut().expect("the open wait"), WaitOutcome::Received, selected, now);
    progressed(state);
    if let Some(old) = state.armed.clone().filter(|old| *old != current) {
        turn.cancel(&old)?;
    }
    arm(turn, None)
}

/// Keeps `value` as the reply to `request`, after the ones kept before it; a value that cannot be saved is refused.
fn keep_reply<F: Flow>(turn: &mut Turn<FlowActor<F>>, request: &MessageId, value: Value) -> HandlerResult {
    check_result(&value).map_err(|problem| {
        HandlerError::permanent(format!("the reply to request {request} cannot be kept: {problem}"))
    })?;
    turn.state_mut().replies.push(FlowReply { request: request.clone(), value, retry: false });
    Ok(())
}

/// Handles a `Signal` to a running or cancelling run, without flow code (ADR 0113): keeps it after the ones kept before
/// it, and when the journal of `phase` ends with an open wait for its name, arms a `Continue` due now, which takes it,
/// in place of the armed one. A signal the run cannot keep fails for good and changes nothing.
fn keep_signal<F: Flow>(turn: &mut Turn<FlowActor<F>>, phase: Phase, name: String, value: Value) -> HandlerResult {
    let bytes = check_signal(&name, &value).map_err(HandlerError::permanent)?;
    let kept = &turn.state().signals;
    let full = |most: String| {
        HandlerError::permanent(format!(
            "the run {} keeps {} signals that no wait has taken, and {most}; `{name}` is refused",
            turn.self_address(),
            kept.len()
        ))
    };
    if kept.len() >= MAX_SIGNALS {
        return Err(full("that is the most".to_owned()));
    }
    let all = bytes + kept.iter().map(|signal| json_bytes(&signal.value)).sum::<usize>();
    if all > MAX_SIGNALS_BYTES {
        return Err(full(format!(
            "with this one they would be {all} bytes of JSON, more than the {MAX_SIGNALS_BYTES} of all together"
        )));
    }
    let current = turn.message().id.clone();
    let state = turn.state_mut();
    let waiting = matches!(active(state, phase).last(),
        Some(JournalEntry::Signal { id, outcome: None, .. }) if *id == name);
    state.signals.push(FlowSignal { name, value });
    if !waiting {
        return Ok(());
    }
    if let Some(old) = state.armed.clone().filter(|old| *old != current) {
        turn.cancel(&old)?;
    }
    arm(turn, None)
}

/// Handles a `Cancel` to a running run, without flow code (ADR 0044): cancels the armed continuation unless it is the
/// current message, marks the run cancelling, clears `rerun` and arms the cleanup's `Continue`, in the turn's one
/// commit. The journals, the replies and an open wait stay as they were.
fn cancel<F: Flow>(turn: &mut Turn<FlowActor<F>>) -> HandlerResult {
    if let Some(old) = turn.state().armed.clone().filter(|old| *old != turn.message().id) {
        turn.cancel(&old)?;
    }
    let state = turn.state_mut();
    state.status = FlowStatus::Cancelling;
    progressed(state);
    arm(turn, None)
}

/// Closes an open wait with `decided` and the replies it selected, at `now`, the claim time of the closing turn, which
/// replaces the time the wait was saved at (ADR 0093).
fn close(entry: &mut JournalEntry, decided: WaitOutcome, selected: Vec<MessageId>, now: Timestamp) {
    if let JournalEntry::Wait { outcome, received, at, .. } = entry {
        *outcome = Some(decided);
        *received = selected;
        *at = Some(now);
    }
}

/// A committed decision of a wait, as replay returns it: its outcome and, in the order of its requests, the position,
/// the request and the kept value of each reply it selected.
struct Closed {
    outcome: WaitOutcome,
    selected: Vec<(usize, MessageId, Value)>,
}

/// What a wait of `mode` over `requests` selects once the run keeps enough replies, given the requests of the kept
/// replies in the order they were accepted (ADR 0044): for all, every request, in request order; for first, the listed
/// request accepted earliest, whatever its place in `requests`. `None` while too few replies are kept.
fn select(requests: &[MessageId], mode: WaitMode, accepted: &[&MessageId]) -> Option<Vec<MessageId>> {
    match mode {
        WaitMode::All => {
            let kept: HashSet<&MessageId> = accepted.iter().copied().collect();
            requests.iter().all(|request| kept.contains(request)).then(|| requests.to_vec())
        }
        WaitMode::First => accepted.iter().find(|kept| requests.contains(kept)).map(|winner| vec![(*winner).clone()]),
    }
}

/// What a wait of `mode` over `requests` that has too few replies selects when it times out: for all, the requests whose
/// replies are kept, in request order; for first, none.
fn timed_out(requests: &[MessageId], mode: WaitMode, accepted: &[&MessageId]) -> Vec<MessageId> {
    match mode {
        WaitMode::All => requests.iter().filter(|request| accepted.contains(request)).cloned().collect(),
        WaitMode::First => Vec::new(),
    }
}

/// The requests of a wait of `mode`, as diagnostics name them.
fn listed(requests: &[&MessageId], mode: WaitMode) -> String {
    let names: Vec<&str> = requests.iter().map(|request| request.as_str()).collect();
    match (mode, names.as_slice()) {
        (WaitMode::All, [one]) => format!("the request {one}"),
        (WaitMode::All, names) => format!("all of the requests {}", names.join(", ")),
        (WaitMode::First, names) => format!("the first of the requests {}", names.join(", ")),
    }
}

/// Buffers the create and the message of a new send or request entry with the turn's raw operations, so that they
/// commit with the entry and the next continuation, or not at all. The message keeps the entry's id and the executing
/// message's correlation id, and has the default retention and no retry policy of its own unless a pool step sent it. A
/// saved request that goes out `again` gets a message id of its own, as its first message had the entry's, and a
/// `Retry` after it: the message starts a run that this create made anew, and the `Retry` one that is still there. A
/// failed read of the registry keeps its typed error, so the failure's cause is `node` and the executing `Continue`'s
/// policy retries it; a refusal is permanent.
async fn apply<F: Flow>(
    turn: &mut Turn<FlowActor<F>>,
    entry: &JournalEntry,
    outbox: Outbox,
    again: bool,
) -> HandlerResult {
    let JournalEntry::Send { id, to, message, create, .. } = entry else {
        unreachable!("only a send entry has an outbox");
    };
    let kind = entry.kind();
    let failed = |e: TurnError| match e {
        TurnError::Store(_) => HandlerError::new(SendFailed { kind, id: id.clone(), to: to.clone(), source: e }),
        e => HandlerError::permanent(format!("{kind} `{id}` to {to} is refused: {e}")),
    };
    let options = outbox.options;
    match (create, outbox.state) {
        (Some(CreateKind::Independent), Some(state)) => {
            turn.create_raw_with(to, state, options).await.map_err(failed)?
        }
        (Some(CreateKind::Child), Some(state)) => {
            turn.create_child_raw_with(to, state, options).await.map_err(failed)?
        }
        (None, None) => {}
        _ => unreachable!("a send creates exactly when it has an initial state"),
    }
    let mut options = SendOptions::new();
    options.id = (!again).then(|| message.clone());
    options.retry = outbox.retry;
    options.correlation_id = turn.message().correlation_id.clone();
    turn.send_raw(to, &outbox.message_type, outbox.payload, options.clone()).await.map_err(failed)?;
    if again {
        let retry = cicada::message::encode(&FlowMsg::Retry).map_err(HandlerError::permanent_from)?;
        options.retry = Some(retry_policy());
        turn.send_raw(to, &retry.message_type, retry.payload, options).await.map_err(failed)?;
    }
    Ok(())
}

/// A send or request whose check of the type registry failed: the store's error stays in its chain of causes.
#[derive(Debug)]
struct SendFailed {
    kind: &'static str,
    id: String,
    to: ActorAddress,
    source: TurnError,
}

impl fmt::Display for SendFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} `{}` to {} could not be checked", self.kind, self.id, self.to)
    }
}

impl std::error::Error for SendFailed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// Why replay stopped at a saved entry.
fn unreplayable(_saved: &JournalEntry) -> String {
    "changed flow code cannot replay this run".to_owned()
}

/// Self-sends a `Continue`, due at `wake` or now, with the flow's retry policy and the incoming correlation id, and
/// saves its id.
fn arm<F: Flow>(turn: &mut Turn<FlowActor<F>>, wake: Option<Timestamp>) -> HandlerResult {
    let mut options = SendOptions::new().retry(F::retry());
    if let Some(until) = wake {
        options = options.at(until);
    }
    options.correlation_id = turn.message().correlation_id.clone();
    let id = turn.send_self_with(FlowMsg::Continue, options).map_err(HandlerError::permanent_from)?;
    turn.state_mut().armed = Some(id);
    Ok(())
}

/// Polls a helper once: one that ends the execution never returns, and reads here as the error of a suspension.
#[cfg(test)]
fn block_on<T>(helper: impl Future<Output = Result<T, HandlerError>>) -> Result<T, HandlerError> {
    use futures::FutureExt;
    helper.now_or_never().unwrap_or_else(|| Err(HandlerError::new(Suspend)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(json: Value) -> Result<FlowState<Value>, serde_json::Error> {
        serde_json::from_value(json)
    }

    fn step(id: &str) -> Value {
        serde_json::json!({"kind": "step", "id": id, "result": null})
    }

    #[test]
    fn the_minimal_state_has_defaults_and_ignores_unknown_fields() {
        let state = decode(serde_json::json!({"input": {"user": "u1"}, "other": 1})).unwrap();
        assert_eq!(state, FlowState::<_>::new(serde_json::json!({"user": "u1"})));
        assert!(decode(serde_json::json!({})).is_err(), "input is required");
        let done = decode(serde_json::json!({"input": 1, "status": "done", "armed": null})).unwrap();
        assert_eq!(done.status, FlowStatus::Done);
        let running = decode(serde_json::json!({"input": 1, "journal": [step("a")], "armed": null})).unwrap();
        assert_eq!((running.status, running.armed), (FlowStatus::Running, None), "running with no armed is valid");
    }

    #[test]
    fn ids_are_checked() {
        for id in ["a", "A-z_0.9~:", &"x".repeat(100)] {
            assert!(check_id(id).is_ok(), "{id}");
            assert!(decode(serde_json::json!({"input": 1, "journal": [step(id)]})).is_ok(), "{id}");
        }
        for id in ["", "a/b", "a b", "é", "a\0", &"x".repeat(101)] {
            assert!(check_id(id).is_err(), "{id:?}");
            let decoded = decode(serde_json::json!({"input": 1, "journal": [step(id)]}));
            assert!(decoded.is_err_and(|e| e.to_string().contains("a step id is")), "{id:?}");
        }
    }

    /// The cleanup's part of a joined reason stays visible: the main reason is cut first (ADR 0080, flow-request-target).
    #[test]
    fn a_joined_reason_cuts_the_main_reason_first() {
        assert_eq!(joined_reason("main", "boom"), "main; cleanup: boom");
        let main = "m".repeat(MAX_REASON);
        let joined = joined_reason(&main, "boom\0");
        assert_eq!(joined.chars().count(), MAX_REASON);
        assert!(joined.ends_with("…; cleanup: boom\u{FFFD}"), "{joined}");
        assert!(joined.starts_with("mmm"));
        let fits = "m".repeat(MAX_REASON - "; cleanup: boom".len());
        assert_eq!(joined_reason(&fits, "boom"), format!("{fits}; cleanup: boom"));
        let long = joined_reason(&main, &"c".repeat(2 * MAX_REASON));
        assert_eq!(long.chars().count(), MAX_REASON);
        assert!(long.starts_with("…; cleanup: ccc") && long.ends_with("c…"), "{long}");
    }

    #[test]
    fn an_inconsistent_state_is_refused() {
        let late = time::format_instant(time::add(MAX_INSTANT, std::time::Duration::from_micros(1)).unwrap());
        let sleep = |until: &str| serde_json::json!({"kind": "sleep", "id": "a", "until": until});
        let many: Vec<Value> = (0..1001).map(|i| step(&format!("s{i}"))).collect();
        for (state, why) in [
            (serde_json::json!({"input": 1, "journal": [step("a"), step("a")]}), "twice"),
            (serde_json::json!({"input": 1, "journal": [step("a"), sleep("2026-01-01T00:00:00Z")]}), "twice"),
            (serde_json::json!({"input": 1, "journal": [sleep(&late)]}), "must not end after"),
            (serde_json::json!({"input": 1, "journal": many}), "at most 1000"),
            (serde_json::json!({"input": 1, "status": "done", "armed": "m1"}), "only while its outcome"),
        ] {
            let decoded = decode(state.clone());
            assert!(decoded.as_ref().is_err_and(|e| e.to_string().contains(why)), "{decoded:?} for {why}");
        }
        let full: Vec<Value> = (0..1000).map(|i| step(&format!("s{i}"))).collect();
        assert!(decode(serde_json::json!({"input": 1, "journal": full})).is_ok());
        let last = time::format_instant(MAX_INSTANT);
        assert!(decode(serde_json::json!({"input": 1, "journal": [sleep(&last)]})).is_ok());
        assert!(decode(serde_json::json!({"input": 1, "journal": [{"kind": "step", "id": "a"}]})).is_err());
    }

    #[test]
    fn results_are_read_by_step_id() {
        let state = decode(serde_json::json!({"input": 1, "journal": [
            {"kind": "step", "id": "n", "result": null},
            {"kind": "step", "id": "a", "result": "a1"},
            {"kind": "sleep", "id": "w", "until": "2026-11-14T00:00:00Z"},
        ]}))
        .unwrap();
        assert_eq!(state.result::<String>("a").unwrap().unwrap(), "a1");
        state.result::<()>("n").unwrap().unwrap();
        assert!(state.result::<i32>("a").unwrap().is_err());
        assert!(state.result::<Value>("w").is_none(), "a sleep is no step");
        assert!(state.result::<Value>("x").is_none());
    }

    fn nested(depth: usize) -> Value {
        (0..depth).fold(Value::Null, |inner, _| Value::Array(vec![inner]))
    }

    #[test]
    fn results_are_checked_before_they_are_saved() {
        assert_eq!(encode("a", &()), Ok(Value::Null));
        assert!(encode("a", &nested(MAX_RESULT_DEPTH)).is_ok());
        assert!(encode("a", &nested(MAX_RESULT_DEPTH + 1)).unwrap_err().contains("more than 61"));
        assert!(encode("a", &"a\0b").unwrap_err().contains("NUL"));
        assert!(encode("a", &serde_json::json!({"k\0": 1})).unwrap_err().contains("NUL"));
        let map: std::collections::HashMap<(u8, u8), u8> = [((1, 2), 3)].into();
        assert!(encode("a", &map).unwrap_err().contains("does not encode"));
        let deep_object = (0..MAX_RESULT_DEPTH + 1).fold(Value::Null, |inner, _| serde_json::json!({"k": inner}));
        assert!(encode("a", &deep_object).is_err());
    }

    #[test]
    fn a_run_ref_is_one_transparent_string() {
        struct NoTraits;
        impl Flow for NoTraits {
            const TYPE: &'static str = "test.flow";
            type Input = ();
            type Output = ();
            async fn run(&self, _step: &mut Step, _input: ()) -> HandlerResult {
                Ok(())
            }
        }
        let run = FlowRun::<NoTraits>::named("a/b");
        assert_eq!(serde_json::to_value(&run).unwrap(), serde_json::json!("a/b"));
        assert_eq!(run.address().unwrap().as_str(), "test.flow/a%2Fb");
        let back: FlowRun<NoTraits> = serde_json::from_value(serde_json::json!("k")).unwrap();
        assert_eq!(back.clone().key, "k");
        assert!(cicada::address::RefBinding::<FlowRun<NoTraits>>::new().is_ok());
    }

    #[test]
    fn an_outcome_names_its_run_whatever_its_end() {
        let run = ActorAddress::parse("verify/v1").unwrap();
        for outcome in [
            FlowOutcome::FlowDone { run: run.clone(), output: 7 },
            FlowOutcome::FlowCancelled { run: run.clone() },
            FlowOutcome::FlowFailed { run: run.clone(), reason: "why".into() },
        ] {
            assert_eq!(outcome.run(), &run, "{outcome:?}");
        }
    }
}

#[cfg(test)]
mod state_tests {
    //! The typed checks of ADR 0044 on the shared wire of sends, waits, replies and cleanup.

    use super::*;
    use serde_json::json;

    fn decode(json: Value) -> Result<FlowState<Value>, String> {
        serde_json::from_value(json).map_err(|e| e.to_string())
    }

    /// Asserts that `state` is refused with `why` in the error.
    #[track_caller]
    fn refused(state: Value, why: &str) {
        match decode(state.clone()) {
            Ok(_) => panic!("accepted {state}, expected {why}"),
            Err(e) => assert!(e.contains(why), "{e} lacks {why} for {state}"),
        }
    }

    #[track_caller]
    fn accepted(state: Value) -> FlowState<Value> {
        decode(state.clone()).unwrap_or_else(|e| panic!("refused {state}: {e}"))
    }

    fn step(id: &str) -> Value {
        json!({"kind": "step", "id": id, "result": null})
    }

    fn send(id: &str, message: &str) -> Value {
        json!({"kind": "send", "id": id, "to": "jobs/j1", "message": message})
    }

    fn request(id: &str, message: &str) -> Value {
        json!({"kind": "send", "id": id, "to": "jobs/j1", "message": message, "create": null, "reply": true})
    }

    fn open(id: &str, requests: &[&str], mode: &str) -> Value {
        json!({"kind": "wait", "id": id, "requests": requests, "mode": mode})
    }

    fn closed(id: &str, requests: &[&str], mode: &str, outcome: &str, received: &[&str]) -> Value {
        let until = if outcome == "timedOut" { json!("2026-11-14T00:00:00Z") } else { Value::Null };
        json!({"kind": "wait", "id": id, "requests": requests, "mode": mode, "until": until, "outcome": outcome,
            "received": received})
    }

    fn reply(request: &str) -> Value {
        json!({"request": request, "value": null})
    }

    /// Scenario: An old journal, on the wire (ADR 0093): an entry without `at` reads `None` and writes back without it;
    /// one with `at` round-trips, and the checks accept times in any order.
    #[test]
    fn an_entry_without_a_time_reads_none_and_is_written_without_it() {
        let old = json!({"input": null, "journal": [step("a"), request("ask", "m1"), open("done", &["m1"], "all")],
            "status": "running", "armed": null, "replies": [], "cleanup": []});
        let state = accepted(old.clone());
        assert!(state.journal.iter().all(|entry| entry.at().is_none()), "{state:?}");
        let written = serde_json::to_value(&state).unwrap();
        assert!(written["journal"].as_array().unwrap().iter().all(|entry| entry.get("at").is_none()), "{written}");
        assert_eq!(accepted(written.clone()), state, "an old state writes back to the same state");

        let mut late = step("b");
        late["at"] = json!("2026-12-08T10:00:00Z");
        let mut early = step("c");
        early["at"] = json!("2026-12-08T09:00:00Z");
        let state = accepted(json!({"input": null, "journal": [late, early]}));
        assert_eq!(state.journal[0].at(), Some(time::parse_instant("2026-12-08T10:00:00Z").unwrap()));
        assert_eq!(
            state.journal[1].at(),
            Some(time::parse_instant("2026-12-08T09:00:00Z").unwrap()),
            "times may step back"
        );
        let written = serde_json::to_value(&state).unwrap();
        assert_eq!(
            written["journal"][0],
            json!({"kind": "step", "id": "b", "result": null, "at": "2026-12-08T10:00:00Z"})
        );
    }

    fn running(journal: Vec<Value>, replies: Vec<Value>) -> Value {
        json!({"input": 1, "journal": journal, "replies": replies})
    }

    fn with(status: &str, journal: Vec<Value>, replies: Vec<Value>, cleanup: Vec<Value>) -> Value {
        json!({"input": 1, "status": status, "journal": journal, "replies": replies, "cleanup": cleanup})
    }

    /// Scenario: Literal progress state; and Journal wire forms.
    #[test]
    fn every_entry_kind_round_trips_with_its_defaults() {
        let state = accepted(running(
            vec![
                step("notify"),
                json!({"kind": "sleep", "id": "wait", "until": "2026-11-14T00:00:00Z"}),
                send("start", "m1"),
                json!({"kind": "send", "id": "child", "to": "jobs/j2", "message": "m2", "create": "child"}),
                request("ask", "m3"),
                open("answer", &["m3"], "all"),
            ],
            vec![],
        ));
        assert_eq!(
            state.journal[2],
            JournalEntry::Send {
                id: "start".into(),
                to: ActorAddress::parse("jobs/j1").unwrap(),
                message: MessageId::new("m1").unwrap(),
                create: None,
                reply: false,
                on_cancel: None,
                at: None,
            }
        );
        let written = serde_json::to_value(&state).unwrap();
        assert_eq!(written["journal"][0], step("notify"));
        assert_eq!(
            written["journal"][2],
            json!({"kind": "send", "id": "start", "to": "jobs/j1", "message": "m1", "create": null, "reply": false})
        );
        assert_eq!(written["journal"][3]["create"], json!("child"));
        assert_eq!(
            written["journal"][5],
            json!({"kind": "wait", "id": "answer", "requests": ["m3"], "mode": "all", "until": null, "outcome": null,
                "received": []})
        );
        assert_eq!((written["replies"].clone(), written["cleanup"].clone()), (json!([]), json!([])));
        assert_eq!(decode(written).unwrap(), state);
        refused(running(vec![json!({"kind": "wait", "id": "w", "requests": ["m1"]})], vec![]), "mode");
        refused(running(vec![json!({"kind": "send", "id": "s", "to": "jobs/j1"})], vec![]), "message");
        refused(running(vec![json!({"kind": "send", "id": "s", "to": "Jobs", "message": "m"})], vec![]), "");
    }

    /// Scenario: Old supported progress.
    #[test]
    fn an_old_state_decodes_without_a_new_depth_check_of_its_results() {
        let deep = (0..70).fold(Value::Null, |inner, _| Value::Array(vec![inner]));
        let old = json!({"input": 1, "journal": [{"kind": "step", "id": "a", "result": deep}], "status": "running",
            "armed": "m1"});
        let state = accepted(old);
        assert_eq!((state.replies.len(), state.cleanup.len()), (0, 0));
    }

    /// Scenario: Required nullable values.
    #[test]
    fn reply_values_are_required_and_may_be_null() {
        let message: FlowMsg =
            serde_json::from_value(json!({"type": "Reply", "request": "m1", "value": null})).unwrap();
        assert_eq!(message, FlowMsg::Reply { request: MessageId::new("m1").unwrap(), value: Value::Null });
        assert!(serde_json::from_value::<FlowMsg>(json!({"type": "Reply", "request": "m1"})).is_err());
        assert_eq!(serde_json::to_value(FlowMsg::Cancel).unwrap(), json!({"type": "Cancel"}));

        let state = accepted(running(vec![request("ask", "m1")], vec![reply("m1")]));
        assert_eq!(
            state.replies,
            [FlowReply { request: MessageId::new("m1").unwrap(), value: Value::Null, retry: false }]
        );
        refused(running(vec![request("ask", "m1")], vec![json!({"request": "m1"})]), "missing field `value`");
    }

    /// Scenario: Invalid state.
    #[test]
    fn counts_ids_message_ids_and_deadlines_are_checked() {
        let late = time::format_instant(time::add(MAX_INSTANT, Duration::from_micros(1)).unwrap());
        refused(running(vec![send("a", "m1"), send("b", "m1")], vec![]), "repeats the message id m1");
        refused(with("cancelling", vec![send("a", "m1")], vec![], vec![send("b", "m1")]), "repeats the message id");
        refused(running(vec![send("a", "m1"), step("a")], vec![]), "holds the id `a` twice");
        refused(running(vec![send("a/b", "m1")], vec![]), "a step id is");
        let mut wait = open("w", &["m1"], "all");
        wait["until"] = json!(late);
        refused(running(vec![request("r", "m1"), wait], vec![]), "wait `w` must not end after");
        let full: Vec<Value> = (0..1000).map(|i| step(&format!("s{i}"))).collect();
        accepted(with("cancelling", full.clone(), vec![], full.clone()));
        let mut over = full.clone();
        over.push(step("x"));
        refused(with("cancelling", vec![], vec![], over), "the cleanup journal holds at most 1000");

        let sends: Vec<Value> = (0..1000).map(|i| request(&format!("r{i}"), &format!("m{i}"))).collect();
        let cleanup: Vec<Value> = (0..1000).map(|i| request(&format!("r{i}"), &format!("c{i}"))).collect();
        let mut replies: Vec<Value> = (0..1000).map(|i| reply(&format!("m{i}"))).collect();
        replies.extend((0..1000).map(|i| reply(&format!("c{i}"))));
        accepted(with("cancelling", sends.clone(), replies.clone(), cleanup.clone()));
        replies.push(reply("m0"));
        refused(with("cancelling", sends, replies, cleanup), "at most 2000 replies");
    }

    #[test]
    fn replies_name_requests_once() {
        refused(running(vec![], vec![reply("m1")]), "names no request");
        refused(running(vec![send("s", "m1")], vec![reply("m1")]), "names no request");
        refused(running(vec![request("r", "m1")], vec![reply("m1"), reply("m1")]), "two replies to m1");
        accepted(with("cancelling", vec![], vec![reply("c1")], vec![request("r", "c1")]));
    }

    /// Scenario: Separate phases.
    #[test]
    fn phases_have_separate_ids_and_the_status_rules() {
        accepted(with("cancelling", vec![step("a")], vec![], vec![step("a")]));
        accepted(with("cancelled", vec![step("a")], vec![], vec![step("a")]));
        refused(with("running", vec![], vec![], vec![step("a")]), "a running run has no cleanup");
        refused(with("done", vec![], vec![], vec![step("a")]), "a done run has no cleanup");
        refused(json!({"input": 1, "status": "done", "armed": "m9"}), "a done run has an armed continuation only");
        refused(json!({"input": 1, "status": "cancelled", "armed": "m9"}), "a cancelled run has an armed continuation");
        accepted(json!({"input": 1, "status": "cancelling", "armed": "m9"}));
        let asked = vec![request("r", "m1"), open("w", &["m1"], "all")];
        accepted(running(asked.clone(), vec![]));
        refused(with("done", asked.clone(), vec![], vec![]), "a done run has no open wait");
        accepted(with("cancelled", asked.clone(), vec![], vec![]));
        let cleanup = vec![request("c", "m2"), open("cw", &["m2"], "all")];
        accepted(with("cancelling", vec![], vec![], cleanup.clone()));
        refused(with("cancelled", vec![], vec![], cleanup), "a cancelled run has no open cleanup wait");
    }

    /// The ends of ADR 0080: only a done run has an output, read as `null` when absent; only a failed run, which always
    /// has one, or a cancelling run has a reason; a failed run has nothing armed.
    #[test]
    fn outputs_and_reasons_belong_to_their_ends() {
        let typed = |state: Value| serde_json::from_value::<FlowState<Value, u32>>(state).map_err(|e| e.to_string());
        let done = typed(json!({"input": 1, "status": "done", "output": 42})).unwrap();
        assert_eq!((done.output, done.failure), (Some(42), None));
        assert_eq!(accepted(json!({"input": 1, "status": "done"})).output, Some(()), "absent reads as null");
        assert_eq!(accepted(json!({"input": 1, "status": "done", "output": null})).output, Some(()));
        assert!(typed(json!({"input": 1, "status": "done"})).is_err_and(|e| e.contains("output of the done run")));
        assert!(
            typed(json!({"input": 1, "status": "done", "output": "x"})).is_err_and(|e| e.contains("does not decode"))
        );
        for status in ["running", "cancelling", "cancelled", "failed"] {
            let state = json!({"input": 1, "status": status, "output": 42, "failure": "why"});
            assert!(typed(state).is_err_and(|e| e.contains("only a done run has an output")), "{status}");
        }
        for status in ["running", "cancelling", "cancelled"] {
            let state = accepted(json!({"input": 1, "status": status, "output": null}));
            assert_eq!(state.output, None, "{status}: a null output reads as none");
        }
        for status in ["running", "done", "cancelled"] {
            refused(json!({"input": 1, "status": status, "failure": "why"}), "only a failed or cancelling run");
        }
        let cancelling = accepted(json!({"input": 1, "status": "cancelling", "armed": "m9", "failure": "why"}));
        assert_eq!(cancelling.failure.as_deref(), Some("why"));
        let failed = accepted(json!({"input": 1, "status": "failed", "journal": [step("a")], "cleanup": [step("c")],
            "failure": "why"}));
        assert_eq!(failed.status, FlowStatus::Failed);
        refused(json!({"input": 1, "status": "failed"}), "a failed run has a reason");
        refused(json!({"input": 1, "status": "failed", "failure": "why", "armed": "m9"}), "a failed run has an armed");
        let written = serde_json::to_value(&failed).unwrap();
        assert_eq!((written["status"].clone(), written.get("output")), (json!("failed"), None));
    }

    /// ADR 0081: `replied` needs a route, and an ended run is armed only while its outcome is to be sent.
    #[test]
    fn a_route_is_replied_once_and_an_ended_run_is_armed_only_for_its_outcome() {
        let route = json!({"actor": "callers/a", "correlation": "c1"});
        refused(json!({"input": 1, "replied": true}), "only a run with a reply route has replied");
        refused(json!({"input": 1, "status": "done", "replied": true}), "only a run with a reply route");
        for (status, extra) in [("done", json!({})), ("cancelled", json!({})), ("failed", json!({"failure": "why"}))] {
            let with = |fields: Value| {
                let mut state = json!({"input": 1, "status": status});
                for (key, value) in extra.as_object().unwrap().iter().chain(fields.as_object().unwrap()) {
                    state[key] = value.clone();
                }
                state
            };
            let waiting = accepted(with(json!({"reply": route, "armed": "m9"})));
            assert_eq!((waiting.armed.is_some(), waiting.replied), (true, false), "{status}");
            accepted(with(json!({"reply": route, "replied": true})));
            accepted(with(json!({"reply": route})));
            refused(
                with(json!({"reply": route, "replied": true, "armed": "m9"})),
                "only while its outcome is to be sent",
            );
            refused(with(json!({"armed": "m9"})), "only while its outcome is to be sent");
        }
        let running = accepted(json!({"input": 1, "armed": "m9", "reply": {"run": "callers/f", "request": "m1"}}));
        let written = serde_json::to_value(&running).unwrap();
        assert_eq!(written["reply"], json!({"run": "callers/f", "request": "m1"}));
        assert_eq!(written.get("replied"), None, "false is not written");
        let fresh = serde_json::to_value(FlowState::<Value>::new(json!(1))).unwrap();
        assert_eq!((fresh.get("reply"), fresh.get("replied")), (None, None), "a state without a route is unchanged");
        refused(json!({"input": 1, "reply": {"actor": "callers/a", "run": "callers/f", "request": "m1"}}), "actor");
    }

    /// Scenario: An old state (ADR 0113): `tries` reads zero when absent, is written only when it is not, and
    /// round-trips.
    #[test]
    fn tries_reads_zero_when_absent_and_is_written_only_when_set() {
        let old = accepted(json!({"input": 1, "journal": [step("f:0")]}));
        assert_eq!(old.tries, 0);
        assert_eq!(serde_json::to_value(&old).unwrap().get("tries"), None);
        let tried = serde_json::to_value(FlowState { tries: 2, ..old }).unwrap();
        assert_eq!(tried["tries"], json!(2));
        assert_eq!(accepted(tried).tries, 2);
    }

    /// Scenario: An old state (ADR 0092): `rerun` reads false when absent, is written only when true, and is valid on a
    /// run of any status.
    #[test]
    fn rerun_reads_false_when_absent_and_is_written_only_when_true() {
        let old = accepted(json!({"input": 1, "journal": [step("a")], "armed": "m1"}));
        assert!(!old.rerun, "a state of an earlier release");
        let written = serde_json::to_value(&old).unwrap();
        assert_eq!(written.get("rerun"), None, "false is not written");
        assert_eq!(written, serde_json::to_value(FlowState { rerun: false, ..old.clone() }).unwrap());
        let marked = FlowState { rerun: true, ..old };
        let written = serde_json::to_value(&marked).unwrap();
        assert_eq!(written["rerun"], json!(true));
        assert_eq!(decode(written).unwrap(), marked, "it round-trips");
        for status in ["running", "cancelling", "done", "cancelled"] {
            assert!(accepted(json!({"input": 1, "status": status, "rerun": true})).rerun, "{status}");
        }
        assert!(accepted(json!({"input": 1, "status": "failed", "failure": "why", "rerun": true})).rerun);
        let fresh = serde_json::to_value(FlowState::<Value>::new(json!(1))).unwrap();
        assert_eq!(fresh.get("rerun"), None, "a new state is unchanged");
    }

    /// `removesAt` (ADR 0101): absent reads `None` and is not written; set, it round-trips on an ended run and is
    /// refused on a running or cancelling one. `Remove` is a bare tag.
    #[test]
    fn removes_at_belongs_to_ended_runs_and_round_trips() {
        let old = accepted(json!({"input": 1, "status": "done", "output": null}));
        assert_eq!(old.removes_at, None, "a state of an earlier release");
        assert_eq!(serde_json::to_value(&old).unwrap().get("removesAt"), None, "none is not written");
        let at = "2027-01-11T10:00:00Z";
        for ended in [
            json!({"input": 1, "status": "done", "output": null, "removesAt": at}),
            json!({"input": 1, "status": "cancelled", "removesAt": at}),
            json!({"input": 1, "status": "failed", "failure": "why", "removesAt": at}),
        ] {
            let state = accepted(ended.clone());
            assert_eq!(state.removes_at, Some(at.parse().unwrap()), "{ended}");
            let written = serde_json::to_value(&state).unwrap();
            assert_eq!(written["removesAt"], json!(at));
            assert_eq!(decode(written).unwrap(), state, "it round-trips");
        }
        for status in ["running", "cancelling"] {
            refused(json!({"input": 1, "status": status, "removesAt": at}), "only an ended run has a removal time");
        }
        assert_eq!(serde_json::to_value(FlowMsg::Remove).unwrap(), json!({"type": "Remove"}));
        assert_eq!(serde_json::from_value::<FlowMsg>(json!({"type": "Remove"})).unwrap(), FlowMsg::Remove);
    }

    /// `mainFailed`, `failedStep` and `retries` (ADR 0113) are written only when set, and refused where they do not
    /// fit.
    #[test]
    fn what_a_retry_needs_belongs_to_runs_whose_main_code_failed() {
        let failed = || json!({"kind": "stepFailed", "id": "b", "error": "why", "permanent": true});
        let run = |status: &str, more: Value| {
            let mut state = with(status, vec![step("a"), failed()], vec![], vec![]);
            state.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            state
        };
        let state =
            accepted(run("failed", json!({"failure": "why", "mainFailed": true, "failedStep": "b", "retries": 2})));
        let written = serde_json::to_value(&state).unwrap();
        assert_eq!(
            (&written["mainFailed"], &written["failedStep"], &written["retries"]),
            (&json!(true), &json!("b"), &json!(2))
        );
        accepted(run("cancelling", json!({"failure": "why", "failedStep": "b"})));
        accepted(run("failed", json!({"failure": "why", "mainFailed": true})));
        let state = accepted(run("running", json!({"retries": 1, "failedStep": null})));
        assert_eq!((state.main_failed, state.failed_step), (false, None));
        let absent = serde_json::to_value(accepted(running(vec![], vec![]))).unwrap();
        for field in ["mainFailed", "failedStep", "retries"] {
            assert!(absent.get(field).is_none(), "{field} is written only when set");
        }

        refused(run("running", json!({"mainFailed": true})), "only a failed run has `mainFailed`, not a running one");
        let why = "only a run whose main code failed has a failed step";
        refused(run("running", json!({"failedStep": "b"})), why);
        refused(run("cancelling", json!({"failedStep": "b"})), why);
        refused(run("failed", json!({"failure": "cleanup: why", "failedStep": "b"})), why);
        let main = |step: &str| json!({"failure": "why", "mainFailed": true, "failedStep": step});
        refused(run("failed", main("a")), "the failed step `a` is no failed step of the journal");
        refused(run("failed", main("c")), "the failed step `c` is no failed step of the journal");
    }

    /// Scenarios: A run that ended before, and A running run with an end (ADR 0106). `endedAt`: absent reads `None`
    /// and is not written, on every end; set, it round-trips on an ended run and is refused on a running or cancelling
    /// one.
    #[test]
    fn ended_at_belongs_to_ended_runs_and_round_trips() {
        let at = "2027-01-11T10:00:00Z";
        for ended in [
            json!({"input": 1, "status": "done", "output": null}),
            json!({"input": 1, "status": "cancelled"}),
            json!({"input": 1, "status": "failed", "failure": "why"}),
        ] {
            let old = accepted(ended.clone());
            assert_eq!(old.ended_at, None, "a run that ended before: {ended}");
            assert_eq!(serde_json::to_value(&old).unwrap().get("endedAt"), None, "none is not written");
            let mut timed = ended;
            timed["endedAt"] = json!(at);
            let state = accepted(timed);
            assert_eq!(state.ended_at, Some(at.parse().unwrap()));
            let written = serde_json::to_value(&state).unwrap();
            assert_eq!(written["endedAt"], json!(at));
            assert_eq!(decode(written).unwrap(), state, "it round-trips");
        }
        for status in ["running", "cancelling"] {
            refused(json!({"input": 1, "status": status, "endedAt": at}), "only an ended run has an end time");
        }
        let fresh = serde_json::to_value(FlowState::<Value>::new(json!(1))).unwrap();
        assert_eq!(fresh.get("endedAt"), None, "a new state is unchanged");
    }

    /// Scenario: Unknown or reused request.
    #[test]
    fn a_wait_names_unique_earlier_requests_of_its_journal() {
        let r = |id: &str, m: &str| request(id, m);
        for (journal, why) in [
            (vec![open("w", &["m1"], "all")], "names m1, no earlier request"),
            (vec![send("s", "m1"), open("w", &["m1"], "all")], "no earlier request"),
            (vec![open("w", &["m1"], "all"), r("r", "m1")], "no earlier request"),
            (vec![r("r", "m1"), open("w", &["m1", "m1"], "all")], "names the request m1 twice"),
            (
                vec![r("r", "m1"), r("q", "m2"), open("w", &["m1"], "all"), open("v", &["m2"], "all")],
                "follows the open",
            ),
            (
                vec![r("r", "m1"), closed("w", &["m1"], "all", "received", &["m1"]), open("v", &["m1"], "all")],
                "names the request m1 of another wait",
            ),
            (vec![json!({"kind": "wait", "id": "w", "requests": [], "mode": "all"})], "1 through 100 requests"),
        ] {
            refused(running(journal, vec![reply("m1")]), why);
        }
        let many: Vec<Value> = (0..101).map(|i| r(&format!("r{i}"), &format!("m{i}"))).collect();
        let names: Vec<String> = (0..101).map(|i| format!("m{i}")).collect();
        let mut journal = many.clone();
        journal.push(json!({"kind": "wait", "id": "w", "requests": names, "mode": "all"}));
        refused(running(journal, vec![]), "1 through 100 requests, had 101");
        let mut journal = many[..100].to_vec();
        journal.push(json!({"kind": "wait", "id": "w", "requests": names[..100], "mode": "all"}));
        accepted(running(journal, vec![]));
        refused(with("cancelling", vec![], vec![], vec![open("w", &["m1"], "all")]), "no earlier request");
        let sleep = json!({"kind": "sleep", "id": "after", "until": "2026-11-14T00:00:00Z"});
        for (successor, kind) in [
            (step("after"), "step"),
            (sleep, "sleep"),
            (send("after", "m9"), "send"),
            (request("after", "m9"), "request"),
        ] {
            let why = format!("{kind} `after` of the journal follows the open wait `w`");
            refused(running(vec![r("r", "m1"), open("w", &["m1"], "all"), successor.clone()], vec![]), &why);
            let cleanup = vec![r("c", "c1"), open("w", &["c1"], "all"), successor];
            let why = format!("{kind} `after` of the cleanup journal follows the open wait `w`");
            refused(with("cancelling", vec![], vec![], cleanup), &why);
        }
        refused(with("cancelling", vec![open("w", &["c1"], "all")], vec![], vec![r("c", "c1")]), "no earlier request");
    }

    /// Scenario: Cleanup consumes an interrupted request.
    #[test]
    fn cleanup_may_wait_only_for_main_requests_no_closed_main_wait_names() {
        let main = vec![request("r", "m1"), request("q", "m2"), open("w", &["m1", "m2"], "all")];
        for status in ["cancelling", "cancelled"] {
            accepted(with(
                status,
                main.clone(),
                vec![reply("m1")],
                vec![closed("cw", &["m1"], "all", "received", &["m1"])],
            ));
            let partial = closed("cw", &["m1", "m2"], "all", "timedOut", &["m1"]);
            accepted(with(status, main.clone(), vec![reply("m1")], vec![partial]));
        }
        accepted(with("cancelling", main.clone(), vec![], vec![open("cw", &["m2"], "all")]));
        let unwaited = vec![request("r", "m1")];
        accepted(with("cancelling", unwaited, vec![], vec![open("cw", &["m1"], "all")]));
        let done = vec![request("r", "m1"), closed("w", &["m1"], "all", "received", &["m1"])];
        refused(
            with("cancelling", done, vec![reply("m1")], vec![open("cw", &["m1"], "all")]),
            "names m1, a request a closed main wait names",
        );
        let twice = vec![open("cw", &["m1"], "all"), open("cv", &["m1"], "all")];
        refused(with("cancelling", main, vec![], twice), "follows the open wait");
    }

    /// Scenario: Invalid outcome; and Partial timeout and interrupted main wait.
    #[test]
    fn a_closed_wait_selects_kept_replies_in_request_order() {
        let asked = || vec![request("a", "m1"), request("b", "m2"), request("c", "m3")];
        let all = ["m1", "m2", "m3"];
        let replies = || vec![reply("m1"), reply("m2"), reply("m3")];
        let case = |wait: Value| {
            let mut journal = asked();
            journal.push(wait);
            running(journal, replies())
        };
        for wait in [
            closed("w", &all, "all", "received", &all),
            closed("w", &all, "first", "received", &["m2"]),
            closed("w", &all, "all", "timedOut", &["m1", "m3"]),
            closed("w", &all, "all", "timedOut", &[]),
            closed("w", &all, "first", "timedOut", &[]),
        ] {
            accepted(case(wait));
        }
        let mut selecting = open("w", &all, "all");
        selecting["received"] = json!(["m1"]);
        for (wait, why) in [
            (selecting, "is open but selects replies"),
            (closed("w", &all, "all", "received", &["m1", "m2"]), "selects 2 of 3"),
            (closed("w", &all, "first", "received", &["m1", "m2"]), "selects 2 of 3"),
            (closed("w", &all, "first", "received", &[]), "selects 0 of 3"),
            (closed("w", &all, "all", "timedOut", &all), "selects 3 of 3"),
            (closed("w", &all, "first", "timedOut", &["m1"]), "selects 1 of 3"),
            (closed("w", &all, "all", "received", &["m2", "m1", "m3"]), "out of the order"),
            (closed("w", &all, "all", "timedOut", &["m1", "m1"]), "out of the order of its requests, or twice"),
            (closed("w", &["m1"], "all", "timedOut", &["m2"]), "selects m2, which it does not name"),
        ] {
            refused(case(wait), why);
        }
        let mut journal = asked();
        journal.push(closed("w", &all, "all", "received", &all));
        refused(running(journal, vec![reply("m1"), reply("m2")]), "selects m3, whose reply the run does not keep");
        let mut no_deadline = closed("w", &all, "all", "timedOut", &[]);
        no_deadline["until"] = Value::Null;
        refused(case(no_deadline), "timed out with no deadline");
    }
}

#[cfg(test)]
mod send_tests {
    //! Step::send without a runner: what it latches, what it converts and when, and its replay.

    use std::borrow::Cow;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::{Arc, Mutex};

    use super::block_on;
    use super::*;
    use serde::{Deserializer, Serializer};
    use serde_json::json;

    /// The user-code boundaries of a new send, in the order a send reaches them.
    const POINTS: [&str; 5] = ["target", "address", "message", "encode", "state"];

    /// Counts each conversion of a send's arguments, and panics or fails at a planned one.
    #[derive(Default)]
    struct Counters {
        hits: Mutex<Vec<&'static str>>,
        panic_at: Mutex<Option<&'static str>>,
        fail_at: Mutex<Option<&'static str>>,
    }

    impl Counters {
        fn hit(&self, point: &'static str) -> Result<(), String> {
            self.hits.lock().unwrap().push(point);
            if *self.panic_at.lock().unwrap() == Some(point) {
                panic!("{point} panicked");
            }
            if *self.fail_at.lock().unwrap() == Some(point) {
                return Err(format!("{point} failed"));
            }
            Ok(())
        }

        fn hits(&self) -> Vec<&'static str> {
            self.hits.lock().unwrap().clone()
        }
    }

    /// A ref of `jobs` whose serialization, and so its address, is counted.
    #[derive(Clone)]
    struct Job {
        name: String,
        counters: Arc<Counters>,
    }

    impl Serialize for Job {
        fn serialize<Z: Serializer>(&self, s: Z) -> Result<Z::Ok, Z::Error> {
            self.counters.hit("address").map_err(serde::ser::Error::custom)?;
            s.serialize_str(&self.name)
        }
    }

    impl<'de> Deserialize<'de> for Job {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            Ok(Job { name: String::deserialize(d)?, counters: Arc::default() })
        }
    }

    impl ActorRef for Job {
        const TYPE: &'static str = "jobs";
        type Message = JobMsg;
    }

    /// A field whose serialization is counted.
    struct Counted(Arc<Counters>);

    impl Serialize for Counted {
        fn serialize<Z: Serializer>(&self, s: Z) -> Result<Z::Ok, Z::Error> {
            self.0.hit("encode").map_err(serde::ser::Error::custom)?;
            s.serialize_u32(3)
        }
    }

    impl<'de> Deserialize<'de> for Counted {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            u32::deserialize(d).map(|_| Counted(Arc::default()))
        }
    }

    impl JsonSchema for Counted {
        fn schema_name() -> Cow<'static, str> {
            "Counted".into()
        }

        fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
            schemars::json_schema!({"type": "integer"})
        }
    }

    #[derive(Serialize, Deserialize, JsonSchema)]
    #[serde(tag = "type")]
    enum JobMsg {
        Start { size: Counted },
        Ask { size: Counted, reply: ReplyTo<u32> },
    }

    /// A message argument whose conversion is counted.
    struct Start(Arc<Counters>);

    impl From<Start> for JobMsg {
        fn from(start: Start) -> Self {
            start.0.hit("message").unwrap();
            JobMsg::Start { size: Counted(start.0) }
        }
    }

    /// An initial state whose serialization is counted.
    struct Initial(Arc<Counters>);

    impl Serialize for Initial {
        fn serialize<Z: Serializer>(&self, s: Z) -> Result<Z::Ok, Z::Error> {
            self.0.hit("state").map_err(serde::ser::Error::custom)?;
            json!({"size": 3}).serialize(s)
        }
    }

    /// A target argument whose conversion is counted: a child create of the job with its initial state.
    struct To<'a>(&'a Job, &'a Initial);

    impl<'a> From<To<'a>> for Target<'a, Job, Initial> {
        fn from(to: To<'a>) -> Self {
            to.0.counters.hit("target").unwrap();
            Target::child(to.0, to.1)
        }
    }

    fn execution(journal: Vec<JournalEntry>) -> Step {
        let now = time::parse_instant("2026-11-14T00:00:00Z").unwrap();
        Step::new(journal, &ActorAddress::parse("test.flow/k").unwrap(), now)
    }

    fn job(counters: &Arc<Counters>) -> Job {
        Job { name: "j1".into(), counters: counters.clone() }
    }

    fn saved_send(id: &str, reply: bool) -> JournalEntry {
        JournalEntry::Send {
            id: id.into(),
            to: ActorAddress::parse("jobs/elsewhere").unwrap(),
            message: MessageId::new("m-saved").unwrap(),
            create: None,
            reply,
            on_cancel: None,
            at: None,
        }
    }

    /// Calls the counted send `id` in `step` with `counters` and returns whether it suspended.
    fn send(step: &mut Step, id: &str, counters: &Arc<Counters>) -> bool {
        let (job, initial) = (job(counters), Initial(counters.clone()));
        block_on(step.send(id, To(&job, &initial), Start(counters.clone()))).is_err()
    }

    fn latched(step: &Step) -> String {
        match &step.latch {
            None => "none".to_owned(),
            Some(Latch::InProgress(kind, id)) => format!("in progress {kind} {id}"),
            Some(Latch::New(entry, _)) => format!("new {}", entry.id()),
            Some(Latch::Waiting(until)) => format!("waiting {}", time::format_instant(*until)),
            Some(Latch::Close(index, outcome, selected)) => {
                let selected: Vec<&str> = selected.iter().map(MessageId::as_str).collect();
                format!("close {index} {outcome:?} [{}]", selected.join(","))
            }
            Some(Latch::Parked) => "parked".to_owned(),
            Some(Latch::Again(entry, _)) => format!("again {}", entry.id()),
            Some(Latch::Calls(called, _)) => format!("{} calls", called.len()),
            Some(Latch::Signal(index, _)) => format!("signal {index}"),
            Some(Latch::Permanent(reason)) => format!("permanent {reason}"),
        }
    }

    /// Scenario: Create and send, as far as the step goes.
    #[test]
    fn a_new_send_converts_in_order_and_latches_its_entry_and_outbox() {
        let counters = Arc::new(Counters::default());
        let mut step = execution(vec![]);
        assert!(send(&mut step, "start", &counters), "a new send suspends");
        assert_eq!(counters.hits(), POINTS, "each conversion once, in order");
        let Some(Latch::New(
            JournalEntry::Send { id, to, message, create, reply, on_cancel: None, at: None },
            Some(outbox),
        )) = &step.latch
        else {
            panic!("{}", latched(&step));
        };
        assert_eq!((id.as_str(), to.as_str(), *create, *reply), ("start", "jobs/j1", Some(CreateKind::Child), false));
        assert_eq!((outbox.message_type.as_str(), &outbox.payload), ("Start", &json!({"size": 3})));
        assert_eq!(outbox.state, Some(json!({"size": 3})));
        let first = message.clone();
        let mut again = execution(vec![]);
        send(&mut again, "start", &Arc::default());
        let Some(Latch::New(JournalEntry::Send { message, .. }, _)) = &again.latch else { panic!() };
        assert_ne!(message, &first, "a fresh message id each time");

        let mut plain = execution(vec![]);
        let counters = Arc::new(Counters::default());
        let target = job(&counters);
        assert!(block_on(plain.send("plain", &target, Start(counters.clone()))).is_err());
        let Some(Latch::New(JournalEntry::Send { create: None, .. }, Some(outbox))) = &plain.latch else {
            panic!("{}", latched(&plain));
        };
        assert!(outbox.state.is_none(), "no create, no initial state");
        assert_eq!(counters.hits(), ["address", "message", "encode"]);
    }

    /// Scenario: Proposed arguments change after commit.
    #[test]
    fn a_replayed_send_converts_nothing_and_keeps_its_saved_destination() {
        for point in POINTS {
            let counters = Arc::new(Counters::default());
            *counters.panic_at.lock().unwrap() = Some(point);
            let mut step = execution(vec![saved_send("start", false)]);
            assert!(!send(&mut step, "start", &counters), "{point}: replayed");
            assert!(counters.hits().is_empty(), "{point}: no conversion on replay");
            assert_eq!((latched(&step), step.cursor), ("none".to_owned(), 1), "{point}");
            assert_eq!(step.journal[0], saved_send("start", false), "the saved destination stays");
        }
    }

    /// Scenario: Latch and unpolled future.
    #[test]
    fn an_earlier_latch_or_an_unpolled_send_converts_nothing() {
        let counters = Arc::new(Counters::default());
        let mut step = execution(vec![]);
        step.latch = Some(Latch::InProgress("step", "a".to_owned()));
        assert!(send(&mut step, "start", &counters));
        assert_eq!(latched(&step), "in progress step a");
        assert!(counters.hits().is_empty() && step.seen.is_empty());

        let mut step = execution(vec![]);
        let (target, initial) = (job(&counters), Initial(counters.clone()));
        drop(step.send("start", To(&target, &initial), Start(counters.clone())));
        assert!(counters.hits().is_empty(), "an unpolled send does nothing");
        assert_eq!((latched(&step), step.seen.len()), ("none".to_owned(), 0));
    }

    /// Scenario: Swallowed suspension.
    #[test]
    fn a_new_send_latch_wins_over_later_helpers() {
        let mut step = execution(vec![]);
        let _ = send(&mut step, "start", &Arc::default());
        let mut invoked = false;
        let caught = block_on(step.run("next", |_key| {
            invoked = true;
            async { Ok::<_, HandlerError>(()) }
        }));
        assert!(caught.is_err() && !invoked);
        let later = Arc::new(Counters::default());
        assert!(send(&mut step, "other", &later));
        assert!(block_on(step.sleep("nap", Duration::ZERO)).is_err());
        assert!(later.hits().is_empty());
        assert_eq!(latched(&step), "new start", "one outbox, one new entry");
    }

    /// Scenario: Caught conversion panic.
    #[test]
    fn a_caught_panic_at_each_conversion_leaves_the_send_in_progress() {
        for (at, point) in POINTS.iter().enumerate() {
            let counters = Arc::new(Counters::default());
            *counters.panic_at.lock().unwrap() = Some(point);
            let mut step = execution(vec![]);
            let panicked = catch_unwind(AssertUnwindSafe(|| send(&mut step, "start", &counters)));
            assert!(panicked.is_err(), "{point}");
            assert_eq!(counters.hits(), POINTS[..=at], "{point}: nothing after the panic");
            assert_eq!(latched(&step), "in progress send start", "{point}");
            let later = Arc::new(Counters::default());
            assert!(send(&mut step, "other", &later), "{point}");
            let mut invoked = false;
            let _ = block_on(step.run("next", |_key| {
                invoked = true;
                async { Ok::<_, HandlerError>(()) }
            }));
            assert!(later.hits().is_empty() && !invoked, "{point}: no later helper runs");
            assert_eq!(latched(&step), "in progress send start", "{point}");
        }
    }

    #[test]
    fn a_failed_conversion_or_a_self_target_is_permanent() {
        for (point, why) in [
            ("address", "the target of send `start` has no address"),
            ("encode", "the message of send `start` does not encode"),
            ("state", "the initial state of send `start` does not encode"),
        ] {
            let counters = Arc::new(Counters::default());
            *counters.fail_at.lock().unwrap() = Some(point);
            let mut step = execution(vec![]);
            assert!(send(&mut step, "start", &counters));
            assert!(latched(&step).starts_with(&format!("permanent {why}")), "{point}: {}", latched(&step));
        }

        struct Myself;
        impl Flow for Myself {
            const TYPE: &'static str = "test.flow";
            type Input = ();
            type Output = ();
            async fn run(&self, _step: &mut Step, _input: ()) -> HandlerResult {
                Ok(())
            }
        }
        let mut step = execution(vec![]);
        let me = FlowRun::<Myself>::named("k");
        assert!(
            block_on(step.send("loop", Target::create(&me, &FlowState::<()>::new(())), FlowMsg::Continue)).is_err()
        );
        assert!(latched(&step).contains("send `loop` names the run itself, test.flow/k"), "{}", latched(&step));
        let mut step = execution(vec![]);
        let other = FlowRun::<Myself>::named("other");
        assert!(block_on(step.send("sibling", &other, FlowMsg::Continue)).is_err());
        assert_eq!(latched(&step), "new sibling", "another run of the same type is no self target");
    }

    /// Scenario: A pin without a create, as far as the step goes; and a pin goes in the outbox, not the entry.
    #[test]
    fn a_pin_goes_in_the_outbox_and_needs_a_create() {
        let node = NodeId::new("host-a").unwrap();
        let counters = Arc::new(Counters::default());
        let (target, initial) = (job(&counters), Initial(counters.clone()));
        let mut step = execution(vec![]);
        let to = Target::child(&target, &initial).pinned_to(node.clone());
        assert!(block_on(step.send("start", to, Start(counters.clone()))).is_err());
        let Some(Latch::New(JournalEntry::Send { create, .. }, Some(outbox))) = &step.latch else {
            panic!("{}", latched(&step));
        };
        assert_eq!((*create, outbox.options.pinned_to.as_ref()), (Some(CreateKind::Child), Some(&node)));

        let counters = Arc::new(Counters::default());
        let target = job(&counters);
        let mut step = execution(vec![]);
        assert!(block_on(step.send("go", Target::existing(&target).pinned_to(node), Start(counters.clone()))).is_err());
        assert!(
            latched(&step).starts_with("permanent send `go` pins a target it does not create"),
            "{}",
            latched(&step)
        );
        assert_eq!(counters.hits(), ["address"], "refused before the message is built");
    }

    /// Scenario: Replay misuse.
    #[test]
    fn ids_kinds_requests_and_capacity_are_checked_before_any_conversion() {
        let journal_full: Vec<JournalEntry> =
            (0..1000).map(|i| JournalEntry::Step { id: format!("s{i}"), result: Value::Null, at: None }).collect();
        let cases: Vec<(Vec<JournalEntry>, &str, &str)> = vec![
            (vec![], "a b", "a step id is"),
            (
                vec![JournalEntry::Step { id: "start".into(), result: Value::Null, at: None }],
                "start",
                "journal holds step",
            ),
            (vec![saved_send("other", false)], "start", "calls send `start` where its journal holds send `other`"),
            (vec![saved_send("start", true)], "start", "holds request `start` at entry 1: changed flow code"),
        ];
        for (journal, id, why) in cases {
            let counters = Arc::new(Counters::default());
            let mut step = execution(journal);
            assert!(send(&mut step, id, &counters));
            assert!(latched(&step).contains(why), "{id}: {}", latched(&step));
            assert!(counters.hits().is_empty(), "{id}");
        }
        let mut step = execution(vec![saved_send("start", false)]);
        assert!(!send(&mut step, "start", &Arc::default()));
        assert!(send(&mut step, "start", &Arc::default()));
        assert!(latched(&step).contains("calls the id `start` twice"), "{}", latched(&step));

        let mut step = execution(journal_full);
        for i in 0..1000 {
            block_on(step.run(&format!("s{i}"), |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
        }
        let counters = Arc::new(Counters::default());
        assert!(send(&mut step, "start", &counters));
        assert!(latched(&step).contains("send `start` would be entry 1001"), "{}", latched(&step));
        assert!(counters.hits().is_empty());
    }

    // Requests (flow-reply-waits): the same boundaries as a send, with the builder in place of the message's conversion.

    /// The user-code boundaries of a new request, in the order a request reaches them.
    const REQUEST_POINTS: [&str; 5] = ["target", "address", "build", "encode", "state"];

    /// Calls the counted request `id` in `step`, whose builder is counted too: its handle on replay, `None` when it
    /// suspended.
    fn request(step: &mut Step, id: &str, counters: &Arc<Counters>) -> Option<Request<u32>> {
        let (job, initial) = (job(counters), Initial(counters.clone()));
        let build = |reply| {
            counters.hit("build").unwrap();
            JobMsg::Ask { size: Counted(counters.clone()), reply }
        };
        block_on(step.request(id, To(&job, &initial), build)).ok()
    }

    /// Scenario: Typed creation and send, as far as the step goes.
    #[test]
    fn a_new_request_builds_its_route_in_order_and_latches_a_request_entry() {
        let counters = Arc::new(Counters::default());
        let mut step = execution(vec![]);
        assert!(request(&mut step, "ask", &counters).is_none(), "a new request suspends");
        assert_eq!(counters.hits(), REQUEST_POINTS, "each conversion once, in order");
        let Some(Latch::New(
            JournalEntry::Send { id, to, message, create, reply, on_cancel: None, at: None },
            Some(outbox),
        )) = &step.latch
        else {
            panic!("{}", latched(&step));
        };
        assert_eq!((id.as_str(), to.as_str(), *create, *reply), ("ask", "jobs/j1", Some(CreateKind::Child), true));
        let route = json!({"run": "test.flow/k", "request": message.as_str()});
        assert_eq!((outbox.message_type.as_str(), &outbox.payload), ("Ask", &json!({"size": 3, "reply": route})));
        assert_eq!(outbox.state, Some(json!({"size": 3})));

        let mut plain = execution(vec![]);
        let target = job(&counters);
        let asked =
            block_on(plain.request("plain", &target, |reply| JobMsg::Ask { size: Counted(Arc::default()), reply }));
        assert!(asked.is_err());
        let Some(Latch::New(JournalEntry::Send { create: None, reply: true, .. }, Some(outbox))) = &plain.latch else {
            panic!("{}", latched(&plain));
        };
        assert!(outbox.state.is_none());
    }

    /// Scenario: Replay and first latch, of a saved request.
    #[test]
    fn a_replayed_request_returns_its_saved_id_and_converts_nothing() {
        for point in REQUEST_POINTS {
            let counters = Arc::new(Counters::default());
            *counters.panic_at.lock().unwrap() = Some(point);
            let mut step = execution(vec![saved_send("ask", true)]);
            let handle = request(&mut step, "ask", &counters).expect("replayed");
            assert_eq!(handle.id().as_str(), "m-saved", "{point}");
            assert_eq!(format!("{:?}", handle.clone()), r#"Request("m-saved")"#);
            assert!(counters.hits().is_empty(), "{point}: no conversion and no builder on replay");
            assert_eq!((latched(&step), step.cursor), ("none".to_owned(), 1), "{point}");
        }
        let counters = Arc::new(Counters::default());
        let mut step = execution(vec![saved_send("ask", false)]);
        assert!(request(&mut step, "ask", &counters).is_none());
        let why = "calls request `ask` where its journal holds send `ask` at entry 1: changed flow code";
        assert!(latched(&step).contains(why), "{}", latched(&step));
        assert!(counters.hits().is_empty(), "a plain send is no request");
    }

    /// Scenario: Replay and first latch, of an earlier latch and an unpolled request.
    #[test]
    fn an_earlier_latch_or_an_unpolled_request_builds_nothing() {
        let counters = Arc::new(Counters::default());
        let mut step = execution(vec![]);
        step.latch = Some(Latch::InProgress("step", "a".to_owned()));
        assert!(request(&mut step, "ask", &counters).is_none());
        assert_eq!(latched(&step), "in progress step a");
        assert!(counters.hits().is_empty() && step.seen.is_empty());

        let mut step = execution(vec![]);
        let (target, initial) = (job(&counters), Initial(counters.clone()));
        let build = |reply| {
            counters.hit("build").unwrap();
            JobMsg::Ask { size: Counted(counters.clone()), reply }
        };
        drop(step.request("ask", To(&target, &initial), build));
        assert!(counters.hits().is_empty(), "an unpolled request does nothing");
        assert_eq!((latched(&step), step.seen.len()), ("none".to_owned(), 0));

        let mut step = execution(vec![]);
        assert!(request(&mut step, "ask", &Arc::default()).is_none());
        let later = Arc::new(Counters::default());
        assert!(request(&mut step, "other", &later).is_none());
        assert!(send(&mut step, "more", &later));
        assert!(later.hits().is_empty());
        assert_eq!(latched(&step), "new ask", "the first latch wins");
    }

    /// A saved request that a retry sends again is built like a new one, with the route it had, and only for the target
    /// it had.
    #[test]
    fn a_request_to_send_again_keeps_its_id_and_its_target() {
        for (to, known) in [("jobs/j1", true), ("jobs/elsewhere", false)] {
            let mut saved = saved_send("ask", true);
            let JournalEntry::Send { to: before, .. } = &mut saved else { panic!() };
            *before = ActorAddress::parse(to).unwrap();
            let counters = Arc::new(Counters::default());
            let mut step = execution(vec![saved]);
            step.again.insert(MessageId::new("m-saved").unwrap());
            assert!(request(&mut step, "ask", &counters).is_none(), "it suspends");
            assert_eq!(counters.hits(), REQUEST_POINTS);
            if let Some(Latch::Again(JournalEntry::Send { message, .. }, outbox)) = &step.latch {
                assert!(known);
                assert_eq!(message.as_str(), "m-saved");
                assert_eq!(outbox.payload["reply"], json!({"run": "test.flow/k", "request": "m-saved"}));
                assert_eq!(outbox.state, Some(json!({"size": 3})));
            } else {
                assert!(!known);
                let why = "request `ask` went to jobs/elsewhere, which failed, and the code now names jobs/j1";
                assert!(latched(&step).contains(why), "{}", latched(&step));
            }
        }
    }

    /// Scenario: Request misuse and panic, of a caught panic.
    #[test]
    fn a_caught_panic_at_each_point_of_a_request_leaves_it_in_progress() {
        for (at, point) in REQUEST_POINTS.iter().enumerate() {
            let counters = Arc::new(Counters::default());
            *counters.panic_at.lock().unwrap() = Some(point);
            let mut step = execution(vec![]);
            let panicked = catch_unwind(AssertUnwindSafe(|| request(&mut step, "ask", &counters)));
            assert!(panicked.is_err(), "{point}");
            assert_eq!(counters.hits(), REQUEST_POINTS[..=at], "{point}: nothing after the panic");
            assert_eq!(latched(&step), "in progress request ask", "{point}");
            let later = Arc::new(Counters::default());
            assert!(request(&mut step, "other", &later).is_none(), "{point}");
            assert!(later.hits().is_empty(), "{point}: no later helper runs");
            assert_eq!(latched(&step), "in progress request ask", "{point}");
        }
    }

    /// Scenario: Request misuse and panic: failed conversions, self targets, ids and capacity.
    #[test]
    fn request_misuse_is_permanent_and_checked_before_any_builder() {
        for (point, why) in [
            ("address", "the target of request `ask` has no address"),
            ("encode", "the message of request `ask` does not encode"),
            ("state", "the initial state of request `ask` does not encode"),
        ] {
            let counters = Arc::new(Counters::default());
            *counters.fail_at.lock().unwrap() = Some(point);
            let mut step = execution(vec![]);
            assert!(request(&mut step, "ask", &counters).is_none());
            assert!(latched(&step).starts_with(&format!("permanent {why}")), "{point}: {}", latched(&step));
        }

        struct Myself;
        impl Flow for Myself {
            const TYPE: &'static str = "test.flow";
            type Input = ();
            type Output = ();
            async fn run(&self, _step: &mut Step, _input: ()) -> HandlerResult {
                Ok(())
            }
        }
        let mut step = execution(vec![]);
        let me = FlowRun::<Myself>::named("k");
        let mut built = false;
        let asked = block_on(step.request("loop", &me, |_: ReplyTo<()>| {
            built = true;
            FlowMsg::Continue
        }));
        assert!(asked.is_err() && !built, "a self target is refused before the builder");
        assert!(latched(&step).contains("request `loop` names the run itself, test.flow/k"), "{}", latched(&step));

        let cases: Vec<(Vec<JournalEntry>, &str, &str)> = vec![
            (vec![], "a b", "a step id is"),
            (vec![JournalEntry::Step { id: "ask".into(), result: Value::Null, at: None }], "ask", "journal holds step"),
            (vec![saved_send("other", true)], "ask", "calls request `ask` where its journal holds request `other`"),
        ];
        for (journal, id, why) in cases {
            let counters = Arc::new(Counters::default());
            let mut step = execution(journal);
            assert!(request(&mut step, id, &counters).is_none());
            assert!(latched(&step).contains(why), "{id}: {}", latched(&step));
            assert!(counters.hits().is_empty(), "{id}");
        }
        let mut step = execution(vec![saved_send("ask", true)]);
        assert!(request(&mut step, "ask", &Arc::default()).is_some());
        assert!(request(&mut step, "ask", &Arc::default()).is_none());
        assert!(latched(&step).contains("calls the id `ask` twice"), "{}", latched(&step));

        let mut journal: Vec<JournalEntry> =
            (0..999).map(|i| JournalEntry::Step { id: format!("s{i}"), result: Value::Null, at: None }).collect();
        journal.push(saved_send("last", true));
        let mut step = execution(journal);
        for i in 0..999 {
            block_on(step.run(&format!("s{i}"), |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
        }
        assert!(request(&mut step, "last", &Arc::default()).is_some(), "entry 1000 replays");
        let counters = Arc::new(Counters::default());
        assert!(request(&mut step, "ask", &counters).is_none());
        assert!(latched(&step).contains("request `ask` would be entry 1001"), "{}", latched(&step));
        assert!(counters.hits().is_empty());
    }

    /// A reply value whose serialization fails.
    struct Unencodable;

    impl Serialize for Unencodable {
        fn serialize<Z: Serializer>(&self, _: Z) -> Result<Z::Ok, Z::Error> {
            Err(serde::ser::Error::custom("no reply"))
        }
    }

    fn route<T>() -> ReplyTo<T> {
        ReplyTo::new(ActorAddress::parse("test.flow/k").unwrap(), MessageId::new("m1").unwrap())
    }

    fn nested(depth: usize) -> Value {
        (0..depth).fold(Value::Null, |inner, _| Value::Array(vec![inner]))
    }

    /// Scenario: Value boundaries, of the helper's checks before anything is buffered.
    #[test]
    fn a_reply_is_encoded_and_checked_before_it_is_sent() {
        let (run, encoded) = route::<Value>().encode(&Value::Null).unwrap();
        assert_eq!((run.as_str(), encoded.message_type.as_str()), ("test.flow/k", "Reply"));
        assert_eq!(encoded.payload, json!({"request": "m1", "value": null}));
        assert!(route::<Value>().encode(&nested(MAX_RESULT_DEPTH)).is_ok());
        for (value, why) in [
            (nested(MAX_RESULT_DEPTH + 1), "more than 61"),
            (nested(MAX_RESULT_DEPTH + 2), "more than 61"),
            (json!("a\0b"), "NUL"),
            (json!({"k\0": 1}), "NUL"),
        ] {
            match route::<Value>().encode(&value) {
                Err(TurnError::Invalid(reason)) => assert!(reason.contains(why), "{reason}"),
                other => panic!("{other:?} for {why}"),
            }
        }
        match route::<Unencodable>().encode(&Unencodable) {
            Err(TurnError::Invalid(reason)) => assert!(reason.contains("does not encode: no reply"), "{reason}"),
            other => panic!("{other:?}"),
        }
    }

    /// Scenario: Stable schema, of the route's traits: none needs anything of `T`.
    #[test]
    fn a_route_is_the_same_whatever_its_reply_type() {
        struct Opaque;
        let (a, b) = (route::<Opaque>(), route::<Opaque>().clone());
        assert_eq!(a, b);
        assert_eq!(format!("{a:?}"), r#"ReplyTo { run: "test.flow/k", request: "m1" }"#);
        assert_eq!(serde_json::to_value(&a).unwrap(), json!({"run": "test.flow/k", "request": "m1"}));
        let back: ReplyTo<Opaque> =
            serde_json::from_value(json!({"run": "test.flow/k", "request": "m1", "other": true})).unwrap();
        assert_eq!(back, a, "unknown fields are ignored");
        assert!(serde_json::from_value::<ReplyTo<Opaque>>(json!({"run": "test.flow/k"})).is_err());
        assert!(serde_json::from_value::<ReplyTo<Opaque>>(json!({"request": "m1"})).is_err());
        let schema = |s: schemars::Schema| serde_json::to_value(s).unwrap();
        assert_eq!(
            schema(schemars::schema_for!(ReplyTo<String>)),
            schema(schemars::schema_for!(ReplyTo<u64>)),
            "one schema for every T"
        );
    }
}

#[cfg(test)]
mod sleep_tests {
    use super::block_on;
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn at(text: &str) -> Timestamp {
        time::parse_instant(text).unwrap()
    }

    fn execution(journal: Vec<JournalEntry>, now: Timestamp) -> Step {
        Step::new(journal, &ActorAddress::parse("test.flow/k").unwrap(), now)
    }

    fn saved_sleep(id: &str, until: &str) -> JournalEntry {
        JournalEntry::Sleep { id: id.to_owned(), until: at(until), at: None }
    }

    fn saved_step(id: &str) -> JournalEntry {
        JournalEntry::Step { id: id.to_owned(), result: Value::Null, at: None }
    }

    /// What the execution latched, as text.
    fn latched(step: &Step) -> String {
        match &step.latch {
            None => "none".to_owned(),
            Some(Latch::InProgress(kind, id)) => format!("in progress {kind} {id}"),
            Some(Latch::New(entry, _)) => format!("new {}", serde_json::to_string(entry).unwrap()),
            Some(Latch::Waiting(until)) => format!("waiting {}", time::format_instant(*until)),
            Some(Latch::Close(index, outcome, selected)) => {
                let selected: Vec<&str> = selected.iter().map(MessageId::as_str).collect();
                format!("close {index} {outcome:?} [{}]", selected.join(","))
            }
            Some(Latch::Parked) => "parked".to_owned(),
            Some(Latch::Again(entry, _)) => format!("again {}", entry.id()),
            Some(Latch::Calls(called, _)) => format!("{} calls", called.len()),
            Some(Latch::Signal(index, _)) => format!("signal {index}"),
            Some(Latch::Permanent(reason)) => format!("permanent {reason}"),
        }
    }

    /// Calls a sleep in `step` and returns whether it suspended.
    fn sleep(step: &mut Step, id: &str, duration: Duration) -> bool {
        block_on(step.sleep(id, duration)).is_err()
    }

    #[test]
    fn a_new_sleep_latches_its_wake_time_rounded_up_to_microseconds() {
        let now = at("2026-11-14T00:00:00Z");
        for (duration, until) in [
            (Duration::ZERO, "2026-11-14T00:00:00Z"),
            (Duration::from_nanos(1), "2026-11-14T00:00:00.000001Z"),
            (Duration::from_nanos(1_001), "2026-11-14T00:00:00.000002Z"),
            (Duration::from_micros(1), "2026-11-14T00:00:00.000001Z"),
            (Duration::from_secs(60), "2026-11-14T00:01:00Z"),
        ] {
            let mut step = execution(vec![], now);
            assert!(sleep(&mut step, "w", duration), "{duration:?}: a new sleep suspends, zero included");
            let expected = format!(r#"new {{"kind":"sleep","id":"w","until":"{until}"}}"#);
            assert_eq!(latched(&step), expected, "{duration:?}");
        }
    }

    #[test]
    fn a_new_sleep_is_bounded_by_max_delay_and_max_instant() {
        let now = at("2026-11-14T00:00:00Z");
        let mut step = execution(vec![], now);
        assert!(sleep(&mut step, "w", MAX_DELAY));
        assert!(latched(&step).starts_with("new "), "MAX_DELAY itself is allowed: {}", latched(&step));
        let mut step = execution(vec![], now);
        sleep(&mut step, "w", MAX_DELAY + Duration::from_nanos(1));
        assert!(latched(&step).contains("longer than the most a sleep may last"), "{}", latched(&step));

        let late = time::sub(MAX_INSTANT, SECOND);
        let mut step = execution(vec![], late);
        sleep(&mut step, "w", SECOND);
        assert_eq!(latched(&step), r#"new {"kind":"sleep","id":"w","until":"9999-12-31T23:59:59.999999Z"}"#);
        for duration in [SECOND + Duration::from_nanos(1), Duration::from_secs(2), MAX_DELAY] {
            let mut step = execution(vec![], late);
            sleep(&mut step, "w", duration);
            assert!(latched(&step).contains("after 9999-12-31T23:59:59.999999Z"), "{duration:?}: {}", latched(&step));
        }
    }

    #[test]
    fn sleep_ids_share_the_step_namespace_and_the_entry_limit() {
        let now = at("2026-11-14T00:00:00Z");
        let mut step = execution(vec![], now);
        sleep(&mut step, "a b", SECOND);
        assert!(latched(&step).contains("a step id is"), "{}", latched(&step));

        let mut step = execution(vec![saved_step("a")], now);
        block_on(step.run("a", |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
        sleep(&mut step, "a", SECOND);
        assert!(latched(&step).contains("calls the id `a` twice"), "{}", latched(&step));

        let full: Vec<JournalEntry> = (0..1000).map(|i| saved_step(&format!("s{i}"))).collect();
        let mut step = execution(full, now);
        for i in 0..1000 {
            block_on(step.run(&format!("s{i}"), |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
        }
        sleep(&mut step, "w", SECOND);
        assert!(latched(&step).contains("sleep `w` would be entry 1001"), "{}", latched(&step));
    }

    #[test]
    fn a_replayed_sleep_waits_for_its_saved_wake_time_whatever_the_duration() {
        let until = "2026-11-14T00:01:00Z";
        for duration in [Duration::ZERO, SECOND, MAX_DELAY + SECOND] {
            let mut step = execution(vec![saved_sleep("w", until)], at("2026-11-14T00:00:59.999999Z"));
            assert!(sleep(&mut step, "w", duration), "{duration:?}: not yet due");
            assert_eq!(latched(&step), format!("waiting {until}"), "{duration:?}");

            for now in [until, "2026-11-15T00:00:00Z"] {
                let mut step = execution(vec![saved_sleep("w", until)], at(now));
                assert!(!sleep(&mut step, "w", duration), "{duration:?} at {now}: elapsed");
                assert_eq!((latched(&step), step.cursor), ("none".to_owned(), 1), "{duration:?} at {now}");
            }
        }
    }

    #[test]
    fn a_sleep_and_a_step_do_not_replay_each_other() {
        let now = at("2026-11-14T00:00:00Z");
        let mut step = execution(vec![saved_step("w")], now);
        sleep(&mut step, "w", SECOND);
        assert!(latched(&step).contains("calls sleep `w` where its journal holds step `w`"), "{}", latched(&step));

        let mut step = execution(vec![saved_sleep("v", "2026-11-13T00:00:00Z")], now);
        sleep(&mut step, "w", SECOND);
        assert!(latched(&step).contains("calls sleep `w` where its journal holds sleep `v`"), "{}", latched(&step));

        let mut step = execution(vec![saved_sleep("w", "2026-11-13T00:00:00Z")], now);
        let mut invoked = false;
        let _ = block_on(step.run("w", |_key| {
            invoked = true;
            async { Ok::<_, HandlerError>(()) }
        }));
        assert!(!invoked);
        assert!(latched(&step).contains("calls step `w` where its journal holds sleep `w`"), "{}", latched(&step));
    }

    #[test]
    fn an_earlier_latch_wins_over_a_sleep_and_a_sleep_latch_over_a_later_step() {
        let now = at("2026-11-14T00:00:00Z");
        let mut step = execution(vec![], now);
        step.latch = Some(Latch::InProgress("step", "a".to_owned()));
        assert!(sleep(&mut step, "w", SECOND));
        assert_eq!(latched(&step), "in progress step a", "an abandoned step stays the outcome");
        assert!(step.seen.is_empty() && step.cursor == 0, "the sleep did nothing");

        for journal in [vec![], vec![saved_sleep("w", "2026-11-15T00:00:00Z")]] {
            let mut step = execution(journal, now);
            assert!(sleep(&mut step, "w", SECOND));
            let before = latched(&step);
            let mut invoked = false;
            let caught = block_on(step.run("next", |_key| {
                invoked = true;
                async { Ok::<_, HandlerError>(()) }
            }));
            assert!(caught.is_err() && !invoked, "{before}: a later step invokes nothing");
            assert!(sleep(&mut step, "again", SECOND));
            assert_eq!(latched(&step), before, "the sleep's latch stays");
        }

        let mut step = execution(vec![], now);
        drop(step.sleep("w", SECOND));
        assert_eq!((latched(&step), step.seen.len()), ("none".to_owned(), 0), "an unpolled sleep does nothing");
    }

    /// Scenario: After a suspension; and replaying while saved entries are ahead.
    #[test]
    fn replaying_holds_ahead_of_saved_entries_and_after_a_suspension_in_the_same_execution() {
        let now = at("2026-11-14T00:00:00Z");
        let mut step = execution(vec![saved_step("a"), saved_sleep("w", "2026-11-13T00:00:00Z")], now);
        assert!(step.replaying(), "two saved entries ahead");
        block_on(step.run("a", |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
        assert!(step.replaying(), "the elapsed sleep is ahead");
        assert!(!sleep(&mut step, "w", SECOND), "elapsed");
        assert!(!step.replaying(), "nothing saved ahead, nothing suspended: a first run of this point");
        assert!(block_on(step.run("b", |_key| async { Ok::<_, HandlerError>(()) })).is_err(), "a new step suspends");
        assert!(step.replaying(), "after a new step");

        let mut step = execution(vec![saved_step("a"), saved_sleep("w", "2026-11-15T00:00:00Z")], now);
        block_on(step.run("a", |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
        assert!(sleep(&mut step, "w", SECOND), "not over");
        assert_eq!(step.cursor, step.journal.len(), "the sleep is the last entry");
        assert!(step.replaying(), "after a sleep not over as the last entry");

        let mut step = execution(vec![], now);
        assert!(!step.replaying(), "a new run");
        assert!(sleep(&mut step, "w", SECOND));
        assert!(step.replaying(), "after a new sleep");
    }
}

#[cfg(test)]
mod wait_tests {
    //! Step::wait without a runner: what it latches for new, open and closed waits, its checks, and its decoding.

    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::block_on;
    use super::*;
    use serde::Deserializer;
    use serde_json::json;

    fn id(text: &str) -> MessageId {
        MessageId::new(text).unwrap()
    }

    fn execution(journal: Vec<JournalEntry>, replies: &[(&str, Value)]) -> Step {
        let now = time::parse_instant("2026-11-14T00:00:00Z").unwrap();
        let mut step = Step::new(journal, &ActorAddress::parse("test.flow/k").unwrap(), now);
        step.replies = replies.iter().map(|(request, value)| (id(request), value.clone())).collect();
        step
    }

    fn request(name: &str, message: &str) -> JournalEntry {
        JournalEntry::Send {
            id: name.into(),
            to: ActorAddress::parse("jobs/j1").unwrap(),
            message: id(message),
            create: None,
            reply: true,
            on_cancel: None,
            at: None,
        }
    }

    fn wait(name: &str, requests: &[&str], outcome: Option<WaitOutcome>) -> JournalEntry {
        let requests: Vec<MessageId> = requests.iter().map(|r| id(r)).collect();
        let received = if outcome.is_some() { requests.clone() } else { Vec::new() };
        JournalEntry::Wait { id: name.into(), requests, mode: WaitMode::All, until: None, outcome, received, at: None }
    }

    fn latched(step: &Step) -> String {
        match &step.latch {
            None => "none".to_owned(),
            Some(Latch::InProgress(kind, id)) => format!("in progress {kind} {id}"),
            Some(Latch::New(entry, outbox)) => {
                format!("new {} {}", serde_json::to_string(entry).unwrap(), outbox.is_some())
            }
            Some(Latch::Waiting(until)) => format!("waiting {}", time::format_instant(*until)),
            Some(Latch::Close(index, outcome, selected)) => {
                let selected: Vec<&str> = selected.iter().map(MessageId::as_str).collect();
                format!("close {index} {outcome:?} [{}]", selected.join(","))
            }
            Some(Latch::Parked) => "parked".to_owned(),
            Some(Latch::Again(entry, _)) => format!("again {}", entry.id()),
            Some(Latch::Calls(called, _)) => format!("{} calls", called.len()),
            Some(Latch::Signal(index, _)) => format!("signal {index}"),
            Some(Latch::Permanent(reason)) => format!("permanent {reason}"),
        }
    }

    /// Replays the request `name` and then waits `wait` for it: the wait's result.
    fn replay_and_wait<T: DeserializeOwned + Send>(step: &mut Step, name: &str, wait: &str) -> Result<T, HandlerError> {
        let handle = block_on(step.request(name, &job(), |_: ReplyTo<T>| Never::Go)).expect("the request replays");
        block_on(step.wait(wait, &handle))
    }

    /// `jobs/j1`.
    #[derive(Clone, Serialize, Deserialize)]
    #[serde(transparent)]
    struct Job(String);

    impl ActorRef for Job {
        const TYPE: &'static str = "jobs";
        type Message = Never;
    }

    fn job() -> Job {
        Job("j1".into())
    }

    /// A message that replay never builds.
    #[derive(Serialize, Deserialize, JsonSchema)]
    #[serde(tag = "type")]
    enum Never {
        Go,
    }

    /// Scenario: Wait before reply; and Reply before wait, as far as the step goes.
    #[test]
    fn a_new_wait_latches_an_open_entry_or_a_closed_one_when_the_reply_is_kept() {
        let mut step = execution(vec![request("ask", "m1")], &[]);
        assert!(replay_and_wait::<Value>(&mut step, "ask", "done").is_err(), "a new wait suspends");
        assert_eq!(
            latched(&step),
            r#"new {"kind":"wait","id":"done","requests":["m1"],"mode":"all","until":null,"outcome":null,"received":[]} false"#
        );

        let mut step = execution(vec![request("ask", "m1")], &[("m1", json!(7))]);
        assert!(replay_and_wait::<Value>(&mut step, "ask", "done").is_err(), "a closed new wait suspends too");
        let closed = r#"{"kind":"wait","id":"done","requests":["m1"],"mode":"all","until":null,"outcome":"received","received":["m1"]}"#;
        assert_eq!(latched(&step), format!("new {closed} false"));
    }

    /// Replay never reads `at` (ADR 0093): a journal with times replays as the same journal without them.
    #[test]
    fn replay_ignores_the_time_of_an_entry() {
        let time = time::parse_instant("2026-11-13T00:00:00Z").unwrap();
        let journal = |stamp: bool, outcome: Option<WaitOutcome>| {
            let mut entries = vec![
                JournalEntry::Step { id: "s".into(), result: json!(3), at: None },
                JournalEntry::Sleep { id: "nap".into(), until: time, at: None },
                request("ask", "m1"),
                wait("done", &["m1"], outcome),
            ];
            if stamp {
                entries.iter_mut().for_each(|entry| entry.stamp(time));
            }
            entries
        };
        let replay = |entries: Vec<JournalEntry>| {
            let mut step = execution(entries, &[("m1", json!(7))]);
            let result = block_on(step.run("s", |_key| async { Ok::<_, HandlerError>(0) })).unwrap();
            block_on(step.sleep("nap", Duration::from_secs(60))).unwrap();
            let waited = replay_and_wait::<u32>(&mut step, "ask", "done").ok();
            (result, waited, latched(&step), step.cursor)
        };
        for outcome in [Some(WaitOutcome::Received), None] {
            let plain = replay(journal(false, outcome));
            assert_eq!(replay(journal(true, outcome)), plain, "{outcome:?}");
            assert_eq!(plain.0, 3, "the saved result, not the closure's");
        }
        assert_eq!(replay(journal(true, Some(WaitOutcome::Received))), (3, Some(7), "none".to_owned(), 4));
        assert_eq!(
            replay(journal(true, None)).2,
            "close 3 Received [m1]",
            "an open wait with a time closes as without"
        );
    }

    /// Scenario: Supplied open wait with a reply; Public Continue while parked; and Reply before wait, on replay.
    #[test]
    fn a_saved_wait_closes_parks_or_returns_its_committed_value() {
        let journal = vec![request("ask", "m1"), wait("done", &["m1"], None)];
        let mut step = execution(journal.clone(), &[]);
        assert!(replay_and_wait::<Value>(&mut step, "ask", "done").is_err());
        assert_eq!((latched(&step), step.cursor), ("parked".to_owned(), 2), "open, no reply: parked");

        let mut step = execution(journal, &[("m1", json!("v"))]);
        assert!(replay_and_wait::<Value>(&mut step, "ask", "done").is_err(), "the value waits for the closure");
        assert_eq!(latched(&step), "close 1 Received [m1]");

        let journal = vec![request("ask", "m1"), wait("done", &["m1"], Some(WaitOutcome::Received))];
        let mut step = execution(journal.clone(), &[("m1", json!("v"))]);
        assert_eq!(replay_and_wait::<String>(&mut step, "ask", "done").unwrap(), "v");
        assert_eq!(latched(&step), "none", "the decoding marker is cleared");
        assert!(block_on(step.run("next", |_key| async { Ok::<_, HandlerError>(()) })).is_err(), "later helpers go on");
        assert!(latched(&step).starts_with("new "), "{}", latched(&step));

        let mut step = execution(journal, &[("m1", Value::Null)]);
        assert_eq!(replay_and_wait::<Option<u32>>(&mut step, "ask", "done").unwrap(), None, "null is data");
    }

    /// Scenario: Typed decode failure.
    #[test]
    fn a_saved_value_that_does_not_decode_or_whose_decoder_panics_fails_for_good() {
        let journal = vec![request("ask", "m1"), wait("done", &["m1"], Some(WaitOutcome::Received))];
        let mut step = execution(journal.clone(), &[("m1", json!("seven"))]);
        assert!(replay_and_wait::<u32>(&mut step, "ask", "done").is_err());
        let why = "the saved reply of wait `done` does not decode as the type asked for";
        assert!(latched(&step).contains(why), "{}", latched(&step));
        assert!(latched(&step).contains("fix the code and send a public Continue"), "{}", latched(&step));

        /// A reply whose decoder panics.
        struct Exploding;
        impl<'de> Deserialize<'de> for Exploding {
            fn deserialize<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
                panic!("the decoder panicked")
            }
        }
        let mut step = execution(journal, &[("m1", json!(1))]);
        let handle = block_on(step.request("ask", &job(), |_: ReplyTo<Exploding>| Never::Go)).unwrap();
        let panicked = catch_unwind(AssertUnwindSafe(|| block_on(step.wait("done", &handle))));
        assert!(panicked.is_err());
        assert_eq!(latched(&step), "in progress wait done");
        let mut invoked = false;
        let _ = block_on(step.run("next", |_key| {
            invoked = true;
            async { Ok::<_, HandlerError>(()) }
        }));
        assert!(!invoked, "the marker blocks later helpers");
        assert_eq!(latched(&step), "in progress wait done");
    }

    /// Scenario: Wait misuse.
    #[test]
    fn a_wait_names_its_own_earlier_unused_request_and_its_saved_shape() {
        let saved = |entry: JournalEntry| vec![request("ask", "m1"), request("other", "m2"), entry];
        let deadline = JournalEntry::Wait {
            id: "done".into(),
            requests: vec![id("m1")],
            mode: WaitMode::All,
            until: Some(time::parse_instant("2026-11-15T00:00:00Z").unwrap()),
            outcome: None,
            received: vec![],
            at: None,
        };
        let mut first = wait("done", &["m1"], None);
        if let JournalEntry::Wait { mode, .. } = &mut first {
            *mode = WaitMode::First;
        }
        for (journal, why) in [
            (saved(wait("done", &["m1", "m2"], None)), "saved for all of the requests m1, m2, not for the request m1"),
            (saved(first), "wait `done` is saved for the first of the requests m1, not for the request m1"),
            (saved(deadline), "wait `done` is saved with a deadline, which Step::wait cannot replay"),
            (saved(wait("done", &["m2"], None)), "wait `done` is saved for the request m2, not for the request m1"),
            (
                saved(JournalEntry::Step { id: "done".into(), result: Value::Null, at: None }),
                "where its journal holds step",
            ),
            (saved(wait("later", &["m1"], None)), "calls wait `done` where its journal holds wait `later`"),
        ] {
            let mut step = execution(journal, &[]);
            let handle = block_on(step.request("ask", &job(), |_: ReplyTo<Value>| Never::Go)).unwrap();
            block_on(step.request("other", &job(), |_: ReplyTo<Value>| Never::Go)).unwrap();
            assert!(block_on(step.wait("done", &handle)).is_err());
            assert!(latched(&step).contains(why), "{why}: {}", latched(&step));
        }

        // A new wait for an unknown request, or for one another wait names.
        let mut step = execution(vec![request("ask", "m1")], &[]);
        block_on(step.request("ask", &job(), |_: ReplyTo<Value>| Never::Go)).unwrap();
        assert!(block_on(step.wait("done", &Request::<Value>::new(id("m9")))).is_err());
        assert!(
            latched(&step).contains("wait `done` names m9, no earlier request of the journal"),
            "{}",
            latched(&step)
        );
        let journal = vec![request("ask", "m1"), wait("first", &["m1"], Some(WaitOutcome::Received))];
        let mut step = execution(journal, &[("m1", json!(1))]);
        let handle: Request<Value> = block_on(step.request("ask", &job(), |_| Never::Go)).unwrap();
        block_on(step.wait("first", &handle)).unwrap();
        assert!(block_on(step.wait("again", &handle)).is_err());
        assert!(latched(&step).contains("names the request m1 of the wait `first`"), "{}", latched(&step));

        // A plain send is no request; a repeated id, and entry 1001.
        let mut plain = request("ask", "m1");
        if let JournalEntry::Send { reply, .. } = &mut plain {
            *reply = false;
        }
        let mut step = execution(vec![plain], &[]);
        assert!(block_on(step.send("ask", &job(), Never::Go)).is_ok());
        assert!(block_on(step.wait("done", &Request::<Value>::new(id("m1")))).is_err());
        assert!(latched(&step).contains("no earlier request"), "{}", latched(&step));
        let mut step = execution(vec![request("ask", "m1")], &[]);
        let handle: Request<Value> = block_on(step.request("ask", &job(), |_| Never::Go)).unwrap();
        assert!(block_on(step.wait("ask", &handle)).is_err());
        assert!(latched(&step).contains("calls the id `ask` twice"), "{}", latched(&step));

        let mut journal: Vec<JournalEntry> =
            (0..999).map(|i| JournalEntry::Step { id: format!("s{i}"), result: Value::Null, at: None }).collect();
        journal.push(request("ask", "m1"));
        let mut step = execution(journal, &[]);
        for i in 0..999 {
            block_on(step.run(&format!("s{i}"), |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
        }
        let handle: Request<Value> = block_on(step.request("ask", &job(), |_| Never::Go)).unwrap();
        assert!(block_on(step.wait("done", &handle)).is_err());
        assert!(latched(&step).contains("wait `done` would be entry 1001"), "{}", latched(&step));

        let mut journal: Vec<JournalEntry> =
            (0..998).map(|i| JournalEntry::Step { id: format!("s{i}"), result: Value::Null, at: None }).collect();
        journal.push(request("ask", "m1"));
        let mut step = execution(journal, &[]);
        for i in 0..998 {
            block_on(step.run(&format!("s{i}"), |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
        }
        let handle: Request<Value> = block_on(step.request("ask", &job(), |_| Never::Go)).unwrap();
        assert!(block_on(step.wait("done", &handle)).is_err());
        assert!(latched(&step).starts_with(r#"new {"kind":"wait""#), "entry 1000: {}", latched(&step));
    }

    /// Scenario: Swallowed suspension; first latch, unpolled waits and earlier latches.
    #[test]
    fn the_first_latch_wins_over_and_against_a_wait() {
        let mut step = execution(vec![request("ask", "m1")], &[]);
        let handle: Request<Value> = block_on(step.request("ask", &job(), |_| Never::Go)).unwrap();
        drop(step.wait("done", &handle));
        assert_eq!((latched(&step), step.cursor), ("none".to_owned(), 1), "an unpolled wait does nothing");
        let _ = block_on(step.wait("done", &handle));
        let open = latched(&step);
        assert!(open.starts_with("new "), "{open}");
        let mut invoked = false;
        let _ = block_on(step.run("next", |_key| {
            invoked = true;
            async { Ok::<_, HandlerError>(()) }
        }));
        assert!(block_on(step.wait("other", &handle)).is_err());
        assert!(!invoked && latched(&step) == open, "the swallowed wait's latch stays");

        let mut step = execution(vec![request("ask", "m1"), wait("done", &["m1"], None)], &[]);
        step.latch = Some(Latch::InProgress("step", "a".to_owned()));
        assert!(block_on(step.wait("done", &Request::<Value>::new(id("m1")))).is_err());
        assert_eq!((latched(&step), step.seen.len()), ("in progress step a".to_owned(), 0), "an earlier latch wins");
    }
}

#[cfg(test)]
mod wait_timeout_tests {
    //! Step::wait_timeout without a runner: the deadline of a new wait and its limits, checked before an early reply;
    //! replay by the saved deadline; the paths of an open, received and timed-out wait; misuse; latches and decoding.

    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::block_on;
    use super::*;
    use serde::Deserializer;
    use serde_json::json;

    const SECOND: Duration = Duration::from_secs(1);
    const NOW: &str = "2026-11-14T00:00:00Z";
    const DEADLINE: &str = "2026-11-14T00:01:00Z";

    fn at(text: &str) -> Timestamp {
        time::parse_instant(text).unwrap()
    }

    fn id(text: &str) -> MessageId {
        MessageId::new(text).unwrap()
    }

    fn execution(journal: Vec<JournalEntry>, replies: &[(&str, Value)], now: Timestamp) -> Step {
        let mut step = Step::new(journal, &ActorAddress::parse("test.flow/k").unwrap(), now);
        step.replies = replies.iter().map(|(request, value)| (id(request), value.clone())).collect();
        step
    }

    fn request(name: &str, message: &str) -> JournalEntry {
        JournalEntry::Send {
            id: name.into(),
            to: ActorAddress::parse("jobs/j1").unwrap(),
            message: id(message),
            create: None,
            reply: true,
            on_cancel: None,
            at: None,
        }
    }

    /// A single wait `name` for `m1` with the deadline `until`, if any, and `outcome`.
    fn wait(name: &str, until: Option<&str>, outcome: Option<WaitOutcome>) -> JournalEntry {
        let received = if outcome == Some(WaitOutcome::Received) { vec![id("m1")] } else { Vec::new() };
        JournalEntry::Wait {
            id: name.into(),
            requests: vec![id("m1")],
            mode: WaitMode::All,
            until: until.map(at),
            outcome,
            received,
            at: None,
        }
    }

    fn latched(step: &Step) -> String {
        match &step.latch {
            None => "none".to_owned(),
            Some(Latch::InProgress(kind, id)) => format!("in progress {kind} {id}"),
            Some(Latch::New(entry, outbox)) => {
                format!("new {} {}", serde_json::to_string(entry).unwrap(), outbox.is_some())
            }
            Some(Latch::Waiting(until)) => format!("waiting {}", time::format_instant(*until)),
            Some(Latch::Close(index, outcome, selected)) => {
                let selected: Vec<&str> = selected.iter().map(MessageId::as_str).collect();
                format!("close {index} {outcome:?} [{}]", selected.join(","))
            }
            Some(Latch::Parked) => "parked".to_owned(),
            Some(Latch::Again(entry, _)) => format!("again {}", entry.id()),
            Some(Latch::Calls(called, _)) => format!("{} calls", called.len()),
            Some(Latch::Signal(index, _)) => format!("signal {index}"),
            Some(Latch::Permanent(reason)) => format!("permanent {reason}"),
        }
    }

    /// `jobs/j1`.
    #[derive(Clone, Serialize, Deserialize)]
    #[serde(transparent)]
    struct Job(String);

    impl ActorRef for Job {
        const TYPE: &'static str = "jobs";
        type Message = Never;
    }

    fn job() -> Job {
        Job("j1".into())
    }

    /// A message that replay never builds.
    #[derive(Serialize, Deserialize, JsonSchema)]
    #[serde(tag = "type")]
    enum Never {
        Go,
    }

    /// Replays the request `ask` and returns its handle.
    fn ask<T>(step: &mut Step) -> Request<T> {
        block_on(step.request("ask", &job(), |_: ReplyTo<T>| Never::Go)).expect("the request replays")
    }

    /// Replays the request `ask` and waits `done` for it with `timeout`: the wait's result.
    fn timed<T: DeserializeOwned + Send>(step: &mut Step, timeout: Duration) -> Result<Waited<T>, HandlerError> {
        let handle = ask::<T>(step);
        block_on(step.wait_timeout("done", &handle, timeout))
    }

    /// The new wait entry `done` for `m1` with the deadline `until`, `outcome` and `received`, as latched.
    fn new_entry(until: &str, outcome: &str, received: &str) -> String {
        format!(
            r#"new {{"kind":"wait","id":"done","requests":["m1"],"mode":"all","until":"{until}","outcome":{outcome},"received":[{received}]}} false"#
        )
    }

    /// Scenarios: New timed wait; Early reply and zero duration; Time limits, of 1ns.
    #[test]
    fn a_new_timed_wait_saves_its_deadline_from_the_claim_open_or_received() {
        for (timeout, until) in [
            (Duration::ZERO, NOW),
            (Duration::from_nanos(1), "2026-11-14T00:00:00.000001Z"),
            (Duration::from_nanos(1_001), "2026-11-14T00:00:00.000002Z"),
            (SECOND * 60, DEADLINE),
        ] {
            let mut step = execution(vec![request("ask", "m1")], &[], at(NOW));
            assert!(timed::<Value>(&mut step, timeout).is_err(), "{timeout:?}: a new wait suspends");
            assert_eq!(latched(&step), new_entry(until, "null", ""), "{timeout:?}: open, never timed out at once");

            let mut step = execution(vec![request("ask", "m1")], &[("m1", json!(7))], at(NOW));
            assert!(timed::<Value>(&mut step, timeout).is_err(), "{timeout:?}: a closed new wait suspends too");
            assert_eq!(latched(&step), new_entry(until, r#""received""#, r#""m1""#), "{timeout:?}");
        }
    }

    /// Scenario: Time limits. MAX_DELAY fits, one nanosecond more does not; at MAX_INSTANT - 1s, 1s fits and 1s + 1ns
    /// does not; an invalid timeout fails even when the reply is already kept.
    #[test]
    fn a_new_deadline_is_bounded_by_max_delay_and_max_instant_before_an_early_reply_is_used() {
        for replies in [vec![], vec![("m1", json!(1))]] {
            let mut step = execution(vec![request("ask", "m1")], &replies, at(NOW));
            assert!(timed::<Value>(&mut step, MAX_DELAY).is_err());
            assert!(latched(&step).starts_with(r#"new {"kind":"wait""#), "MAX_DELAY fits: {}", latched(&step));

            let mut step = execution(vec![request("ask", "m1")], &replies, at(NOW));
            assert!(timed::<Value>(&mut step, MAX_DELAY + Duration::from_nanos(1)).is_err());
            assert!(latched(&step).starts_with("permanent wait `done` lasts"), "{replies:?}: {}", latched(&step));
            assert!(latched(&step).contains("longer than the most a wait may last"), "{}", latched(&step));

            let late = time::sub(MAX_INSTANT, SECOND);
            let mut step = execution(vec![request("ask", "m1")], &replies, late);
            assert!(timed::<Value>(&mut step, SECOND).is_err());
            assert!(latched(&step).contains(r#""until":"9999-12-31T23:59:59.999999Z""#), "{}", latched(&step));
            for timeout in [SECOND + Duration::from_nanos(1), MAX_DELAY] {
                let mut step = execution(vec![request("ask", "m1")], &replies, late);
                assert!(timed::<Value>(&mut step, timeout).is_err());
                let why = "permanent wait `done` would end at";
                assert!(latched(&step).starts_with(why), "{timeout:?}: {}", latched(&step));
                assert!(latched(&step).contains("after 9999-12-31T23:59:59.999999Z"), "{}", latched(&step));
            }
        }
    }

    /// Scenarios: Replay matching, with another and an invalid duration; Early execution; Timer execution; and
    /// Supplied reply past the deadline.
    #[test]
    fn a_saved_open_wait_closes_times_out_or_waits_by_its_saved_deadline_whatever_the_timeout() {
        let open = vec![request("ask", "m1"), wait("done", Some(DEADLINE), None)];
        for timeout in [Duration::ZERO, SECOND * 3600, MAX_DELAY + SECOND] {
            let mut step = execution(open.clone(), &[], at("2026-11-14T00:00:59.999999Z"));
            assert!(timed::<Value>(&mut step, timeout).is_err(), "{timeout:?}");
            assert_eq!((latched(&step), step.cursor), (format!("waiting {DEADLINE}"), 2), "{timeout:?}: re-armed");

            for now in [DEADLINE, "2026-11-15T00:00:00Z"] {
                let mut step = execution(open.clone(), &[], at(now));
                assert!(timed::<Value>(&mut step, timeout).is_err(), "{timeout:?} at {now}");
                assert_eq!(latched(&step), "close 1 TimedOut []", "{timeout:?} at {now}: decided, not returned");

                let mut step = execution(open.clone(), &[("m1", json!("v"))], at(now));
                assert!(timed::<Value>(&mut step, timeout).is_err(), "{timeout:?} at {now}");
                assert_eq!(latched(&step), "close 1 Received [m1]", "{timeout:?} at {now}: a kept reply wins past it");
            }
        }
    }

    /// Scenario: Timer execution and later replay. A committed outcome is returned; a timeout is not decoded and does
    /// not look at a reply kept later, nor at the clock.
    #[test]
    fn a_saved_decision_returns_its_outcome_and_later_helpers_go_on() {
        let received = vec![request("ask", "m1"), wait("done", Some(DEADLINE), Some(WaitOutcome::Received))];
        let mut step = execution(received.clone(), &[("m1", json!(7))], at("2027-01-01T00:00:00Z"));
        assert_eq!(timed::<u32>(&mut step, SECOND).unwrap(), Waited::Received(7));
        assert_eq!(latched(&step), "none", "the decoding marker is cleared");
        let mut step = execution(received, &[("m1", Value::Null)], at(NOW));
        assert_eq!(timed::<Option<u32>>(&mut step, SECOND).unwrap(), Waited::Received(None), "null is data");

        let timed_out = vec![request("ask", "m1"), wait("done", Some(DEADLINE), Some(WaitOutcome::TimedOut))];
        for replies in [vec![], vec![("m1", json!("not a number"))]] {
            let mut step = execution(timed_out.clone(), &replies, at(NOW));
            assert_eq!(timed::<u32>(&mut step, SECOND).unwrap(), Waited::TimedOut, "{replies:?}");
            assert_eq!(latched(&step), "none");
            assert!(
                block_on(step.run("next", |_key| async { Ok::<_, HandlerError>(()) })).is_err(),
                "later helpers go on"
            );
            assert!(latched(&step).starts_with(r#"new {"kind":"step""#), "{}", latched(&step));
        }
    }

    /// Scenario: Replay matching, of misuse: swapped APIs, another handle, a join or a first wait, a reused request, an invalid or
    /// repeated id, and entry 1001.
    #[test]
    fn a_timed_wait_matches_only_a_saved_single_wait_with_a_deadline() {
        let saved = |entry: JournalEntry| vec![request("ask", "m1"), request("other", "m2"), entry];
        let mut join = wait("done", Some(DEADLINE), None);
        if let JournalEntry::Wait { requests, .. } = &mut join {
            requests.push(id("m2"));
        }
        let mut first = wait("done", Some(DEADLINE), None);
        if let JournalEntry::Wait { mode, .. } = &mut first {
            *mode = WaitMode::First;
        }
        let mut other = wait("done", Some(DEADLINE), None);
        if let JournalEntry::Wait { requests, .. } = &mut other {
            requests[0] = id("m2");
        }
        for (journal, why) in [
            (saved(wait("done", None, None)), "wait `done` is saved without a deadline, which Step::wait_timeout"),
            (saved(join), "wait `done` is saved for all of the requests m1, m2, not for the request m1"),
            (saved(first), "wait `done` is saved for the first of the requests m1, not for the request m1"),
            (saved(other), "wait `done` is saved for the request m2, not for the request m1"),
            (
                saved(JournalEntry::Step { id: "done".into(), result: Value::Null, at: None }),
                "where its journal holds step",
            ),
        ] {
            let mut step = execution(journal, &[], at(NOW));
            let handle = ask::<Value>(&mut step);
            block_on(step.request("other", &job(), |_: ReplyTo<Value>| Never::Go)).unwrap();
            assert!(block_on(step.wait_timeout("done", &handle, SECOND)).is_err());
            assert!(latched(&step).contains(why), "{why}: {}", latched(&step));
        }

        // Step::wait on a saved wait with a deadline.
        let mut step = execution(saved(wait("done", Some(DEADLINE), None)), &[], at(NOW));
        let handle = ask::<Value>(&mut step);
        block_on(step.request("other", &job(), |_: ReplyTo<Value>| Never::Go)).unwrap();
        assert!(block_on(step.wait("done", &handle)).is_err());
        let why = "is saved with a deadline, which Step::wait cannot replay";
        assert!(latched(&step).contains(why), "{}", latched(&step));

        // A new timed wait for a request another wait names, or for none of the journal.
        let journal = vec![request("ask", "m1"), wait("first", Some(DEADLINE), Some(WaitOutcome::TimedOut))];
        let mut step = execution(journal, &[], at(NOW));
        let handle = ask::<Value>(&mut step);
        assert_eq!(block_on(step.wait_timeout("first", &handle, SECOND)).unwrap(), Waited::TimedOut);
        assert!(block_on(step.wait_timeout("again", &handle, SECOND)).is_err());
        assert!(latched(&step).contains("names the request m1 of the wait `first`"), "{}", latched(&step));
        let mut step = execution(vec![request("ask", "m1")], &[], at(NOW));
        ask::<Value>(&mut step);
        assert!(block_on(step.wait_timeout("done", &Request::<Value>::new(id("m9")), SECOND)).is_err());
        assert!(latched(&step).contains("names m9, no earlier request"), "{}", latched(&step));

        // Entry 1000 fits, 1001 does not; an invalid or a repeated id.
        for (count, fits) in [(998, true), (999, false)] {
            let mut journal: Vec<JournalEntry> =
                (0..count).map(|i| JournalEntry::Step { id: format!("s{i}"), result: Value::Null, at: None }).collect();
            journal.push(request("ask", "m1"));
            let mut step = execution(journal, &[], at(NOW));
            for i in 0..count {
                block_on(step.run(&format!("s{i}"), |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
            }
            assert!(timed::<Value>(&mut step, SECOND).is_err());
            let expected = if fits { r#"new {"kind":"wait""# } else { "permanent wait `done` would be entry 1001" };
            assert!(latched(&step).starts_with(expected), "{count}: {}", latched(&step));
        }
        for (wait, why) in [("ask", "calls the id `ask` twice"), ("a b", "a step id is")] {
            let mut step = execution(vec![request("ask", "m1")], &[], at(NOW));
            let handle = ask::<Value>(&mut step);
            assert!(block_on(step.wait_timeout(wait, &handle, SECOND)).is_err());
            assert!(latched(&step).contains(why), "{why}: {}", latched(&step));
        }
    }

    /// Scenario: Latch and decoding: an unpolled call changes nothing, the first latch wins over a swallowed decision,
    /// an earlier latch wins over the wait, a received reply that does not decode or whose decoder panics fails for
    /// good and blocks later helpers.
    #[test]
    fn the_first_latch_wins_and_decoding_failures_keep_the_outcome() {
        let mut step = execution(vec![request("ask", "m1")], &[], at(NOW));
        let handle = ask::<Value>(&mut step);
        drop(step.wait_timeout("done", &handle, SECOND));
        assert_eq!((latched(&step), step.cursor, step.seen.len()), ("none".to_owned(), 1, 1), "unpolled: nothing");

        for (journal, now) in [
            (vec![request("ask", "m1")], NOW),
            (vec![request("ask", "m1"), wait("done", Some(DEADLINE), None)], NOW),
            (vec![request("ask", "m1"), wait("done", Some(DEADLINE), None)], DEADLINE),
        ] {
            let mut step = execution(journal, &[], at(now));
            let handle = ask::<Value>(&mut step);
            let _ = block_on(step.wait_timeout("done", &handle, SECOND));
            let first = latched(&step);
            let mut invoked = false;
            let caught = block_on(step.run("next", |_key| {
                invoked = true;
                async { Ok::<_, HandlerError>(()) }
            }));
            assert!(caught.is_err() && !invoked, "{first}: a later step invokes nothing");
            assert!(block_on(step.wait_timeout("other", &handle, SECOND)).is_err());
            assert_eq!(latched(&step), first, "the swallowed latch stays");
        }

        let mut step = execution(vec![request("ask", "m1"), wait("done", Some(DEADLINE), None)], &[], at(DEADLINE));
        step.latch = Some(Latch::InProgress("step", "a".to_owned()));
        assert!(block_on(step.wait_timeout("done", &Request::<Value>::new(id("m1")), SECOND)).is_err());
        assert_eq!((latched(&step), step.seen.len()), ("in progress step a".to_owned(), 0), "an earlier latch wins");

        let received = vec![request("ask", "m1"), wait("done", Some(DEADLINE), Some(WaitOutcome::Received))];
        let mut step = execution(received.clone(), &[("m1", json!("seven"))], at(NOW));
        assert!(timed::<u32>(&mut step, SECOND).is_err());
        assert!(latched(&step).contains("the saved reply of wait `done` does not decode"), "{}", latched(&step));
        assert!(latched(&step).contains("fix the code and send a public Continue"), "{}", latched(&step));

        /// A reply whose decoder panics.
        struct Exploding;
        impl<'de> Deserialize<'de> for Exploding {
            fn deserialize<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
                panic!("the decoder panicked")
            }
        }
        let mut step = execution(received, &[("m1", json!(1))], at(NOW));
        let handle = ask::<Exploding>(&mut step);
        let panicked = catch_unwind(AssertUnwindSafe(|| block_on(step.wait_timeout("done", &handle, SECOND))));
        assert!(panicked.is_err());
        assert_eq!(latched(&step), "in progress wait done");
        let mut invoked = false;
        let _ = block_on(step.run("next", |_key| {
            invoked = true;
            async { Ok::<_, HandlerError>(()) }
        }));
        assert!(!invoked && latched(&step) == "in progress wait done", "the marker blocks later helpers");
    }

    /// The reply type is inferred from the request, and a flow that waits with a timeout has a `Send` future.
    #[test]
    fn the_reply_type_is_inferred_and_a_timed_flow_is_send() {
        struct Timed;
        impl Flow for Timed {
            const TYPE: &'static str = "timed";
            type Input = String;
            type Output = ();

            async fn run(&self, step: &mut Step, name: String) -> HandlerResult {
                let request = step.request("ask", &Job(name), |_reply: ReplyTo<u32>| Never::Go).await?;
                match step.wait_timeout("done", &request, SECOND).await? {
                    Waited::Received(n) => step.run("got", |_key| async move { Ok::<_, HandlerError>(n + 1) }).await?,
                    Waited::TimedOut => step.run("late", |_key| async { Ok::<_, HandlerError>(0) }).await?,
                };
                Ok(())
            }
        }
        fn send<F: Future + Send>(_: F) {}
        let mut step = execution(vec![], &[], at(NOW));
        send(Timed.run(&mut step, "j1".into()));
    }
}

#[cfg(test)]
mod join_tests {
    //! The joins of Step without a runner: the pure selection, the checks of a new join's list, its requests, its room
    //! and its deadline before early replies; replay by the exact ordered list, mode and deadline presence, with the
    //! structural equivalence of a one-request all wait and a single wait; the paths of new, open and closed joins;
    //! decoding only the selection, in request order; latches; and `Send` futures over borrowed handles.

    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::block_on;
    use super::*;
    use serde::Deserializer;
    use serde_json::json;

    const SECOND: Duration = Duration::from_secs(1);
    const NOW: &str = "2026-11-14T00:00:00Z";
    const DEADLINE: &str = "2026-11-14T00:01:00Z";

    fn at(text: &str) -> Timestamp {
        time::parse_instant(text).unwrap()
    }

    fn id(text: &str) -> MessageId {
        MessageId::new(text).unwrap()
    }

    fn ids(texts: &[&str]) -> Vec<MessageId> {
        texts.iter().map(|text| id(text)).collect()
    }

    fn execution(journal: Vec<JournalEntry>, replies: &[(&str, Value)], now: Timestamp) -> Step {
        let mut step = Step::new(journal, &ActorAddress::parse("test.flow/k").unwrap(), now);
        step.replies = replies.iter().map(|(request, value)| (id(request), value.clone())).collect();
        step
    }

    /// The request entry `r<n>` with the message id `m<n>`.
    fn request(n: usize) -> JournalEntry {
        JournalEntry::Send {
            id: format!("r{n}"),
            to: ActorAddress::parse("jobs/j1").unwrap(),
            message: id(&format!("m{n}")),
            create: None,
            reply: true,
            on_cancel: None,
            at: None,
        }
    }

    /// The request entries `r1` through `r<count>`.
    fn requests(count: usize) -> Vec<JournalEntry> {
        (1..=count).map(request).collect()
    }

    /// The request entries `r1` through `r<count>` followed by `entry`.
    fn after_requests(count: usize, entry: JournalEntry) -> Vec<JournalEntry> {
        let mut journal = requests(count);
        journal.push(entry);
        journal
    }

    /// The wait `name` of `mode` for `requests`, with the deadline `until`, `outcome` and `received`.
    fn wait(
        name: &str,
        requests: &[&str],
        mode: WaitMode,
        until: Option<&str>,
        outcome: Option<WaitOutcome>,
        received: &[&str],
    ) -> JournalEntry {
        JournalEntry::Wait {
            id: name.into(),
            requests: ids(requests),
            mode,
            until: until.map(at),
            outcome,
            received: ids(received),
            at: None,
        }
    }

    fn latched(step: &Step) -> String {
        match &step.latch {
            None => "none".to_owned(),
            Some(Latch::InProgress(kind, id)) => format!("in progress {kind} {id}"),
            Some(Latch::New(entry, outbox)) => {
                format!("new {} {}", serde_json::to_string(entry).unwrap(), outbox.is_some())
            }
            Some(Latch::Waiting(until)) => format!("waiting {}", time::format_instant(*until)),
            Some(Latch::Close(index, outcome, selected)) => {
                let selected: Vec<&str> = selected.iter().map(MessageId::as_str).collect();
                format!("close {index} {outcome:?} [{}]", selected.join(","))
            }
            Some(Latch::Parked) => "parked".to_owned(),
            Some(Latch::Again(entry, _)) => format!("again {}", entry.id()),
            Some(Latch::Calls(called, _)) => format!("{} calls", called.len()),
            Some(Latch::Signal(index, _)) => format!("signal {index}"),
            Some(Latch::Permanent(reason)) => format!("permanent {reason}"),
        }
    }

    /// `jobs/j1`.
    #[derive(Clone, Serialize, Deserialize)]
    #[serde(transparent)]
    struct Job(String);

    impl ActorRef for Job {
        const TYPE: &'static str = "jobs";
        type Message = Never;
    }

    fn job() -> Job {
        Job("j1".into())
    }

    /// A message that replay never builds.
    #[derive(Serialize, Deserialize, JsonSchema)]
    #[serde(tag = "type")]
    enum Never {
        Go,
    }

    /// Replays the requests `r1` through `r<count>` and returns their handles.
    fn ask<T>(step: &mut Step, count: usize) -> Vec<Request<T>> {
        (1..=count)
            .map(|n| block_on(step.request(&format!("r{n}"), &job(), |_: ReplyTo<T>| Never::Go)).expect("replays"))
            .collect()
    }

    /// The handles `m<n>` of `ns`, in that order.
    fn handles<T>(ns: &[usize]) -> Vec<Request<T>> {
        ns.iter().map(|n| Request::new(id(&format!("m{n}")))).collect()
    }

    /// The JSON of a latched new wait `done` for `requests` of `mode`, with `until`, `outcome` and `received`.
    fn new_entry(requests: &str, mode: &str, until: &str, outcome: &str, received: &str) -> String {
        format!(
            r#"new {{"kind":"wait","id":"done","requests":[{requests}],"mode":"{mode}","until":{until},"outcome":{outcome},"received":[{received}]}} false"#
        )
    }

    #[test]
    fn all_selects_every_request_in_request_order_and_first_the_earliest_accepted() {
        let (m1, m2, m3) = (id("m1"), id("m2"), id("m3"));
        let requests = ids(&["m1", "m2", "m3"]);
        assert_eq!(select(&requests, WaitMode::All, &[&m3, &m1]), None, "too few");
        assert_eq!(select(&requests, WaitMode::All, &[&m3, &m1, &m2]), Some(requests.clone()), "request order");
        assert_eq!(timed_out(&requests, WaitMode::All, &[&m3, &m1]), ids(&["m1", "m3"]), "the kept subset, in order");
        assert_eq!(timed_out(&requests, WaitMode::First, &[&m3]), Vec::<MessageId>::new(), "first selects none");
        let other = id("m9");
        assert_eq!(select(&requests, WaitMode::First, &[&other]), None, "an unlisted reply");
        assert_eq!(
            select(&requests, WaitMode::First, &[&other, &m3, &m1]),
            Some(vec![m3.clone()]),
            "earliest accepted"
        );
        assert_eq!(select(&requests, WaitMode::First, &[&m1, &m3]), Some(vec![m1]), "not request priority");
    }

    /// Asserts that a new all join `done` for `asked` after the requests `r1` through `r<count>`, with `timeout`, is
    /// refused for good with `why`, with no reply kept and with the replies to `m1` and `m2` kept.
    fn refused(count: usize, asked: &[usize], timeout: Option<Duration>, why: &str) {
        let kept = [("m1", json!(1)), ("m2", json!(2))];
        for replies in [&[][..], &kept[..]] {
            let mut step = execution(requests(count), replies, at(NOW));
            ask::<Value>(&mut step, count);
            let asked = handles::<Value>(asked);
            let _ = match timeout {
                None => block_on(step.wait_all("done", &asked)).map(|_| ()),
                Some(timeout) => block_on(step.wait_all_timeout("done", &asked, timeout)).map(|_| ()),
            };
            assert!(latched(&step).starts_with("permanent "), "{why}: {}", latched(&step));
            assert!(latched(&step).contains(why), "{why}: {}", latched(&step));
        }
    }

    /// Scenarios: Invalid list or reuse; and Capacity and deadline, of the checks of a new join, made before an early
    /// reply is used: its list, its requests, then its deadline.
    #[test]
    fn a_new_join_checks_its_list_requests_and_deadline_before_its_replies() {
        refused(2, &[], None, "wait `done` names 1 through 100 requests, had 0");
        let all: Vec<usize> = (1..=101).collect();
        refused(101, &all, None, "names 1 through 100 requests, had 101");
        refused(2, &[1, 2, 1], None, "wait `done` names the request m1 twice");
        refused(2, &[1, 9], None, "wait `done` names m9, no earlier request of the journal");
        refused(2, &[1, 2], Some(MAX_DELAY + Duration::from_nanos(1)), "permanent wait `done` lasts");
        let mut plain = request(2);
        if let JournalEntry::Send { reply, .. } = &mut plain {
            *reply = false;
        }
        let mut step = execution(vec![request(1), plain], &[("m1", json!(1))], at(NOW));
        ask::<Value>(&mut step, 1);
        block_on(step.send("r2", &job(), Never::Go)).unwrap();
        let _ = block_on(step.wait_all("done", &handles::<Value>(&[1, 2])));
        assert!(latched(&step).contains("names m2, no earlier request"), "a plain send: {}", latched(&step));

        // A losing request of a closed first wait cannot be reused.
        let closed = wait("w", &["m1", "m2"], WaitMode::First, None, Some(WaitOutcome::Received), &["m2"]);
        let mut step = execution(after_requests(2, closed), &[("m1", json!(1)), ("m2", json!(2))], at(NOW));
        let asked = ask::<Value>(&mut step, 2);
        assert_eq!(block_on(step.wait_first("w", &asked)).unwrap(), (1, json!(2)));
        let _ = block_on(step.wait_all("done", &asked[..1]));
        assert!(latched(&step).contains("names the request m1 of the wait `w`"), "{}", latched(&step));

        // A new deadline after MAX_INSTANT fails, also for a first join whose replies are all kept.
        let late = time::sub(MAX_INSTANT, SECOND);
        let mut step = execution(requests(2), &[("m1", json!(1)), ("m2", json!(2))], late);
        let asked = ask::<Value>(&mut step, 2);
        let _ = block_on(step.wait_first_timeout("done", &asked, SECOND + Duration::from_nanos(1)));
        assert!(latched(&step).starts_with("permanent wait `done` would end at"), "{}", latched(&step));
    }

    /// Scenario: Capacity and deadline: 100 requests joined as entry 1000 take one entry; entry 1001 does not fit.
    #[test]
    fn a_join_of_100_requests_is_one_entry_and_entry_1001_does_not_fit() {
        for (steps, fits) in [(899, true), (900, false)] {
            let mut journal: Vec<JournalEntry> =
                (0..steps).map(|i| JournalEntry::Step { id: format!("s{i}"), result: Value::Null, at: None }).collect();
            journal.extend(requests(100));
            let mut step = execution(journal, &[], at(NOW));
            for i in 0..steps {
                block_on(step.run(&format!("s{i}"), |_key| async { Ok::<_, HandlerError>(()) })).unwrap();
            }
            let asked = ask::<Value>(&mut step, 100);
            assert!(block_on(step.wait_all("done", &asked)).is_err());
            if fits {
                let Some(Latch::New(JournalEntry::Wait { requests, .. }, None)) = &step.latch else {
                    panic!("{}", latched(&step))
                };
                assert_eq!(requests.len(), 100, "entry 1000 holds the whole join");
            } else {
                assert!(latched(&step).contains("wait `done` would be entry 1001"), "{}", latched(&step));
            }
        }
    }

    /// Scenarios: Zero timeout and supplied progress, of a new join; and Multiple early replies. A new join commits open,
    /// with its deadline when it has one, also with a partial set of replies and a zero timeout; with enough replies it
    /// commits received, the first wait selecting the reply accepted earliest.
    #[test]
    fn a_new_join_latches_open_or_received_with_its_selection() {
        let list = r#""m1","m2","m3""#;
        let mut step = execution(requests(3), &[("m2", json!(2))], at(NOW));
        let asked = ask::<Value>(&mut step, 3);
        assert!(block_on(step.wait_all("done", &asked)).is_err());
        assert_eq!(latched(&step), new_entry(list, "all", "null", "null", ""), "partial: open, parked");

        for timeout in [Duration::ZERO, SECOND * 60] {
            let until = if timeout.is_zero() { NOW } else { DEADLINE };
            let mut step = execution(requests(3), &[("m3", json!(3)), ("m1", json!(1))], at(NOW));
            let asked = ask::<Value>(&mut step, 3);
            assert!(block_on(step.wait_all_timeout("done", &asked, timeout)).is_err());
            assert_eq!(latched(&step), new_entry(list, "all", &format!(r#""{until}""#), "null", ""), "{timeout:?}");
        }

        let all = [("m3", json!(3)), ("m1", json!(1)), ("m2", json!(2))];
        let mut step = execution(requests(3), &all, at(NOW));
        let asked = ask::<Value>(&mut step, 3);
        assert!(block_on(step.wait_all_timeout("done", &asked, Duration::ZERO)).is_err());
        let closed = new_entry(list, "all", &format!(r#""{NOW}""#), r#""received""#, list);
        assert_eq!(latched(&step), closed, "request order, whatever the order of the replies");

        for (kept, winner) in [(["m2", "m1"], r#""m2""#), (["m1", "m2"], r#""m1""#)] {
            let replies: Vec<(&str, Value)> = kept.iter().map(|r| (*r, json!(r))).collect();
            let mut step = execution(requests(3), &replies, at(NOW));
            let asked = ask::<Value>(&mut step, 3);
            assert!(block_on(step.wait_first("done", &asked)).is_err());
            assert_eq!(latched(&step), new_entry(list, "first", "null", r#""received""#, winner), "{kept:?}");
        }
        let mut step = execution(requests(3), &[], at(NOW));
        let asked = ask::<Value>(&mut step, 3);
        assert!(block_on(step.wait_first_timeout("done", &asked, SECOND * 60)).is_err());
        assert_eq!(latched(&step), new_entry(list, "first", &format!(r#""{DEADLINE}""#), "null", ""));
    }

    /// Scenarios: Zero timeout and supplied progress; Supplied open first wait; and the table of decisions: enough
    /// replies close received before the deadline is looked at; a due incomplete join times out with the kept subset
    /// (all) or none (first); an early one re-arms; an untimed one parks.
    #[test]
    fn a_saved_open_join_closes_times_out_waits_or_parks() {
        let open = |mode, until| after_requests(3, wait("done", &["m1", "m2", "m3"], mode, until, None, &[]));
        let all_timed = |step: &mut Step| {
            let asked = ask::<Value>(step, 3);
            block_on(step.wait_all_timeout("done", &asked, SECOND)).map(|_| ())
        };
        let first_timed = |step: &mut Step| {
            let asked = ask::<Value>(step, 3);
            block_on(step.wait_first_timeout("done", &asked, SECOND)).map(|_| ())
        };
        let partial = [("m3", json!(3)), ("m1", json!(1))];
        let full = [("m3", json!(3)), ("m1", json!(1)), ("m2", json!(2))];
        for now in [NOW, DEADLINE, "2027-01-01T00:00:00Z"] {
            let mut step = execution(open(WaitMode::All, Some(DEADLINE)), &full, at(now));
            assert!(all_timed(&mut step).is_err());
            assert_eq!(latched(&step), "close 3 Received [m1,m2,m3]", "{now}: enough replies, deadline or not");
            let mut step = execution(open(WaitMode::First, Some(DEADLINE)), &partial, at(now));
            assert!(first_timed(&mut step).is_err());
            assert_eq!(latched(&step), "close 3 Received [m3]", "{now}: the earliest accepted listed reply");
        }
        for now in [DEADLINE, "2027-01-01T00:00:00Z"] {
            let mut step = execution(open(WaitMode::All, Some(DEADLINE)), &partial, at(now));
            assert!(all_timed(&mut step).is_err());
            assert_eq!(latched(&step), "close 3 TimedOut [m1,m3]", "{now}: the kept subset, in request order");
            let mut step = execution(open(WaitMode::First, Some(DEADLINE)), &[], at(now));
            assert!(first_timed(&mut step).is_err());
            assert_eq!(latched(&step), "close 3 TimedOut []", "{now}: first selects none");
        }
        let mut step = execution(open(WaitMode::All, Some(DEADLINE)), &partial, at("2026-11-14T00:00:59.999999Z"));
        assert!(all_timed(&mut step).is_err());
        assert_eq!((latched(&step), step.cursor), (format!("waiting {DEADLINE}"), 4), "early: re-armed, no entry");
        let mut step = execution(open(WaitMode::All, None), &partial, at("2027-01-01T00:00:00Z"));
        let asked = ask::<Value>(&mut step, 3);
        assert!(block_on(step.wait_all("done", &asked)).is_err());
        assert_eq!(latched(&step), "parked", "untimed and incomplete");
        let mut step = execution(open(WaitMode::First, None), &[], at(NOW));
        let asked = ask::<Value>(&mut step, 3);
        assert!(block_on(step.wait_first("done", &asked)).is_err());
        assert_eq!(latched(&step), "parked");
    }

    /// Scenarios: Partial typed results; First result; and Decode selection and failure, of a committed decision: values
    /// in request order, one slot per request, the winner's position, and only the selection is decoded.
    #[test]
    fn a_closed_join_returns_its_selection_in_request_order_and_decodes_nothing_else() {
        let three = ["m1", "m2", "m3"];
        let received = wait("done", &three, WaitMode::All, None, Some(WaitOutcome::Received), &three);
        let replies = [("m3", json!(3)), ("m1", json!(1)), ("m2", json!(2))];
        let mut step = execution(after_requests(3, received), &replies, at(NOW));
        let asked = ask::<u32>(&mut step, 3);
        assert_eq!(block_on(step.wait_all("done", &asked)).unwrap(), [1, 2, 3]);
        assert_eq!(latched(&step), "none", "the decoding marker is cleared");

        // A timed-out all join: the missing position is not decoded, even when a reply to it is kept later.
        let timed = wait("done", &three, WaitMode::All, Some(DEADLINE), Some(WaitOutcome::TimedOut), &["m1", "m3"]);
        let replies = [("m3", json!(3)), ("m1", json!(1)), ("m2", json!("not a number"))];
        let mut step = execution(after_requests(3, timed), &replies, at(NOW));
        let asked = ask::<u32>(&mut step, 3);
        let slots = block_on(step.wait_all_timeout("done", &asked, SECOND)).unwrap();
        assert_eq!(slots, [Waited::Received(1), Waited::TimedOut, Waited::Received(3)]);
        assert!(block_on(step.run("next", |_key| async { Ok::<_, HandlerError>(()) })).is_err(), "later helpers go on");
        assert!(latched(&step).starts_with(r#"new {"kind":"step""#), "{}", latched(&step));

        // A received timed all join has only Received slots.
        let timed =
            wait("done", &["m1", "m2"], WaitMode::All, Some(DEADLINE), Some(WaitOutcome::Received), &["m1", "m2"]);
        let mut step = execution(after_requests(2, timed), &replies, at(NOW));
        let asked = ask::<Value>(&mut step, 2);
        let slots = block_on(step.wait_all_timeout("done", &asked, SECOND)).unwrap();
        assert_eq!(slots, [Waited::Received(json!(1)), Waited::Received(json!("not a number"))]);

        // A first join: the winner's position and value; the losers' replies are never decoded.
        let first = wait("done", &three, WaitMode::First, None, Some(WaitOutcome::Received), &["m2"]);
        let replies = [("m1", json!("loser")), ("m2", json!(2)), ("m3", json!("loser"))];
        let mut step = execution(after_requests(3, first), &replies, at(NOW));
        let asked = ask::<u32>(&mut step, 3);
        assert_eq!(block_on(step.wait_first("done", &asked)).unwrap(), (1, 2));
        for (outcome, received, expected) in [
            (WaitOutcome::Received, &["m3"][..], Waited::Received((2, 3))),
            (WaitOutcome::TimedOut, &[][..], Waited::TimedOut),
        ] {
            let first = wait("done", &three, WaitMode::First, Some(DEADLINE), Some(outcome), received);
            let replies = [("m3", json!(3)), ("m1", json!("loser"))];
            let mut step = execution(after_requests(3, first), &replies, at("2027-01-01T00:00:00Z"));
            let asked = ask::<u32>(&mut step, 3);
            assert_eq!(block_on(step.wait_first_timeout("done", &asked, SECOND)).unwrap(), expected, "{outcome:?}");
            assert_eq!(latched(&step), "none");
        }
    }

    /// Scenario: Decode selection and failure: the second selected value fails to decode for good and keeps the
    /// outcome, and a value whose decoder panics leaves the marker, which blocks later helpers.
    #[test]
    fn a_selected_value_that_does_not_decode_or_whose_decoder_panics_fails_for_good() {
        let three = ["m1", "m2", "m3"];
        let journal = after_requests(3, wait("done", &three, WaitMode::All, None, Some(WaitOutcome::Received), &three));
        let replies = [("m1", json!(1)), ("m2", json!("two")), ("m3", json!(3))];
        let mut step = execution(journal.clone(), &replies, at(NOW));
        let asked = ask::<u32>(&mut step, 3);
        assert!(block_on(step.wait_all("done", &asked)).is_err());
        let why = "the saved reply of wait `done` does not decode as the type asked for, at position 1 (request m2)";
        assert!(latched(&step).contains(why), "{}", latched(&step));
        assert!(latched(&step).contains("fix the code and send a public Continue"), "{}", latched(&step));

        /// A reply whose decoder panics.
        struct Exploding;
        impl<'de> Deserialize<'de> for Exploding {
            fn deserialize<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
                panic!("the decoder panicked")
            }
        }
        let mut step = execution(journal, &replies, at(NOW));
        let asked = ask::<Exploding>(&mut step, 3);
        assert!(catch_unwind(AssertUnwindSafe(|| block_on(step.wait_all("done", &asked)))).is_err());
        assert_eq!(latched(&step), "in progress wait done");
        let mut invoked = false;
        let _ = block_on(step.run("next", |_key| {
            invoked = true;
            async { Ok::<_, HandlerError>(()) }
        }));
        assert!(!invoked && latched(&step) == "in progress wait done", "the marker blocks later helpers");
    }

    type Call = fn(&mut Step, &[usize]) -> Result<(), HandlerError>;

    fn all_of(step: &mut Step, ns: &[usize]) -> Result<(), HandlerError> {
        block_on(step.wait_all::<Value>("done", &handles(ns))).map(|_| ())
    }

    fn first_of(step: &mut Step, ns: &[usize]) -> Result<(), HandlerError> {
        block_on(step.wait_first::<Value>("done", &handles(ns))).map(|_| ())
    }

    /// Scenarios: Order changed on replay; and Capacity and deadline, of a saved timed join replayed with an invalid
    /// duration.
    #[test]
    fn replay_matches_the_exact_ordered_list_mode_and_deadline_presence() {
        let saved = |mode, until| after_requests(3, wait("done", &["m1", "m2"], mode, until, None, &[]));
        let cases: [(Call, &[usize], &str); 5] = [
            (all_of, &[2, 1], "is saved for all of the requests m1, m2, not for all of the requests m2, m1"),
            (all_of, &[1, 2, 3], "not for all of the requests m1, m2, m3"),
            (all_of, &[1, 3], "not for all of the requests m1, m3"),
            (all_of, &[1], "not for the request m1"),
            (first_of, &[1, 2], "not for the first of the requests m1, m2"),
        ];
        for (call, ns, why) in cases {
            let mut step = execution(saved(WaitMode::All, None), &[("m1", json!(1))], at(NOW));
            ask::<Value>(&mut step, 3);
            assert!(call(&mut step, ns).is_err());
            assert!(latched(&step).contains(why), "{why}: {}", latched(&step));
            assert_eq!(step.journal, saved(WaitMode::All, None), "the saved wait stays");
        }
        let mut step = execution(saved(WaitMode::First, None), &[], at(NOW));
        ask::<Value>(&mut step, 3);
        assert!(all_of(&mut step, &[1, 2]).is_err());
        let why = "saved for the first of the requests m1, m2, not for all of";
        assert!(latched(&step).contains(why), "{}", latched(&step));

        // Deadline presence, both ways.
        let mut step = execution(saved(WaitMode::All, Some(DEADLINE)), &[], at(NOW));
        ask::<Value>(&mut step, 3);
        assert!(all_of(&mut step, &[1, 2]).is_err());
        let why = "wait `done` is saved with a deadline, which Step::wait_all cannot replay";
        assert!(latched(&step).contains(why), "{}", latched(&step));
        let mut step = execution(saved(WaitMode::First, None), &[], at(NOW));
        ask::<Value>(&mut step, 3);
        assert!(block_on(step.wait_first_timeout::<Value>("done", &handles(&[1, 2]), SECOND)).is_err());
        let why = "wait `done` is saved without a deadline, which Step::wait_first_timeout cannot replay";
        assert!(latched(&step).contains(why), "{}", latched(&step));

        // A saved timed join replayed with another, even an invalid, duration keeps its saved deadline.
        for timeout in [Duration::ZERO, MAX_DELAY + SECOND] {
            let mut step = execution(saved(WaitMode::All, Some(DEADLINE)), &[], at(NOW));
            ask::<Value>(&mut step, 3);
            assert!(block_on(step.wait_all_timeout::<Value>("done", &handles(&[1, 2]), timeout)).is_err());
            assert_eq!(latched(&step), format!("waiting {DEADLINE}"), "{timeout:?}");
            let mut step = execution(saved(WaitMode::First, Some(DEADLINE)), &[], at(DEADLINE));
            ask::<Value>(&mut step, 3);
            assert!(block_on(step.wait_first_timeout::<Value>("done", &handles(&[1, 2]), timeout)).is_err());
            assert_eq!(latched(&step), "close 3 TimedOut []", "{timeout:?}");
        }
    }

    /// Scenario: One-request all structural equivalence, in both directions and for the timed pair; a first wait of one
    /// request matches neither.
    #[test]
    fn a_one_request_all_join_and_a_single_wait_replay_each_other() {
        let saved = |until: Option<&str>, outcome| {
            let received: &[&str] = if outcome == Some(WaitOutcome::Received) { &["m1"] } else { &[] };
            after_requests(1, wait("done", &["m1"], WaitMode::All, until, outcome, received))
        };
        // New: the same entry either way.
        for timeout in [None, Some(SECOND * 60)] {
            let mut by_single = execution(requests(1), &[], at(NOW));
            let asked = ask::<Value>(&mut by_single, 1);
            let mut by_join = execution(requests(1), &[], at(NOW));
            let joined = ask::<Value>(&mut by_join, 1);
            match timeout {
                None => {
                    let _ = block_on(by_single.wait("done", &asked[0]));
                    let _ = block_on(by_join.wait_all("done", &joined));
                }
                Some(timeout) => {
                    let _ = block_on(by_single.wait_timeout("done", &asked[0], timeout));
                    let _ = block_on(by_join.wait_all_timeout("done", &joined, timeout));
                }
            }
            assert!(latched(&by_single).starts_with("new "), "{}", latched(&by_single));
            assert_eq!(latched(&by_single), latched(&by_join), "{timeout:?}");
        }
        // Saved by either, replayed by the other.
        let reply = [("m1", json!(7))];
        let mut step = execution(saved(None, Some(WaitOutcome::Received)), &reply, at(NOW));
        let asked = ask::<u32>(&mut step, 1);
        assert_eq!(block_on(step.wait_all("done", &asked)).unwrap(), [7]);
        let mut step = execution(saved(None, Some(WaitOutcome::Received)), &reply, at(NOW));
        let asked = ask::<u32>(&mut step, 1);
        assert_eq!(block_on(step.wait("done", &asked[0])).unwrap(), 7);
        let mut step = execution(saved(Some(DEADLINE), Some(WaitOutcome::TimedOut)), &[], at(NOW));
        let asked = ask::<u32>(&mut step, 1);
        assert_eq!(block_on(step.wait_all_timeout("done", &asked, SECOND)).unwrap(), [Waited::TimedOut]);
        let mut step = execution(saved(Some(DEADLINE), Some(WaitOutcome::Received)), &reply, at(NOW));
        let asked = ask::<u32>(&mut step, 1);
        assert_eq!(block_on(step.wait_timeout("done", &asked[0], SECOND)).unwrap(), Waited::Received(7));
        let mut step = execution(saved(Some(DEADLINE), None), &[], at(DEADLINE));
        let asked = ask::<u32>(&mut step, 1);
        assert!(block_on(step.wait_all_timeout("done", &asked, SECOND)).is_err());
        assert_eq!(latched(&step), "close 1 TimedOut []", "an open single wait decided by the join helper");

        // Mode first never matches all, with one request too.
        let first =
            after_requests(1, wait("done", &["m1"], WaitMode::First, None, Some(WaitOutcome::Received), &["m1"]));
        let mut step = execution(first.clone(), &reply, at(NOW));
        let asked = ask::<u32>(&mut step, 1);
        assert_eq!(block_on(step.wait_first("done", &asked)).unwrap(), (0, 7));
        for single in [true, false] {
            let mut step = execution(first.clone(), &reply, at(NOW));
            let asked = ask::<u32>(&mut step, 1);
            let _ = if single {
                block_on(step.wait("done", &asked[0])).map(|_| ())
            } else {
                block_on(step.wait_all("done", &asked)).map(|_| ())
            };
            let why = "is saved for the first of the requests m1, not for the request m1";
            assert!(latched(&step).contains(why), "{}", latched(&step));
        }
        let mut step = execution(saved(None, Some(WaitOutcome::Received)), &reply, at(NOW));
        let asked = ask::<u32>(&mut step, 1);
        assert!(block_on(step.wait_first("done", &asked)).is_err());
        let why = "saved for the request m1, not for the first of the requests m1";
        assert!(latched(&step).contains(why), "{}", latched(&step));
    }

    /// Scenario: Latch and decoding, of joins: an unpolled join changes nothing, a swallowed join's latch wins over
    /// later helpers, and an earlier latch wins over a join.
    #[test]
    fn the_first_latch_wins_over_and_against_a_join() {
        let mut step = execution(requests(2), &[], at(NOW));
        let asked = ask::<Value>(&mut step, 2);
        drop(step.wait_all("done", &asked));
        drop(step.wait_first_timeout("done", &asked, SECOND));
        assert_eq!((latched(&step), step.cursor, step.seen.len()), ("none".to_owned(), 2, 2), "unpolled: nothing");
        let _ = block_on(step.wait_first("done", &asked));
        let first = latched(&step);
        assert!(first.starts_with("new "), "{first}");
        let mut invoked = false;
        let _ = block_on(step.run("next", |_key| {
            invoked = true;
            async { Ok::<_, HandlerError>(()) }
        }));
        assert!(block_on(step.wait_all("other", &asked)).is_err());
        assert!(!invoked && latched(&step) == first, "the swallowed join's latch stays");

        let mut step = execution(requests(2), &[], at(NOW));
        step.latch = Some(Latch::InProgress("step", "a".to_owned()));
        assert!(block_on(step.wait_all_timeout::<Value>("done", &handles(&[1, 2]), SECOND)).is_err());
        assert_eq!((latched(&step), step.seen.len()), ("in progress step a".to_owned(), 0), "an earlier latch wins");
    }

    /// Scenario: Send future and borrowed handles: a flow that joins a `Vec` or an array of requests whose reply type is
    /// `Send` but not `Sync` has a `Send` future.
    #[test]
    fn a_flow_that_joins_borrowed_handles_of_a_reply_that_is_not_sync_is_send() {
        struct Joins;
        impl Flow for Joins {
            const TYPE: &'static str = "joins";
            type Input = String;
            type Output = ();

            async fn run(&self, step: &mut Step, name: String) -> HandlerResult {
                let a = step.request("a", &Job(name.clone()), |_reply: ReplyTo<Cell<u32>>| Never::Go).await?;
                let b = step.request("b", &Job(name), |_reply: ReplyTo<Cell<u32>>| Never::Go).await?;
                let pair = [a.clone(), b.clone()];
                let all: Vec<Cell<u32>> = step.wait_all("all", &pair).await?;
                let list = vec![a, b];
                let (_, first) = step.wait_first("first", &list).await?;
                let slots = step.wait_all_timeout("slots", &list, SECOND).await?;
                let won = step.wait_first_timeout("won", &pair, SECOND).await?;
                let total = all.len() + slots.len() + first.get() as usize + usize::from(won == Waited::TimedOut);
                step.run("sum", |_key| async move { Ok::<_, HandlerError>(total) }).await?;
                Ok(())
            }
        }
        fn send<F: Future + Send>(_: F) {}
        let mut step = execution(vec![], &[], at(NOW));
        send(Joins.run(&mut step, "j1".into()));
    }
}

#[cfg(test)]
mod cleanup_tests {
    //! Cleanup without a runner: the lookups of the main journal, their latch and decoding, the main requests a cleanup
    //! wait may name, the keys of its steps, and what compiles.

    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::block_on;
    use super::*;
    use serde::Deserializer;
    use serde_json::json;

    fn id(text: &str) -> MessageId {
        MessageId::new(text).unwrap()
    }

    fn step(name: &str, result: Value) -> JournalEntry {
        JournalEntry::Step { id: name.into(), result, at: None }
    }

    fn send(name: &str, message: &str, reply: bool) -> JournalEntry {
        let to = ActorAddress::parse("jobs/j1").unwrap();
        JournalEntry::Send { id: name.into(), to, message: id(message), create: None, reply, on_cancel: None, at: None }
    }

    fn wait(
        name: &str,
        requests: &[&str],
        mode: WaitMode,
        outcome: Option<WaitOutcome>,
        received: &[&str],
    ) -> JournalEntry {
        JournalEntry::Wait {
            id: name.into(),
            requests: requests.iter().map(|r| id(r)).collect(),
            mode,
            until: None,
            outcome,
            received: received.iter().map(|r| id(r)).collect(),
            at: None,
        }
    }

    /// The main journal of the tests: a step `a`, a sleep, requests `ask`, `lost`, `late`, `open` and `never`, a plain
    /// send `note`, a first wait `w` that `ask` (m1) won over `lost` (m2), a wait `t` that timed out on `late` (m3), and
    /// an interrupted open wait `i` on `open` (m4).
    fn main() -> Vec<JournalEntry> {
        vec![
            step("a", json!("r-a")),
            JournalEntry::Sleep {
                id: "nap".into(),
                until: time::parse_instant("2026-11-14T01:00:00Z").unwrap(),
                at: None,
            },
            send("ask", "m1", true),
            send("lost", "m2", true),
            send("note", "m9", false),
            wait("w", &["m1", "m2"], WaitMode::First, Some(WaitOutcome::Received), &["m1"]),
            send("late", "m3", true),
            JournalEntry::Wait {
                id: "t".into(),
                requests: vec![id("m3")],
                mode: WaitMode::All,
                until: Some(time::parse_instant("2026-11-14T00:00:00Z").unwrap()),
                outcome: Some(WaitOutcome::TimedOut),
                received: vec![],
                at: None,
            },
            send("never", "m5", true),
            send("open", "m4", true),
            wait("i", &["m4"], WaitMode::All, None, &[]),
        ]
    }

    /// A cleanup over `cleanup` and the tests' main journal, which keeps the replies to `ask`, to the loser `lost`
    /// (kept before `w` closed) and to `open` (kept while cancelling).
    fn execution(cleanup: Vec<JournalEntry>) -> Cleanup {
        let now = time::parse_instant("2026-11-14T00:00:00Z").unwrap();
        let address = ActorAddress::parse("test.flow/k").unwrap();
        let mut step = Step::cleanup(cleanup, main(), &address, now);
        step.replies = vec![(id("m2"), json!("early loser")), (id("m1"), json!("one")), (id("m4"), json!("four"))];
        Cleanup { step, failure: None }
    }

    fn latched(cleanup: &Cleanup) -> String {
        match &cleanup.latch {
            None => "none".to_owned(),
            Some(Latch::InProgress(kind, id)) => format!("in progress {kind} {id}"),
            Some(Latch::New(entry, _)) => format!("new {}", entry.id()),
            Some(Latch::Permanent(reason)) => format!("permanent {reason}"),
            Some(Latch::Close(index, outcome, _)) => format!("close {index} {outcome:?}"),
            Some(Latch::Parked) => "parked".to_owned(),
            Some(Latch::Again(entry, _)) => format!("again {}", entry.id()),
            Some(Latch::Waiting(_)) => "waiting".to_owned(),
            Some(Latch::Calls(called, _)) => format!("{} calls", called.len()),
            Some(Latch::Signal(index, _)) => format!("signal {index}"),
        }
    }

    fn handle<T>(message: &str) -> Request<T> {
        Request::new(id(message))
    }

    /// A reply whose decoder panics.
    struct Boom;

    impl<'de> Deserialize<'de> for Boom {
        fn deserialize<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
            panic!("the decoder panicked")
        }
    }

    impl fmt::Debug for Boom {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("Boom")
        }
    }

    /// Scenario: Missing and wrong kind. A valid id gives the main key whether saved or not; a saved step or request is
    /// found, an absent one is `None`; an entry of another kind and an invalid id fail for good, not as absence.
    #[test]
    fn lookups_find_saved_main_entries_and_tell_absence_from_another_kind() {
        let mut cleanup = execution(Vec::new());
        assert_eq!(cleanup.main_key("a").unwrap(), "test.flow/k/a");
        assert_eq!(cleanup.main_key("unsaved").unwrap(), "test.flow/k/unsaved", "a valid unsaved id");
        assert_eq!(cleanup.main_result::<String>("a").unwrap(), Some("r-a".to_owned()));
        assert_eq!(cleanup.main_result::<String>("missing").unwrap(), None);
        assert_eq!(cleanup.main_request::<Value>("ask").unwrap().map(|r| r.id().clone()), Some(id("m1")));
        assert!(cleanup.main_request::<Value>("missing").unwrap().is_none());
        assert_eq!(latched(&cleanup), "none");

        type Lookup = fn(&mut Cleanup) -> Result<(), HandlerError>;
        let wrong: [(Lookup, &str); 7] = [
            (
                |c| c.main_result::<Value>("nap").map(drop),
                "main_result asks for the step `nap`, but the main journal holds sleep `nap`",
            ),
            (|c| c.main_result::<Value>("ask").map(drop), "holds request `ask`"),
            (|c| c.main_result::<Value>("w").map(drop), "holds wait `w`"),
            (
                |c| c.main_request::<Value>("note").map(drop),
                "main_request asks for the request `note`, but the main journal holds send `note`",
            ),
            (|c| c.main_request::<Value>("a").map(drop), "holds step `a`"),
            (|c| c.main_key("a/b").map(drop), "main_key: a step id is"),
            (|c| c.main_result::<Value>("").map(drop), "main_result: a step id is"),
        ];
        for (lookup, why) in wrong {
            let mut cleanup = execution(Vec::new());
            assert!(lookup(&mut cleanup).is_err(), "{why}");
            assert!(
                latched(&cleanup).starts_with("permanent ") && latched(&cleanup).contains(why),
                "{}",
                latched(&cleanup)
            );
        }
        let mut cleanup = execution(Vec::new());
        assert!(cleanup.main_request::<Value>("é").is_err());
        assert!(latched(&cleanup).contains("main_request: a step id is"));
    }

    /// Scenarios: Closed main winner or loser; and Reply arrives during cleanup. Only a closed main wait decides: its
    /// winner and its early loser are replied, a timed-out request is closed, and a request of an open main wait or of
    /// no wait is open, also with a kept reply. A cleanup request, or one the run never made, fails for good.
    #[test]
    fn main_reply_answers_from_closed_main_waits_alone() {
        let mut cleanup = execution(vec![send("stop", "c1", true)]);
        assert_eq!(cleanup.main_reply(&handle::<String>("m1")).unwrap(), MainReply::Replied("one".to_owned()));
        assert_eq!(cleanup.main_reply(&handle::<String>("m2")).unwrap(), MainReply::Replied("early loser".to_owned()));
        assert_eq!(cleanup.main_reply(&handle::<String>("m3")).unwrap(), MainReply::Closed, "timed out");
        assert_eq!(cleanup.main_reply(&handle::<String>("m4")).unwrap(), MainReply::Open, "a kept reply, no decision");
        assert_eq!(cleanup.main_reply(&handle::<String>("m5")).unwrap(), MainReply::Open, "never awaited");
        assert_eq!(latched(&cleanup), "none");
        for (message, why) in [("c1", "a cleanup request"), ("m9", "a plain send"), ("zz", "unknown")] {
            let mut cleanup = execution(vec![send("stop", "c1", true)]);
            assert!(cleanup.main_reply(&handle::<Value>(message)).is_err(), "{why}");
            let expected = format!("main_reply was given {message}, which is no request of the main journal");
            assert!(latched(&cleanup).contains(&expected), "{why}: {}", latched(&cleanup));
        }
    }

    /// Scenario: Pure repeated lookup. Lookups repeat with the same answers and leave both journals, the used ids and
    /// the replay cursor as they were; a cleanup step may then use a main id, which it does not share.
    #[test]
    fn lookups_consume_no_id_and_leave_the_replay_where_it_was() {
        let mut cleanup = execution(vec![step("a", json!("c-a"))]);
        block_on(cleanup.run("a", |_key| async { Ok::<_, HandlerError>("never".to_owned()) })).unwrap();
        let before = (cleanup.journal.clone(), cleanup.seen.clone(), cleanup.cursor, cleanup.main.clone());
        for _ in 0..2 {
            assert_eq!(cleanup.main_key("b").unwrap(), "test.flow/k/b");
            assert_eq!(cleanup.main_result::<String>("a").unwrap().as_deref(), Some("r-a"));
            assert!(cleanup.main_request::<Value>("never").unwrap().is_some());
            assert_eq!(cleanup.main_reply(&handle::<String>("m4")).unwrap(), MainReply::Open);
            assert_eq!(cleanup.main_journal(), main().as_slice());
        }
        let after = (cleanup.journal.clone(), cleanup.seen.clone(), cleanup.cursor, cleanup.main.clone());
        assert_eq!(after, before);
        assert_eq!(latched(&cleanup), "none");
        let next = block_on(cleanup.run("nap", |key| async move { Ok::<_, HandlerError>(key) }));
        assert!(next.is_err(), "suspends");
        assert_eq!(latched(&cleanup), "new nap", "a main id is free in the cleanup");
    }

    /// Scenario: Pure repeated lookup, after a latch. Every lookup then suspends without decoding (a decoder that would
    /// panic is not called) and keeps the first latch, a permanent one or a new entry.
    #[test]
    fn after_a_latch_lookups_suspend_without_decoding_or_replacing_it() {
        let mut refused = execution(Vec::new());
        assert!(refused.main_result::<Value>("nap").is_err());
        let mut fresh = execution(Vec::new());
        assert!(block_on(fresh.run("x", |_key| async { Ok::<_, HandlerError>(1) })).is_err());
        for mut cleanup in [refused, fresh] {
            let first = latched(&cleanup);
            assert!(cleanup.main_key("a").is_err_and(|e| e.error().is::<Suspend>()));
            assert!(cleanup.main_key("a/b").is_err_and(|e| e.error().is::<Suspend>()), "not even the id is checked");
            assert!(cleanup.main_result::<Boom>("a").is_err_and(|e| e.error().is::<Suspend>()), "never decoded");
            assert!(cleanup.main_request::<Value>("a").is_err_and(|e| e.error().is::<Suspend>()));
            assert!(
                cleanup.main_reply(&handle::<Boom>("m1")).is_err_and(|e| e.error().is::<Suspend>()),
                "never decoded"
            );
            assert_eq!(latched(&cleanup), first);
        }
    }

    /// Scenario: Lookup decoding cannot be swallowed. A typed lookup that does not decode latches a permanent failure,
    /// and a decoder's caught panic leaves the in-progress marker; a decode that succeeds clears its marker.
    #[test]
    fn a_decoding_failure_latches_for_good_and_a_caught_decoder_panic_leaves_the_marker() {
        let mut cleanup = execution(Vec::new());
        assert!(cleanup.main_result::<u32>("a").is_err());
        assert!(latched(&cleanup).contains("the saved result of main step `a` does not decode as the type asked for"));
        let mut cleanup = execution(Vec::new());
        assert!(cleanup.main_reply(&handle::<u32>("m1")).is_err());
        assert!(latched(&cleanup).contains("the kept reply to main request `ask` does not decode"));

        let mut cleanup = execution(Vec::new());
        assert!(catch_unwind(AssertUnwindSafe(|| cleanup.main_result::<Boom>("a"))).is_err());
        assert_eq!(latched(&cleanup), "in progress lookup a");
        let mut cleanup = execution(Vec::new());
        assert!(catch_unwind(AssertUnwindSafe(|| cleanup.main_reply(&handle::<Boom>("m2")))).is_err());
        assert_eq!(latched(&cleanup), "in progress lookup lost");
        let mut cleanup = execution(Vec::new());
        assert!(catch_unwind(AssertUnwindSafe(|| cleanup.main_reply(&handle::<Boom>("m3")))).is_ok(), "no value");
        assert_eq!(latched(&cleanup), "none");
    }

    /// Scenario: Raw journal view. The raw journal is the fixed main journal, as saved.
    #[test]
    fn the_raw_view_is_the_saved_main_journal() {
        let cleanup = execution(Vec::new());
        assert_eq!(cleanup.main_journal(), main().as_slice());
        assert!(
            matches!(&cleanup.main_journal()[4], JournalEntry::Send { to, reply: false, .. } if to.as_str() == "jobs/j1")
        );
    }

    /// Scenarios: Mixed join and early reply; and Closed or reused request. A new cleanup wait may name its own earlier
    /// request with main requests no closed main wait names, an interrupted open one's and a never-awaited one's; a
    /// request a closed main wait names (its winner, its loser or a timed-out one) or one another cleanup wait names is
    /// refused for good. The main code's waits name only main requests.
    #[test]
    fn a_cleanup_wait_names_cleanup_requests_and_main_requests_no_closed_main_wait_names() {
        let ours = vec![send("stop", "c1", true)];
        let mut cleanup = execution(ours.clone());
        block_on(cleanup.request("stop", &Job, |_: ReplyTo<Value>| Never::Go)).unwrap();
        let asked = [handle::<Value>("m4"), handle("c1"), handle("m5")];
        let _ = block_on(cleanup.wait_all("both", &asked));
        assert_eq!(latched(&cleanup), "new both");
        let JournalEntry::Wait { outcome, received, .. } = (match &cleanup.latch {
            Some(Latch::New(entry, _)) => entry.clone(),
            _ => unreachable!(),
        }) else {
            unreachable!()
        };
        assert_eq!((outcome, received), (None, vec![]), "only m4 has a kept reply: open");

        for (message, why) in [
            ("m1", "the closed main wait `w` names"),
            ("m2", "the closed main wait `w` names"),
            ("m3", "the closed main wait `t` names"),
            ("m9", "no earlier request of the cleanup or main journal"),
        ] {
            let mut cleanup = execution(ours.clone());
            block_on(cleanup.request("stop", &Job, |_: ReplyTo<Value>| Never::Go)).unwrap();
            let _ = block_on(cleanup.wait("w2", &handle::<Value>(message)));
            assert!(latched(&cleanup).contains(why), "{message}: {}", latched(&cleanup));
        }
        let reused = vec![send("stop", "c1", true), wait("first", &["m4"], WaitMode::All, None, &[])];
        let mut cleanup = execution(reused);
        block_on(cleanup.request("stop", &Job, |_: ReplyTo<Value>| Never::Go)).unwrap();
        let _ = block_on(cleanup.wait("first", &handle::<Value>("m4")));
        assert_eq!(latched(&cleanup), "close 1 Received", "the open cleanup wait closes on the kept reply");
        let mut cleanup = execution(vec![
            send("stop", "c1", true),
            wait("first", &["m4"], WaitMode::All, Some(WaitOutcome::Received), &["m4"]),
        ]);
        block_on(cleanup.request("stop", &Job, |_: ReplyTo<Value>| Never::Go)).unwrap();
        assert_eq!(block_on(cleanup.wait("first", &handle::<Value>("m4"))).unwrap(), json!("four"));
        let _ = block_on(cleanup.wait("again", &handle::<Value>("m4")));
        assert!(latched(&cleanup).contains("names the request m4 of the wait `first`"), "{}", latched(&cleanup));

        let now = time::parse_instant("2026-11-14T00:00:00Z").unwrap();
        let address = ActorAddress::parse("test.flow/k").unwrap();
        let mut main_code = Step::new(vec![send("stop", "c1", true)], &address, now);
        block_on(main_code.request("stop", &Job, |_: ReplyTo<Value>| Never::Go)).unwrap();
        let _ = block_on(main_code.wait("w", &handle::<Value>("m4")));
        assert!(latched_step(&main_code).contains("no earlier request of the journal"));
    }

    fn latched_step(step: &Step) -> String {
        match &step.latch {
            Some(Latch::Permanent(reason)) => reason.clone(),
            _ => "other".to_owned(),
        }
    }

    /// Scenario: Separate namespaces. A cleanup step's key is `<run>/cancel/<id>`, a main step's `<run>/<id>`.
    #[test]
    fn cleanup_step_keys_have_their_own_prefix() {
        let mut cleanup = execution(Vec::new());
        let key = std::sync::Mutex::new(String::new());
        let _ = block_on(cleanup.run("a", |k| {
            *key.lock().unwrap() = k;
            async { Ok::<_, HandlerError>(()) }
        }));
        assert_eq!(*key.lock().unwrap(), "test.flow/k/cancel/a");
        assert_eq!(format!("{cleanup:?}"), r#"Cleanup { run: "test.flow/k", cursor: 0, .. }"#);
    }

    /// `jobs/j1`.
    #[derive(Clone, Serialize, Deserialize)]
    struct Job;

    impl ActorRef for Job {
        const TYPE: &'static str = "jobs";
        type Message = Never;
    }

    /// A message that replay never builds.
    #[derive(Serialize, Deserialize, JsonSchema)]
    enum Never {
        Go,
    }

    /// A flow that keeps the default cleanup.
    struct Plain;

    impl Flow for Plain {
        const TYPE: &'static str = "test.plain";
        type Input = ();
        type Output = ();

        async fn run(&self, _step: &mut Step, _input: ()) -> HandlerResult {
            Ok(())
        }
    }

    /// A cleanup that holds a reply type that is `Send` but not `Sync` across its awaits, and borrows the cleanup in
    /// turn for lookups, a helper through `DerefMut` and a wait.
    struct Custom;

    impl Flow for Custom {
        const TYPE: &'static str = "test.custom";
        type Input = String;
        type Output = ();

        async fn run(&self, _step: &mut Step, _input: String) -> HandlerResult {
            Ok(())
        }

        async fn on_cancel(&self, cleanup: &mut Cleanup, input: String) -> HandlerResult {
            let started: Option<Request<Cell<u32>>> = cleanup.main_request("start")?;
            let Some(started) = started else {
                return Ok(());
            };
            let answer: MainReply<Cell<u32>> = cleanup.main_reply(&started)?;
            let key = cleanup.main_key("start")?;
            cleanup.run("note", |_key| async move { Ok::<_, HandlerError>(format!("{input} {key}")) }).await?;
            if let MainReply::Replied(size) = answer {
                cleanup.run("size", |_key| async move { Ok::<_, HandlerError>(size.get()) }).await?;
            } else {
                let size: Cell<u32> = cleanup.wait("started", &started).await?;
                cleanup.run("late-size", |_key| async move { Ok::<_, HandlerError>(size.get()) }).await?;
            }
            Ok(())
        }
    }

    fn require_send<T: Send>(_: T) {}

    /// The default and a custom cleanup compile, and both cleanup futures are `Send`.
    #[test]
    fn default_and_custom_cleanups_are_send() {
        let mut cleanup = execution(Vec::new());
        require_send(Plain.on_cancel(&mut cleanup, ()));
        require_send(Custom.on_cancel(&mut cleanup, "in".to_owned()));
        assert!(block_on(Plain.on_cancel(&mut cleanup, ())).is_ok());
        assert_eq!(latched(&cleanup), "none", "the default does nothing");
        assert!(block_on(Custom.on_cancel(&mut cleanup, "in".to_owned())).is_ok(), "no request `start`: done");
    }
}
