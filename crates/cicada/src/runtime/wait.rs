//! The polling that the waits of host code share: `wait_outcome` and `wait_state` of [`ActorSystem`](super::ActorSystem)
//! and of the `ActorClient` of `cicada-client`, and the result of a flow run in `cicada-actors`. Public for those crates
//! only, and no part of the API.

use std::fmt::Display;
use std::ops::ControlFlow;
use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::time::Instant;

use super::actor_api::{ActorApiError, ActorCalls, no_such_instance};
use crate::address::{ActorAddress, ActorRef};
use crate::store::MessageId;
use crate::turn::SendOptions;

/// The first pause between two reads.
const FIRST_PAUSE: Duration = Duration::from_millis(50);
/// The longest pause between two reads.
const LONGEST_PAUSE: Duration = Duration::from_secs(1);
/// How long after the deadline a read may still answer.
const GRACE: Duration = Duration::from_secs(1);

/// A wait that began at `started` and may take `timeout`.
#[derive(Debug, Clone, Copy)]
pub struct Wait {
    started: Instant,
    timeout: Duration,
}

impl Wait {
    /// A wait that begins now.
    pub fn new(timeout: Duration) -> Self {
        Self { started: Instant::now(), timeout }
    }

    /// How much is left of a time that began with the wait.
    fn left(&self, of: Duration) -> Duration {
        of.saturating_sub(self.started.elapsed())
    }

    /// Sends `msg` to `to` within the time that is left, and gives its id. The id is chosen here, so that the error can
    /// name it when it is unknown whether the message was accepted: no answer in time ([`ActorApiError::TimedOut`]), or
    /// [`ActorApiError::Unavailable`].
    pub async fn send<R: ActorRef>(
        &self,
        calls: &dyn ActorCalls,
        to: &R,
        msg: impl Into<R::Message>,
    ) -> Result<MessageId, ActorApiError> {
        let id = MessageId::random();
        let send = calls.send_with(to, msg, SendOptions::new().id(id.clone()));
        let unknown = format!("message {id} may have been accepted");
        match tokio::time::timeout(self.left(self.timeout), send).await {
            Ok(Ok(_)) => Ok(id),
            Ok(Err(ActorApiError::Unavailable(why))) => Err(ActorApiError::Unavailable(format!("{why}; {unknown}"))),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                Err(ActorApiError::TimedOut(format!("the send had no answer after {:?}; {unknown}", self.timeout)))
            }
        }
    }

    /// Reads until `judge` gives a `Break` for what was read, whose value this returns; a `Continue` says what was seen
    /// instead. (No single async closure does both: its future would not be `Send` for borrowed data.)
    ///
    /// It reads at once, then after 50 ms, and doubles the pause up to 1 s. It reads once more when the time runs out,
    /// and a read without an answer by then has one more second. A read that is [`ActorApiError::Unavailable`] is tried
    /// again; every other error ends the wait. When the time runs out, this is [`ActorApiError::TimedOut`]: `awaited`,
    /// such as `counter/c1 had not ended`, the timeout, and what the last read saw.
    pub async fn poll<R, T, F: Future<Output = Result<R, ActorApiError>>>(
        &self,
        awaited: String,
        mut read: impl FnMut() -> F,
        mut judge: impl FnMut(R) -> ControlFlow<T, String>,
    ) -> Result<T, ActorApiError> {
        let mut last = "no answer yet".to_owned();
        let mut pause = FIRST_PAUSE;
        loop {
            let at_deadline = self.left(self.timeout).is_zero();
            match tokio::time::timeout(self.left(self.timeout.saturating_add(GRACE)), read()).await {
                Ok(Ok(read)) => match judge(read) {
                    ControlFlow::Break(value) => return Ok(value),
                    ControlFlow::Continue(saw) => last = saw,
                },
                Ok(Err(e @ ActorApiError::Unavailable(_))) => last = format!("the last read failed: {e}"),
                Ok(Err(e)) => return Err(e),
                Err(_) => break, // no answer in the grace
            }
            if at_deadline {
                break;
            }
            tokio::time::sleep(pause.min(self.left(self.timeout))).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
        Err(ActorApiError::TimedOut(format!("{awaited} after {:?}: {last}", self.timeout)))
    }
}

/// The state of the actor at `address`, decoded; [`ActorApiError::NoSuchInstance`] without the actor and
/// [`ActorApiError::Fatal`] when it does not decode as `S`.
pub async fn read_state<S: DeserializeOwned>(
    calls: &dyn ActorCalls,
    address: &ActorAddress,
) -> Result<S, ActorApiError> {
    let state = calls.read_state(address).await?.ok_or_else(|| no_such_instance(address))?;
    serde_json::from_value(state)
        .map_err(|e| ActorApiError::Fatal(format!("The state of {address} cannot be read: {e}")))
}

/// [`Wait::poll`] on the state of the actor at `address` until `until` gives a value.
pub async fn wait_state<S: DeserializeOwned, T>(
    calls: &dyn ActorCalls,
    address: &ActorAddress,
    timeout: Duration,
    mut until: impl FnMut(S) -> Option<T>,
) -> Result<T, ActorApiError> {
    let awaited = format!("{address} had not reached the awaited state");
    let judge = |state| match until(state) {
        Some(value) => ControlFlow::Break(value),
        None => ControlFlow::Continue("the last state read did not fit".to_owned()),
    };
    Wait::new(timeout).poll(awaited, || read_state(calls, address), judge).await
}

/// What a wait says about a message that has not ended.
pub fn unfinished(running: bool, last_error: Option<&str>) -> String {
    let status = if running { "running" } else { "pending" };
    let failure = last_error.map(|e| format!("; its last attempt failed: {e}")).unwrap_or_default();
    format!("it is {status}{failure}")
}

/// The error of a wait after a send for a message whose record is gone.
pub fn no_record(id: impl Display) -> ActorApiError {
    ActorApiError::Fatal(format!("message {id} was sent, but its record is gone, so how it ended is unknown"))
}
