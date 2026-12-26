//! The permit pool, on virtual time with `TestActors` (ADR 0058): grants in FIFO order with fenced numbers, answers in
//! the commit of each `Acquire`, a full queue, releases and cancels, resizes, audits, the undelivered grant that comes
//! back, and the refusals for good. And a flow run as the caller (ADR 0091): one answer per route, no `queued` and no
//! `check`, `cancelled` in the commit of a `Cancel` or a `Withdraw`, a grant that crossed the cancel, and a deleted run
//! that frees what it holds. A `Withdraw` ends a request wherever it is (ADR 0111). And the pool steps of a flow:
//! `Step::take_permit`, `Step::release` and `Cleanup::give_back`.

mod common;

use std::time::Duration;

use cicada::observer::CopyHeaders;
use cicada::prelude::*;
use cicada::runtime::{ActorApi, RetryResult};
use cicada::store::{Message, OutcomeStatus};
use cicada::{FailureCause, OutcomesQuery, WatchTarget};
use cicada::{StopCause, Stopped};
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus, JournalEntry, MainReply, PermitNotice,
    PermitNoticeKind, Permits, PermitsActor, PermitsMsg, PermitsState, ReplyTo, Step,
};
use cicada_test::TestActors;
use common::*;
use serde::{Deserialize, Serialize};

/// `holder/{id}`: keeps every notice of a pool it is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Holder {
    id: String,
}

impl ActorRef for Holder {
    const TYPE: &'static str = "holder";
    type Message = HolderMsg;
}

fn holder(id: &str) -> Holder {
    Holder { id: id.into() }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum HolderMsg {
    Permit(PermitNotice),
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct Notices {
    #[serde(default)]
    log: Vec<PermitNotice>,
}

struct HolderActor;

impl Actor for HolderActor {
    type Ref = Holder;
    type State = Notices;

    async fn handle(&self, turn: &mut Turn<Self>, message: HolderMsg) -> HandlerResult {
        let HolderMsg::Permit(notice) = message;
        turn.state_mut().log.push(notice);
        Ok(())
    }
}

fn pool() -> Permits {
    Permits::named("builds")
}

/// A node with the pool `cicada.permits/builds` of `capacity` and `max_waiting`, the holders `holder/a` through
/// `holder/e`, the worker `worker/a`, and the witness, which watches the pool.
async fn node(capacity: u32, max_waiting: u32) -> TestActors {
    node_observed(capacity, max_waiting, None).await
}

/// [`node`] with `copy` observing its turns.
async fn node_observed(capacity: u32, max_waiting: u32, copy: Option<CopyHeaders>) -> TestActors {
    let test = hosts(copy).await;
    test.create(&pool(), &PermitsState::new(capacity, max_waiting).unwrap()).await;
    for id in ["a", "b", "c", "d", "e"] {
        test.create(&holder(id), &Notices::default()).await;
    }
    test.create(&worker("a"), &WorkerState::default()).await;
    witness(&test, "cicada.permits").await;
    test
}

/// A node that hosts the pool and its peers, with no actor created yet.
async fn hosts(copy: Option<CopyHeaders>) -> TestActors {
    TestActors::builder()
        .with(|node| {
            let node = node
                .host(PermitsActor)
                .host(HolderActor)
                .host(WorkerActor)
                .host(WitnessActor)
                .host(FlowActor::new(Agent))
                .host(FlowActor::new(Taker));
            match copy {
                Some(copy) => node.observe(copy),
                None => node,
            }
        })
        .build()
        .await
        .unwrap()
}

/// The `Acquire` of request `id` by `holder/{id}`.
fn acquire(id: &str) -> PermitsMsg {
    PermitsMsg::acquire(id, &holder(id), "Permit").unwrap()
}

async fn ask(test: &TestActors, id: &str) {
    test.send(&pool(), acquire(id)).await;
    test.run_until_idle().await;
}

async fn release(test: &TestActors, request: &str, grant: u64) {
    test.send(&pool(), PermitsMsg::Release { request: request.into(), grant }).await;
    test.run_until_idle().await;
}

async fn state(test: &TestActors) -> PermitsState {
    test.state::<_, PermitsState>(&pool()).await
}

/// The requests that hold a permit, with their grant numbers.
async fn holders(test: &TestActors) -> Vec<(String, u64)> {
    state(test).await.holders.into_iter().map(|h| (h.request, h.grant)).collect()
}

/// The waiting requests, in order.
async fn waiting(test: &TestActors) -> Vec<String> {
    state(test).await.waiting.into_iter().map(|w| w.request).collect()
}

/// The notices `holder/{id}` got: their kind and grant.
async fn notices(test: &TestActors, id: &str) -> Vec<(PermitNoticeKind, Option<u64>)> {
    let log = test.state::<_, Notices>(&holder(id)).await.log;
    log.into_iter().map(|n| (n.kind, n.grant)).collect()
}

/// The `Failed` the witness was told of the `Notify` messages of the pool.
async fn failed_notifies(test: &TestActors) -> Vec<cicada::Failed> {
    told(test).await.into_iter().filter(|f| f.message_type == "Notify").collect()
}

use PermitNoticeKind::{Check, Granted, Queued, Refused};

/// Scenario: A pool from its create.
#[tokio::test(start_paused = true)]
async fn a_pool_from_its_create_has_its_bounds_and_nothing_in_its_books() {
    let test = node(2, 10).await;
    assert_eq!(state(&test).await, PermitsState::new(2, 10).unwrap());
    let json = test.state_json(&pool()).await.unwrap();
    assert_eq!(
        json,
        serde_json::json!({"capacity": 2, "maxWaiting": 10, "nextGrant": 1, "holders": [],
        "waiting": []})
    );
}

/// An `Acquire` with room is granted in its own commit, and the notice names the pool and the request.
#[tokio::test(start_paused = true)]
async fn an_acquire_with_room_is_granted_at_once() {
    let test = node(2, 10).await;
    ask(&test, "a").await;
    assert_eq!(holders(&test).await, [("a".to_owned(), 1)]);
    assert!(state(&test).await.holders[0].notified);
    let log = test.state::<_, Notices>(&holder("a")).await.log;
    let granted = PermitNotice { pool: "builds".into(), request: "a".into(), kind: Granted, grant: Some(1) };
    assert_eq!(log, [granted]);
    assert_eq!(state(&test).await.next_grant, 2);
}

/// Scenario: FIFO order.
#[tokio::test(start_paused = true)]
async fn the_head_of_the_queue_is_granted_in_the_commit_that_made_room_and_told_in_a_later_turn() {
    let test = node(1, 10).await;
    for id in ["e", "a", "b", "c"] {
        ask(&test, id).await;
    }
    assert_eq!(waiting(&test).await, ["a", "b", "c"]);
    test.send(&pool(), PermitsMsg::Release { request: "e".into(), grant: 1 }).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    assert_eq!(holders(&test).await, [("a".to_owned(), 2)], "the commit of the release grants a");
    assert!(!state(&test).await.holders[0].notified);
    assert_eq!(waiting(&test).await, ["b", "c"]);
    assert_eq!(notices(&test, "a").await, [(Queued, None)], "not told yet");
    let pending = test.pending(&pool()).await;
    assert_eq!(pending.iter().map(|m| m.message_type.as_str()).collect::<Vec<_>>(), ["Notify"]);
    test.run_until_idle().await;
    assert_eq!(notices(&test, "a").await, [(Queued, None), (Granted, Some(2))]);
    assert!(state(&test).await.holders[0].notified);
    assert_eq!(notices(&test, "b").await, [(Queued, None)]);
    assert_eq!(waiting(&test).await, ["b", "c"]);
}

/// `since` of an entry is the store time of the turn that granted or queued it: a holder that waited first has the time
/// of its grant, also after it was told of it, and a repeated `Acquire` changes neither.
#[tokio::test(start_paused = true)]
async fn since_is_the_time_of_the_grant_for_a_holder_and_of_the_queueing_for_a_waiting_request() {
    let test = node(1, 10).await;
    let granted = test.now();
    ask(&test, "a").await;
    test.advance_time_by(Duration::from_secs(5)).await;
    let queued = test.now();
    ask(&test, "b").await;
    test.advance_time_by(Duration::from_secs(5)).await;
    ask(&test, "a").await;
    ask(&test, "b").await;
    let books = state(&test).await;
    assert_eq!((books.holders[0].since, books.waiting[0].since), (Some(granted), Some(queued)));
    let json = test.state_json(&pool()).await.unwrap();
    assert_eq!(json["waiting"][0]["since"], serde_json::json!(queued));

    let freed = test.now();
    test.send(&pool(), PermitsMsg::Release { request: "a".into(), grant: 1 }).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    test.advance_time_by(Duration::from_secs(5)).await;
    let holder = state(&test).await.holders.remove(0);
    assert_eq!((holder.request.as_str(), holder.notified, holder.since), ("b", true, Some(freed)));
}

/// Scenario: Grant numbers only go up.
#[tokio::test(start_paused = true)]
async fn a_later_grant_has_a_higher_number() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    release(&test, "a", 1).await;
    ask(&test, "b").await;
    assert_eq!(holders(&test).await, [("b".to_owned(), 2)]);
    assert_eq!(notices(&test, "b").await, [(Granted, Some(2))]);
}

/// Scenario: A repeated acquire of a holder. The repeat names another target: the first one is kept.
#[tokio::test(start_paused = true)]
async fn a_repeated_acquire_of_a_holder_answers_the_same_grant_to_the_first_target() {
    let test = node(2, 10).await;
    ask(&test, "a").await;
    test.send(&pool(), PermitsMsg::acquire("a", &holder("b"), "Permit").unwrap()).await;
    test.run_until_idle().await;
    assert_eq!(notices(&test, "a").await, [(Granted, Some(1)), (Granted, Some(1))]);
    assert!(notices(&test, "b").await.is_empty());
    assert_eq!(holders(&test).await, [("a".to_owned(), 1)], "one permit for it");
}

/// Scenario: A repeated acquire of a waiter.
#[tokio::test(start_paused = true)]
async fn a_repeated_acquire_of_a_waiter_answers_queued_and_keeps_its_place() {
    let test = node(1, 10).await;
    for id in ["e", "a", "b", "c"] {
        ask(&test, id).await;
    }
    test.send(&pool(), PermitsMsg::acquire("b", &holder("d"), "Permit").unwrap()).await;
    test.run_until_idle().await;
    assert_eq!(notices(&test, "b").await, [(Queued, None), (Queued, None)]);
    assert!(notices(&test, "d").await.is_empty(), "the first target is kept");
    assert_eq!(waiting(&test).await, ["a", "b", "c"]);
}

/// Scenario: An acquire with a gone target, with room and with a full pool.
#[tokio::test(start_paused = true)]
async fn an_acquire_with_a_gone_target_is_rejected_and_records_nothing() {
    let test = node(1, 10).await;
    for ghost in ["ghost-1", "ghost-2"] {
        let version = test.version(&pool()).await;
        let m = test.send(&pool(), PermitsMsg::acquire(ghost, &holder(ghost), "Permit").unwrap()).await;
        test.run_until_idle().await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed));
        let failed = told(&test).await;
        assert_eq!(failed.last().map(|f| f.cause), Some(FailureCause::Commit));
        assert_eq!(test.version(&pool()).await, version, "nothing recorded");
        ask(&test, "a").await;
    }
    assert_eq!(holders(&test).await, [("a".to_owned(), 1)]);
    assert!(waiting(&test).await.is_empty());
}

/// Scenario: A full queue.
#[tokio::test(start_paused = true)]
async fn a_full_queue_refuses_and_records_nothing() {
    let test = node(1, 1).await;
    ask(&test, "a").await;
    ask(&test, "b").await;
    let version = test.version(&pool()).await;
    ask(&test, "c").await;
    assert_eq!(notices(&test, "c").await, [(Refused, None)]);
    assert_eq!(test.version(&pool()).await, version);
    assert_eq!(waiting(&test).await, ["b"]);
}

/// A capacity of 0 pauses the pool: every request waits.
#[tokio::test(start_paused = true)]
async fn a_pool_of_capacity_0_grants_nothing() {
    let test = node(0, 10).await;
    ask(&test, "a").await;
    assert_eq!(notices(&test, "a").await, [(Queued, None)]);
    assert!(holders(&test).await.is_empty());
}

/// Sends `message` to the pool and checks that it is refused for good, with the state and the holders unchanged.
async fn assert_refused(test: &TestActors, message: PermitsMsg) -> cicada::Failed {
    assert_refused_with(test, message, SendOptions::new()).await
}

/// [`assert_refused`] for a message sent with `options`.
async fn assert_refused_with(test: &TestActors, message: PermitsMsg, options: SendOptions) -> cicada::Failed {
    let before = state(test).await;
    let version = test.version(&pool()).await;
    let m = test.send_with(&pool(), message, options).await;
    test.run_until_idle().await;
    assert_eq!(status(test, &m).await, Some(OutcomeStatus::Failed));
    let failed = told(test).await.into_iter().find(|f| f.message_id == m.id).expect("a Failed");
    assert_eq!(failed.cause, FailureCause::Refused, "{}", failed.error);
    assert_eq!(failed.attempts, 1, "a refusal is not tried again");
    assert_eq!(test.version(&pool()).await, version);
    assert_eq!(state(test).await, before);
    failed
}

/// Scenario: A resize above the bound.
#[tokio::test(start_paused = true)]
async fn a_resize_above_1000_is_refused_for_good() {
    let test = node(2, 10).await;
    let failed = assert_refused(&test, PermitsMsg::Resize { capacity: 1001 }).await;
    assert!(failed.error.contains("capacity must be 0 through 1000"), "{}", failed.error);
    assert_eq!(state(&test).await.capacity, 2);
}

/// Scenario: A bad request ID. Also an empty one, and in a cancel; a NUL is refused at the send.
#[tokio::test(start_paused = true)]
async fn an_acquire_with_a_bad_request_id_is_refused_for_good_and_sends_nothing() {
    let test = node(2, 10).await;
    for request in ["r".repeat(201), String::new()] {
        let message = PermitsMsg::Acquire { request, to: addr(&holder("a")), message_type: "Permit".into() };
        let failed = assert_refused(&test, message).await;
        assert!(failed.error.contains("request ID"), "{}", failed.error);
    }
    assert!(notices(&test, "a").await.is_empty());
    assert_refused(&test, PermitsMsg::Cancel { request: String::new() }).await;
}

/// Scenario: A message type the target does not take. Also a target without a registered type, and a message type
/// out of bounds.
#[tokio::test(start_paused = true)]
async fn an_acquire_whose_notice_the_send_refuses_is_refused_for_good_and_does_not_queue() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    let wrong = PermitsMsg::Acquire { request: "w".into(), to: addr(&worker("a")), message_type: "Permit".into() };
    let failed = assert_refused(&test, wrong).await;
    assert!(failed.error.contains("Permit"), "{}", failed.error);
    let nobody = PermitsMsg::Acquire {
        request: "n".into(),
        to: ActorAddress::parse("nobody/x").unwrap(),
        message_type: "Permit".into(),
    };
    assert_refused(&test, nobody).await;
    let long = PermitsMsg::Acquire { request: "l".into(), to: addr(&holder("b")), message_type: "P".repeat(201) };
    let failed = assert_refused(&test, long).await;
    assert!(failed.error.contains("messageType"), "{}", failed.error);
    assert!(waiting(&test).await.is_empty());
}

/// Scenario: A bad request ID in a release.
#[tokio::test(start_paused = true)]
async fn a_release_with_an_empty_request_id_is_refused_for_good() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    assert_refused(&test, PermitsMsg::Release { request: String::new(), grant: 1 }).await;
    assert_eq!(holders(&test).await, [("a".to_owned(), 1)]);
}

/// Scenario: A stale release. The request is granted, released, and granted again under the same ID.
#[tokio::test(start_paused = true)]
async fn a_release_of_an_earlier_grant_is_ignored() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    release(&test, "a", 1).await;
    ask(&test, "a").await;
    assert_eq!(holders(&test).await, [("a".to_owned(), 2)], "a reused ID is a new request");
    let version = test.version(&pool()).await;
    release(&test, "a", 1).await;
    assert_eq!(holders(&test).await, [("a".to_owned(), 2)]);
    assert_eq!(test.version(&pool()).await, version, "nothing changes");
    release(&test, "b", 2).await;
    assert_eq!(holders(&test).await, [("a".to_owned(), 2)], "another request's release frees nothing");
}

/// Scenario: Cancel while waiting.
#[tokio::test(start_paused = true)]
async fn a_cancelled_waiter_leaves_the_queue_and_is_never_granted() {
    let test = node(1, 10).await;
    for id in ["e", "a", "b", "c"] {
        ask(&test, id).await;
    }
    test.send(&pool(), PermitsMsg::Cancel { request: "b".into() }).await;
    test.run_until_idle().await;
    assert_eq!(waiting(&test).await, ["a", "c"]);
    release(&test, "e", 1).await;
    release(&test, "a", 2).await;
    assert_eq!(holders(&test).await, [("c".to_owned(), 3)]);
    assert_eq!(notices(&test, "b").await, [(Queued, None)]);
}

/// Scenario: Cancel of a holder.
#[tokio::test(start_paused = true)]
async fn a_cancel_of_a_holder_keeps_its_permit() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    ask(&test, "b").await;
    test.send(&pool(), PermitsMsg::Cancel { request: "a".into() }).await;
    test.run_until_idle().await;
    assert_eq!(holders(&test).await, [("a".to_owned(), 1)]);
    assert_eq!(waiting(&test).await, ["b"]);
}

/// Scenario: A deleted waiter.
#[tokio::test(start_paused = true)]
async fn a_grant_to_a_deleted_waiter_comes_back_and_goes_to_the_next() {
    let test = node(1, 10).await;
    for id in ["e", "a", "b"] {
        ask(&test, id).await;
    }
    test.system().delete_actor(&addr(&holder("a"))).await.unwrap();
    let m = test.send(&pool(), PermitsMsg::Release { request: "e".into(), grant: 1 }).await;
    test.run_until_idle().await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "the release commits");
    let failed = failed_notifies(&test).await;
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!((failed[0].cause, &failed[0].payload["request"]), (FailureCause::Commit, &serde_json::json!("a")));
    assert_eq!(holders(&test).await, [("b".to_owned(), 3)]);
    assert!(waiting(&test).await.is_empty());
    assert_eq!(notices(&test, "b").await, [(Queued, None), (Granted, Some(3))]);
}

/// Scenario: A failed check.
#[tokio::test(start_paused = true)]
async fn a_failed_check_keeps_the_permit() {
    let test = node(2, 10).await;
    ask(&test, "a").await;
    test.system().delete_actor(&addr(&holder("a"))).await.unwrap();
    test.send(&pool(), PermitsMsg::Audit).await;
    test.run_until_idle().await;
    let failed = failed_notifies(&test).await;
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0].payload["check"], true);
    assert_eq!(holders(&test).await, [("a".to_owned(), 1)]);
}

/// Scenario: A message the pool did not send itself: a `Notify` for a waiter and for a holder.
#[tokio::test(start_paused = true)]
async fn a_notify_sent_by_a_client_sends_nothing() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    ask(&test, "b").await;
    let version = test.version(&pool()).await;
    for (request, check) in [("b", false), ("b", true), ("a", false), ("a", true)] {
        let m = test.send(&pool(), PermitsMsg::Notify { request: request.into(), check }).await;
        test.run_until_idle().await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    }
    assert_eq!(notices(&test, "a").await, [(Granted, Some(1))]);
    assert_eq!(notices(&test, "b").await, [(Queued, None)]);
    assert_eq!(test.version(&pool()).await, version);
}

/// Scenario: A message the pool did not send itself: a `Failed` that names a grant notice of a holder never told.
#[tokio::test(start_paused = true)]
async fn a_failed_sent_by_a_client_frees_nothing() {
    let test = node(1, 10).await;
    test.system().delete_actor(&addr(&pool())).await.unwrap();
    let untold = serde_json::json!({"capacity": 1, "maxWaiting": 10, "nextGrant": 2, "holders": [
        {"request": "a", "to": "holder/a", "messageType": "Permit", "grant": 1, "notified": false}]});
    test.create(&pool(), &untold).await;
    let notify = cicada::message::encode(&PermitsMsg::Notify { request: "a".into(), check: false }).unwrap();
    let planted = cicada::Failed {
        actor: addr(&pool()),
        message_id: MessageId::new("m-planted").unwrap(),
        message_type: notify.message_type,
        payload: notify.payload,
        correlation_id: None,
        from: Some(addr(&pool())),
        error: "made up".into(),
        attempts: 1,
        cause: FailureCause::Commit,
    };
    let version = test.version(&pool()).await;
    let m = test.send(&pool(), PermitsMsg::Failed(planted)).await;
    test.run_until_idle().await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(holders(&test).await, [("a".to_owned(), 1)]);
    assert_eq!(test.version(&pool()).await, version);
}

/// Scenario: A resize up.
#[tokio::test(start_paused = true)]
async fn a_resize_up_grants_the_waiters_in_its_commit() {
    let test = node(1, 10).await;
    for id in ["e", "a", "b"] {
        ask(&test, id).await;
    }
    test.send(&pool(), PermitsMsg::Resize { capacity: 3 }).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    assert_eq!(holders(&test).await, [("e".to_owned(), 1), ("a".to_owned(), 2), ("b".to_owned(), 3)]);
    assert!(waiting(&test).await.is_empty());
    assert_eq!(notices(&test, "a").await, [(Queued, None)], "told in later turns");
    test.run_until_idle().await;
    assert_eq!(notices(&test, "a").await, [(Queued, None), (Granted, Some(2))]);
    assert_eq!(notices(&test, "b").await, [(Queued, None), (Granted, Some(3))]);
}

/// Scenario: A resize down.
#[tokio::test(start_paused = true)]
async fn a_resize_down_revokes_nothing_and_holds_new_grants_back() {
    let test = node(3, 10).await;
    for id in ["a", "b", "c", "d"] {
        ask(&test, id).await;
    }
    test.send(&pool(), PermitsMsg::Resize { capacity: 1 }).await;
    test.run_until_idle().await;
    assert_eq!(holders(&test).await.len(), 3, "nothing is revoked");
    release(&test, "a", 1).await;
    assert_eq!(holders(&test).await, [("b".to_owned(), 2), ("c".to_owned(), 3)]);
    assert_eq!(waiting(&test).await, ["d"], "not granted while two hold");
    release(&test, "b", 2).await;
    assert_eq!(waiting(&test).await, ["d"], "not granted while one holds");
    release(&test, "c", 3).await;
    assert_eq!(holders(&test).await, [("d".to_owned(), 4)]);
}

/// Scenario: An audit frees only on a release. A waiting request gets a `check` without a number.
#[tokio::test(start_paused = true)]
async fn an_audit_asks_every_request_and_frees_nothing_itself() {
    let test = node(2, 10).await;
    for id in ["a", "b", "c"] {
        ask(&test, id).await;
    }
    test.send(&pool(), PermitsMsg::Audit).await;
    test.run_until_idle().await;
    assert_eq!(notices(&test, "a").await, [(Granted, Some(1)), (Check, Some(1))]);
    assert_eq!(notices(&test, "b").await, [(Granted, Some(2)), (Check, Some(2))]);
    assert_eq!(notices(&test, "c").await, [(Queued, None), (Check, None)]);
    assert_eq!(holders(&test).await.len(), 2, "the audit frees nothing");
    release(&test, "a", 1).await;
    assert_eq!(holders(&test).await, [("b".to_owned(), 2), ("c".to_owned(), 3)]);
}

/// An audit sends no `check` to a holder whose `granted` notice has not committed; once it has, the next audit does.
#[tokio::test(start_paused = true)]
async fn an_audit_checks_a_holder_only_after_its_grant_notice_committed() {
    let test = node(1, 10).await;
    test.system().delete_actor(&addr(&pool())).await.unwrap();
    let untold = serde_json::json!({"capacity": 1, "maxWaiting": 10, "nextGrant": 2, "holders": [
        {"request": "a", "to": "holder/a", "messageType": "Permit", "grant": 1, "notified": false}]});
    test.create(&pool(), &untold).await;
    test.send(&pool(), PermitsMsg::Audit).await;
    test.run_until_idle().await;
    assert!(notices(&test, "a").await.is_empty(), "no check before its grant notice");
    ask(&test, "a").await;
    assert_eq!(notices(&test, "a").await, [(Granted, Some(1))]);
    assert!(state(&test).await.holders[0].notified);
    test.send(&pool(), PermitsMsg::Audit).await;
    test.run_until_idle().await;
    assert_eq!(notices(&test, "a").await, [(Granted, Some(1)), (Check, Some(1))]);
}

/// A waiter checked by an audit and granted before its `check` runs gets no `check`: its number comes by `granted`.
#[tokio::test(start_paused = true)]
async fn a_waiter_granted_before_its_check_runs_gets_only_its_grant() {
    let test = node(1, 10).await;
    ask(&test, "e").await;
    ask(&test, "a").await;
    test.send(&pool(), PermitsMsg::Audit).await;
    test.send(&pool(), PermitsMsg::Release { request: "e".into(), grant: 1 }).await;
    test.run_until_idle().await;
    assert_eq!(notices(&test, "a").await, [(Queued, None), (Granted, Some(2))]);
    assert_eq!(notices(&test, "e").await, [(Granted, Some(1))], "a released holder is no longer checked");
    assert_eq!(holders(&test).await, [("a".to_owned(), 2)]);
}

/// A notice of a `Notify` carries the correlation id of the request's `Acquire`, not that of the release that made it.
#[tokio::test(start_paused = true)]
async fn a_grant_notice_carries_the_correlation_id_of_its_acquire_not_of_the_release() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    test.send_with(&pool(), acquire("b"), SendOptions::new().correlation_id("b-1")).await;
    test.run_until_idle().await;
    test.system().pause_mailbox(&addr(&holder("b"))).await.unwrap();
    let release = PermitsMsg::Release { request: "a".into(), grant: 1 };
    test.send_with(&pool(), release, SendOptions::new().correlation_id("c1")).await;
    test.run_until_idle().await;
    let pending = test.pending(&holder("b")).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].correlation_id.as_deref(), Some("b-1"));
    assert!(pending[0].retry.is_some(), "with the shared retry policy");
}

// A grant carries the headers of its request.

/// A node of capacity 1 that copies `work-id` and `traceparent`, where `holder/a` holds the only permit and `holder/b`
/// waits, its `Acquire` sent with `options`; `holder/b`'s mailbox is paused, so its notices stay pending.
async fn b_waits(options: SendOptions) -> TestActors {
    let test = node_observed(1, 10, Some(CopyHeaders::new(["work-id", "traceparent"]).unwrap())).await;
    test.send_with(&pool(), acquire("a"), SendOptions::new().header("work-id", "a")).await;
    test.run_until_idle().await;
    test.system().pause_mailbox(&addr(&holder("b"))).await.unwrap();
    test.send_with(&pool(), acquire("b"), options).await;
    test.run_until_idle().await;
    test
}

/// `holder/a` releases with `work-id=a`, a correlation id of its own and the trace context `00-a…`.
async fn a_releases(test: &TestActors) {
    let options = SendOptions::new().correlation_id("a-release").header("work-id", "a").header("traceparent", A_TRACE);
    test.send_with(&pool(), PermitsMsg::Release { request: "a".into(), grant: 1 }, options).await;
    test.run_until_idle().await;
}

const A_TRACE: &str = "00-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-aaaaaaaaaaaaaaaa-01";
const B_TRACE: &str = "00-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-bbbbbbbbbbbbbbbb-01";

/// The correlation id and the `work-id` and `traceparent` headers of each notice pending for `holder/b`.
async fn b_notices(test: &TestActors) -> Vec<(Option<String>, Option<String>, Option<String>)> {
    let pending = test.pending(&holder("b")).await;
    pending
        .into_iter()
        .map(|m| (m.correlation_id, m.headers.get("work-id").cloned(), m.headers.get("traceparent").cloned()))
        .collect()
}

/// Scenario: A grant sent in another session's release.
#[tokio::test(start_paused = true)]
async fn a_grant_sent_in_another_sessions_release_carries_the_headers_of_its_acquire() {
    let test = b_waits(SendOptions::new().correlation_id("b-1").header("work-id", "b")).await;
    a_releases(&test).await;
    let notices = b_notices(&test).await;
    assert_eq!(notices[1..], [(Some("b-1".into()), Some("b".into()), Some(A_TRACE.into()))]);
    assert_eq!(notices[0], (Some("b-1".into()), Some("b".into()), None), "queued in its own turn");
    let held = &state(&test).await.holders[0];
    assert_eq!(
        (held.headers.get("work-id").map(String::as_str), held.correlation_id.as_deref()),
        (Some("b"), Some("b-1"))
    );
}

/// Scenario: Trace context is not kept.
#[tokio::test(start_paused = true)]
async fn the_trace_context_of_an_acquire_is_not_kept_and_its_grant_continues_the_releasing_turn() {
    let options = SendOptions::new().correlation_id("b-1").header("work-id", "b").header("traceparent", B_TRACE);
    let test = b_waits(options).await;
    assert_eq!(state(&test).await.waiting[0].headers.keys().collect::<Vec<_>>(), ["work-id"]);
    a_releases(&test).await;
    assert_eq!(b_notices(&test).await[1], (Some("b-1".into()), Some("b".into()), Some(A_TRACE.into())));
}

/// Scenario: A request without the header.
#[tokio::test(start_paused = true)]
async fn a_request_without_the_header_gets_the_releasers_value_the_known_limit() {
    let test = b_waits(SendOptions::new()).await;
    a_releases(&test).await;
    assert_eq!(b_notices(&test).await[1], (None, Some("a".into()), Some(A_TRACE.into())));
}

/// A repeated `Acquire` keeps the headers of the first, and an audit's `check` carries them too.
#[tokio::test(start_paused = true)]
async fn a_repeated_acquire_keeps_the_first_headers_and_a_check_carries_them() {
    let test = b_waits(SendOptions::new().correlation_id("b-1").header("work-id", "b")).await;
    test.send_with(&pool(), acquire("b"), SendOptions::new().correlation_id("b-2").header("work-id", "b2")).await;
    test.run_until_idle().await;
    let audit = SendOptions::new().correlation_id("op").header("work-id", "operator");
    test.send_with(&pool(), PermitsMsg::Audit, audit).await;
    test.run_until_idle().await;
    let notices = b_notices(&test).await;
    assert_eq!(notices[1], (Some("b-2".into()), Some("b2".into()), None), "answered in its own turn");
    assert_eq!(notices[2], (Some("b-1".into()), Some("b".into()), None), "the check of the audit");
}

/// Scenario: State from before the change.
#[tokio::test(start_paused = true)]
async fn waiters_stored_without_headers_get_the_headers_of_the_turn_that_grants_them() {
    let test = node_observed(1, 10, Some(CopyHeaders::new(["work-id"]).unwrap())).await;
    test.system().delete_actor(&addr(&pool())).await.unwrap();
    let old = serde_json::json!({"capacity": 1, "maxWaiting": 10, "nextGrant": 2,
        "holders": [{"request": "a", "to": "holder/a", "messageType": "Permit", "grant": 1, "notified": true}],
        "waiting": [{"request": "b", "to": "holder/b", "messageType": "Permit"}]});
    test.create(&pool(), &old).await;
    assert!(state(&test).await.waiting[0].headers.is_empty());
    test.system().pause_mailbox(&addr(&holder("b"))).await.unwrap();
    a_releases(&test).await;
    assert_eq!(b_notices(&test).await, [(None, Some("a".into()), None)]);
}

/// A created pool with a stored header that breaks the rules is refused.
#[tokio::test(start_paused = true)]
async fn a_create_with_stored_trace_context_is_refused() {
    let json = serde_json::json!({"capacity": 1, "maxWaiting": 10,
        "waiting": [{"request": "b", "to": "holder/b", "messageType": "Permit", "headers": {"traceparent": "x"}}]});
    let decoded = serde_json::from_value::<PermitsState>(json);
    assert!(decoded.is_err_and(|e| e.to_string().contains("trace header")));
}

async fn pool_watches(test: &TestActors) -> Vec<cicada::watch::Watch> {
    test.system().watches(Some(&addr(&pool())), None, None, 10).await.unwrap().items
}

/// The pool watches only itself, and only once it sent a `Notify`.
#[tokio::test(start_paused = true)]
async fn a_pool_watches_itself_once_it_sends_a_notify() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    assert!(pool_watches(&test).await.is_empty(), "an answer in the commit needs no watch");
    test.send(&pool(), PermitsMsg::Audit).await;
    test.run_until_idle().await;
    let targets: Vec<String> = pool_watches(&test).await.iter().map(|w| w.target.to_string()).collect();
    assert_eq!(targets, ["cicada.permits/builds"]);
    let of_holder = test.system().watches(None, Some(&WatchTarget::from(addr(&holder("a")))), None, 10).await;
    assert!(of_holder.unwrap().items.is_empty());
}

// A flow run as the caller (ADR 0091).

/// What the test flow asks: its request ID, and whether it keeps its permit after the answer, sleeping a day.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct Need {
    request: String,
    #[serde(default)]
    hold: bool,
}

/// `agent/{run}`: a flow that acquires a permit with a reply route and returns the answer. Its cleanup withdraws an
/// open request with `Withdraw` and waits on it, and releases a grant.
struct Agent;

impl Flow for Agent {
    const TYPE: &'static str = "agent";
    type Input = Need;
    type Output = PermitNotice;

    async fn run(&self, step: &mut Step, need: Need) -> Result<PermitNotice, HandlerError> {
        let acquire = PermitsMsg::acquire_with(&need.request).map_err(HandlerError::permanent)?;
        let permit = step.request("permit", &pool(), acquire).await?;
        let notice: PermitNotice = step.wait("permitted", &permit).await?;
        if need.hold {
            step.sleep("hold", std::time::Duration::from_secs(86_400)).await?;
        }
        Ok(notice)
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, need: Need) -> HandlerResult {
        let Some(permit) = cleanup.main_request::<PermitNotice>("permit")? else { return Ok(()) };
        let notice = match cleanup.main_reply(&permit)? {
            MainReply::Open => {
                let reply = cleanup.reply_to(&permit);
                cleanup
                    .send("withdraw", &pool(), PermitsMsg::Withdraw { request: need.request.clone(), reply })
                    .await?;
                cleanup.wait("withdrawn", &permit).await?
            }
            MainReply::Replied(notice) => notice,
            MainReply::Closed => return Ok(()),
        };
        if let (Granted, Some(grant)) = (notice.kind, notice.grant) {
            cleanup.send("release", &pool(), PermitsMsg::Release { request: need.request, grant }).await?;
        }
        Ok(())
    }
}

fn agent(run: &str) -> FlowRun<Agent> {
    FlowRun::named(run)
}

/// Starts the run `agent/{run}` for the request `run`, holding its permit when `hold`, and runs what is due.
async fn start(test: &TestActors, run: &str, hold: bool) {
    let need = Need { request: run.into(), hold };
    test.create(&agent(run), &FlowRun::<Agent>::initial(need)).await;
    test.send(&agent(run), FlowMsg::Continue).await;
    test.run_until_idle().await;
}

async fn run_state(test: &TestActors, run: &str) -> FlowState<Need, PermitNotice> {
    test.state(&agent(run)).await
}

/// The kinds of every notice sent to `agent/{run}` as a `Reply`, handled or pending.
async fn replies(test: &TestActors, run: &str) -> Vec<PermitNoticeKind> {
    let handled =
        test.system().outcomes(&OutcomesQuery::new().prefix(format!("agent/{run}")).limit(500)).await.unwrap().items;
    let mut messages: Vec<Message> = handled.into_iter().map(|o| o.envelope).collect();
    messages.extend(test.pending(&agent(run)).await);
    messages
        .into_iter()
        .filter(|m| m.message_type == "Reply")
        .map(|m| serde_json::from_value::<PermitNotice>(m.payload["value"].clone()).unwrap().kind)
        .collect()
}

/// The runs the pool watches.
async fn watched_runs(test: &TestActors) -> Vec<String> {
    let watches = pool_watches(test).await.into_iter().map(|w| w.target.to_string());
    let mut runs: Vec<String> = watches.filter(|t| t.starts_with("agent/")).collect();
    runs.sort();
    runs
}

/// A run of the test flow that never runs: created, its mailbox paused, so every reply it is sent stays pending.
async fn parked(test: &TestActors, run: &str) {
    test.create(&agent(run), &FlowRun::<Agent>::initial(Need { request: run.into(), hold: false })).await;
    test.system().pause_mailbox(&addr(&agent(run))).await.unwrap();
}

/// The route of request `request` of the run `agent/{run}`.
fn route(run: &str, request: &str) -> ReplyTo<PermitNotice> {
    serde_json::from_value(serde_json::json!({"run": format!("agent/{run}"), "request": request})).unwrap()
}

/// Scenario: Granted at once.
#[tokio::test(start_paused = true)]
async fn a_flow_with_room_is_granted_in_one_wait() {
    let test = node(2, 10).await;
    start(&test, "r1", false).await;
    let done = run_state(&test, "r1").await;
    assert_eq!(done.status, FlowStatus::Done);
    let notice = PermitNotice { pool: "builds".into(), request: "r1".into(), kind: Granted, grant: Some(1) };
    assert_eq!(done.output, Some(notice));
    let held = &state(&test).await.holders[0];
    assert_eq!((held.to.as_str(), held.message_type.as_deref(), held.notified), ("agent/r1", None, true));
    assert!(held.reply_request.is_some());
    assert_eq!(replies(&test, "r1").await, [Granted]);
    assert_eq!(watched_runs(&test).await, ["agent/r1"]);
}

/// Scenario: Granted from the line.
#[tokio::test(start_paused = true)]
async fn a_flow_from_the_queue_gets_no_reply_while_it_waits_and_then_one_grant() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    start(&test, "r2", false).await;
    assert_eq!(run_state(&test, "r2").await.status, FlowStatus::Running);
    assert!(replies(&test, "r2").await.is_empty(), "no queued");
    assert_eq!(waiting(&test).await, ["r2"]);
    assert_eq!(watched_runs(&test).await, ["agent/r2"], "watched while it waits");
    release(&test, "a", 1).await;
    let done = run_state(&test, "r2").await;
    assert_eq!((done.status, done.output.and_then(|n| n.grant)), (FlowStatus::Done, Some(2)));
    assert_eq!(replies(&test, "r2").await, [Granted]);
    assert_eq!(holders(&test).await, [("r2".to_owned(), 2)]);
}

/// Scenario: The line is full.
#[tokio::test(start_paused = true)]
async fn a_full_queue_refuses_a_flow_and_records_nothing() {
    let test = node(1, 0).await;
    ask(&test, "a").await;
    start(&test, "r2", false).await;
    let done = run_state(&test, "r2").await;
    assert_eq!((done.status, done.output.map(|n| n.kind)), (FlowStatus::Done, Some(Refused)));
    assert_eq!((holders(&test).await, waiting(&test).await), (vec![("a".to_owned(), 1)], vec![]));
    assert!(watched_runs(&test).await.is_empty());
}

/// Scenario: An audit. A route that holds and one that waits get no `check`; an actor's waiting request does.
#[tokio::test(start_paused = true)]
async fn an_audit_sends_no_check_to_a_flow() {
    let test = node(1, 10).await;
    start(&test, "r1", true).await;
    start(&test, "r2", false).await;
    ask(&test, "b").await;
    test.send(&pool(), PermitsMsg::Audit).await;
    test.run_until_idle().await;
    assert_eq!(notices(&test, "b").await, [(Queued, None), (Check, None)]);
    assert_eq!(replies(&test, "r1").await, [Granted]);
    assert!(replies(&test, "r2").await.is_empty());
    assert_eq!(run_state(&test, "r2").await.status, FlowStatus::Running);
}

/// Scenario: A bad request ID in a flow. The builder fails in the flow, and the pool gets nothing.
#[tokio::test(start_paused = true)]
async fn a_flow_with_a_bad_request_id_sends_the_pool_nothing() {
    let test = node(1, 10).await;
    let version = test.version(&pool()).await;
    test.create(&agent("r1"), &FlowRun::<Agent>::initial(Need { request: String::new(), hold: false })).await;
    test.send(&agent("r1"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    let failed = run_state(&test, "r1").await;
    assert_eq!(failed.status, FlowStatus::Failed);
    assert!(failed.failure.unwrap().contains("a request ID must be"));
    assert_eq!(test.version(&pool()).await, version);
    let handled =
        test.system().outcomes(&OutcomesQuery::new().prefix("cicada.permits/").limit(10)).await.unwrap().items;
    assert!(handled.is_empty() && test.pending(&pool()).await.is_empty());
}

/// Scenario: A repeated acquire of a waiting route. Neither an `Acquire` nor an `AcquireWithReply` with its request ID
/// sends anything; the request keeps its place and its route, and is granted through it.
#[tokio::test(start_paused = true)]
async fn a_repeat_of_a_waiting_route_sends_nothing_and_keeps_its_place_and_route() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    start(&test, "r2", false).await;
    parked(&test, "r3").await;
    test.send(&pool(), PermitsMsg::acquire("r2", &holder("b"), "Permit").unwrap()).await;
    test.send(&pool(), PermitsMsg::acquire_with("r2").unwrap()(route("r3", "m1"))).await;
    test.run_until_idle().await;
    assert!(notices(&test, "b").await.is_empty());
    assert!(replies(&test, "r3").await.is_empty());
    let waiter = &state(&test).await.waiting[0];
    assert_eq!((waiter.request.as_str(), waiter.to.as_str()), ("r2", "agent/r2"));
    release(&test, "a", 1).await;
    assert_eq!(replies(&test, "r2").await, [Granted]);
}

/// A route whose run is the pool itself is refused for good and records nothing.
#[tokio::test(start_paused = true)]
async fn a_route_to_the_pool_itself_is_refused() {
    let test = node(1, 10).await;
    let (before, version) = (state(&test).await, test.version(&pool()).await);
    let itself = serde_json::from_value(serde_json::json!({"run": "cicada.permits/builds", "request": "m1"})).unwrap();
    let m = test.send(&pool(), PermitsMsg::AcquireWithReply { request: "p".into(), reply: itself }).await;
    test.run_until_idle().await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed));
    assert_eq!(told(&test).await.last().map(|f| f.cause), Some(FailureCause::Refused));
    assert_eq!((state(&test).await, test.version(&pool()).await), (before, version));
}

/// Scenario: A cleanup withdraws. The run's `Withdraw` takes its waiting request out; the cleanup's wait ends with
/// `cancelled`, and a later release grants it nothing.
#[tokio::test(start_paused = true)]
async fn a_cleanup_withdraws_a_waiting_request_and_its_wait_ends_cancelled() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    start(&test, "r2", false).await;
    test.send(&agent("r2"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(run_state(&test, "r2").await.status, FlowStatus::Cancelled);
    assert_eq!(replies(&test, "r2").await, [PermitNoticeKind::Cancelled]);
    assert!(waiting(&test).await.is_empty());
    assert!(watched_runs(&test).await.is_empty());
    release(&test, "a", 1).await;
    assert!(holders(&test).await.is_empty(), "never granted");
}

/// Scenario: The grant crossed the cancel. The run's `Cancel` is ahead of its grant in its mailbox: the cleanup finds
/// the request open, its `Withdraw` finds a holder, and its wait ends with `granted`, which it releases. The pool
/// answers the `Withdraw` with the same grant again, which the run ignores.
#[tokio::test(start_paused = true)]
async fn a_grant_that_crossed_the_cancel_reaches_the_cleanup_and_its_release_frees_it() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    start(&test, "r2", false).await;
    test.system().pause_mailbox(&addr(&agent("r2"))).await.unwrap();
    test.send(&agent("r2"), FlowMsg::Cancel).await;
    release(&test, "a", 1).await;
    assert_eq!(holders(&test).await, [("r2".to_owned(), 2)]);
    test.system().resume_mailbox(&addr(&agent("r2"))).await.unwrap();
    test.run_until_idle().await;
    let cancelled = run_state(&test, "r2").await;
    assert_eq!(cancelled.status, FlowStatus::Cancelled);
    let closed = |e: &JournalEntry| matches!(e, JournalEntry::Wait { outcome: Some(_), .. });
    assert!(!cancelled.journal.iter().any(closed), "the main wait never closed");
    assert!(cancelled.cleanup.iter().any(closed), "the cleanup's wait took the grant");
    assert_eq!(replies(&test, "r2").await, [Granted, Granted]);
    assert!(holders(&test).await.is_empty(), "the cleanup released grant 2");
    assert!(watched_runs(&test).await.is_empty());
}

/// Scenario: A cancelled route. The answer carries the request's headers and correlation id, not the `Cancel`'s.
#[tokio::test(start_paused = true)]
async fn a_cancelled_route_carries_the_headers_and_correlation_id_of_its_request() {
    let test = node_observed(1, 10, Some(CopyHeaders::new(["work-id"]).unwrap())).await;
    ask(&test, "a").await;
    parked(&test, "r3").await;
    let options = SendOptions::new().correlation_id("c-b").header("work-id", "b");
    test.send_with(&pool(), PermitsMsg::acquire_with("b").unwrap()(route("r3", "m1")), options).await;
    test.run_until_idle().await;
    let options = SendOptions::new().correlation_id("c-x").header("work-id", "x");
    test.send_with(&pool(), PermitsMsg::Cancel { request: "b".into() }, options).await;
    test.run_until_idle().await;
    let pending = test.pending(&agent("r3")).await;
    let [answer] = pending.as_slice() else { panic!("one answer: {pending:?}") };
    assert_eq!(answer.message_type, "Reply");
    assert_eq!(answer.payload["request"], "m1");
    assert_eq!(answer.payload["value"]["kind"], "cancelled");
    assert_eq!(answer.headers.get("work-id").map(String::as_str), Some("b"));
    assert_eq!(answer.correlation_id.as_deref(), Some("c-b"));
    assert!(answer.retry.is_some(), "with the shared retry policy");
}

/// A `Cancel` of an actor's waiting request, of a route that holds or of an unknown request sends nothing.
#[tokio::test(start_paused = true)]
async fn a_cancel_of_an_actor_request_or_a_holder_sends_nothing() {
    let test = node(1, 10).await;
    start(&test, "r1", true).await;
    ask(&test, "b").await;
    for request in ["r1", "b", "unknown"] {
        test.send(&pool(), PermitsMsg::Cancel { request: request.into() }).await;
    }
    test.run_until_idle().await;
    assert_eq!(replies(&test, "r1").await, [Granted]);
    assert_eq!(notices(&test, "b").await, [(Queued, None)]);
    assert_eq!((holders(&test).await, waiting(&test).await), (vec![("r1".to_owned(), 1)], vec![]));
}

/// A `Withdraw` finds the request by its route, not by its ID: a run that repeated the ID of another run's request is
/// answered `cancelled`, and the holder keeps its permit and hears nothing.
#[tokio::test(start_paused = true)]
async fn a_withdraw_leaves_the_same_request_id_of_another_run_alone() {
    let test = node(1, 10).await;
    start(&test, "r1", true).await;
    let need = Need { request: "r1".into(), hold: false };
    test.create(&agent("r2"), &FlowRun::<Agent>::initial(need)).await;
    test.send(&agent("r2"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    assert_eq!(run_state(&test, "r2").await.status, FlowStatus::Running, "never answered");
    test.send(&agent("r2"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(run_state(&test, "r2").await.status, FlowStatus::Cancelled);
    assert_eq!(replies(&test, "r2").await, [PermitNoticeKind::Cancelled]);
    assert_eq!(holders(&test).await, [("r1".to_owned(), 1)]);
    assert_eq!(replies(&test, "r1").await, [Granted, Granted], "the second for the repeat of the ID");
}

/// A `Withdraw` of a grant from the queue whose `Notify` was lost tells the run its grant and marks it as told. The
/// answer to a request the pool does not know carries the headers and the correlation id of the `Withdraw`.
#[tokio::test(start_paused = true)]
async fn a_withdraw_is_always_answered() {
    let test = node_observed(1, 10, Some(CopyHeaders::new(["work-id"]).unwrap())).await;
    ask(&test, "a").await;
    parked(&test, "r3").await;
    test.send(&pool(), PermitsMsg::acquire_with("b").unwrap()(route("r3", "m1"))).await;
    test.run_until_idle().await;
    test.send(&pool(), PermitsMsg::Release { request: "a".into(), grant: 1 }).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the release");
    let notify = test.pending(&pool()).await.remove(0);
    assert_eq!(notify.message_type, "Notify");
    test.system().cancel(&notify.id).await.unwrap();
    assert!(!state(&test).await.holders[0].notified);
    let withdraw =
        |request: &str, message: &str| PermitsMsg::Withdraw { request: request.into(), reply: route("r3", message) };
    test.send(&pool(), withdraw("b", "m1")).await;
    let options = SendOptions::new().correlation_id("c-x").header("work-id", "x");
    test.send_with(&pool(), withdraw("c", "m2"), options).await;
    test.run_until_idle().await;
    assert!(state(&test).await.holders[0].notified);
    let pending = test.pending(&agent("r3")).await;
    let answer = |m: &Message| {
        let value = &m.payload["value"];
        (m.payload["request"].clone(), value["request"].clone(), value["kind"].clone(), value["grant"].clone())
    };
    assert_eq!(answer(&pending[0]), ("m1".into(), "b".into(), "granted".into(), 2.into()));
    let unknown = pending.last().unwrap();
    assert_eq!(answer(unknown), ("m2".into(), "c".into(), "cancelled".into(), serde_json::Value::Null));
    assert_eq!(unknown.headers.get("work-id").map(String::as_str), Some("x"));
    assert_eq!(unknown.correlation_id.as_deref(), Some("c-x"));
    assert!(unknown.retry.is_some(), "with the shared retry policy");
}

/// A `Withdraw` with a bad request ID, a route to the pool itself or its own message as the request is refused.
#[tokio::test(start_paused = true)]
async fn a_withdraw_out_of_bounds_is_refused_for_good() {
    let test = node(1, 10).await;
    parked(&test, "r1").await;
    assert_refused(&test, PermitsMsg::Withdraw { request: "".into(), reply: route("r1", "m1") }).await;
    let itself = serde_json::json!({"run": addr(&pool()), "request": "m1"});
    let reply = serde_json::from_value(itself).unwrap();
    assert_refused(&test, PermitsMsg::Withdraw { request: "b".into(), reply }).await;
    let own = PermitsMsg::Withdraw { request: "b".into(), reply: route("r1", "w1") };
    let failed = assert_refused_with(&test, own, SendOptions::new().id(MessageId::new("w1").unwrap())).await;
    assert!(failed.error.contains("cannot cancel its own message w1"), "{}", failed.error);
    assert!(test.pending(&agent("r1")).await.is_empty());
}

/// Scenario: A run deleted while it holds a permit.
#[tokio::test(start_paused = true)]
async fn a_deleted_run_frees_its_permit_and_the_next_waiter_is_granted() {
    let test = node(1, 10).await;
    start(&test, "r1", true).await;
    start(&test, "r2", false).await;
    assert_eq!(watched_runs(&test).await, ["agent/r1", "agent/r2"]);
    test.system().delete_actor(&addr(&agent("r1"))).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(holders(&test).await, [("r2".to_owned(), 2)]);
    assert_eq!(run_state(&test, "r2").await.output.and_then(|n| n.grant), Some(2));
    assert_eq!(watched_runs(&test).await, ["agent/r2"]);
}

/// Scenario: A run deleted while it waits.
#[tokio::test(start_paused = true)]
async fn a_deleted_run_leaves_the_queue() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    start(&test, "r2", false).await;
    ask(&test, "c").await;
    test.system().delete_actor(&addr(&agent("r2"))).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(waiting(&test).await, ["c"]);
    assert!(watched_runs(&test).await.is_empty());
}

/// Scenario: A run that holds nothing.
#[tokio::test(start_paused = true)]
async fn a_run_that_releases_its_only_permit_is_unwatched() {
    let test = node(2, 10).await;
    start(&test, "r1", false).await;
    assert_eq!(watched_runs(&test).await, ["agent/r1"]);
    release(&test, "r1", 1).await;
    assert!(watched_runs(&test).await.is_empty());
}

/// Scenario: A forged Stopped. Only a notification the store wrote frees a run's permit.
#[tokio::test(start_paused = true)]
async fn a_stopped_sent_by_a_client_frees_nothing() {
    let test = node(1, 10).await;
    start(&test, "r1", true).await;
    let before = state(&test).await;
    let stopped = Stopped { actor: addr(&agent("r1")), cause: StopCause::Deleted, by: None };
    let m = test.send(&pool(), PermitsMsg::Stopped(stopped)).await;
    test.run_until_idle().await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(state(&test).await, before);
}

// The pool steps of a flow: `take_permit`, `release` and `give_back`.

/// What the test flow `taker` does: sleeps `before` seconds, takes a permit under `id` (`permit` when empty), sleeps
/// `hold` seconds, releases when `release`, then sleeps `after` seconds. With `no_take` it only releases.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
struct Plan {
    id: String,
    before: u64,
    hold: u64,
    release: bool,
    after: u64,
    no_take: bool,
}

impl Plan {
    fn id(&self) -> &str {
        if self.id.is_empty() { "permit" } else { &self.id }
    }
}

/// `taker/{run}`: takes a permit of the pool with `take_permit` and returns the answer; its cleanup is `give_back`.
struct Taker;

impl Flow for Taker {
    const TYPE: &'static str = "taker";
    type Input = Plan;
    type Output = Option<PermitNotice>;

    async fn run(&self, step: &mut Step, plan: Plan) -> Result<Option<PermitNotice>, HandlerError> {
        if plan.no_take {
            step.release(plan.id()).await?;
            return Ok(None);
        }
        if plan.before > 0 {
            step.sleep("before", secs(plan.before)).await?;
        }
        let notice = step.take_permit(plan.id(), &pool()).await?;
        if plan.hold > 0 {
            step.sleep("hold", secs(plan.hold)).await?;
        }
        if plan.release {
            step.release(plan.id()).await?;
        }
        if plan.after > 0 {
            step.sleep("after", secs(plan.after)).await?;
        }
        Ok(Some(notice))
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, plan: Plan) -> HandlerResult {
        cleanup.give_back(plan.id()).await
    }
}

fn secs(n: u64) -> std::time::Duration {
    std::time::Duration::from_secs(n)
}

fn taker(run: &str) -> FlowRun<Taker> {
    FlowRun::named(run)
}

/// Creates the run `taker/{run}` with `plan`, starts it and runs what is due.
async fn take(test: &TestActors, run: &str, plan: Plan) {
    test.create(&taker(run), &FlowRun::<Taker>::initial(plan)).await;
    test.send(&taker(run), FlowMsg::Continue).await;
    test.run_until_idle().await;
}

async fn taker_state(test: &TestActors, run: &str) -> FlowState<Plan, Option<PermitNotice>> {
    test.state(&taker(run)).await
}

/// Cancels the run `taker/{run}` and runs what is due.
async fn cancel_taker(test: &TestActors, run: &str) {
    test.send(&taker(run), FlowMsg::Cancel).await;
    test.run_until_idle().await;
}

fn ids(journal: &[JournalEntry]) -> Vec<&str> {
    journal.iter().map(JournalEntry::id).collect()
}

/// The message id of the request `id` of a journal.
fn message_of(journal: &[JournalEntry], id: &str) -> String {
    let message = journal.iter().find_map(|entry| match entry {
        JournalEntry::Send { id: saved, message, reply: true, .. } if saved == id => Some(message.to_string()),
        _ => None,
    });
    message.expect("the request")
}

/// The types of the messages the pool handled.
async fn pool_handled(test: &TestActors) -> Vec<String> {
    let handled =
        test.system().outcomes(&OutcomesQuery::new().prefix("cicada.permits/").limit(500)).await.unwrap().items;
    handled.into_iter().map(|o| o.envelope.message_type).collect()
}

/// The failure of the last failed turn of `taker/{run}`, which must have failed for good.
async fn failed_for_good(test: &TestActors, run: &str) -> String {
    let failures = test.failures().await;
    let failure = failures.iter().rfind(|f| f.envelope.to == addr(&taker(run))).expect("the turn failed");
    assert_eq!(failure.envelope.failures, 0, "for good: {failure:?}");
    failure.error.clone().unwrap_or_default()
}

/// Scenario: Granted at once (`take_permit`). One request and one wait; the request ID is the request's message id.
#[tokio::test(start_paused = true)]
async fn take_permit_is_granted_in_one_wait_under_the_requests_own_id() {
    let test = node(2, 10).await;
    take(&test, "t1", Plan::default()).await;
    let done = taker_state(&test, "t1").await;
    assert_eq!(done.status, FlowStatus::Done);
    assert_eq!(ids(&done.journal), ["permit", "permit:wait"]);
    let request = message_of(&done.journal, "permit");
    let notice = PermitNotice { pool: "builds".into(), request: request.clone(), kind: Granted, grant: Some(1) };
    assert_eq!(done.output, Some(Some(notice)));
    let held = &state(&test).await.holders[0];
    assert_eq!((held.request.as_str(), held.to.as_str()), (request.as_str(), "taker/t1"));
    assert_eq!(held.reply_request.as_ref().map(|m| m.to_string()), Some(request));
    assert!(done.at("permit:wait").is_some(), "the time of the answer");
}

/// Scenario: The queue is full (`take_permit`).
#[tokio::test(start_paused = true)]
async fn take_permit_returns_refused_when_the_queue_is_full() {
    let test = node(1, 0).await;
    ask(&test, "a").await;
    take(&test, "t1", Plan::default()).await;
    let done = taker_state(&test, "t1").await;
    assert_eq!(done.output.flatten().map(|n| n.kind), Some(Refused));
    assert_eq!((holders(&test).await, waiting(&test).await), (vec![("a".to_owned(), 1)], vec![]));
}

/// Scenario: Bad input. An id of 93 characters fails the turn for good, before anything is sent.
#[tokio::test(start_paused = true)]
async fn take_permit_with_an_id_of_93_characters_fails_for_good_and_sends_nothing() {
    let test = node(1, 10).await;
    let version = test.version(&pool()).await;
    take(&test, "t1", Plan { id: "x".repeat(93), ..Plan::default() }).await;
    let running = taker_state(&test, "t1").await;
    assert_eq!((running.status, running.journal.len()), (FlowStatus::Running, 0), "the run stays as it was");
    assert!(failed_for_good(&test, "t1").await.contains("at most 92 characters"));
    assert_eq!(test.version(&pool()).await, version);
    assert!(pool_handled(&test).await.is_empty());
}

/// Scenario: A new life of a run. Deleted, created again at the same address, it takes with another request ID.
#[tokio::test(start_paused = true)]
async fn a_new_life_of_a_run_takes_with_another_request_id() {
    let test = node(2, 10).await;
    take(&test, "t1", Plan::default()).await;
    let first = message_of(&taker_state(&test, "t1").await.journal, "permit");
    test.system().delete_actor(&addr(&taker("t1"))).await.unwrap();
    test.run_until_idle().await;
    take(&test, "t1", Plan::default()).await;
    let again = taker_state(&test, "t1").await;
    let second = message_of(&again.journal, "permit");
    assert_ne!(first, second);
    assert_eq!(again.output.flatten().map(|n| (n.request, n.kind)), Some((second.clone(), Granted)));
    assert_eq!(holders(&test).await, [(second, 2)], "the old life's permit was freed at its deletion");
}

/// Scenario: Released after a grant. The waiting run is granted.
#[tokio::test(start_paused = true)]
async fn release_frees_the_permit_and_the_waiting_run_is_granted() {
    let test = node(1, 10).await;
    take(&test, "t1", Plan { hold: 60, release: true, ..Plan::default() }).await;
    take(&test, "t2", Plan::default()).await;
    assert_eq!(taker_state(&test, "t2").await.status, FlowStatus::Running, "t2 waits");
    test.advance_time_by(secs(60)).await;
    test.run_until_idle().await;
    let released = taker_state(&test, "t1").await;
    assert_eq!(ids(&released.journal), ["permit", "permit:wait", "hold", "permit:release"]);
    let t2 = taker_state(&test, "t2").await;
    assert_eq!(t2.output.flatten().map(|n| (n.kind, n.grant)), Some((Granted, Some(2))));
    let request = message_of(&t2.journal, "permit");
    assert_eq!(holders(&test).await, [(request, 2)]);
}

/// Scenario: Nothing to release. After a refusal, `release` saves nothing.
#[tokio::test(start_paused = true)]
async fn release_after_a_refusal_saves_nothing() {
    let test = node(1, 0).await;
    ask(&test, "a").await;
    take(&test, "t1", Plan { release: true, ..Plan::default() }).await;
    let done = taker_state(&test, "t1").await;
    assert_eq!(done.status, FlowStatus::Done);
    assert_eq!(ids(&done.journal), ["permit", "permit:wait"]);
}

/// Scenario: No take. `release` of an id the run never took fails the turn for good.
#[tokio::test(start_paused = true)]
async fn release_without_a_take_fails_for_good() {
    let test = node(1, 10).await;
    take(&test, "t1", Plan { no_take: true, ..Plan::default() }).await;
    let running = taker_state(&test, "t1").await;
    assert_eq!((running.status, running.journal.len()), (FlowStatus::Running, 0));
    assert!(failed_for_good(&test, "t1").await.contains("pairs with a take of a pool"));
}

/// The state of a `taker` run whose take `permit` was answered with `grant` of `request`, an ID that is not the
/// request's message id, as a run given its progress at the create; it holds for an hour, and releases after when
/// `release`.
fn answered_as(request: &str, grant: u64, release: bool) -> serde_json::Value {
    serde_json::json!({
        "input": {"hold": 3600, "release": release},
        "journal": [
            {"kind": "send", "id": "permit", "to": "cicada.permits/builds", "message": "m1", "reply": true},
            {"kind": "wait", "id": "permit:wait", "requests": ["m1"], "mode": "all", "outcome": "received",
             "received": ["m1"]}],
        "replies": [{"request": "m1", "value": {"pool": "builds", "request": request, "kind": "granted", "grant": grant}}]
    })
}

/// `release` and `give_back` name the ID of the answer in the `Release`, not the request's message id.
#[tokio::test(start_paused = true)]
async fn release_and_give_back_name_the_id_of_the_answer() {
    let test = node(2, 10).await;
    test.send(&pool(), PermitsMsg::acquire("other", &holder("a"), "Permit").unwrap()).await;
    test.run_until_idle().await;
    test.create(&taker("t1"), &answered_as("other", 1, true)).await;
    test.send(&taker("t1"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    test.advance_time_by(secs(3600)).await;
    test.run_until_idle().await;
    assert_eq!(taker_state(&test, "t1").await.status, FlowStatus::Done);
    assert!(holders(&test).await.is_empty(), "the release named `other`");

    test.send(&pool(), PermitsMsg::acquire("another", &holder("b"), "Permit").unwrap()).await;
    test.run_until_idle().await;
    test.create(&taker("t2"), &answered_as("another", 2, false)).await;
    test.send(&taker("t2"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    cancel_taker(&test, "t2").await;
    let cancelled = taker_state(&test, "t2").await;
    assert_eq!((cancelled.status, ids(&cancelled.cleanup)), (FlowStatus::Cancelled, vec!["permit:release"]));
    assert!(holders(&test).await.is_empty(), "the give back named `another`");
}

/// Scenario: Cancelled while queued (`give_back`). The request leaves the queue, the wait ends cancelled, and nothing
/// is released.
#[tokio::test(start_paused = true)]
async fn give_back_of_a_waiting_request_cancels_it_and_releases_nothing() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    take(&test, "t2", Plan::default()).await;
    cancel_taker(&test, "t2").await;
    let cancelled = taker_state(&test, "t2").await;
    assert_eq!(cancelled.status, FlowStatus::Cancelled);
    assert_eq!(ids(&cancelled.cleanup), ["permit:cancel", "permit:wait"]);
    assert!(waiting(&test).await.is_empty());
    release(&test, "a", 1).await;
    assert!(holders(&test).await.is_empty(), "never granted");
}

/// Scenario: The grant crossed the cancel (`give_back`). The cleanup's wait gets the grant and releases it.
#[tokio::test(start_paused = true)]
async fn give_back_releases_a_grant_that_crossed_the_cancel() {
    let test = node(1, 10).await;
    ask(&test, "a").await;
    take(&test, "t2", Plan::default()).await;
    test.system().pause_mailbox(&addr(&taker("t2"))).await.unwrap();
    test.send(&taker("t2"), FlowMsg::Cancel).await;
    release(&test, "a", 1).await;
    assert_eq!(holders(&test).await.len(), 1, "t2 was granted");
    test.system().resume_mailbox(&addr(&taker("t2"))).await.unwrap();
    test.run_until_idle().await;
    let cancelled = taker_state(&test, "t2").await;
    assert_eq!(cancelled.status, FlowStatus::Cancelled);
    assert_eq!(ids(&cancelled.cleanup), ["permit:cancel", "permit:wait", "permit:release"]);
    assert!(holders(&test).await.is_empty(), "the cleanup released grant 2");
}

/// A run cancelled while it holds its permit releases it, with no `Withdraw`.
#[tokio::test(start_paused = true)]
async fn give_back_of_a_held_permit_releases_it_without_a_cancel() {
    let test = node(1, 10).await;
    take(&test, "t1", Plan { hold: 3600, ..Plan::default() }).await;
    cancel_taker(&test, "t1").await;
    let cancelled = taker_state(&test, "t1").await;
    assert_eq!((cancelled.status, ids(&cancelled.cleanup)), (FlowStatus::Cancelled, vec!["permit:release"]));
    assert!(holders(&test).await.is_empty());
    assert!(!pool_handled(&test).await.contains(&"Withdraw".to_owned()));
}

/// Scenario: Released already. The main code released before the cancel: `give_back` sends nothing.
#[tokio::test(start_paused = true)]
async fn give_back_after_the_main_code_released_sends_nothing() {
    let test = node(1, 10).await;
    take(&test, "t1", Plan { release: true, after: 3600, ..Plan::default() }).await;
    let handled = pool_handled(&test).await;
    cancel_taker(&test, "t1").await;
    let cancelled = taker_state(&test, "t1").await;
    assert_eq!((cancelled.status, cancelled.cleanup.len()), (FlowStatus::Cancelled, 0));
    assert_eq!(pool_handled(&test).await, handled);
}

/// Scenario: Cancelled before the take. `give_back` sends nothing.
#[tokio::test(start_paused = true)]
async fn give_back_before_the_take_sends_nothing() {
    let test = node(1, 10).await;
    let version = test.version(&pool()).await;
    take(&test, "t1", Plan { before: 3600, ..Plan::default() }).await;
    cancel_taker(&test, "t1").await;
    let cancelled = taker_state(&test, "t1").await;
    assert_eq!((cancelled.status, cancelled.cleanup.len()), (FlowStatus::Cancelled, 0));
    assert_eq!(test.version(&pool()).await, version);
    assert!(pool_handled(&test).await.is_empty());
}

/// Scenario: Not a take, with or without a release (`give_back`). A main step `permit` fails the cleanup's turn for
/// good, also when the main journal holds a `permit:release`; the run is cancelled before the main code replays.
#[tokio::test(start_paused = true)]
async fn give_back_of_a_main_entry_that_is_no_take_fails_for_good_with_or_without_a_release() {
    let step = serde_json::json!({"kind": "step", "id": "permit", "result": null});
    let release = serde_json::json!(
        {"kind": "send", "id": "permit:release", "to": "cicada.permits/builds", "message": "m2", "reply": false}
    );
    for journal in [vec![step.clone()], vec![step, release]] {
        let test = node(1, 10).await;
        let version = test.version(&pool()).await;
        test.create(&taker("t1"), &serde_json::json!({"input": {}, "journal": journal})).await;
        cancel_taker(&test, "t1").await;
        let state = taker_state(&test, "t1").await;
        assert_eq!((state.status, state.cleanup.len()), (FlowStatus::Cancelling, 0), "{journal:?}");
        assert!(failed_for_good(&test, "t1").await.contains("no request to a pool"), "{journal:?}");
        assert_eq!(test.version(&pool()).await, version);
        assert!(pool_handled(&test).await.is_empty());
    }
}

// A store error in the pool's turn, and a run created again at the address of a deleted one.

/// Creates the run `taker/{run}` with `plan` and lets it send its request, which waits in the pool's mailbox.
async fn take_unanswered(test: &TestActors, run: &str, plan: Plan) {
    test.system().pause_mailbox(&addr(&pool())).await.unwrap();
    take(test, run, plan).await;
    test.system().resume_mailbox(&addr(&pool())).await.unwrap();
}

/// Creates the run `taker/{run}` whose request fails at the pool on every attempt; returns the request.
async fn take_failed(test: &TestActors, run: &str) -> Message {
    take_unanswered(test, run, Plan::default()).await;
    let m1 = fail_next_turn::<Permits>(test, FailureCause::Node, true).await;
    for failures in 1..7 {
        test.system().pause_mailbox(&addr(&pool())).await.unwrap();
        test.advance_time_by(secs(1 << (failures - 1))).await;
        test.system().resume_mailbox(&addr(&pool())).await.unwrap();
        assert_eq!(fail_next_turn::<Permits>(test, FailureCause::Node, true).await.id, m1.id);
    }
    assert_eq!(status(test, &m1).await, Some(OutcomeStatus::Failed));
    m1
}

/// The pool's turn fails once with a store error while a flow takes a permit: the request's retry grants it.
#[tokio::test(start_paused = true)]
async fn take_permit_gets_its_permit_after_a_store_error_in_the_pools_turn() {
    let test = node(1, 10).await;
    take_unanswered(&test, "t1", Plan::default()).await;
    let request = fail_next_turn::<Permits>(&test, FailureCause::Node, true).await;
    test.run_until_idle().await;
    assert_eq!(status(&test, &request).await, None, "pending again");
    assert_eq!(taker_state(&test, "t1").await.status, FlowStatus::Running);
    test.advance_time_by(secs(1)).await;
    let done = taker_state(&test, "t1").await;
    assert_eq!(done.output.flatten().map(|n| (n.kind, n.grant)), Some((Granted, Some(1))));
    assert_eq!(holders(&test).await, [(request.id.to_string(), 1)]);
}

/// The capacity of a pool that is free, full with the request `a`, or paused, and the pool itself.
async fn free_full_and_paused() -> [(u32, TestActors); 3] {
    let full = node(1, 10).await;
    ask(&full, "a").await;
    [(2, node(2, 10).await), (1, full), (0, node(0, 10).await)]
}

/// Lets every attempt of the request `m1` of `taker/{run}` pass, and checks that it ended as `ended`, that the pool
/// has nothing for the run and that it granted nothing meanwhile, also with room for one more.
async fn assert_withdrawn(test: &TestActors, run: &str, m1: &Message, ended: OutcomeStatus, capacity: u32) {
    let cancelled = taker_state(test, run).await;
    assert_eq!(cancelled.status, FlowStatus::Cancelled, "capacity {capacity}, without waiting for the retry");
    assert_eq!(ids(&cancelled.cleanup), ["permit:cancel", "permit:wait"], "nothing to release");
    let grants = state(test).await.next_grant;
    test.send(&pool(), PermitsMsg::Resize { capacity: capacity + 1 }).await;
    test.advance_time_by(secs(100)).await;
    assert_eq!(status(test, m1).await, Some(ended), "capacity {capacity}: it can no longer be claimed");
    assert!(test.pending(&pool()).await.is_empty() && waiting(test).await.is_empty(), "capacity {capacity}");
    assert!(state(test).await.holders.iter().all(|h| h.request == "a"), "capacity {capacity}");
    assert_eq!(state(test).await.next_grant, grants, "capacity {capacity}: never granted");
    assert_eq!(taker_state(test, run).await.status, FlowStatus::Cancelled);
}

/// The run is cancelled while its request waits at the pool for its retry after a store error. The `Withdraw` ends the
/// request, so the run ends at once and nothing is granted to it later, with a free, a full and a paused pool.
#[tokio::test(start_paused = true)]
async fn give_back_of_a_request_that_waits_for_its_retry_ends_at_once() {
    for (capacity, test) in free_full_and_paused().await {
        take_unanswered(&test, "t1", Plan::default()).await;
        let m1 = fail_next_turn::<Permits>(&test, FailureCause::Node, true).await;
        assert_eq!(status(&test, &m1).await, None, "pending again");
        cancel_taker(&test, "t1").await;
        assert_withdrawn(&test, "t1", &m1, OutcomeStatus::Cancelled, capacity).await;
    }
}

/// The run is cancelled after its request failed on all 7 attempts, so the pool never answers it: the run ends too.
#[tokio::test(start_paused = true)]
async fn give_back_of_a_request_that_failed_on_every_attempt_ends_at_once() {
    for (capacity, test) in free_full_and_paused().await {
        let m1 = take_failed(&test, "t1").await;
        cancel_taker(&test, "t1").await;
        assert_withdrawn(&test, "t1", &m1, OutcomeStatus::Failed, capacity).await;
    }
}

/// An operator retries the failed request of a run that has ended since: the run made that request, and got
/// `cancelled` for it, so it gives the grant of the copy back.
#[tokio::test(start_paused = true)]
async fn an_ended_run_gives_back_a_grant_for_the_request_it_withdrew() {
    let test = node(1, 10).await;
    let m1 = take_failed(&test, "t1").await;
    cancel_taker(&test, "t1").await;
    let version = test.version(&taker("t1")).await;
    let copy = test.system().retry_message(&m1.id).await.unwrap();
    assert!(matches!(copy, RetryResult::Accepted(_)), "{copy:?}");
    test.run_until_idle().await;
    assert_eq!(state(&test).await.next_grant, 2, "the copy was granted");
    assert!(holders(&test).await.is_empty());
    assert_eq!(test.version(&taker("t1")).await, version, "the run is unchanged");

    // From the queue.
    let m2 = take_failed(&test, "t2").await;
    cancel_taker(&test, "t2").await;
    ask(&test, "a").await;
    let copy = test.system().retry_message(&m2.id).await.unwrap();
    assert!(matches!(copy, RetryResult::Accepted(_)), "{copy:?}");
    test.run_until_idle().await;
    assert_eq!(waiting(&test).await, [m2.id.to_string()]);
    release(&test, "a", 2).await;
    assert_eq!(state(&test).await.next_grant, 4, "the copy was granted from the queue");
    assert!(holders(&test).await.is_empty());
}

/// A run of the release before, cancelled while its request waits at the pool: its cleanup saved a `Cancel` under
/// `permit:cancel`, which found no request. The cleanup replays and waits, and the `Withdraw` of the upgrade guide,
/// which an operator sends, ends it.
#[tokio::test(start_paused = true)]
async fn a_cleanup_journal_from_before_withdraw_replays_and_an_operators_withdraw_ends_it() {
    let test = node(0, 10).await;
    let old: FlowState<Plan, Option<PermitNotice>> = serde_json::from_value(serde_json::json!({
        "input": {}, "status": "cancelling",
        "journal": [
            {"kind": "send", "id": "permit", "to": "cicada.permits/builds", "message": "m1", "reply": true},
            {"kind": "wait", "id": "permit:wait", "requests": ["m1"], "mode": "all"}],
        "cleanup": [{"kind": "send", "id": "permit:cancel", "to": "cicada.permits/builds", "message": "m2"}]
    }))
    .unwrap();
    test.create(&taker("t1"), &old).await;
    test.send(&taker("t1"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    let replayed = taker_state(&test, "t1").await;
    assert_eq!(
        (replayed.status, ids(&replayed.cleanup)),
        (FlowStatus::Cancelling, vec!["permit:cancel", "permit:wait"])
    );

    let withdraw =
        serde_json::json!({"type": "Withdraw", "request": "m1", "reply": {"run": "taker/t1", "request": "m1"}});
    test.send(&pool(), serde_json::from_value::<PermitsMsg>(withdraw).unwrap()).await;
    test.run_until_idle().await;
    let cancelled = taker_state(&test, "t1").await;
    assert_eq!(
        (cancelled.status, ids(&cancelled.cleanup)),
        (FlowStatus::Cancelled, vec!["permit:cancel", "permit:wait"])
    );
}

/// The `Release` of the main code, and the `Withdraw` and the `Release` of the cleanup, are tried again after a store
/// error in the pool's turn.
#[tokio::test(start_paused = true)]
async fn release_and_give_back_of_a_permit_survive_a_store_error_in_the_pools_turn() {
    let test = node(1, 10).await;
    let system = test.system();
    let paused = addr(&pool());
    take(&test, "t1", Plan { hold: 60, release: true, ..Plan::default() }).await;
    take(&test, "t2", Plan::default()).await;

    system.pause_mailbox(&paused).await.unwrap();
    cancel_taker(&test, "t2").await;
    system.resume_mailbox(&paused).await.unwrap();
    assert_eq!(fail_next_turn::<Permits>(&test, FailureCause::Node, true).await.message_type, "Withdraw");
    test.advance_time_by(secs(1)).await;
    assert_eq!(taker_state(&test, "t2").await.status, FlowStatus::Cancelled);
    assert!(waiting(&test).await.is_empty());

    system.pause_mailbox(&paused).await.unwrap();
    test.advance_time_by(secs(60)).await;
    system.resume_mailbox(&paused).await.unwrap();
    assert_eq!(fail_next_turn::<Permits>(&test, FailureCause::Node, true).await.message_type, "Release");
    assert_eq!(holders(&test).await.len(), 1);
    test.advance_time_by(secs(1)).await;
    assert!(holders(&test).await.is_empty(), "released by the main code");

    take(&test, "t3", Plan { hold: 3600, ..Plan::default() }).await;
    system.pause_mailbox(&paused).await.unwrap();
    cancel_taker(&test, "t3").await;
    system.resume_mailbox(&paused).await.unwrap();
    assert_eq!(fail_next_turn::<Permits>(&test, FailureCause::Node, true).await.message_type, "Release");
    assert_eq!(holders(&test).await.len(), 1);
    test.advance_time_by(secs(1)).await;
    assert!(holders(&test).await.is_empty(), "released by the cleanup");
}

/// A grant from the queue whose `Notify` ends failed: for a store error the permit keeps its holder, a flow run here,
/// which is told of it by another `Notify`; a refused one frees the permit for the next waiter.
#[tokio::test(start_paused = true)]
async fn an_undelivered_grant_keeps_its_permit_after_a_store_error_and_frees_it_when_refused() {
    for (cause, kept) in [(FailureCause::Node, true), (FailureCause::Refused, false)] {
        let test = node(1, 10).await;
        ask(&test, "a").await;
        take(&test, "t1", Plan::default()).await;
        ask(&test, "b").await;
        test.send(&pool(), PermitsMsg::Release { request: "a".into(), grant: 1 }).await;
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the release");
        let granted = holders(&test).await;
        assert_eq!(fail_next_turn::<Permits>(&test, cause, false).await.message_type, "Notify");
        test.run_until_idle().await;
        assert_eq!(failed_notifies(&test).await.len(), 1);
        let run = taker_state(&test, "t1").await;
        if kept {
            assert_eq!(holders(&test).await, granted);
            assert_eq!(run.output.flatten().map(|n| (n.kind, n.grant)), Some((Granted, Some(2))));
            assert_eq!(waiting(&test).await, ["b"]);
        } else {
            assert_eq!(run.status, FlowStatus::Running, "never told");
            assert_eq!(holders(&test).await, [("b".to_owned(), 3)]);
        }
    }
}

/// A run is deleted while its request waits in the pool's mailbox, and a new run starts at the same address: the old
/// request is granted to the new run, which gives the permit back and gets its own.
#[tokio::test(start_paused = true)]
async fn a_new_life_of_a_run_gives_back_a_permit_its_old_life_asked_for() {
    let test = node(1, 10).await;
    test.system().pause_mailbox(&addr(&pool())).await.unwrap();
    take(&test, "t1", Plan::default()).await;
    test.system().delete_actor(&addr(&taker("t1"))).await.unwrap();
    take(&test, "t1", Plan { hold: 60, ..Plan::default() }).await;
    test.system().resume_mailbox(&addr(&pool())).await.unwrap();
    test.run_until_idle().await;
    let own = message_of(&taker_state(&test, "t1").await.journal, "permit");
    assert_eq!(holders(&test).await, [(own, 2)], "grant 1 went to the old request and came back");
}

/// The same with a new run that ended before the old request was granted.
#[tokio::test(start_paused = true)]
async fn an_ended_run_gives_back_a_permit_its_old_life_asked_for() {
    let test = node(1, 10).await;
    take_unanswered(&test, "t1", Plan::default()).await;
    let old = fail_next_turn::<Permits>(&test, FailureCause::Node, true).await;
    test.system().delete_actor(&addr(&taker("t1"))).await.unwrap();
    take(&test, "t1", Plan { release: true, ..Plan::default() }).await;
    assert_eq!(taker_state(&test, "t1").await.status, FlowStatus::Done);
    let version = test.version(&taker("t1")).await;
    test.advance_time_by(secs(1)).await;
    assert_eq!(status(&test, &old).await, Some(OutcomeStatus::Done));
    assert_eq!(state(&test).await.next_grant, 3, "the old request was granted");
    assert!(holders(&test).await.is_empty());
    assert_eq!(taker_state(&test, "t1").await.status, FlowStatus::Done);
    assert_eq!(test.version(&taker("t1")).await, version, "the run is unchanged");
}

// Ensure: set a pool up from start-up code.

/// Scenario: A new pool. `ensure` creates it with the state's capacity and queue bound.
#[tokio::test(start_paused = true)]
async fn ensure_creates_a_new_pool_with_its_state() {
    let test = hosts(None).await;
    let api: &dyn ActorApi = test.system();
    assert!(pool().ensure(api, PermitsState::new(4, 100).unwrap()).await.unwrap(), "created");
    test.run_until_idle().await;
    assert_eq!(state(&test).await, PermitsState::new(4, 100).unwrap());
}

/// Scenario: A lower capacity. Holders over it keep their permits; the waiting request is granted only once fewer
/// than 2 hold.
#[tokio::test(start_paused = true)]
async fn ensure_of_an_existing_pool_resizes_it_and_revokes_nothing() {
    let test = node(4, 10).await;
    for id in ["a", "b", "c", "d", "e"] {
        ask(&test, id).await;
    }
    let api: &dyn ActorApi = test.system();
    assert!(!pool().ensure(api, PermitsState::new(2, 10).unwrap()).await.unwrap(), "existed");
    test.run_until_idle().await;
    assert_eq!(state(&test).await.capacity, 2);
    assert_eq!(holders(&test).await.len(), 4, "nothing is revoked");
    release(&test, "a", 1).await;
    release(&test, "b", 2).await;
    assert_eq!(waiting(&test).await, ["e"], "not granted while two hold");
    release(&test, "c", 3).await;
    assert_eq!(holders(&test).await, [("d".to_owned(), 4), ("e".to_owned(), 5)]);
}

/// Scenario: A pause by an operator. The next `ensure` sets the capacity of its state again.
#[tokio::test(start_paused = true)]
async fn ensure_undoes_an_operators_pause() {
    let test = node(4, 10).await;
    test.send(&pool(), PermitsMsg::Resize { capacity: 0 }).await;
    test.run_until_idle().await;
    assert_eq!(state(&test).await.capacity, 0);
    let api: &dyn ActorApi = test.system();
    pool().ensure(api, PermitsState::new(4, 10).unwrap()).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(state(&test).await.capacity, 4);
}

/// Scenario: Another queue bound. An existing pool keeps the `maxWaiting` it was created with.
#[tokio::test(start_paused = true)]
async fn ensure_keeps_the_queue_bound_of_the_create() {
    let test = node(4, 100).await;
    let api: &dyn ActorApi = test.system();
    assert!(!pool().ensure(api, PermitsState::new(4, 10).unwrap()).await.unwrap());
    test.run_until_idle().await;
    assert_eq!(state(&test).await.max_waiting, 100);
}

/// Scenario: Two nodes at once. Exactly one call creates the pool, and the pool has that state. On the in-memory store;
/// the SQL stores' create race is the conformance test `s3_concurrent_creates_of_one_instance_create_it_once`, which
/// every backend runs.
#[tokio::test(start_paused = true)]
async fn two_ensures_at_once_create_one_pool() {
    let test = hosts(None).await;
    let api: &dyn ActorApi = test.system();
    let (one, other) = (pool(), pool());
    let (first, second) = tokio::join!(
        one.ensure(api, PermitsState::new(3, 20).unwrap()),
        other.ensure(api, PermitsState::new(3, 20).unwrap())
    );
    let created = [first.unwrap(), second.unwrap()];
    assert_eq!(created.iter().filter(|c| **c).count(), 1, "{created:?}");
    test.run_until_idle().await;
    assert_eq!(state(&test).await, PermitsState::new(3, 20).unwrap());
}
