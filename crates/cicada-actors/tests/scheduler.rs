//! The scheduler, on virtual time with `TestActors`: its state and messages, a delivery on each slot, the slot header
//! and `Scheduler::slot`, missed and early slots, the operator's `Run` and `Update`, its own ticks, not listed once
//! done, failed deliveries, a chain that ends, and the correlation id and copied headers that a chain keeps; and
//! `Scheduler::ensure`.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::observer::CopyHeaders;
use cicada::prelude::*;
use cicada::runtime::{ActorApi, NodeConfig, RetryResult};
use cicada::store::{Message, OutcomeStatus};
use cicada::time::Timestamp;
use cicada::{Failed, FailureCause, OpError, WatchTarget};
use cicada_actors::{
    DeadLetters, DeadLettersActor, DeadLettersMsg, DeadLettersState, SLOT_HEADER, Schedule, Scheduler, SchedulerActor,
    SchedulerMsg, SchedulerState, StoredMessage,
};
use cicada_test::{TestActors, claim_and_abandon};
use common::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MINUTE: Duration = Duration::from_secs(60);

fn ts(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn nightly() -> Scheduler {
    Scheduler::named("nightly")
}

fn every(seconds: i64) -> Schedule {
    Schedule::every(seconds).unwrap()
}

fn daily(hour: u32, minute: u32) -> Schedule {
    Schedule::daily(hour, minute).unwrap()
}

/// A scheduler that sends `worker/a` a `Note` with `text` on each slot of `schedule`.
fn note(schedule: Schedule, text: &str) -> SchedulerState {
    SchedulerState::new(schedule, &worker("a"), WorkerMsg::Note { text: text.into() }).unwrap()
}

/// A message of a family that the worker does not take.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum Shout {
    Shout { text: String },
}

/// A node at `start` with the scheduler type, the workers `worker/a` and `worker/b`, the dead letters (not created) and
/// the witness, which watches the schedulers.
async fn node_with(start: &str, config: Option<NodeConfig>) -> TestActors {
    let test = TestActors::builder()
        .start_at(ts(start))
        .with(move |node| {
            let node = node.host(SchedulerActor).host(WorkerActor).host(WitnessActor).host(DeadLettersActor::default());
            match config {
                Some(config) => node.config(config),
                None => node,
            }
        })
        .build()
        .await
        .unwrap();
    for id in ["a", "b"] {
        test.create(&worker(id), &WorkerState::default()).await;
    }
    witness(&test, "cicada.scheduler").await;
    test
}

async fn node_at(start: &str) -> TestActors {
    node_with(start, None).await
}

async fn node() -> TestActors {
    node_at("2026-01-01T00:00:00Z").await
}

/// Creates `nightly` with `state`.
async fn created(test: &TestActors, state: SchedulerState) {
    test.create(&nightly(), &state).await;
}

/// Creates `nightly` with `state` and starts it.
async fn started(test: &TestActors, state: SchedulerState) {
    created(test, state).await;
    send(test, SchedulerMsg::Start).await;
}

/// Sends `nightly` `message` from a client and runs what is due.
async fn send(test: &TestActors, message: SchedulerMsg) -> Message {
    let m = test.send(&nightly(), message).await;
    test.run_until_idle().await;
    m
}

async fn held(test: &TestActors) -> SchedulerState {
    test.state(&nightly()).await
}

async fn log(test: &TestActors, id: &str) -> Vec<String> {
    test.state::<_, WorkerState>(&worker(id)).await.log
}

/// The `Failed` the witness was told of the runs of the scheduler.
async fn failed_runs(test: &TestActors) -> Vec<Failed> {
    told(test).await.into_iter().filter(|f| f.message_type == "Run").collect()
}

/// The one pending message of the scheduler, which is its armed tick.
async fn armed(test: &TestActors) -> Message {
    let pending = test.pending(&nightly()).await;
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].message_type, "Tick");
    assert_eq!(held(test).await.armed_tick.as_ref(), Some(&pending[0].id), "the pending tick is the armed one");
    pending.into_iter().next().unwrap()
}

/// A value `levels` deep: a chain of arrays around a number, built without recursion.
fn nested(levels: usize) -> Value {
    (0..levels).fold(json!(1), |inner, _| Value::Array(vec![inner]))
}

fn two_attempts() -> RetryPolicy {
    RetryPolicy::new(2, Backoff::fixed(Duration::from_secs(10)).unwrap()).unwrap()
}

// The types.

#[test]
fn the_state_and_the_update_of_the_design_decode_to_the_values_they_name() {
    let state: SchedulerState = serde_json::from_value(json!({
        "schedule": {"type": "daily", "hour": 2, "minute": 0}, "target": "reports/_",
        "message": {"type": "Build", "payload": {"full": true}},
        "retry": {"maxAttempts": 3, "backoff": {"kind": "fixed", "delay": "PT5M"}}
    }))
    .unwrap();
    assert_eq!(state.schedule, daily(2, 0));
    assert_eq!(state.target.as_str(), "reports/_");
    assert_eq!(state.message, StoredMessage { message_type: "Build".into(), payload: json!({"full": true}) });
    let retry = RetryPolicy::new(3, Backoff::fixed(Duration::from_secs(300)).unwrap()).unwrap();
    assert_eq!(state.retry, Some(retry));
    assert_eq!((state.next_run, state.armed_tick, state.runs, state.last_run), (None, None, 0, None));

    let update = cicada::message::decode::<SchedulerMsg>(
        "Update",
        &json!({"message": {"type": "Build", "payload": {"full": false}}}),
    )
    .unwrap();
    let message = StoredMessage { message_type: "Build".into(), payload: json!({"full": false}) };
    assert_eq!(
        update,
        SchedulerMsg::Update { schedule: None, target: None, message: Some(message), retry: None, clear_retry: false }
    );
    assert_eq!(cicada::message::decode::<SchedulerMsg>("Run", &json!({})).unwrap(), SchedulerMsg::Run { slot: None });
}

// A scheduler keeps a schedule, a target and a message.

/// Scenario: Not started.
#[tokio::test(start_paused = true)]
async fn a_scheduler_that_was_not_started_delivers_nothing() {
    let test = node().await;
    created(&test, note(every(60), "tick")).await;
    test.advance_time_by(3 * MINUTE).await;
    assert!(log(&test, "a").await.is_empty());
    assert!(test.pending(&nightly()).await.is_empty());
}

// A scheduler sends its message to its target on each slot.

/// Scenario: A daily schedule.
#[tokio::test(start_paused = true)]
async fn a_daily_schedule_delivers_once_at_its_slot_from_the_scheduler() {
    let test = node_at("2026-01-01T10:00:00Z").await;
    test.system().pause_mailbox(&addr(&worker("a"))).await.unwrap();
    let mut state = note(daily(2, 0), "nightly");
    state.retry = Some(two_attempts());
    started(&test, state).await;
    assert_eq!(held(&test).await.next_run, Some(ts("2026-01-02T02:00:00Z")));
    test.advance_time_by(Duration::from_secs(16 * 3600)).await;
    let pending = test.pending(&worker("a")).await;
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!((pending[0].message_type.as_str(), &pending[0].payload), ("Note", &json!({"text": "nightly"})));
    assert_eq!(pending[0].from, Some(addr(&nightly())));
    assert_eq!(pending[0].retry, Some(two_attempts()));
    assert_eq!(pending[0].correlation_id, None);
    let state = held(&test).await;
    assert_eq!((state.runs, state.last_run), (1, Some(ts("2026-01-02T02:00:00Z"))));
    assert_eq!(state.next_run, Some(ts("2026-01-03T02:00:00Z")));
}

/// Scenario: Each slot delivers.
#[tokio::test(start_paused = true)]
async fn each_slot_delivers_once() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    test.advance_time_by(3 * MINUTE).await;
    assert_eq!(log(&test, "a").await, ["tick", "tick", "tick"]);
    assert_eq!(held(&test).await.runs, 3);
}

/// Scenario: A second start.
#[tokio::test(start_paused = true)]
async fn a_second_start_keeps_one_tick_armed() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    let first = armed(&test).await;
    send(&test, SchedulerMsg::Start).await;
    let second = armed(&test).await;
    assert_ne!(first.id, second.id);
    assert_eq!(status(&test, &first).await, Some(OutcomeStatus::Cancelled));
    test.advance_time_by(MINUTE).await;
    assert_eq!(log(&test, "a").await, ["tick"]);
}

/// Scenario: The target's run is retried.
#[tokio::test(start_paused = true)]
async fn the_run_of_the_target_is_retried_by_the_retry_policy_of_the_scheduler() {
    let test = node().await;
    let mut state = SchedulerState::new(every(60), &worker("a"), WorkerMsg::FailOnce { text: "again".into() }).unwrap();
    state.retry = Some(two_attempts());
    started(&test, state).await;
    test.advance_time_by(MINUTE).await;
    assert!(log(&test, "a").await.is_empty(), "the first run failed");
    test.advance_time_by(Duration::from_secs(10)).await;
    assert_eq!(log(&test, "a").await, ["again"]);
}

/// Without a retry policy a failed run of the target ends `failed` at the target.
#[tokio::test(start_paused = true)]
async fn without_a_retry_policy_the_run_of_the_target_is_not_retried() {
    let test = node().await;
    started(&test, SchedulerState::new(every(60), &worker("a"), WorkerMsg::FailOnce { text: "again".into() }).unwrap())
        .await;
    test.advance_time_by(MINUTE + Duration::from_secs(30)).await;
    assert!(log(&test, "a").await.is_empty());
    let failures = test.failures().await;
    assert!(failures.iter().any(|f| f.envelope.message_type == "FailOnce"), "{failures:?}");
}

// The target learns its slot.

/// Scenario: A late tick.
#[tokio::test(start_paused = true)]
async fn a_late_tick_names_its_slot_in_the_header() {
    let test = node_at("2026-01-01T10:00:00Z").await;
    started(&test, note(daily(2, 0), "nightly")).await;
    test.system().pause_mailbox(&addr(&nightly())).await.unwrap();
    test.advance_time_by(Duration::from_secs(17 * 3600)).await;
    test.system().pause_mailbox(&addr(&worker("a"))).await.unwrap();
    test.system().resume_mailbox(&addr(&nightly())).await.unwrap();
    test.run_until_idle().await;
    let pending = test.pending(&worker("a")).await;
    assert_eq!(pending.len(), 1);
    let slot = pending[0].headers.get("cicada-slot").expect("the header");
    assert_eq!(slot.as_bytes(), b"2026-01-02T02:00:00Z");
    assert_eq!(held(&test).await.last_run, Some(ts("2026-01-02T03:00:00Z")));
}

/// Scenario: A run sent by an operator.
#[tokio::test(start_paused = true)]
async fn a_run_without_a_slot_has_no_slot_header() {
    let test = node().await;
    test.system().pause_mailbox(&addr(&worker("a"))).await.unwrap();
    created(&test, note(every(60), "now")).await;
    send(&test, SchedulerMsg::Run { slot: None }).await;
    let pending = test.pending(&worker("a")).await;
    assert_eq!(pending.len(), 1);
    assert!(!pending[0].headers.contains_key("cicada-slot"), "{:?}", pending[0].headers);
}

/// `slots/_`: keeps `Scheduler::slot` of each message it handles.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Slots;

impl ActorRef for Slots {
    const TYPE: &'static str = "slots";
    type Message = SlotsMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum SlotsMsg {
    Note,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct SlotLog {
    slots: Vec<Option<Timestamp>>,
}

struct SlotsActor;

impl Actor for SlotsActor {
    type Ref = Slots;
    type State = SlotLog;

    async fn handle(&self, turn: &mut Turn<Self>, _message: SlotsMsg) -> HandlerResult {
        let slot = Scheduler::slot(turn.message());
        turn.state_mut().slots.push(slot);
        Ok(())
    }
}

/// Scenarios: A scheduled delivery, and a run sent by an operator. The target reads the slot of a tick's delivery with
/// `Scheduler::slot`, and none for a `Run` without a slot.
#[tokio::test(start_paused = true)]
async fn a_target_reads_the_slot_of_a_delivery_and_none_for_a_run_now() {
    let test = TestActors::builder()
        .start_at(ts("2026-01-01T00:00:00Z"))
        .with(|node| node.host(SchedulerActor).host(SlotsActor))
        .build()
        .await
        .unwrap();
    test.create(&Slots, &SlotLog::default()).await;
    started(&test, SchedulerState::new(daily(2, 0), &Slots, SlotsMsg::Note).unwrap()).await;
    test.advance_time_by(Duration::from_secs(2 * 3600)).await;
    send(&test, SchedulerMsg::Run { slot: None }).await;
    let slots = test.state::<_, SlotLog>(&Slots).await.slots;
    assert_eq!(slots, [Some(ts("2026-01-01T02:00:00Z")), None]);
    assert_eq!(SLOT_HEADER, "cicada-slot");
}

// A scheduler skips the slots it missed.

/// Scenario: A pause over three slots.
#[tokio::test(start_paused = true)]
async fn a_pause_over_three_slots_delivers_once_at_the_resume() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    test.advance_time_by(Duration::from_secs(30)).await;
    test.system().pause_mailbox(&addr(&nightly())).await.unwrap();
    test.advance_time_by(3 * MINUTE).await;
    assert!(log(&test, "a").await.is_empty());
    test.system().resume_mailbox(&addr(&nightly())).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(log(&test, "a").await, ["tick"], "once at the resume");
    assert_eq!(held(&test).await.next_run, Some(ts("2026-01-01T00:04:00Z")));
    test.advance_time_by(2 * MINUTE).await;
    assert_eq!(log(&test, "a").await.len(), 3, "then once at each slot");
}

/// Scenario: An early tick.
#[tokio::test(start_paused = true)]
async fn an_early_tick_delivers_its_slot_once_and_arms_the_slot_after_it() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    test.advance_time_by(Duration::from_secs(40)).await;
    let tick = armed(&test).await;
    test.system().deliver_now(&tick.id).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(log(&test, "a").await, ["tick"]);
    assert_eq!(held(&test).await.next_run, Some(ts("2026-01-01T00:02:00Z")));
    test.advance_time_by(Duration::from_secs(50)).await;
    assert_eq!(log(&test, "a").await, ["tick"], "the slot 00:01 is not delivered again");
    test.advance_time_by(Duration::from_secs(30)).await;
    assert_eq!(log(&test, "a").await.len(), 2);
}

/// Scenario: A delete.
#[tokio::test(start_paused = true)]
async fn a_deleted_scheduler_delivers_nothing_more() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    let tick = armed(&test).await;
    test.system().delete_actor(&addr(&nightly())).await.unwrap();
    test.advance_time_by(3 * MINUTE).await;
    assert!(log(&test, "a").await.is_empty());
    assert_eq!(status(&test, &tick).await, Some(OutcomeStatus::Purged));
}

// An operator runs a schedule now.

/// Scenario: Run now.
#[tokio::test(start_paused = true)]
async fn a_run_between_two_slots_delivers_at_once_and_keeps_the_armed_tick() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    let tick = armed(&test).await;
    test.advance_time_by(Duration::from_secs(20)).await;
    send(&test, SchedulerMsg::Run { slot: None }).await;
    assert_eq!(log(&test, "a").await, ["tick"]);
    assert_eq!(armed(&test).await.id, tick.id);
    test.advance_time_by(Duration::from_secs(40)).await;
    assert_eq!(log(&test, "a").await, ["tick", "tick"]);
    assert_eq!(held(&test).await.runs, 2);
}

/// Scenario: Run before the start.
#[tokio::test(start_paused = true)]
async fn a_run_before_the_start_delivers_once_and_arms_nothing() {
    let test = node().await;
    created(&test, note(every(60), "now")).await;
    send(&test, SchedulerMsg::Run { slot: None }).await;
    assert_eq!(log(&test, "a").await, ["now"]);
    let state = held(&test).await;
    assert_eq!((state.armed_tick, state.runs, state.last_run), (None, 1, Some(test.now())));
    test.advance_time_by(3 * MINUTE).await;
    assert_eq!(log(&test, "a").await, ["now"]);
}

// An operator edits a schedule.

fn update() -> SchedulerMsg {
    SchedulerMsg::Update { schedule: None, target: None, message: None, retry: None, clear_retry: false }
}

/// Scenario: A new schedule.
#[tokio::test(start_paused = true)]
async fn a_new_schedule_cancels_the_old_tick_and_arms_the_next_slot() {
    let test = node_at("2026-01-01T01:58:30Z").await;
    started(&test, note(daily(2, 0), "tick")).await;
    let old = armed(&test).await;
    send(
        &test,
        SchedulerMsg::Update {
            schedule: Some(every(60)),
            target: None,
            message: None,
            retry: None,
            clear_retry: false,
        },
    )
    .await;
    assert_eq!(status(&test, &old).await, Some(OutcomeStatus::Cancelled));
    assert_eq!(held(&test).await.next_run, Some(ts("2026-01-01T01:59:00Z")));
    test.advance_time_by(2 * MINUTE).await;
    assert_eq!(log(&test, "a").await.len(), 2, "01:59 and 02:00, and none more from the old tick");
}

/// Scenario: A new message.
#[tokio::test(start_paused = true)]
async fn a_new_message_is_sent_from_the_next_slot_and_the_runs_count_on() {
    let test = node().await;
    started(&test, note(every(60), "old")).await;
    test.advance_time_by(MINUTE).await;
    let message = StoredMessage::for_ref(&worker("a"), WorkerMsg::Note { text: "new".into() }).unwrap();
    send(
        &test,
        SchedulerMsg::Update { schedule: None, target: None, message: Some(message), retry: None, clear_retry: false },
    )
    .await;
    test.advance_time_by(MINUTE).await;
    assert_eq!(log(&test, "a").await, ["old", "new"]);
    assert_eq!(held(&test).await.runs, 2);
}

/// Scenario: A new target.
#[tokio::test(start_paused = true)]
async fn a_new_target_gets_the_message_from_the_next_slot() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    send(
        &test,
        SchedulerMsg::Update {
            schedule: None,
            target: Some(addr(&worker("b"))),
            message: None,
            retry: None,
            clear_retry: false,
        },
    )
    .await;
    test.advance_time_by(MINUTE).await;
    assert_eq!(log(&test, "b").await, ["tick"]);
    assert!(log(&test, "a").await.is_empty());
}

/// Scenario: A new retry policy.
#[tokio::test(start_paused = true)]
async fn a_new_retry_policy_retries_the_run_of_the_target() {
    let test = node().await;
    started(&test, SchedulerState::new(every(60), &worker("a"), WorkerMsg::FailOnce { text: "again".into() }).unwrap())
        .await;
    send(
        &test,
        SchedulerMsg::Update {
            schedule: None,
            target: None,
            message: None,
            retry: Some(two_attempts()),
            clear_retry: false,
        },
    )
    .await;
    test.advance_time_by(MINUTE + Duration::from_secs(10)).await;
    assert_eq!(log(&test, "a").await, ["again"]);
}

/// Scenario: An empty update.
#[tokio::test(start_paused = true)]
async fn an_empty_update_changes_nothing() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    let (before, tick) = (held(&test).await, armed(&test).await);
    let m = send(&test, update()).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(held(&test).await, before);
    assert_eq!(armed(&test).await.id, tick.id);
}

/// Scenario: A waiting run sees an update.
#[tokio::test(start_paused = true)]
async fn a_waiting_run_sends_the_message_of_an_update_ahead_of_it() {
    let test = node().await;
    created(&test, note(every(60), "old")).await;
    let message = StoredMessage::for_ref(&worker("a"), WorkerMsg::Note { text: "new".into() }).unwrap();
    test.send(
        &nightly(),
        SchedulerMsg::Update { schedule: None, target: None, message: Some(message), retry: None, clear_retry: false },
    )
    .await;
    test.send(&nightly(), SchedulerMsg::Run { slot: None }).await;
    test.run_until_idle().await;
    assert_eq!(log(&test, "a").await, ["new"]);
}

/// Scenario: A new schedule before the start.
#[tokio::test(start_paused = true)]
async fn a_new_schedule_before_the_start_is_kept_and_delivers_nothing() {
    let test = node().await;
    created(&test, note(daily(2, 0), "tick")).await;
    send(
        &test,
        SchedulerMsg::Update {
            schedule: Some(every(60)),
            target: None,
            message: None,
            retry: None,
            clear_retry: false,
        },
    )
    .await;
    let state = held(&test).await;
    assert_eq!((state.schedule, state.armed_tick), (every(60), None));
    test.advance_time_by(3 * MINUTE).await;
    assert!(log(&test, "a").await.is_empty());
}

// A schedule keeps the correlation id that armed it.

/// The correlation ids and `work-id` headers of the messages waiting for `worker/a`.
async fn waiting(test: &TestActors) -> Vec<(Option<String>, Option<String>)> {
    let pending = test.pending(&worker("a")).await;
    pending.into_iter().map(|m| (m.correlation_id, m.headers.get("work-id").cloned())).collect()
}

fn with(correlation: &str) -> SendOptions {
    SendOptions::new().correlation_id(correlation).header("work-id", format!("w-{correlation}"))
}

fn tagged(correlation: &str) -> (Option<String>, Option<String>) {
    (Some(correlation.into()), Some(format!("w-{correlation}")))
}

/// Scenario: Runs with the setter's correlation id. Scenario: An update re-arms with its own correlation id. With
/// `CopyHeaders` on the node, the `work-id` follows the same chain.
#[tokio::test(start_paused = true)]
async fn the_runs_of_a_schedule_carry_the_correlation_id_and_copied_headers_of_the_message_that_armed_it() {
    let test = TestActors::builder()
        .start_at(ts("2026-01-01T00:00:00Z"))
        .with(|node| node.host(SchedulerActor).host(WorkerActor).observe(CopyHeaders::new(["work-id"]).unwrap()))
        .build()
        .await
        .unwrap();
    test.create(&worker("a"), &WorkerState::default()).await;
    test.system().pause_mailbox(&addr(&worker("a"))).await.unwrap();
    created(&test, note(every(60), "tick")).await;
    test.send_with(&nightly(), SchedulerMsg::Start, with("c1")).await;
    test.advance_time_by(2 * MINUTE).await;
    assert_eq!(waiting(&test).await, [tagged("c1"), tagged("c1")]);
    // The next slots of this schedule are 00:02:30 and 00:03:20.
    let schedule = SchedulerMsg::Update {
        schedule: Some(every(50)),
        target: None,
        message: None,
        retry: None,
        clear_retry: false,
    };
    test.send_with(&nightly(), schedule, with("c2")).await;
    test.advance_time_by(MINUTE).await;
    assert_eq!(waiting(&test).await[2..], [tagged("c2")]);
    // An update without a schedule does not re-arm, and a run now carries its own id.
    let retry = SchedulerMsg::Update {
        schedule: None,
        target: None,
        message: None,
        retry: Some(two_attempts()),
        clear_retry: false,
    };
    test.send_with(&nightly(), retry, with("c3")).await;
    test.send_with(&nightly(), SchedulerMsg::Run { slot: None }, with("c4")).await;
    test.run_until_idle().await;
    test.advance_time_by(MINUTE).await;
    assert_eq!(waiting(&test).await[3..], [tagged("c4"), tagged("c2")]);
}

// The ticks of a scheduler are its own.

/// Scenario: A tick sent by a client.
#[tokio::test(start_paused = true)]
async fn a_tick_sent_by_a_client_ends_done_and_changes_nothing() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    let (before, tick) = (held(&test).await, armed(&test).await);
    let m = send(&test, SchedulerMsg::Tick { slot: ts("2026-01-01T00:01:00Z") }).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert!(log(&test, "a").await.is_empty());
    assert_eq!(held(&test).await, before);
    assert_eq!(armed(&test).await.id, tick.id);
}

/// Scenario: A tick. The armed tick carries `Retention::REMOVE_ON_DONE`; when it fires and its `Run` delivers, the
/// scheduler's outcomes list the `Run` and not the `Tick`.
#[tokio::test(start_paused = true)]
async fn a_tick_that_ends_done_is_not_listed_and_its_run_is() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    let tick = armed(&test).await;
    assert_eq!(tick.retention, Some(Retention::REMOVE_ON_DONE));
    test.advance_time_by(MINUTE).await;
    assert_eq!(log(&test, "a").await, ["tick"]);
    assert!(hidden(&test, &tick).await);
    assert_eq!(listed(&test, "cicada.scheduler/").await, ["Start", "Run"]);
}

// A failed delivery does not end the chain.

/// Scenario: A target that is gone.
#[tokio::test(start_paused = true)]
async fn a_target_that_is_gone_fails_each_run_with_the_cause_commit_and_the_chain_goes_on() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    test.system().delete_actor(&addr(&worker("a"))).await.unwrap();
    test.advance_time_by(2 * MINUTE).await;
    let failed = failed_runs(&test).await;
    assert_eq!(failed.iter().map(|f| (f.cause, f.attempts)).collect::<Vec<_>>(), [(FailureCause::Commit, 1); 2]);
    assert_eq!(armed(&test).await.deliver_at, ts("2026-01-01T00:03:00Z"));
    assert_eq!(held(&test).await.runs, 0);
}

/// Scenario: The target is back.
#[tokio::test(start_paused = true)]
async fn a_target_created_again_gets_the_next_slot() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    test.system().delete_actor(&addr(&worker("a"))).await.unwrap();
    test.advance_time_by(MINUTE).await;
    test.create(&worker("a"), &WorkerState::default()).await;
    test.advance_time_by(MINUTE).await;
    assert_eq!(log(&test, "a").await, ["tick"]);
}

/// Scenario: A message the target does not take.
#[tokio::test(start_paused = true)]
async fn a_message_the_target_does_not_take_is_refused_on_each_slot_and_the_chain_goes_on() {
    let test = node().await;
    let mut state = note(every(60), "tick");
    state.message = StoredMessage::of(&Shout::Shout { text: "hey".into() }).unwrap();
    started(&test, state).await;
    test.advance_time_by(2 * MINUTE).await;
    let failed = failed_runs(&test).await;
    assert_eq!(failed.iter().map(|f| (f.cause, f.attempts)).collect::<Vec<_>>(), [(FailureCause::Refused, 1); 2]);
    assert!(failed[0].error.contains("Shout"), "{}", failed[0].error);
    armed(&test).await;
}

/// Scenario: A failed run is retried.
#[tokio::test(start_paused = true)]
async fn a_failed_run_that_an_operator_retries_delivers() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    test.system().delete_actor(&addr(&worker("a"))).await.unwrap();
    test.advance_time_by(MINUTE).await;
    let failed = failed_runs(&test).await.pop().expect("a failed run");
    test.create(&worker("a"), &WorkerState::default()).await;
    let RetryResult::Accepted(_) = test.system().retry_message(&failed.message_id).await.unwrap() else {
        panic!("not retried")
    };
    test.run_until_idle().await;
    assert_eq!(log(&test, "a").await, ["tick"]);
}

/// A failed run that the dead letters redrive delivers.
#[tokio::test(start_paused = true)]
async fn a_failed_run_that_the_dead_letters_redrive_delivers() {
    let test = node().await;
    test.create(&DeadLetters::default(), &DeadLettersState::default()).await;
    let watched = WatchTarget::parse("cicada.scheduler/nightly").unwrap();
    test.system().watch(&watched, &addr(&DeadLetters::default())).await.unwrap();
    started(&test, note(every(60), "tick")).await;
    test.system().delete_actor(&addr(&worker("a"))).await.unwrap();
    test.advance_time_by(MINUTE).await;
    let failed = failed_runs(&test).await.pop().expect("a failed run");
    test.create(&worker("a"), &WorkerState::default()).await;
    test.send(&DeadLetters::default(), DeadLettersMsg::Redrive { message_id: failed.message_id }).await;
    test.run_until_idle().await;
    assert_eq!(log(&test, "a").await, ["tick"]);
}

// A start or a new schedule arms a chain again.

/// A node with a claim limit of 2 whose started scheduler `every(60)` lost its armed tick to the claim limit; returns
/// the tick.
async fn tick_failed_for_good() -> (TestActors, Message) {
    let config = NodeConfig { max_lost_claims: Some(2), ..NodeConfig::default() };
    let test = node_with("2026-01-01T00:00:00Z", Some(config)).await;
    started(&test, note(every(60), "tick")).await;
    let tick = armed(&test).await;
    tokio::time::sleep(MINUTE).await;
    for _ in 0..2 {
        let lease = Duration::from_secs(30);
        assert_eq!(claim_and_abandon(test.store(), &types::<Scheduler>(), lease, 1).await.unwrap().len(), 1);
        tokio::time::sleep(lease + Duration::from_secs(1)).await;
    }
    test.run_until_idle().await;
    let failed = told(&test).await.into_iter().find(|f| f.message_id == tick.id).expect("the tick failed");
    assert_eq!(failed.cause, FailureCause::ClaimLimit);
    assert!(test.pending(&nightly()).await.is_empty());
    assert!(log(&test, "a").await.is_empty());
    (test, tick)
}

/// Scenario: A start after a tick that failed for good.
#[tokio::test(start_paused = true)]
async fn a_start_after_a_tick_that_failed_for_good_arms_the_chain_again() {
    let (test, _) = tick_failed_for_good().await;
    send(&test, SchedulerMsg::Start).await;
    armed(&test).await;
    test.advance_time_by(MINUTE).await;
    assert_eq!(log(&test, "a").await, ["tick"]);
}

/// Scenario: An update after a tick that failed for good.
#[tokio::test(start_paused = true)]
async fn an_update_with_a_schedule_after_a_tick_that_failed_for_good_arms_the_new_schedule() {
    let (test, _) = tick_failed_for_good().await;
    send(
        &test,
        SchedulerMsg::Update {
            schedule: Some(every(600)),
            target: None,
            message: None,
            retry: None,
            clear_retry: false,
        },
    )
    .await;
    assert_eq!(armed(&test).await.deliver_at, ts("2026-01-01T00:10:00Z"));
    assert_eq!(held(&test).await.next_run, Some(ts("2026-01-01T00:10:00Z")));
}

// An armed tick that is due still runs.

/// `nightly` in the minute schedule, paused since 00:00:30 with `message` queued then, resumed at 00:01:30: the tick of
/// 00:01:00 is due behind it.
async fn handled_after_the_slot(message: SchedulerMsg) -> TestActors {
    let test = node().await; // 00:00:00
    started(&test, note(every(60), "tick")).await;
    test.advance_time_by(Duration::from_secs(30)).await;
    test.system().pause_mailbox(&addr(&nightly())).await.unwrap();
    test.send(&nightly(), message).await;
    test.advance_time_by(MINUTE).await;
    test.system().resume_mailbox(&addr(&nightly())).await.unwrap();
    test.run_until_idle().await;
    test
}

fn new_schedule(schedule: Schedule) -> SchedulerMsg {
    SchedulerMsg::Update { schedule: Some(schedule), target: None, message: None, retry: None, clear_retry: false }
}

#[tokio::test(start_paused = true)]
async fn a_start_handled_after_the_armed_tick_came_due_still_delivers_its_slot() {
    let test = node().await; // 00:00:00
    started(&test, note(every(60), "tick")).await; // Tick armed for 00:01:00
    let me = addr(&nightly());
    test.advance_time_by(Duration::from_secs(30)).await;
    test.system().pause_mailbox(&me).await.unwrap();
    test.send(&nightly(), SchedulerMsg::Start).await; // due 00:00:30, ahead of the tick
    test.advance_time_by(MINUTE).await; // 00:01:30: the tick is due behind it
    test.system().resume_mailbox(&me).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(log(&test, "a").await, ["tick"], "the 00:01:00 slot must still deliver once");
    assert_eq!(armed(&test).await.deliver_at, ts("2026-01-01T00:02:00Z"));
}

/// A changed schedule takes effect after the slot that was due.
#[tokio::test(start_paused = true)]
async fn a_new_schedule_handled_after_the_armed_tick_came_due_delivers_its_slot_and_then_arms_its_own() {
    let test = handled_after_the_slot(new_schedule(every(600))).await;
    assert_eq!(log(&test, "a").await, ["tick"]);
    assert_eq!(armed(&test).await.deliver_at, ts("2026-01-01T00:10:00Z"));
}

/// The two messages of `ensure` at a boot just before the slot, handled after it.
#[tokio::test(start_paused = true)]
async fn an_ensure_handled_after_the_armed_tick_came_due_still_delivers_its_slot() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    let me = addr(&nightly());
    test.advance_time_by(Duration::from_secs(30)).await;
    test.system().pause_mailbox(&me).await.unwrap();
    assert!(!nightly().ensure(test.system(), note(every(600), "tick")).await.unwrap(), "existed");
    test.advance_time_by(MINUTE).await;
    test.system().resume_mailbox(&me).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(log(&test, "a").await, ["tick"]);
    assert_eq!(armed(&test).await.deliver_at, ts("2026-01-01T00:10:00Z"));
}

/// A `Start` sent before the slot of a tick that is gone, and handled after it, still repairs the chain. So does one
/// sent at the very time of the slot.
#[tokio::test(start_paused = true)]
async fn a_start_handled_after_the_slot_of_a_purged_tick_arms_the_chain_again() {
    for before_slot in [30, 0] {
        let test = node().await;
        started(&test, note(every(60), "tick")).await;
        let me = addr(&nightly());
        test.system().purge_mailbox(&me).await.unwrap();
        test.advance_time_by(MINUTE - Duration::from_secs(before_slot)).await;
        test.system().pause_mailbox(&me).await.unwrap();
        test.send(&nightly(), SchedulerMsg::Start).await;
        test.advance_time_by(Duration::from_secs(before_slot)).await;
        test.system().resume_mailbox(&me).await.unwrap();
        test.run_until_idle().await;
        assert!(log(&test, "a").await.is_empty(), "the purged slot stays gone");
        assert_eq!(armed(&test).await.deliver_at, ts("2026-01-01T00:02:00Z"));
    }
}

/// An `Update` with the schedule the scheduler has keeps the armed tick; one with another schedule moves the next run.
#[tokio::test(start_paused = true)]
async fn an_update_with_the_same_schedule_keeps_the_armed_tick_and_a_changed_one_moves_it() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    let tick = armed(&test).await;
    send(&test, new_schedule(every(60))).await;
    assert_eq!(armed(&test).await.id, tick.id);
    assert_eq!(held(&test).await.next_run, Some(ts("2026-01-01T00:01:00Z")));

    send(&test, new_schedule(every(600))).await;
    assert_eq!(status(&test, &tick).await, Some(OutcomeStatus::Cancelled));
    assert_eq!(armed(&test).await.deliver_at, ts("2026-01-01T00:10:00Z"));
    assert_eq!(held(&test).await.next_run, Some(ts("2026-01-01T00:10:00Z")));
}

/// Scenario: A purge.
#[tokio::test(start_paused = true)]
async fn a_purge_ends_the_chain_until_a_start() {
    let test = node().await;
    started(&test, note(every(60), "tick")).await;
    test.system().purge_mailbox(&addr(&nightly())).await.unwrap();
    test.advance_time_by(2 * MINUTE).await;
    assert!(log(&test, "a").await.is_empty());
    assert!(held(&test).await.armed_tick.is_some(), "it still reads as started");
    send(&test, SchedulerMsg::Start).await;
    test.advance_time_by(MINUTE).await;
    assert_eq!(log(&test, "a").await, ["tick"]);
}

/// Scenario: A retried tick.
#[tokio::test(start_paused = true)]
async fn a_retried_tick_ends_done_and_arms_nothing() {
    let (test, tick) = tick_failed_for_good().await;
    let RetryResult::Accepted(retried) = test.system().retry_message(&tick.id).await.unwrap() else {
        panic!("not retried")
    };
    test.run_until_idle().await;
    assert!(hidden(&test, &retried).await, "the copy keeps the tick's retention: done, it is not listed");
    assert!(test.pending(&nightly()).await.is_empty(), "no tick is armed");
    test.advance_time_by(3 * MINUTE).await;
    assert!(log(&test, "a").await.is_empty());
}

// How deep.

fn deep(levels: usize) -> StoredMessage {
    StoredMessage { message_type: "Note".into(), payload: nested(levels) }
}

/// A payload of 62 levels is a state of 64: the create of the scheduler takes it, and refuses one of 63.
#[tokio::test(start_paused = true)]
async fn the_create_takes_a_payload_of_62_levels_and_refuses_63() {
    let test = node().await;
    let mut state = note(every(60), "x");
    state.message = deep(62);
    test.system().create(&nightly(), &state).await.unwrap();
    state.message = deep(63);
    let refused = test.system().create(&Scheduler::named("deeper"), &state).await;
    assert!(matches!(&refused, Err(OpError::Invalid(why)) if why.contains("64")), "{refused:?}");
}

/// An `Update` holds its message as deep as the state does.
#[tokio::test(start_paused = true)]
async fn an_update_takes_a_payload_of_62_levels_and_refuses_63() {
    let test = node().await;
    created(&test, note(every(60), "x")).await;
    let ok = test
        .system()
        .send(
            &nightly(),
            SchedulerMsg::Update {
                schedule: None,
                target: None,
                message: Some(deep(62)),
                retry: None,
                clear_retry: false,
            },
        )
        .await;
    assert!(matches!(ok, Ok(cicada::SendResult::Accepted(_))), "{ok:?}");
    let refused = test
        .system()
        .send(
            &nightly(),
            SchedulerMsg::Update {
                schedule: None,
                target: None,
                message: Some(deep(63)),
                retry: None,
                clear_retry: false,
            },
        )
        .await;
    assert!(matches!(&refused, Err(OpError::Invalid(why)) if why.contains("64")), "{refused:?}");
}

// Ensure: set a scheduler up from start-up code.

/// Scenario: A changed target. The first `ensure` creates and starts the scheduler; a second one with another target
/// and message updates it, keeps its counts and one armed tick, and the next `Run` goes to the new target.
#[tokio::test(start_paused = true)]
async fn ensure_creates_and_starts_a_scheduler_and_a_second_one_updates_it() {
    let test = node().await;
    let api: &dyn ActorApi = test.system();
    assert!(nightly().ensure(api, note(every(60), "tick")).await.unwrap(), "created");
    test.run_until_idle().await;
    armed(&test).await;
    test.advance_time_by(MINUTE).await;
    assert_eq!(log(&test, "a").await, ["tick"]);

    let moved = SchedulerState::new(every(60), &worker("b"), WorkerMsg::Note { text: "moved".into() }).unwrap();
    assert!(!nightly().ensure(api, moved).await.unwrap(), "existed");
    test.run_until_idle().await;
    armed(&test).await;
    test.advance_time_by(MINUTE).await;
    assert_eq!(log(&test, "b").await, ["moved"]);
    assert_eq!(log(&test, "a").await, ["tick"], "nothing more to the old target");
    let state = held(&test).await;
    assert_eq!((state.target, state.runs), (addr(&worker("b")), 2), "the counts stay");
}

/// `patient/_`: fails each run and notes its time, and its type asks for three runs, a second apart.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Patient;

impl ActorRef for Patient {
    const TYPE: &'static str = "patient";
    type Message = Shout;
}

#[derive(Clone, Default)]
struct PatientActor {
    runs: Arc<Mutex<Vec<Timestamp>>>,
}

impl PatientActor {
    /// How often it ran since the last call.
    fn taken(&self) -> usize {
        std::mem::take(&mut *self.runs.lock().unwrap()).len()
    }
}

impl Actor for PatientActor {
    type Ref = Patient;
    type State = NoState;

    fn create_on_send() -> Option<NoState> {
        Some(NoState::default())
    }

    fn retry() -> RetryPolicy {
        RetryPolicy::fixed(3, Duration::from_secs(1))
    }

    async fn handle(&self, turn: &mut Turn<Self>, _: Shout) -> HandlerResult {
        self.runs.lock().unwrap().push(turn.now());
        Err(HandlerError::msg("not yet"))
    }
}

/// A node with the scheduler type and `patient/_`.
async fn patient_node() -> (TestActors, PatientActor) {
    let patient = PatientActor::default();
    let actor = patient.clone();
    let test = TestActors::builder()
        .start_at(ts("2026-01-01T00:00:00Z"))
        .with(move |node| node.host(SchedulerActor).host(actor))
        .build()
        .await
        .unwrap();
    (test, patient)
}

/// Ensures `nightly` with `retry` for a message to `patient/_`: how often the delivery of the next slot runs.
async fn runs_after_ensure(test: &TestActors, patient: &PatientActor, retry: Option<RetryPolicy>) -> usize {
    let mut state = SchedulerState::new(every(60), &Patient, Shout::Shout { text: "hi".into() }).unwrap();
    state.retry = retry;
    nightly().ensure(test.system(), state).await.unwrap();
    test.run_until_idle().await;
    test.advance_time_by(MINUTE).await;
    test.advance_time_by(Duration::from_secs(10)).await;
    patient.taken()
}

/// Scenario: A host that starts again. Each `ensure` without a retry policy leaves the target's type its own.
#[tokio::test(start_paused = true)]
async fn ensure_twice_without_a_policy_leaves_the_retries_to_the_type_of_the_target() {
    let (test, patient) = patient_node().await;
    assert_eq!(runs_after_ensure(&test, &patient, None).await, 3, "created");
    assert_eq!(runs_after_ensure(&test, &patient, None).await, 3, "ensured again");
    assert_eq!(held(&test).await.retry, None);
}

/// Scenario: A policy taken away. A state without one removes the old policy; [`RetryPolicy::none`] is a policy too.
#[tokio::test(start_paused = true)]
async fn ensure_without_a_policy_takes_an_old_one_away_and_none_asks_for_one_run() {
    let (test, patient) = patient_node().await;
    assert_eq!(runs_after_ensure(&test, &patient, Some(two_attempts())).await, 2);
    assert_eq!(runs_after_ensure(&test, &patient, None).await, 3);
    assert_eq!(runs_after_ensure(&test, &patient, Some(RetryPolicy::none())).await, 1);
    assert_eq!(held(&test).await.retry, Some(RetryPolicy::none()));
    assert_eq!(runs_after_ensure(&test, &patient, None).await, 3);
}

/// Scenario: An update of the retry policy. Without `retry` or `clear_retry` it stays; a `retry` counts before both.
#[tokio::test(start_paused = true)]
async fn an_update_keeps_the_retry_policy_unless_it_names_or_clears_it() {
    let test = node().await;
    let mut state = note(every(60), "tick");
    state.retry = Some(two_attempts());
    started(&test, state).await;
    let update = |schedule, retry, clear_retry| SchedulerMsg::Update {
        schedule,
        target: None,
        message: None,
        retry,
        clear_retry,
    };
    send(&test, update(Some(every(120)), None, false)).await;
    assert_eq!(held(&test).await.retry, Some(two_attempts()));
    send(&test, update(None, Some(RetryPolicy::none()), true)).await;
    assert_eq!(held(&test).await.retry, Some(RetryPolicy::none()));
    send(&test, update(None, None, true)).await;
    assert_eq!(held(&test).await.retry, None);
}
