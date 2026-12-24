//! Signals of a flow on virtual time with `TestActors` (ADR 0113): a run waits for a value from outside, takes signals
//! kept before the wait, gives up at a deadline, replays what it took on another node, and refuses or drops what it
//! cannot use without ending.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::{ActorApiError, ActorCalls};
use cicada::store::{MessageId, OutcomeRecord, OutcomeStatus};
use cicada::{ActorSystem, Store};
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowHandle, FlowMsg, FlowOutcome, FlowRun, FlowState, FlowStatus, JournalEntry, Step,
    WaitOutcome, Waited,
};
use cicada_test::{TestActors, TokioClock, default_start};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const SECOND: Duration = Duration::from_secs(1);
const HOUR: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Approval {
    ok: bool,
}

/// What a run does, one after the other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
enum Do {
    Sleep(String, u64),
    Step(String),
    Signal(String),
    SignalWithin(String, u64),
}

/// Runs its script and returns what each signal gave; the cleanup runs the second script.
#[derive(Clone, Default)]
struct Waiter(Arc<Mutex<Vec<String>>>);

type Script = (Vec<Do>, Vec<Do>);

impl Waiter {
    async fn play(&self, step: &mut Step, script: Vec<Do>) -> Result<Vec<Option<bool>>, HandlerError> {
        let mut seen = Vec::new();
        for next in script {
            match next {
                Do::Sleep(id, seconds) => step.sleep(&id, Duration::from_secs(seconds)).await?,
                Do::Step(id) => {
                    let calls = self.0.clone();
                    let seen = format!("{id} after {seen:?}");
                    step.run(&id, |_key| async move {
                        calls.lock().unwrap().push(seen);
                        Ok::<_, HandlerError>(())
                    })
                    .await?;
                }
                Do::Signal(name) => seen.push(Some(step.signal::<Approval>(&name).await?.ok)),
                Do::SignalWithin(name, seconds) => {
                    seen.push(match step.signal_timeout(&name, Duration::from_secs(seconds)).await? {
                        Waited::Received(Approval { ok }) => Some(ok),
                        Waited::TimedOut => None,
                    });
                }
            }
        }
        Ok(seen)
    }
}

impl Flow for Waiter {
    const TYPE: &'static str = "test.waiter";
    type Input = Script;
    type Output = Vec<Option<bool>>;

    async fn run(&self, step: &mut Step, (main, _): Script) -> Result<Self::Output, HandlerError> {
        self.play(step, main).await
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, (_, script): Script) -> HandlerResult {
        self.play(cleanup, script).await.map(drop)
    }
}

type State = FlowState<Script, Vec<Option<bool>>>;

fn sleep(id: &str, seconds: u64) -> Do {
    Do::Sleep(id.to_owned(), seconds)
}

fn act(id: &str) -> Do {
    Do::Step(id.to_owned())
}

fn signal(name: &str) -> Do {
    Do::Signal(name.to_owned())
}

fn within(name: &str, seconds: u64) -> Do {
    Do::SignalWithin(name.to_owned(), seconds)
}

const YES: Approval = Approval { ok: true };
const NO: Approval = Approval { ok: false };

async fn node() -> (TestActors, Waiter) {
    let waiter = Waiter::default();
    let flow = waiter.clone();
    let test = TestActors::builder().with(move |node| node.host(FlowActor::new(flow))).build().await.unwrap();
    (test, waiter)
}

fn waiter() -> FlowRun<Waiter> {
    FlowRun::named("w1")
}

/// Starts the run of `main` and lets it go as far as it can.
async fn start<'a>(test: &'a TestActors, main: &[Do], cleanup: &[Do]) -> FlowHandle<'a, Waiter> {
    let run = waiter().start(test.system(), (main.to_vec(), cleanup.to_vec())).await.unwrap();
    test.run_until_idle().await;
    run
}

async fn state(test: &TestActors) -> State {
    test.state(&waiter()).await
}

async fn outcome(test: &TestActors, id: &MessageId) -> OutcomeRecord {
    test.system().outcome(id).await.unwrap().expect("an outcome")
}

fn done(output: &[Option<bool>]) -> FlowOutcome<Vec<Option<bool>>> {
    FlowOutcome::FlowDone { run: waiter().address().unwrap(), output: output.to_vec() }
}

fn dropped(entry: &JournalEntry) -> Option<&str> {
    match entry {
        JournalEntry::Signal { dropped, .. } => dropped.as_deref(),
        other => panic!("{other:?}"),
    }
}

/// Scenario: a run waits with nothing armed, the signal arrives, and the run goes on with its value.
#[tokio::test(start_paused = true)]
async fn a_waiting_run_goes_on_with_the_value_of_the_signal() {
    let (test, waiter) = node().await;
    let run = start(&test, &[signal("approval"), act("order")], &[]).await;
    let waiting = state(&test).await;
    assert_eq!((waiting.status, &waiting.armed), (FlowStatus::Running, &None), "parked");
    assert_eq!(waiting.open_wait().map(JournalEntry::id), Some("approval"));
    assert!(test.pending(&self::waiter()).await.is_empty(), "no polling");

    test.advance_time_by(HOUR).await;
    let sent = run.signal("approval", &YES).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(run.result(SECOND).await.unwrap(), done(&[Some(true)]));
    assert_eq!(outcome(&test, &sent).await.status, OutcomeStatus::Done);
    assert_eq!(*waiter.0.lock().unwrap(), ["order after [Some(true)]"]);
    let ended = state(&test).await;
    assert!(ended.signals.is_empty(), "taken");
    assert_eq!(ended.journal[0].at(), Some(test.now()), "when it was taken");
}

/// Scenario: the signal comes before the run is started, and before it reaches the wait; the wait returns at once.
#[tokio::test(start_paused = true)]
async fn a_signal_that_came_first_is_kept_until_the_wait() {
    let (test, _) = node().await;
    let script = (vec![sleep("nap", 60), signal("approval"), within("review", 60)], vec![]);
    test.create(&waiter(), &FlowRun::<Waiter>::initial(script)).await;
    let run = waiter().handle(test.system());
    run.signal("approval", &YES).await.unwrap();
    test.run_until_idle().await;
    assert_eq!((state(&test).await.signals.len(), state(&test).await.armed), (1, None), "kept, and not started");

    test.send(&waiter(), FlowMsg::Continue).await;
    test.run_until_idle().await;
    let armed = state(&test).await.armed;
    run.signal("review", &NO).await.unwrap();
    test.run_until_idle().await;
    let sleeping = state(&test).await;
    assert_eq!((sleeping.signals.len(), sleeping.armed), (2, armed), "a signal does not shorten a sleep");

    test.advance_time_by(60 * SECOND).await;
    let ended = test.now();
    assert_eq!(run.result(SECOND).await.unwrap(), done(&[Some(true), Some(false)]));
    assert_eq!(state(&test).await.ended_at, Some(ended), "no wait parked");
}

#[tokio::test(start_paused = true)]
async fn a_wait_with_a_timeout_gives_up_or_returns_the_value() {
    let (test, _) = node().await;
    let run = start(&test, &[within("approval", 3600), within("approval", 3600)], &[]).await;
    test.advance_time_by(HOUR - SECOND).await;
    assert!(matches!(state(&test).await.open_wait(), Some(JournalEntry::Signal { until: Some(_), .. })));
    test.advance_time_by(SECOND).await;
    let timed_out = state(&test).await;
    assert!(matches!(
        &timed_out.journal[0],
        JournalEntry::Signal { outcome: Some(WaitOutcome::TimedOut), value: Value::Null, .. }
    ));

    test.advance_time_by(HOUR / 2).await;
    run.signal("approval", &YES).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(run.result(SECOND).await.unwrap(), done(&[None, Some(true)]));
    assert!(test.pending(&waiter()).await.is_empty(), "the deadline's Continue is gone");
}

/// A node over `store` that hosts the flow on `waiter`.
async fn node_on(store: &Store, waiter: &Waiter) -> ActorSystem {
    let system = ActorSystem::builder(store.clone()).host(FlowActor::new(waiter.clone())).build();
    system.initialize().await.unwrap();
    system
}

/// Scenario: the signal was sent in time, but the node stood still: its turn comes after the deadline. The run takes
/// it.
#[tokio::test(start_paused = true)]
async fn a_kept_signal_wins_over_a_deadline_that_has_passed() {
    let store = Store::memory_on(Arc::new(TokioClock::new(default_start())));
    let node = node_on(&store, &Waiter::default()).await;
    let run = waiter().start(&node, (vec![within("approval", 60)], vec![])).await.unwrap();
    while node.run_due_turns(10).await.unwrap() > 0 {}
    run.signal("approval", &YES).await.unwrap();
    tokio::time::sleep(HOUR).await;
    while node.run_due_turns(1).await.unwrap() > 0 {}
    assert_eq!(run.result(SECOND).await.unwrap(), done(&[Some(true)]));
}

/// Scenario: the node restarts after the signal was taken. The other node replays the saved value and does not wait
/// again, although the run keeps a second signal of the name.
#[tokio::test(start_paused = true)]
async fn a_restart_after_the_signal_was_taken_replays_the_same_value() {
    let store = Store::memory_on(Arc::new(TokioClock::new(default_start())));
    let (before, after) = (Waiter::default(), Waiter::default());
    let first = node_on(&store, &before).await;
    let script = vec![signal("approval"), sleep("nap", 60), act("order")];
    waiter().start(&first, (script, vec![])).await.unwrap();
    while first.run_due_turns(1).await.unwrap() > 0 {}
    let run = waiter().handle(&first);
    run.signal("approval", &YES).await.unwrap();
    run.signal("approval", &NO).await.unwrap();
    while first.run_due_turns(1).await.unwrap() > 0 {}
    drop(first);

    let second = node_on(&store, &after).await;
    tokio::time::sleep(60 * SECOND).await;
    while second.run_due_turns(1).await.unwrap() > 0 {}
    assert_eq!(waiter().handle(&second).result(SECOND).await.unwrap(), done(&[Some(true)]));
    assert!(before.0.lock().unwrap().is_empty());
    assert_eq!(*after.0.lock().unwrap(), ["order after [Some(true)]"]);
}

/// Scenario: two signals of one name go to two waits in the order they came, past one of another name, which stays
/// with the ended run.
#[tokio::test(start_paused = true)]
async fn signals_of_one_name_are_taken_in_order_one_per_wait() {
    let (test, _) = node().await;
    let run = start(&test, &[sleep("nap", 60), signal("vote"), signal("vote"), within("vote", 60)], &[]).await;
    for (name, value) in [("vote", NO), ("other", YES), ("vote", YES)] {
        run.signal(name, &value).await.unwrap();
    }
    test.advance_time_by(200 * SECOND).await;
    assert_eq!(run.result(SECOND).await.unwrap(), done(&[Some(false), Some(true), None]));
    let ended = state(&test).await;
    assert_eq!(ended.signals.iter().map(|signal| signal.name.as_str()).collect::<Vec<_>>(), ["other"]);
}

/// Scenario: a value of the wrong shape is dropped, its reason stays in the open wait, and the right one ends the wait.
#[tokio::test(start_paused = true)]
async fn a_signal_of_the_wrong_shape_is_dropped_and_the_wait_says_why() {
    let (test, _) = node().await;
    for main in [vec![signal("approval")], vec![within("approval", 3600)]] {
        let run = start(&test, &main, &[]).await;
        let armed = state(&test).await.armed.is_some();
        run.signal("approval", &json!({"okay": true})).await.unwrap();
        test.run_until_idle().await;
        let waiting = state(&test).await;
        assert_eq!((waiting.status, waiting.armed.is_some()), (FlowStatus::Running, armed), "it waits as before");
        assert!(waiting.signals.is_empty());
        let why = dropped(waiting.open_wait().unwrap()).unwrap();
        assert!(why.contains("missing field `ok`"), "{why}");

        run.signal("approval", &json!({"ok": "x".repeat(2_000)})).await.unwrap();
        test.run_until_idle().await;
        let waiting = state(&test).await;
        let why = dropped(waiting.open_wait().unwrap()).unwrap();
        assert!(why.contains("invalid type: string") && why.chars().count() == 1_000, "the last one, cut: {why}");

        run.signal("approval", &YES).await.unwrap();
        test.run_until_idle().await;
        assert_eq!(run.result(SECOND).await.unwrap(), done(&[Some(true)]));
        assert_eq!(dropped(&state(&test).await.journal[0]), None, "gone with the value");
        test.system().delete_actor(&waiter().address().unwrap()).await.unwrap();
    }
}

/// Scenario: wrong shapes that came before the wait are skipped for the first that fits; with none, the new wait opens
/// with the reason, and keeps it when it times out.
#[tokio::test(start_paused = true)]
async fn a_new_wait_skips_wrong_shapes_that_came_first() {
    let (test, _) = node().await;
    let run = start(&test, &[sleep("nap", 60), signal("a"), within("b", 60)], &[]).await;
    run.signal("a", &1).await.unwrap();
    run.signal("a", &NO).await.unwrap();
    run.signal("b", &()).await.unwrap();
    test.advance_time_by(60 * SECOND).await;
    let waiting = state(&test).await;
    assert_eq!(dropped(&waiting.journal[1]), None);
    assert!(dropped(waiting.open_wait().unwrap()).unwrap().contains("null"));
    test.advance_time_by(60 * SECOND).await;
    assert_eq!(run.result(SECOND).await.unwrap(), done(&[Some(false), None]));
    assert!(dropped(&state(&test).await.journal[2]).is_some());
}

/// Scenario: the 101st kept signal fails with the reason; the run is as it was, and goes on once it takes some.
#[tokio::test(start_paused = true)]
async fn one_signal_too_many_is_refused_and_the_run_goes_on() {
    let (test, _) = node().await;
    let run = start(&test, &[sleep("nap", 60), signal("vote")], &[]).await;
    for _ in 0..100 {
        run.signal("vote", &YES).await.unwrap();
    }
    test.run_until_idle().await;
    let full = state(&test).await;
    let one_more = run.signal("vote", &NO).await.unwrap();
    test.run_until_idle().await;
    let refused = outcome(&test, &one_more).await;
    assert_eq!(refused.status, OutcomeStatus::Failed);
    let why =
        "the run test.waiter/w1 keeps 100 signals that no wait has taken, and that is the most; `vote` is refused";
    assert_eq!(refused.error.as_deref(), Some(why));
    assert_eq!(state(&test).await, full, "unchanged");
    test.advance_time_by(60 * SECOND).await;
    assert_eq!(run.result(SECOND).await.unwrap(), done(&[Some(true)]));
}

/// Scenario: 16 signals of the largest size are 1 MiB together; one byte more is refused, and says which cap it hit.
#[tokio::test(start_paused = true)]
async fn kept_signals_are_at_most_1_mib_together() {
    let (test, _) = node().await;
    let run = start(&test, &[sleep("nap", 60)], &[]).await;
    let largest = "x".repeat(64 * 1024 - 2); // and its quotes
    for _ in 0..16 {
        run.signal("file", &largest).await.unwrap();
    }
    let one_more = run.signal("file", &1).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(state(&test).await.signals.len(), 16);
    let refused = outcome(&test, &one_more).await;
    let why = refused.error.unwrap();
    assert!(why.contains("1048577 bytes of JSON, more than the 1048576 of all together"), "{why}");
    assert_eq!(run.status().await.unwrap(), FlowStatus::Running);
}

/// Scenario: what no run takes is refused before it is sent, and by the run when it was sent without the check.
#[tokio::test(start_paused = true)]
async fn a_name_or_a_value_that_no_run_takes_is_refused() {
    let (test, _) = node().await;
    let run = start(&test, &[signal("approval")], &[]).await;
    let mut deep = json!(1);
    for _ in 0..62 {
        deep = json!([deep]);
    }
    let cases = [
        ("the approval", json!(1), "the name of a signal is like a step id"),
        ("", json!(1), "the name of a signal is like a step id"),
        ("approval", json!("a\0b"), "NUL"),
        ("approval", deep, "more than 61 arrays and objects deep"),
        ("approval", json!("x".repeat(64 * 1024 - 1)), "is 65537 bytes of JSON"),
    ];
    for (name, value, why) in cases {
        let refused = run.signal(name, &value).await.unwrap_err();
        assert!(matches!(&refused, ActorApiError::Invalid(e) if e.contains(why)), "{refused}");
        if value.to_string().contains("\\u0000") {
            continue; // the store takes no NUL at all
        }
        let sent = test.send(&waiter(), FlowMsg::Signal { name: name.to_owned(), value }).await;
        test.run_until_idle().await;
        let error = outcome(&test, &sent.id).await.error.unwrap();
        assert!(error.contains(why), "{error}");
    }
    assert!(state(&test).await.signals.is_empty());
    assert_eq!(run.status().await.unwrap(), FlowStatus::Running);

    let absent = FlowRun::<Waiter>::named("absent").handle(test.system());
    assert!(matches!(absent.signal("approval", &YES).await, Err(ActorApiError::NoSuchInstance(_))));
}

#[tokio::test(start_paused = true)]
async fn an_ended_run_refuses_a_signal_and_says_how_it_ended() {
    let (test, _) = node().await;
    let run = start(&test, &[], &[]).await;
    let late = run.signal("approval", &YES).await.unwrap();
    test.run_until_idle().await;
    let refused = outcome(&test, &late).await;
    assert_eq!(refused.status, OutcomeStatus::Failed);
    assert_eq!(refused.error.as_deref(), Some("the run test.waiter/w1 is done and takes no more signals"));
}

/// Scenario: a cancel interrupts the main wait; the cleanup takes a signal the main code left and waits for another.
#[tokio::test(start_paused = true)]
async fn a_cleanup_takes_signals_too() {
    let (test, waiter) = node().await;
    let run = start(&test, &[signal("approval")], &[signal("early"), signal("approval"), act("undo")]).await;
    run.signal("early", &NO).await.unwrap();
    run.cancel().await.unwrap();
    test.run_until_idle().await;
    let waiting = state(&test).await;
    assert_eq!((waiting.status, waiting.cleanup.len()), (FlowStatus::Cancelling, 2));
    assert_eq!(waiting.open_wait().map(JournalEntry::id), Some("approval"));

    run.signal("approval", &YES).await.unwrap();
    test.run_until_idle().await;
    assert!(matches!(run.result(SECOND).await.unwrap(), FlowOutcome::FlowCancelled { .. }));
    assert_eq!(*waiter.0.lock().unwrap(), ["undo after [Some(false), Some(true)]"]);
    let main = &state(&test).await.journal[0];
    assert!(matches!(main, JournalEntry::Signal { outcome: None, .. }), "the main journal stays as it was");
}

/// Scenario: a caller that tries again with the same message id sends one signal.
#[tokio::test(start_paused = true)]
async fn the_same_message_id_twice_counts_once() {
    let (test, _) = node().await;
    let run = start(&test, &[signal("vote"), within("vote", 60)], &[]).await;
    let api: &dyn ActorCalls = test.system();
    for again in [false, true] {
        let options = SendOptions::new().id(MessageId::new("webhook-1").unwrap());
        let receipt = api.send_with(run.run(), FlowMsg::signal("vote", &YES).unwrap(), options).await.unwrap();
        assert_eq!(receipt.duplicate, again);
        test.run_until_idle().await;
    }
    test.advance_time_by(60 * SECOND).await;
    assert_eq!(run.result(SECOND).await.unwrap(), done(&[Some(true), None]));
}

/// Scenario: a changed flow meets a saved signal it cannot replay, and a name is not also the id of a step.
#[tokio::test(start_paused = true)]
async fn a_signal_wait_that_does_not_match_the_journal_fails_the_turn_and_keeps_the_run() {
    let saved = |until: Value| json!({"kind": "signal", "id": "a", "until": until, "outcome": "received", "value": {"ok": true}});
    let cases = [
        (
            vec![signal("a")],
            saved(json!("2027-01-01T00:00:00Z")),
            "is saved with a deadline, but the code waits without",
        ),
        (vec![within("a", 60)], saved(Value::Null), "is saved without a deadline, but the code waits with a timeout"),
        (vec![act("a")], saved(Value::Null), "the flow calls step `a` where its journal holds signal `a`"),
        (vec![signal("a"), act("a")], saved(Value::Null), "calls the id `a` twice"),
        (
            vec![signal("a")],
            json!({"kind": "signal", "id": "a", "outcome": "received", "value": {"no": 1}}),
            "the saved value of signal `a` does not decode as the type asked for: missing field `ok`",
        ),
    ];
    for (main, entry, why) in cases {
        let (test, _) = node().await;
        let state = json!({"input": [main, []], "journal": [entry]});
        test.create(&waiter(), &state).await;
        test.send(&waiter(), FlowMsg::Continue).await;
        test.run_until_idle().await;
        let failed = test.failures().await;
        assert_eq!(failed.len(), 1, "{why}");
        let error = failed[0].error.as_deref().unwrap();
        assert!(error.contains(why), "{error}");
        assert_eq!(self::state(&test).await.status, FlowStatus::Running);
    }
}
