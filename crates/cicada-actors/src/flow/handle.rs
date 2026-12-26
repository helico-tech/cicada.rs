//! [`FlowHandle`]: a run as the code that started it sees it, on a node or over HTTP.

use std::fmt;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::api::flows::{FlowRunStatus, FlowRunView};
use cicada::runtime::wait::{self, Wait};
use cicada::runtime::{ActorApiError, ActorCalls, SendReceipt};
use cicada::store::MessageId;
use cicada::time::Timestamp;
use cicada::{ActorAddress, ActorRef};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{Flow, FlowMsg, FlowOutcome, FlowRun, FlowState, FlowStatus, not_failed, outcome};

/// Which failure of which run one is: how often the run had been retried, and when it ended.
type Failure = (u32, Option<Timestamp>);

/// A run of the flow `F` in reach of `api`: [`FlowRun::start`] gives one, and [`FlowRun::handle`] makes one for a run
/// that somebody else started. It awaits the run's result, reads its status, sends it signals, cancels it and
/// retries it once it failed, the same with an `ActorSystem` and with an `ActorClient` of `cicada-client`.
///
/// It borrows `api` and keeps only what it retried, which its clones share: drop it, or make another one, at any time.
/// A task that outlives the borrow owns the system or the client, both cheap to clone, and calls [`FlowRun::handle`]
/// itself.
///
/// A run that does not exist, also one that was deleted or removed itself after its [`Flow::keep`], is
/// [`ActorApiError::NoSuchInstance`].
///
/// Over HTTP, [`Self::status`], [`Self::result`] and [`Self::retry`] read the run through the flow routes
/// (`flow_routes`, ADR 0122), which take a token of the scope `worker`. From a server without them they read the actor,
/// which needs the scope `read`: a `worker` token alone is then [`ActorApiError::Fatal`] with the server's `403`.
///
/// ```
/// # use cicada::prelude::*;
/// # use cicada_actors::{Flow, FlowActor, FlowOutcome, FlowRun, Step};
/// # use cicada_test::TestActors;
/// # use std::time::Duration;
/// # struct Greet;
/// # impl Flow for Greet {
/// #     const TYPE: &'static str = "greet";
/// #     type Input = String;
/// #     type Output = String;
/// #     async fn run(&self, _step: &mut Step, name: String) -> Result<String, HandlerError> {
/// #         Ok(format!("Hello {name}"))
/// #     }
/// # }
/// # #[tokio::main(flavor = "current_thread", start_paused = true)]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # let test = TestActors::builder().with(|node| node.host(FlowActor::new(Greet))).build().await?;
/// # let api = test.system();
/// let run = FlowRun::<Greet>::named("g1").start(api, "Ada".to_owned()).await?;
/// # test.run_until_idle().await;
/// match run.result(Duration::from_secs(30)).await? {
///     FlowOutcome::FlowDone { output, .. } => assert_eq!(output, "Hello Ada"),
///     FlowOutcome::FlowFailed { reason, .. } => panic!("{reason}"),
///     FlowOutcome::FlowCancelled { .. } => panic!("cancelled"),
/// }
/// # Ok(())
/// # }
/// ```
pub struct FlowHandle<'a, F> {
    api: &'a dyn ActorCalls,
    run: FlowRun<F>,
    created: bool,
    /// The failure that the last [`Self::retry`] was sent for, which is no result any more.
    retried: Arc<Mutex<Option<Failure>>>,
}

impl<'a, F: Flow> FlowHandle<'a, F> {
    pub(super) fn new(api: &'a dyn ActorCalls, run: FlowRun<F>, created: bool) -> Self {
        Self { api, run, created, retried: Arc::default() }
    }

    /// Whether the [`FlowRun::start`] that gave this handle created the run; `false` when it found one, whose input it
    /// kept, and always on a handle of [`FlowRun::handle`].
    pub fn created(&self) -> bool {
        self.created
    }

    /// The run's ref, for calls the handle does not have, such as `ActorClient::state` for the run's progress.
    pub fn run(&self) -> &FlowRun<F> {
        &self.run
    }

    /// The run's status now.
    pub async fn status(&self) -> Result<FlowStatus, ActorApiError> {
        Ok(self.read(&self.address()?).await?.status)
    }

    /// Waits for the run's end and returns how it ended: done with its output, cancelled, or failed with its reason. At
    /// once when it has ended already. A failed run is an `Ok` too: only the wait itself can be an error.
    ///
    /// [`ActorApiError::TimedOut`] when `timeout` passes first; the text says what the run was doing. The wait only
    /// reads, so the run goes on, and a later call waits again.
    ///
    /// It reads the run's state at once, then after 50 ms, and doubles the pause up to 1 s. It reads once more when the
    /// timeout passes, so an end just before that is seen. A read without an answer by then has one more second, so the
    /// call takes at most a second longer than `timeout`. A read that fails with [`ActorApiError::Unavailable`], such as
    /// a node that restarts or a wrong port, is tried again until the time runs out, whose text then holds that error.
    /// Every other error ends the wait.
    ///
    /// After [`Self::retry`] on this handle, or on a clone of it, it never returns the failure from before the retry:
    /// that counts as not ended yet. Another handle may still read the old failure until the run has handled the retry.
    ///
    /// On a `TestActors` node no turn runs by itself: call `test.run_until_idle()`, or `test.advance_time_by(..)` for a
    /// run that sleeps, before this.
    pub async fn result(&self, timeout: Duration) -> Result<FlowOutcome<F::Output>, ActorApiError> {
        let run = self.address()?;
        let awaited = format!("{run} had not ended");
        Wait::new(timeout)
            .poll(
                awaited,
                || self.read(&run),
                |seen| {
                    if seen.status == FlowStatus::Failed && self.is_retried(&seen) {
                        return ControlFlow::Continue("it is failed, and has not handled its retry yet".to_owned());
                    }
                    let saw = format!("it is {}", seen.status.name());
                    let outcome = outcome(seen.status, &run, seen.output, seen.failure.as_deref());
                    outcome.map_or(ControlFlow::Continue(saw), ControlFlow::Break)
                },
            )
            .await
    }

    /// Asks the run to stop: sends it [`FlowMsg::Cancel`] and returns once that is queued. The run stops at its next
    /// turn, runs its cleanup, [`Flow::on_cancel`], and is cancelled when that succeeded: [`Self::result`] waits for
    /// that. A run that ended first keeps its end, so the result can still be done or failed.
    pub async fn cancel(&self) -> Result<(), ActorApiError> {
        self.send(FlowMsg::Cancel).await?;
        Ok(())
    }

    /// Runs the failed run again from where it failed, such as after a fix of the flow's code: sends it
    /// [`FlowMsg::Retry`] and returns once that is queued; [`Self::result`] then awaits the new end. What worked before
    /// the failed step is not repeated, and the step gets the idempotency key it had.
    ///
    /// When the run failed because a run it had requested failed ([`Step::request_flow`](super::Step::request_flow)),
    /// that one goes on where it failed too, and so on down the tree. One that cannot be retried ends the run with a
    /// reason that names it.
    ///
    /// It reads the run first. [`ActorApiError::Invalid`] with the reason, and nothing sent, for a run that has not
    /// failed, for a cancelled run whose cleanup failed, for a run that saved anything but a failed step or a wait
    /// after the step whose error it passed on, and for one whose cleanup saved any entry, as those may have undone
    /// earlier steps: start a new run under another key. When somebody else retried the run in between, the message is refused,
    /// and the result is the end of their retry.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada_actors::{Flow, FlowActor, FlowOutcome, FlowRun, Step};
    /// # use cicada_test::TestActors;
    /// # use std::sync::atomic::{AtomicBool, Ordering};
    /// # use std::time::Duration;
    /// # static FIXED: AtomicBool = AtomicBool::new(false);
    /// # struct Greet;
    /// # impl Flow for Greet {
    /// #     const TYPE: &'static str = "greet";
    /// #     type Input = String;
    /// #     type Output = String;
    /// #     async fn run(&self, step: &mut Step, name: String) -> Result<String, HandlerError> {
    /// #         step.run("greet", |_key| async move {
    /// #             if !FIXED.load(Ordering::SeqCst) { return Err(HandlerError::permanent("no template")); }
    /// #             Ok(format!("Hello {name}"))
    /// #         }).await
    /// #     }
    /// # }
    /// # #[tokio::main(flavor = "current_thread", start_paused = true)]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let test = TestActors::builder().with(|node| node.host(FlowActor::new(Greet))).build().await?;
    /// # let run = FlowRun::<Greet>::named("g1").start(test.system(), "Ada".to_owned()).await?;
    /// # test.run_until_idle().await;
    /// let outcome = run.result(Duration::from_secs(30)).await?;
    /// assert!(matches!(outcome, FlowOutcome::FlowFailed { reason, .. } if reason == "no template"));
    /// # FIXED.store(true, Ordering::SeqCst);
    /// // Once the fix is deployed:
    /// run.retry().await?;
    /// # test.run_until_idle().await;
    /// let outcome = run.result(Duration::from_secs(30)).await?;
    /// assert!(matches!(outcome, FlowOutcome::FlowDone { output, .. } if output == "Hello Ada"));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A run that is stuck has not failed, so this refuses it: `ActorClient::retry_run` and the route
    /// `POST /flows/{type}/{key}/retry` move it on.
    pub async fn retry(&self) -> Result<(), ActorApiError> {
        let run = self.address()?;
        let seen = self.read(&run).await?;
        if let Some(refusal) = seen.retry_refusal {
            return Err(ActorApiError::Invalid(refusal));
        }
        self.send(FlowMsg::Retry).await?;
        *self.retried.lock().unwrap() = Some((seen.retries, seen.ended_at));
        Ok(())
    }

    /// Sends the run the signal `name` with `value`, which the flow takes with [`Step::signal`](super::Step::signal),
    /// and returns the id of its message once that is queued. The run keeps the signal until it waits for one of that
    /// name, so it may come early; it must exist, or this is [`ActorApiError::NoSuchInstance`].
    ///
    /// The outcome of the message says whether the run kept it: it fails, with the reason, on a run that has ended and
    /// on one that keeps too many already ([`FlowMsg::Signal`]). A value that does not fit the type the flow asks for
    /// is dropped, and the run waits on: its open wait says why
    /// ([`JournalEntry::Signal`](super::JournalEntry::Signal)). A name or a value that no run takes is
    /// [`ActorApiError::Invalid`], and nothing is sent.
    ///
    /// Each call is a new signal. To try again without sending two, send [`FlowMsg::signal`] with an id of your own
    /// ([`SendOptions::id`](cicada::SendOptions::id)): the store takes one message per id.
    pub async fn signal<T: Serialize + ?Sized>(&self, name: &str, value: &T) -> Result<MessageId, ActorApiError> {
        let signal = FlowMsg::signal(name, value).map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        Ok(self.send(signal).await?.id)
    }

    /// Sends the run `message`. The error of a missing run says no more than that: the cure that a send names, to create
    /// the actor, is none for a run.
    async fn send(&self, message: FlowMsg) -> Result<SendReceipt, ActorApiError> {
        self.api.send(&self.run, message).await.map_err(|e| match (e, self.address()) {
            (ActorApiError::NoSuchInstance(_), Ok(run)) => {
                ActorApiError::NoSuchInstance(format!("{run} does not exist"))
            }
            (e, _) => e,
        })
    }

    /// Whether the end that was `seen` is the one that this handle, or a clone of it, sent a retry for.
    fn is_retried(&self, seen: &Seen<F::Output>) -> bool {
        *self.retried.lock().unwrap() == Some((seen.retries, seen.ended_at))
    }

    fn address(&self) -> Result<ActorAddress, ActorApiError> {
        self.run.address().map_err(|e| ActorApiError::Invalid(e.to_string()))
    }

    /// Reads the run at `address`, through the flow routes when `api` has them, else from the state of its actor.
    async fn read(&self, address: &ActorAddress) -> Result<Seen<F::Output>, ActorApiError> {
        match self.api.flow_run(address).await? {
            Some(view) => Seen::of(view),
            None => {
                let state: FlowState<F::Input, F::Output> = wait::read_state(self.api, address).await?;
                Ok(Seen {
                    retry_refusal: state.retry_refusal(address),
                    status: state.status,
                    output: state.output,
                    failure: state.failure,
                    retries: state.retries,
                    ended_at: state.ended_at,
                })
            }
        }
    }
}

/// What one read of a run says.
struct Seen<O> {
    status: FlowStatus,
    output: Option<O>,
    failure: Option<String>,
    retries: u32,
    ended_at: Option<Timestamp>,
    /// Why a retry is refused; `None` when it is not.
    retry_refusal: Option<String>,
}

impl<O: DeserializeOwned> Seen<O> {
    /// The run of `view`, with its output decoded.
    fn of(view: FlowRunView) -> Result<Self, ActorApiError> {
        let run = &view.run;
        let unreadable = |why: String| ActorApiError::Fatal(format!("The run {run} cannot be read: {why}"));
        let status = match view.status {
            FlowRunStatus::Running => FlowStatus::Running,
            FlowRunStatus::Cancelling => FlowStatus::Cancelling,
            FlowRunStatus::Done => FlowStatus::Done,
            FlowRunStatus::Cancelled => FlowStatus::Cancelled,
            FlowRunStatus::Failed => FlowStatus::Failed,
            other => return Err(unreadable(format!("the status {other:?} is not known here"))),
        };
        let output = match status {
            FlowStatus::Done => {
                let output = O::deserialize(view.output.unwrap_or_default());
                Some(output.map_err(|e| unreadable(format!("its output does not decode: {e}")))?)
            }
            _ => None,
        };
        let retry_refusal = view.not_retryable.or_else(|| not_failed(status, run));
        let (retries, ended_at) = (view.retries, view.ended_at);
        Ok(Self { status, output, failure: view.failure, retries, ended_at, retry_refusal })
    }
}

impl<F> Clone for FlowHandle<'_, F> {
    fn clone(&self) -> Self {
        Self { api: self.api, run: self.run.clone(), created: self.created, retried: self.retried.clone() }
    }
}

impl<F: Flow> fmt::Debug for FlowHandle<'_, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FlowHandle").field("run", &self.run).field("created", &self.created).finish_non_exhaustive()
    }
}
