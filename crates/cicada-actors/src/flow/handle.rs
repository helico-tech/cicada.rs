//! [`FlowHandle`]: a run as the code that started it sees it, on a node or over HTTP.

use std::fmt;
use std::time::Duration;

use cicada::runtime::{ActorApiError, ActorCalls};
use cicada::store::MessageId;
use cicada::{ActorAddress, ActorRef};
use serde::Serialize;
use tokio::time::Instant;

use super::{Flow, FlowMsg, FlowOutcome, FlowRun, FlowState, FlowStatus, outcome};

/// The first pause between two reads of [`FlowHandle::result`].
const FIRST_PAUSE: Duration = Duration::from_millis(50);
/// The longest pause between two reads of [`FlowHandle::result`].
const LONGEST_PAUSE: Duration = Duration::from_secs(1);
/// How long after its deadline [`FlowHandle::result`] waits for the answer of a read.
const GRACE: Duration = Duration::from_secs(1);

/// A run of the flow `F` in reach of `api`: [`FlowRun::start`] gives one, and [`FlowRun::handle`] makes one for a run
/// that somebody else started. It awaits the run's result, reads its status, sends it signals and cancels it, the same
/// with an `ActorSystem` and with an `ActorClient` of `cicada-client`.
///
/// It borrows `api` and keeps nothing else: drop it, or make another one, at any time. A task that outlives the borrow
/// owns the system or the client, both cheap to clone, and calls [`FlowRun::handle`] itself.
///
/// A run that does not exist, also one that was deleted or removed itself after its [`Flow::keep`], is
/// [`ActorApiError::NoSuchInstance`]. Over HTTP, [`Self::status`] and [`Self::result`] read the actor, which a token of
/// the scope `worker` may not: that is [`ActorApiError::Fatal`] with the server's `403`.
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
}

impl<'a, F: Flow> FlowHandle<'a, F> {
    pub(super) fn new(api: &'a dyn ActorCalls, run: FlowRun<F>, created: bool) -> Self {
        Self { api, run, created }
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
        Ok(self.state(&self.address()?).await?.status)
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
    /// On a `TestActors` node no turn runs by itself: call `test.run_until_idle()`, or `test.advance_time_by(..)` for a
    /// run that sleeps, before this.
    pub async fn result(&self, timeout: Duration) -> Result<FlowOutcome<F::Output>, ActorApiError> {
        let run = self.address()?;
        let started = Instant::now();
        let left = |until: Duration| until.saturating_sub(started.elapsed());
        let mut last = "no answer yet".to_owned();
        let mut pause = FIRST_PAUSE;
        loop {
            let at_deadline = left(timeout).is_zero();
            match tokio::time::timeout(left(timeout.saturating_add(GRACE)), self.state(&run)).await {
                Ok(Ok(state)) => {
                    last = format!("it is {}", state.status.name());
                    let failure = state.failure.as_deref();
                    if let Some(outcome) = outcome(state.status, &run, state.output, failure) {
                        return Ok(outcome);
                    }
                }
                Ok(Err(e @ ActorApiError::Unavailable(_))) => last = format!("the last read failed: {e}"),
                Ok(Err(e)) => return Err(e),
                Err(_) => break, // no answer in the grace
            }
            if at_deadline {
                break;
            }
            tokio::time::sleep(pause.min(left(timeout))).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
        Err(ActorApiError::TimedOut(format!("{run} had not ended after {timeout:?}: {last}")))
    }

    /// Asks the run to stop: sends it [`FlowMsg::Cancel`] and returns once that is queued. The run stops at its next
    /// turn, runs its cleanup, [`Flow::on_cancel`], and is cancelled when that succeeded: [`Self::result`] waits for
    /// that. A run that ended first keeps its end, so the result can still be done or failed.
    pub async fn cancel(&self) -> Result<(), ActorApiError> {
        self.api.send(&self.run, FlowMsg::Cancel).await?;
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
        Ok(self.api.send(&self.run, signal).await?.id)
    }

    fn address(&self) -> Result<ActorAddress, ActorApiError> {
        self.run.address().map_err(|e| ActorApiError::Invalid(e.to_string()))
    }

    async fn state(&self, address: &ActorAddress) -> Result<FlowState<F::Input, F::Output>, ActorApiError> {
        let state = self.api.read_state(address).await?;
        let state = state.ok_or_else(|| ActorApiError::NoSuchInstance(format!("{address} does not exist")))?;
        serde_json::from_value(state)
            .map_err(|e| ActorApiError::Fatal(format!("The state of {address} cannot be read: {e}")))
    }
}

impl<F> Clone for FlowHandle<'_, F> {
    fn clone(&self) -> Self {
        Self { api: self.api, run: self.run.clone(), created: self.created }
    }
}

impl<F: Flow> fmt::Debug for FlowHandle<'_, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FlowHandle").field("run", &self.run).field("created", &self.created).finish_non_exhaustive()
    }
}
