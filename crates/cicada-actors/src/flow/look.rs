//! What the store says about the next turn of a flow run: when it is due, how often it failed, and whether the run is
//! stuck, which its state alone does not tell. A turn that fails for good writes no state, so the run still says that
//! it runs.

use cicada::ActorAddress;
use cicada::api::flows::{FlowRunStuckReason, FlowRunStuckView, FlowRunView};
use cicada::runtime::{ActorSnapshot, ActorSystem};
use cicada::store::{NextTurn, NextTurnOf, OutcomeStatus};
use cicada_axum::support::ApiError;
use serde_json::Value;

use super::{FlowState, FlowStatus};

/// How often a run is read again when a turn of it commits between the read of its state and that of its mailbox. Each
/// such commit is progress, so a run that moves on during every read is not stuck.
const LOOKS: usize = 5;

/// Where a run stands, as far as it says what to ask the store about it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    /// It has ended.
    Ended,
    /// It waits for a reply or a signal without a deadline: no message of its own is to come.
    Waits,
    /// No turn has begun it: its first message is a `Start`, with the route of its caller, or a `Continue`. A run that
    /// was created with a journal is one too.
    New,
    /// A `Continue` of its own runs its next turn.
    Armed,
}

impl Standing {
    pub(super) fn of(state: &FlowState<Value, Value>) -> Self {
        if state.status.is_ended() {
            Self::Ended
        } else if state.armed.is_some() {
            Self::Armed
        } else if state.open_wait().is_some() {
            Self::Waits
        } else {
            Self::New
        }
    }

    /// What to ask about `run`: the messages that make it go on whatever it does, and which of its messages tells why
    /// it does not. A reply or a signal makes only some waits go on, and a run that is `cancelling` ignores a `Cancel`.
    pub(super) fn ask(self, run: &ActorAddress, cancelling: bool) -> NextTurnOf {
        let wakes: &[&str] = match self {
            Self::Ended => &[],
            _ if cancelling => &["Continue", "Start"],
            _ => &["Continue", "Start", "Cancel"],
        };
        let ends: &[&str] = match self {
            Self::Ended | Self::Waits => &[],
            Self::New => &["Start", "Continue"],
            Self::Armed => &["Continue"],
        };
        NextTurnOf { actor: run.clone(), wakes, ends }
    }

    /// Whether a run that stands so and has `turn` before it may be stuck: for a row of the list, which can be a moment
    /// behind its run.
    pub(super) fn may_be_stuck(self, turn: &NextTurn) -> bool {
        matches!(self, Self::New | Self::Armed) && turn.wake.is_none()
    }
}

/// What to ask about the run at `run` with this `state`.
pub(super) fn ask(run: &ActorAddress, state: &FlowState<Value, Value>) -> NextTurnOf {
    Standing::of(state).ask(run, state.status == FlowStatus::Cancelling)
}

/// `run` with its state and its next turn, of one moment where that matters: a run that has not ended is read again
/// when it moved on in between. The turn is `None` when the run was removed meanwhile.
pub(super) async fn look(
    system: &ActorSystem,
    mut run: ActorSnapshot,
) -> Result<(ActorSnapshot, FlowState<Value, Value>, Option<NextTurn>), ApiError> {
    let mut looks = 1;
    loop {
        let state = super::routes::state(&run)?;
        let turn = system.next_turns(&[ask(&run.address, &state)]).await?.remove(&run.address);
        let of_one_moment = turn.as_ref().is_none_or(|turn| turn.version == run.version);
        if state.status.is_ended() || of_one_moment || looks == LOOKS {
            return Ok((run, state, turn));
        }
        looks += 1;
        match system.get_actor(&run.address).await? {
            Some(newer) => run = newer,
            None => return Ok((run, state, None)),
        }
    }
}

/// Writes what `turn` says into `view`, a run whose step was tried `tries` times in turns that committed.
pub(super) fn describe(view: &mut FlowRunView, turn: &NextTurn, tries: u32) {
    view.paused = turn.paused;
    view.turn_running = turn.running;
    if view.status.is_ended() {
        return;
    }
    view.failures = tries;
    if let Some(wake) = &turn.wake {
        view.next_turn_at = Some(wake.deliver_at);
        view.failures = tries.saturating_add(wake.failures);
        view.last_error = wake.last_error.clone();
    }
}

/// Why the run with this `state`, read at `version`, will not go on by itself; `None` when it will, when it has ended,
/// and when `turn` is of another moment than the state.
pub(super) fn stuck(state: &FlowState<Value, Value>, version: i64, turn: &NextTurn) -> Option<FlowRunStuckView> {
    let standing = Standing::of(state);
    if turn.version != version || !standing.may_be_stuck(turn) {
        return None;
    }
    // A turn that ends well arms the next one in its commit, so the end of a message that is done explains nothing.
    let Some(last) = turn.ended.as_ref().filter(|last| last.status != OutcomeStatus::Done) else {
        let mut stuck = FlowRunStuckView::new(match standing {
            Standing::New => FlowRunStuckReason::NotStarted,
            _ => FlowRunStuckReason::Unknown,
        });
        stuck.message = state.armed.clone();
        return Some(stuck);
    };
    let mut stuck = FlowRunStuckView::new(match last.status {
        // The copy that a retry sent is gone, and its outcome is no longer kept.
        _ if last.retried => FlowRunStuckReason::Unknown,
        OutcomeStatus::Failed => FlowRunStuckReason::Failed,
        OutcomeStatus::Purged => FlowRunStuckReason::Purged,
        _ => FlowRunStuckReason::Cancelled,
    });
    stuck.message = Some(last.message.clone());
    if !last.retried {
        stuck.error = last.error.clone();
        stuck.since = Some(last.finished_at);
    }
    Some(stuck)
}

#[cfg(test)]
mod tests {
    use cicada::prelude::*;
    use cicada::store::EndedWake;
    use cicada_test::TestActors;
    use serde_json::json;

    use super::*;
    use crate::flow::{Flow, FlowActor, FlowMsg, FlowRun, Step};

    /// Waits for the signal `go`.
    struct Ask;

    impl Flow for Ask {
        const TYPE: &'static str = "test.ask";
        type Input = ();
        type Output = Value;

        async fn run(&self, step: &mut Step, _input: ()) -> Result<Value, HandlerError> {
            step.run("first", |_key| async { Ok::<_, HandlerError>(()) }).await?;
            step.signal("go").await
        }
    }

    /// Between two turns the state of version 4 names a message that is done or cancelled, while the store is at
    /// version 5.
    #[test]
    fn a_state_and_a_next_turn_of_two_moments_are_no_verdict() {
        let state = json!({"input": null, "status": "running", "armed": "m1"});
        let state: FlowState<Value, Value> = serde_json::from_value(state).unwrap();
        for status in [OutcomeStatus::Done, OutcomeStatus::Cancelled, OutcomeStatus::Failed] {
            let ended = EndedWake {
                message: cicada::store::MessageId::new("m1").unwrap(),
                status,
                error: None,
                finished_at: cicada::time::parse_instant("2026-01-01T00:00:00Z").unwrap(),
                retried: false,
            };
            let turn = NextTurn { version: 5, paused: false, running: false, wake: None, ended: Some(ended) };
            assert_eq!(stuck(&state, 4, &turn), None, "{status:?}");
            assert!(stuck(&state, 5, &turn).is_some(), "{status:?}");
        }
    }

    /// A snapshot from before a turn is read again, so that the state and the next turn are of one moment.
    #[tokio::test(start_paused = true)]
    async fn a_run_that_moved_on_since_it_was_read_is_read_again() {
        let test = TestActors::builder().with(|node| node.host(FlowActor::new(Ask))).build().await.unwrap();
        let run = FlowRun::<Ask>::named("w1");
        test.create(&run, &FlowRun::<Ask>::initial(())).await;
        let system = test.system();
        let address = run.address().unwrap();
        let old = system.get_actor(&address).await.unwrap().unwrap();
        test.send(&run, FlowMsg::Continue).await;
        test.run_until_idle().await;

        let (read, state, turn) = look(system, old.clone()).await.unwrap();
        let turn = turn.unwrap();
        assert!(read.version > old.version && read.version == turn.version, "{} {}", read.version, turn.version);
        assert_eq!(state.open_wait().map(|wait| wait.id().to_owned()).as_deref(), Some("go"));
        assert_eq!(stuck(&state, read.version, &turn), None);

        assert!(system.delete_actor(&address).await.is_ok());
        assert!(look(system, old).await.unwrap().2.is_none(), "it is gone");
    }

    /// Two retries that read the run at one moment: the first sends the message, and the second learns of it.
    #[tokio::test(start_paused = true)]
    async fn the_second_of_two_retries_that_read_the_same_end_sends_nothing() {
        let test = TestActors::builder().with(|node| node.host(FlowActor::new(Ask))).build().await.unwrap();
        let run = FlowRun::<Ask>::named("w1");
        test.create(&run, &FlowRun::<Ask>::initial(())).await;
        let sent = test.send(&run, FlowMsg::Continue).await;
        let (system, address) = (test.system(), run.address().unwrap());
        system.cancel(&sent.id).await.unwrap();
        let read = system.get_actor(&address).await.unwrap().unwrap();
        let (_, _, turn) = look(system, read).await.unwrap();
        let ended = turn.unwrap().ended;
        assert_eq!(ended.as_ref().map(|ended| &ended.message), Some(&sent.id));
        assert!(super::super::routes::move_on(system, &address, ended.clone()).await.unwrap().is_some());
        assert!(super::super::routes::move_on(system, &address, ended).await.unwrap().is_none());
        assert_eq!(test.pending(&run).await.len(), 1);
    }
}
