//! The waits of host code on a node on the store, in virtual time: `send_and_wait`, `wait_outcome` and `wait_state` of
//! `ActorSystem`. Public API only.

use std::time::Duration;

use cicada::prelude::*;
use cicada::store::OutcomeStatus;
use cicada::testing::TestActors;
use cicada::{ActorApiError, ActorCalls, ActorSystem, Store};
use serde::{Deserialize, Serialize};

const SECOND: Duration = Duration::from_secs(1);
const HOUR: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Counter {
    id: String,
}

impl ActorRef for Counter {
    const TYPE: &'static str = "counter";
    type Message = CounterMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CounterMsg {
    Add { amount: i64 },
    Explode,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct CounterState {
    total: i64,
}

struct CounterActor;

impl Actor for CounterActor {
    type Ref = Counter;
    type State = CounterState;

    async fn handle(&self, turn: &mut Turn<Self>, msg: CounterMsg) -> HandlerResult {
        match msg {
            CounterMsg::Add { amount } => turn.state_mut().total += amount,
            CounterMsg::Explode => return Err(HandlerError::msg("boom")),
        }
        Ok(())
    }
}

fn counter() -> Counter {
    Counter { id: "c1".to_owned() }
}

/// A node with `counter/c1`.
async fn node() -> TestActors {
    let test = TestActors::builder().with(|node| node.host(CounterActor)).build().await.unwrap();
    test.create(&counter(), &CounterState::default()).await;
    test
}

async fn send(test: &TestActors, msg: CounterMsg, options: SendOptions) -> MessageId {
    let calls: &dyn ActorCalls = test.system();
    calls.send_with(&counter(), msg, options).await.unwrap().id
}

fn id(text: &str) -> MessageId {
    MessageId::new(text).unwrap()
}

fn fits(total: i64) -> impl FnMut(CounterState) -> Option<i64> {
    move |s| (s.total >= total).then_some(s.total)
}

#[tokio::test(start_paused = true)]
async fn send_and_wait_gives_the_outcome_done_or_failed_with_its_reason() {
    let test = node().await;
    let (r, system) = (counter(), test.system());
    let (done, _) =
        tokio::join!(system.send_and_wait(&r, CounterMsg::Add { amount: 2 }, HOUR), test.advance_time_by(SECOND));
    let done = done.unwrap();
    assert_eq!((done.status, done.error), (OutcomeStatus::Done, None));
    assert_eq!(done.actor.as_str(), "counter/c1");
    assert_eq!(test.state::<_, CounterState>(&r).await.total, 2);

    let (failed, _) = tokio::join!(system.send_and_wait(&r, CounterMsg::Explode, HOUR), test.advance_time_by(SECOND));
    let failed = failed.unwrap();
    assert_eq!((failed.status, failed.error.as_deref()), (OutcomeStatus::Failed, Some("boom")));
}

#[tokio::test(start_paused = true)]
async fn send_and_wait_on_an_absent_actor_is_no_such_instance_at_once() {
    let test = node().await;
    let started = test.now();
    let absent = Counter { id: "absent".to_owned() };
    let error = test.system().send_and_wait(&absent, CounterMsg::Explode, HOUR).await.unwrap_err();
    assert!(matches!(&error, ActorApiError::NoSuchInstance(why) if why.starts_with("counter/absent does not exist: ")));
    assert_eq!(test.now(), started);
}

#[tokio::test(start_paused = true)]
async fn wait_outcome_gives_an_ended_message_at_once() {
    let test = node().await;
    let sent = send(&test, CounterMsg::Explode, SendOptions::new()).await;
    test.run_until_idle().await;
    let started = test.now();
    let outcome = test.system().wait_outcome(&sent, HOUR).await.unwrap().expect("a record");
    assert_eq!((outcome.message_id, outcome.status), (sent, OutcomeStatus::Failed));
    assert_eq!(outcome.error.as_deref(), Some("boom"));
    assert_eq!(test.now(), started);
}

#[tokio::test(start_paused = true)]
async fn wait_outcome_times_out_and_leaves_the_message_alone() {
    let test = node().await;
    let sent = send(&test, CounterMsg::Add { amount: 1 }, SendOptions::new().id(id("m1")).delay(HOUR)).await;
    let started = test.now();
    let error = test.system().wait_outcome(&sent, 5 * SECOND).await.unwrap_err();
    assert_eq!(error, ActorApiError::TimedOut("message m1 had not ended after 5s: it is pending".to_owned()));
    assert_eq!(test.now(), started + 5 * SECOND);
    assert_eq!(test.pending(&counter()).await.len(), 1);

    test.advance_time_by(HOUR).await;
    let outcome = test.system().wait_outcome(&sent, SECOND).await.unwrap().expect("a record");
    assert_eq!(outcome.status, OutcomeStatus::Done, "a later wait gets the end");
}

#[tokio::test(start_paused = true)]
async fn a_timeout_names_the_error_of_the_last_attempt() {
    let test = node().await;
    let options = SendOptions::new().id(id("m1")).retry(RetryPolicy::fixed(2, HOUR));
    let sent = send(&test, CounterMsg::Explode, options).await;
    test.run_until_idle().await;
    let error = test.system().wait_outcome(&sent, SECOND).await.unwrap_err();
    let why = "message m1 had not ended after 1s: it is pending; its last attempt failed: boom";
    assert_eq!(error, ActorApiError::TimedOut(why.to_owned()));
}

/// The reads are at 0, 50, 150, 350 and 750 ms, and the next pause would go past the deadline.
#[tokio::test(start_paused = true)]
async fn an_end_just_before_the_deadline_is_seen() {
    let test = node().await;
    let sent = send(&test, CounterMsg::Add { amount: 1 }, SendOptions::new().delay(SECOND)).await;
    let started = test.now();
    let wait = async { (test.system().wait_outcome(&sent, Duration::from_millis(1500)).await, test.now()) };
    let ((outcome, at), _) = tokio::join!(wait, test.advance_time_by(2 * SECOND));
    assert_eq!(outcome.unwrap().expect("a record").status, OutcomeStatus::Done);
    assert_eq!(at, started + Duration::from_millis(1500), "read once more at the deadline");
}

#[tokio::test(start_paused = true)]
async fn wait_outcome_is_none_for_a_message_whose_record_was_removed_at_its_end() {
    let test = node().await;
    let options = SendOptions::new().delay(SECOND).retention(Retention::REMOVE_ON_DONE);
    let sent = send(&test, CounterMsg::Add { amount: 1 }, options).await;
    let (outcome, _) = tokio::join!(test.system().wait_outcome(&sent, HOUR), test.advance_time_by(2 * SECOND));
    assert_eq!(outcome.unwrap(), None, "it ended while the wait went on");
    assert_eq!(test.state::<_, CounterState>(&counter()).await.total, 1);

    let started = test.now();
    assert_eq!(test.system().wait_outcome(&sent, HOUR).await.unwrap(), None);
    assert_eq!(test.system().wait_outcome(&id("unknown"), HOUR).await.unwrap(), None);
    assert_eq!(test.now(), started, "at once");
}

#[tokio::test(start_paused = true)]
async fn a_delete_during_the_wait_purges_the_message() {
    let test = node().await;
    let (system, r) = (test.system(), counter());
    let delete = async {
        tokio::time::sleep(SECOND).await;
        test.system().delete_actor(&r.address().unwrap()).await.unwrap();
    };
    let sent = send(&test, CounterMsg::Explode, SendOptions::new().delay(HOUR)).await;
    let add = CounterMsg::Add { amount: 1 };
    let (one, both, state, ()) = tokio::join!(
        system.wait_outcome(&sent, HOUR),
        system.send_and_wait(&r, add, HOUR),
        system.wait_state(&r, HOUR, fits(1)),
        delete
    );
    assert_eq!(one.unwrap().expect("a record").status, OutcomeStatus::Purged);
    assert_eq!(both.unwrap().status, OutcomeStatus::Purged);
    assert_eq!(state.unwrap_err(), ActorApiError::NoSuchInstance("counter/c1 does not exist".to_owned()));
}

#[tokio::test(start_paused = true)]
async fn wait_state_gives_what_its_closure_gives_once_the_state_fits() {
    let test = node().await;
    for delay in [1, 2, 3] {
        send(&test, CounterMsg::Add { amount: 2 }, SendOptions::new().delay(delay * SECOND)).await;
    }
    let r = counter();
    let (total, _) = tokio::join!(test.system().wait_state(&r, HOUR, fits(3)), test.advance_time_by(5 * SECOND));
    assert_eq!(total.unwrap(), 4);
}

#[tokio::test(start_paused = true)]
async fn wait_state_times_out_on_a_state_that_never_fits() {
    let test = node().await;
    let started = test.now();
    let error = test.system().wait_state(&counter(), 5 * SECOND, fits(5)).await.unwrap_err();
    let why = "counter/c1 had not reached the awaited state after 5s: the last state read did not fit";
    assert_eq!(error, ActorApiError::TimedOut(why.to_owned()));
    assert_eq!(test.now(), started + 5 * SECOND);
}

#[tokio::test(start_paused = true)]
async fn wait_state_ends_at_once_without_the_actor_or_a_readable_state() {
    let test = node().await;
    let started = test.now();
    let absent = Counter { id: "absent".to_owned() };
    let error = test.system().wait_state(&absent, HOUR, fits(1)).await.unwrap_err();
    assert_eq!(error, ActorApiError::NoSuchInstance("counter/absent does not exist".to_owned()));

    let error = test.system().wait_state(&counter(), HOUR, |s: String| Some(s)).await.unwrap_err();
    assert!(matches!(&error, ActorApiError::Fatal(why) if why.contains("counter/c1 cannot be read")), "{error}");
    assert_eq!(test.now(), started);
}

#[tokio::test(start_paused = true)]
async fn an_unavailable_store_is_asked_again_until_the_time_runs_out() {
    let store = Store::memory();
    let system = ActorSystem::builder(store.clone()).host(CounterActor).build();
    system.initialize().await.unwrap();
    store.close().await;
    let error = system.wait_outcome(&id("m1"), SECOND).await.unwrap_err();
    let ActorApiError::TimedOut(why) = &error else { panic!("{error:?}") };
    assert!(why.contains("the last read failed: unavailable"), "{why}");
}

/// Host code waits in tasks of its own.
#[tokio::test(start_paused = true)]
async fn the_waits_run_in_a_spawned_task() {
    let test = node().await;
    let system = test.system().clone();
    let task = tokio::spawn(async move {
        let sent = system.send_and_wait(&counter(), CounterMsg::Add { amount: 1 }, HOUR).await?;
        assert!(system.wait_outcome(&sent.message_id, HOUR).await?.is_some());
        system.wait_state(&counter(), HOUR, fits(1)).await
    });
    test.advance_time_by(5 * SECOND).await;
    assert_eq!(task.await.unwrap().unwrap(), 1);
}
