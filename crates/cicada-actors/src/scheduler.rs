//! The scheduler: an actor that sends a stored message to a target on each slot of a [`Schedule`].

use cicada::prelude::*;
use cicada::runtime::{ActorApiError, ActorCalls};
use cicada::store::Message;
use cicada::time::Timestamp;
use cicada::turn::TurnError;
use serde::{Deserialize, Serialize};

use crate::supervisor::retry_policy;
use crate::{EncodeError, Schedule, StoredMessage};

/// The header of a delivery for a slot: the slot in UTC to the second, as `2026-11-13T02:00:00Z`. Stable: a target keys
/// its work by it. Read it with [`Scheduler::slot`].
pub const SLOT_HEADER: &str = "cicada-slot";
/// The form of a slot in [`SLOT_HEADER`].
const SLOT_FORMAT: &str = "%Y-%m-%dT%H:%M:%SZ";

/// A scheduler, `cicada.scheduler/<name>`: one for each schedule.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Scheduler {
    /// The name of the schedule: the key of its address.
    pub name: String,
}

impl Scheduler {
    /// The scheduler named `name`.
    pub fn named(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }

    /// Sets this scheduler up from start-up code or a client of the node, and starts it: creates it with `state`, or,
    /// when it exists, sends it an `Update` with the schedule, the target, the message and the retry policy of `state`,
    /// so a changed configuration takes effect; then sends `Start`. `true` when this call created it. Build `state`
    /// with [`SchedulerState::new`]: of an existing scheduler only that configuration changes, and its counts stay. A
    /// state without a retry policy takes an old policy away, so the deliveries follow the policy of the target's type
    /// ([`Actor::retry`]); a state with [`RetryPolicy::none`] asks for one run. Safe to repeat: one tick stays armed,
    /// and a slot that comes due meanwhile still delivers. A refusal is the [`ActorApiError`] of the create or of a
    /// send.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada::ActorCalls;
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Debug, Clone, Serialize, Deserialize)]
    /// # struct Reports;
    /// # impl ActorRef for Reports { const TYPE: &'static str = "reports"; type Message = ReportsMsg; }
    /// # #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    /// # #[serde(tag = "type")]
    /// # enum ReportsMsg { Build { full: bool } }
    /// use cicada_actors::{Schedule, Scheduler, SchedulerState};
    ///
    /// async fn at_start(api: &dyn ActorCalls) -> Result<(), Box<dyn std::error::Error>> {
    ///     let state = SchedulerState::new(Schedule::daily(2, 0)?, &Reports, ReportsMsg::Build { full: true })?;
    ///     Scheduler::named("nightly-reports").ensure(api, state).await?;
    ///     Ok(())
    /// }
    /// ```
    pub async fn ensure(&self, api: &dyn ActorCalls, state: SchedulerState) -> Result<bool, ActorApiError> {
        let created = api.create(self, &state).await?;
        if !created {
            let update = SchedulerMsg::Update {
                schedule: Some(state.schedule),
                target: Some(state.target),
                message: Some(state.message),
                clear_retry: state.retry.is_none(),
                retry: state.retry,
            };
            api.send(self, update).await?;
        }
        api.send(self, SchedulerMsg::Start).await?;
        Ok(created)
    }

    /// The slot a message carries in [`SLOT_HEADER`]: the slot of a scheduler's tick, in a delivery that a `Run` with
    /// that slot sent. None when the header is absent or not exactly in the form the scheduler writes, UTC to the
    /// second as `2026-11-13T02:00:00Z`; so none for a `Run` that a client sent without a slot. It reads only the
    /// header, not the sender: whoever set it, a relay or a test, gives the slot, and a node whose
    /// [`CopyHeaders`](cicada::observer::CopyHeaders) names `cicada-slot` carries it onward to the messages a target
    /// sends. In a turn: `Scheduler::slot(turn.message())`.
    ///
    /// ```
    /// # use cicada::store::Message;
    /// use cicada_actors::{SLOT_HEADER, Scheduler};
    ///
    /// fn slot_key(message: &Message) -> Option<String> {
    ///     Scheduler::slot(message).map(|slot| slot.format("%Y-%m-%d %H:%M").to_string())
    /// }
    /// assert_eq!(SLOT_HEADER, "cicada-slot");
    /// ```
    pub fn slot(message: &Message) -> Option<Timestamp> {
        parse_slot(message.headers.get(SLOT_HEADER)?)
    }
}

/// The slot in `text` when it is exactly in [`SLOT_FORMAT`]: chrono reads `23:59:60Z` as a leap second that formats
/// back the same, so the sub-second part must be zero too.
fn parse_slot(text: &str) -> Option<Timestamp> {
    let slot = cicada::time::parse_instant(text).ok()?;
    (slot.timestamp_subsec_nanos() == 0 && slot.format(SLOT_FORMAT).to_string() == text).then_some(slot)
}

impl ActorRef for Scheduler {
    const TYPE: &'static str = "cicada.scheduler";
    type Message = SchedulerMsg;
}

/// The messages of a [`Scheduler`]. `Tick` is its own: it counts only when the scheduler sent it itself and it is the
/// armed tick; otherwise it ends `done` and changes nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
pub enum SchedulerMsg {
    /// Cancels the armed tick, if there is one, and arms a `Tick` at the next slot of the schedule. An armed tick that
    /// is already due runs first, unless it waits for a retry or was moved with a deliver-now. Safe to repeat: one tick
    /// stays armed. It also arms a chain again that ended.
    Start,
    /// Sends the stored message to the target, with the retry policy of the state, and keeps the armed tick. A tick sends
    /// it with its slot, which the delivery carries in the header `cicada-slot`; a client sends it without one, to run
    /// the schedule now, also on a scheduler that was never started.
    Run {
        /// The slot of the tick that sent it; none for a run now.
        #[serde(default)]
        slot: Option<Timestamp>,
    },
    /// Replaces each field it gives and keeps the counts. A changed schedule on a started scheduler cancels the armed
    /// tick and arms one at the new schedule's next slot; an armed tick that is already due runs first, as at a
    /// `Start`, and the schedule it has already leaves the tick alone. A new target, message or retry policy counts from
    /// the next `Run`, also one that is already waiting. With no field it changes nothing.
    Update {
        /// The new schedule.
        schedule: Option<Schedule>,
        /// The new target.
        target: Option<ActorAddress>,
        /// The new message.
        message: Option<StoredMessage>,
        /// The new retry policy of the delivered message, which wins over the one of the target's type; a policy of one
        /// attempt asks for one run. None leaves the policy as it is.
        retry: Option<RetryPolicy>,
        /// Takes the retry policy away, so that the delivered message follows the one of the target's type. A `retry`
        /// in the same update counts instead.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        clear_retry: bool,
    },
    /// One slot: arms the next tick and sends the scheduler a `Run` with the slot. Sent by the scheduler to itself, with
    /// a retry policy.
    Tick {
        /// The slot.
        slot: Timestamp,
    },
}

/// The state of a [`Scheduler`]: what it sends, where and when, and what it did. Build it with `SchedulerState::new`.
/// A scheduler is started when `armed_tick` is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerState {
    /// When it sends.
    pub schedule: Schedule,
    /// Where it sends.
    pub target: ActorAddress,
    /// What it sends.
    pub message: StoredMessage,
    /// The retry policy of the delivered message; none: that of the target's type, one attempt unless it says
    /// otherwise.
    #[serde(default)]
    pub retry: Option<RetryPolicy>,
    /// The slot of the armed tick.
    #[serde(default)]
    pub next_run: Option<Timestamp>,
    /// The id of the armed tick, which `Start` and `Update` cancel. It stays set when the tick goes without running.
    #[serde(default)]
    pub armed_tick: Option<MessageId>,
    /// The deliveries that reached the mailbox of the target.
    #[serde(default)]
    pub runs: u64,
    /// The store's time of the run that sent the last of them.
    #[serde(default)]
    pub last_run: Option<Timestamp>,
}

impl SchedulerState {
    /// A scheduler that sends `message` to `target` on each slot of `schedule`, with no retry policy for it: the
    /// compiler checks that `target` takes the message, as for a send. It is not started: a `Start` arms its first
    /// tick. Fails for a ref without an address, and for a value that is not a message family. Set the retry policy of
    /// the delivered message with `state.retry = Some(policy)`.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Debug, Clone, Serialize, Deserialize)]
    /// # struct Reports;
    /// # impl ActorRef for Reports { const TYPE: &'static str = "reports"; type Message = ReportsMsg; }
    /// # #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    /// # #[serde(tag = "type")]
    /// # enum ReportsMsg { Build { full: bool } }
    /// use cicada_actors::{Schedule, SchedulerState};
    ///
    /// let state = SchedulerState::new(Schedule::daily(2, 0)?, &Reports, ReportsMsg::Build { full: true })?;
    /// assert_eq!(state.target.as_str(), "reports/_");
    /// assert_eq!((state.message.message_type.as_str(), &state.message.payload), ("Build", &serde_json::json!({"full": true})));
    /// assert_eq!((state.armed_tick, state.runs), (None, 0));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// A message of another family does not compile:
    ///
    /// ```compile_fail
    /// # use cicada::prelude::*;
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Debug, Clone, Serialize, Deserialize)]
    /// # struct Reports;
    /// # impl ActorRef for Reports { const TYPE: &'static str = "reports"; type Message = ReportsMsg; }
    /// # #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    /// # #[serde(tag = "type")]
    /// # enum ReportsMsg { Build { full: bool } }
    /// # #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    /// # #[serde(tag = "type")]
    /// # enum MailerMsg { Send { to: String } }
    /// use cicada_actors::{Schedule, SchedulerState};
    ///
    /// let wrong = SchedulerState::new(Schedule::daily(2, 0).unwrap(), &Reports, MailerMsg::Send { to: "a@b.c".into() });
    /// ```
    pub fn new<R: ActorRef>(
        schedule: Schedule,
        target: &R,
        message: impl Into<R::Message>,
    ) -> Result<Self, EncodeError> {
        let address = target.address().map_err(|e| EncodeError(e.to_string()))?;
        Ok(Self {
            schedule,
            target: address,
            message: StoredMessage::for_ref(target, message)?,
            retry: None,
            next_run: None,
            armed_tick: None,
            runs: 0,
            last_run: None,
        })
    }
}

/// The scheduler type. It has no settings: the schedule, the target, the message and its retry policy are in the state
/// of each scheduler, so an operator creates and edits a schedule at runtime. Pause, resume and delete it with the
/// core's control.
///
/// Each slot takes two turns. The `Tick` arms the next tick, at the first slot after the later of the store's time and
/// its own slot, and sends the scheduler a `Run` with its slot; the `Run` sends the stored message to the target. So a
/// target that is gone fails that run alone (the cause `commit`), a message the target does not take is refused for good
/// (`refused`), and the next slot delivers as usual; a `Run` whose read of the store fails is tried again. A failed run
/// is a failed message of the scheduler, which its watchers are told of. Slots missed while no node ran, or while the
/// scheduler was paused, are skipped: a late tick delivers once.
///
/// A chain ends when its armed tick goes without running: a purge of the mailbox, a cancel of the tick, or a tick that
/// fails for good. A `Start`, or an `Update` with a changed schedule, arms it again.
///
/// A `Start` or `Update` handled after the armed tick came due does not cancel it: the slot delivers, and a `Start` that
/// the scheduler sends itself then arms the next tick, also when the due tick turns out to be gone.
///
/// Each tick, run and delivery carries the correlation id of the turn that sends it, so the deliveries of a chain carry
/// that of the message that last armed it: a `Start` or an `Update` with a changed schedule. A `Run` sent by a client
/// carries its own. With [`CopyHeaders`](cicada::observer::CopyHeaders) on the node, the copied headers follow the same
/// chain.
#[derive(Debug, Clone, Copy, Default)]
pub struct SchedulerActor;

impl Actor for SchedulerActor {
    type Ref = Scheduler;
    type State = SchedulerState;
    /// 2: `clearRetry` of `Update`.
    const VERSION: u32 = 2;

    async fn handle(&self, turn: &mut Turn<Self>, message: SchedulerMsg) -> HandlerResult {
        match message {
            SchedulerMsg::Start => rearm(turn)?,
            SchedulerMsg::Run { slot } => run(turn, slot).await?,
            SchedulerMsg::Update { schedule, target, message, retry, clear_retry } => {
                update(turn, schedule, target, message, retry, clear_retry)?;
            }
            SchedulerMsg::Tick { slot } => {
                let own = turn.message().from.as_ref() == Some(turn.self_address());
                if own && turn.state().armed_tick.as_ref() == Some(&turn.message().id) {
                    // From the slot when the tick runs early, so that it does not arm its own slot again.
                    let next = turn.state().schedule.next(turn.now().max(slot));
                    arm(turn, next)?;
                    let options = correlated(turn).retry(retry_policy());
                    turn.send_self_with(SchedulerMsg::Run { slot: Some(slot) }, options)?;
                }
            }
        }
        Ok(())
    }
}

/// Sends the stored message to the target; when that commits, the run is counted.
async fn run(turn: &mut Turn<SchedulerActor>, slot: Option<Timestamp>) -> HandlerResult {
    let mut options = correlated(turn);
    let state = turn.state();
    let (target, message) = (state.target.clone(), state.message.clone());
    options.retry = state.retry.clone();
    if let Some(slot) = slot {
        options = options.header(SLOT_HEADER, slot.format(SLOT_FORMAT).to_string());
    }
    match turn.send_raw(&target, &message.message_type, message.payload, options).await {
        Ok(_) => {}
        // Tried again by the retry policy of the run.
        Err(e @ TurnError::Store(_)) => return Err(e.into()),
        // No registered type, a type that does not take the message, or a payload out of bounds.
        Err(e) => return Err(HandlerError::permanent_from(e)),
    }
    let now = turn.now();
    let state = turn.state_mut();
    state.runs = state.runs.saturating_add(1);
    state.last_run = Some(now);
    Ok(())
}

fn update(
    turn: &mut Turn<SchedulerActor>,
    schedule: Option<Schedule>,
    target: Option<ActorAddress>,
    message: Option<StoredMessage>,
    retry: Option<RetryPolicy>,
    clear_retry: bool,
) -> Result<(), TurnError> {
    if schedule.is_none() && target.is_none() && message.is_none() && retry.is_none() && !clear_retry {
        return Ok(());
    }
    let started = turn.state().armed_tick.is_some();
    let state = turn.state_mut();
    if let Some(target) = target {
        state.target = target;
    }
    if let Some(message) = message {
        state.message = message;
    }
    if retry.is_some() || clear_retry {
        state.retry = retry;
    }
    if let Some(schedule) = schedule
        && schedule != state.schedule
    {
        state.schedule = schedule;
        if started {
            rearm(turn)?;
        }
    }
    Ok(())
}

/// Cancels the armed tick, if there is one, and arms a tick at the next slot of the schedule. A tick that is due behind
/// this message is kept: it runs next and arms the one after it.
fn rearm(turn: &mut Turn<SchedulerActor>) -> Result<(), TurnError> {
    if due_behind(turn) {
        // A purge or a cancel may have taken the tick, which a turn cannot see. This `Start` is handled after the tick,
        // and arms the chain in either case.
        let options = correlated(turn).retry(retry_policy()).retention(Retention::REMOVE_ON_DONE);
        turn.send_self_with(SchedulerMsg::Start, options)?;
        return Ok(());
    }
    if let Some(armed) = turn.state().armed_tick.clone() {
        turn.cancel(&armed)?;
    }
    let next = turn.state().schedule.next(turn.now());
    arm(turn, next)
}

/// Whether the armed tick is due and may still wait behind the turn's message. A mailbox delivers by due time, so a tick
/// with an earlier slot than the message is gone or waits for a retry. At the same time either may be first, but a
/// `Start` of the scheduler itself is always the later one.
fn due_behind(turn: &Turn<SchedulerActor>) -> bool {
    let (state, message) = (turn.state(), turn.message());
    let Some(slot) = state.next_run.filter(|_| state.armed_tick.is_some()) else {
        return false;
    };
    let own = message.from.as_ref() == Some(turn.self_address());
    slot <= turn.now() && (message.deliver_at < slot || (message.deliver_at == slot && !own))
}

/// Sends the scheduler a `Tick` at `slot`, with the shared retry policy, and keeps it as the armed tick. A `Tick` that
/// ends `done` leaves no outcome.
fn arm(turn: &mut Turn<SchedulerActor>, slot: Timestamp) -> Result<(), TurnError> {
    let options = correlated(turn).at(slot).retry(retry_policy()).retention(Retention::REMOVE_ON_DONE);
    let id = turn.send_self_with(SchedulerMsg::Tick { slot }, options)?;
    let state = turn.state_mut();
    state.next_run = Some(slot);
    state.armed_tick = Some(id);
    Ok(())
}

/// Send options with the correlation id of the turn's message, if it has one.
fn correlated(turn: &Turn<SchedulerActor>) -> SendOptions {
    let mut options = SendOptions::new();
    options.correlation_id = turn.message().correlation_id.clone();
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_written_form_reads_back() {
        let slot = cicada::time::parse_instant("2026-11-13T02:00:00Z").unwrap();
        let written = slot.format(SLOT_FORMAT).to_string();
        assert_eq!(written, "2026-11-13T02:00:00Z");
        assert_eq!(parse_slot(&written), Some(slot));
    }

    /// Scenario: Another form.
    #[test]
    fn another_form_gives_none() {
        for text in [
            "tomorrow",
            "2026-11-13T02:00:00+00:00",
            "2026-11-13T02:00:00.5Z",
            "2026-11-13T2:0:0Z",
            "2026-12-31T23:59:60Z",
            "2026-11-13t02:00:00z",
            "",
        ] {
            assert_eq!(parse_slot(text), None, "{text}");
        }
    }
}
