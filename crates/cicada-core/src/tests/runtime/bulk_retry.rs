//! Retrying by filter: what counts as retried already, in virtual time. The conformance suite checks the mark behind it
//! on every store.

use crate::prelude::*;
use crate::runtime::{ActorSystem, BULK_LIMIT, BulkResult, FailureSelection, OpError, RetryResult};
use crate::store::{MessageId, MessageStatus, OutcomeRecord, OutcomeStatus, OutcomesQuery};
use crate::testing::TestActors;
use crate::time::Timestamp;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Flaky {
    pub(crate) id: String,
}

impl ActorRef for Flaky {
    const TYPE: &'static str = "flaky";
    type Message = FlakyMsg;
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
pub(crate) enum FlakyMsg {
    Work,
    Heal,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub(crate) struct FlakyState {
    pub(crate) fail: bool,
    pub(crate) worked: u32,
}

/// Fails its work until it is healed.
pub(crate) struct FlakyActor;

impl Actor for FlakyActor {
    type Ref = Flaky;
    type State = FlakyState;

    async fn handle(&self, turn: &mut Turn<Self>, message: FlakyMsg) -> HandlerResult {
        match message {
            FlakyMsg::Work if turn.state().fail => return Err(HandlerError::msg("boom")),
            FlakyMsg::Work => turn.state_mut().worked += 1,
            FlakyMsg::Heal => turn.state_mut().fail = false,
        }
        Ok(())
    }
}

/// The failed work of every flaky actor.
pub(crate) fn all() -> FailureSelection {
    FailureSelection::Matching(work())
}

/// The query of [`all`].
fn work() -> OutcomesQuery {
    OutcomesQuery::new().prefix("flaky/").message_type("Work")
}

/// A node with the actor `flaky/f`, which fails its work.
async fn failing() -> (TestActors, Flaky) {
    let test = TestActors::builder().with(|n| n.host(FlakyActor)).build().await.unwrap();
    let flaky = Flaky { id: "f".into() };
    test.create(&flaky, &FlakyState { fail: true, worked: 0 }).await;
    (test, flaky)
}

async fn worked(test: &TestActors, flaky: &Flaky) -> u32 {
    test.state::<_, FlakyState>(flaky).await.worked
}

#[tokio::test(start_paused = true)]
async fn a_retry_by_filter_is_not_repeated_once_its_copy_ended_done_without_a_record() {
    let (test, flaky) = failing().await;
    test.send_with(&flaky, FlakyMsg::Work, SendOptions::new().retention(Retention::REMOVE_ON_DONE)).await;
    test.run_until_idle().await; // fails for good
    test.send(&flaky, FlakyMsg::Heal).await;
    test.run_until_idle().await;
    let first = test.system().bulk_retry(all()).await.unwrap();
    assert_eq!(first.affected, 1, "the failed work is retried once");
    test.run_until_idle().await; // the copy ends done; its record is hidden at once
    let second = test.system().bulk_retry(all()).await.unwrap();
    test.run_until_idle().await;
    assert_eq!((second.affected, worked(&test, &flaky).await), (0, 1), "a second call must not send the work again");
}

#[tokio::test(start_paused = true)]
async fn a_retry_by_id_counts_for_the_filter_and_another_one_by_id_still_sends() {
    let (test, flaky) = failing().await;
    let work = test.send_with(&flaky, FlakyMsg::Work, SendOptions::new().retention(Retention::REMOVE_ON_DONE)).await;
    test.run_until_idle().await;
    test.send(&flaky, FlakyMsg::Heal).await;
    assert!(matches!(test.system().retry_message(&work.id).await.unwrap(), RetryResult::Accepted(_)));
    test.run_until_idle().await;
    assert_eq!(test.system().bulk_retry(all()).await.unwrap().affected, 0, "the filter skips it");
    assert!(matches!(test.system().retry_message(&work.id).await.unwrap(), RetryResult::Accepted(_)));
    test.run_until_idle().await;
    assert_eq!(worked(&test, &flaky).await, 2, "a retry by id is not idempotent");
}

#[tokio::test(start_paused = true)]
async fn a_retry_by_filter_reaches_the_failure_behind_a_page_of_retried_ones() {
    let (test, flaky) = failing().await;
    let retention = || SendOptions::new().retention(Retention::REMOVE_ON_DONE);
    let page = BULK_LIMIT as u64 + 1;
    for _ in 0..page {
        test.send_with(&flaky, FlakyMsg::Work, retention()).await;
    }
    test.run_until_idle().await;
    test.send(&flaky, FlakyMsg::Heal).await;
    test.run_until_idle().await;
    let first = test.system().bulk_retry(all()).await.unwrap();
    assert_eq!((first.affected, first.more), (BULK_LIMIT as u64, true));
    let rest = test.system().bulk_retry(all()).await.unwrap();
    assert_eq!((rest.affected, rest.more), (1, false));
    test.run_until_idle().await;

    let behind = Flaky { id: "g".into() };
    test.create(&behind, &FlakyState { fail: true, worked: 0 }).await;
    let last = test.send(&behind, FlakyMsg::Work).await;
    test.run_until_idle().await;
    let next = test.system().bulk_retry(all()).await.unwrap();
    assert_eq!((next.affected, next.more), (1, false), "only the one behind them");
    let caused = test.system().caused_by(&last.id, None, 10).await.unwrap().unwrap().items;
    assert!(matches!(&caused[..], [MessageStatus::Pending(_)]), "{caused:?}");
    assert_eq!(u64::from(worked(&test, &flaky).await), page, "each earlier one ran again once");
}

/// A call by filter stops after its time, with one message sent at least, and the next ones go on where it stopped.
#[tokio::test(start_paused = true)]
async fn a_retry_by_filter_that_takes_long_answers_that_more_is_left() {
    let (test, flaky) = failing().await;
    for _ in 0..3 {
        test.send(&flaky, FlakyMsg::Work).await;
    }
    test.run_until_idle().await;
    for left in [2, 1, 0] {
        let did = test.system().bulk_retry_for(work(), Duration::ZERO).await.unwrap();
        assert_eq!((did.affected, did.more), (1, left > 0));
    }
    assert_eq!(test.system().bulk_retry(all()).await.unwrap(), BulkResult { affected: 0, more: false });
}

#[tokio::test(start_paused = true)]
async fn a_copy_that_failed_again_is_retried_by_the_next_call_once() {
    let (test, flaky) = failing().await;
    test.send_with(&flaky, FlakyMsg::Work, SendOptions::new().retention(Retention::REMOVE_ON_DONE)).await;
    test.run_until_idle().await;
    assert_eq!(test.system().bulk_retry(all()).await.unwrap().affected, 1);
    test.run_until_idle().await; // the copy fails too
    test.send(&flaky, FlakyMsg::Heal).await;
    test.run_until_idle().await;
    assert_eq!(test.system().bulk_retry(all()).await.unwrap().affected, 1, "the copy, not the first message");
    test.run_until_idle().await;
    assert_eq!(test.system().bulk_retry(all()).await.unwrap().affected, 0);
    assert_eq!(worked(&test, &flaky).await, 1);
}

/// A caller that names the actor gets no message of another one sent, and only one of two at once sends the copy.
#[tokio::test(start_paused = true)]
async fn a_retry_for_an_actor_sends_only_its_own_message_and_once() {
    let (test, flaky) = failing().await;
    let other = Flaky { id: "other".into() };
    test.create(&other, &FlakyState { fail: true, worked: 0 }).await;
    let (own, foreign) = (test.send(&flaky, FlakyMsg::Work).await, test.send(&other, FlakyMsg::Work).await);
    test.run_until_idle().await;
    let system = test.system();
    let address = flaky.address().unwrap();
    let refused = system.retry_ended(&address, &foreign.id, true).await.unwrap();
    assert!(matches!(refused, Some(RetryResult::NotFound)), "{refused:?}");
    assert!(test.outcome(&foreign).await.unwrap().retried_by.is_none());
    assert!(test.pending(&other).await.is_empty());

    let retry = || system.retry_ended(&address, &own.id, true);
    let (first, second) = tokio::join!(retry(), retry());
    let sent = [first.unwrap(), second.unwrap()].into_iter().flatten().count();
    assert_eq!((sent, test.pending(&flaky).await.len()), (1, 1));
    let again = system.retry_ended(&address, &own.id, false).await.unwrap();
    assert!(matches!(again, Some(RetryResult::Accepted(_))), "{again:?}");
}

/// Fails every message, each type with an error of its own.
struct StubbornActor;

impl Actor for StubbornActor {
    type Ref = Flaky;
    type State = FlakyState;

    async fn handle(&self, _: &mut Turn<Self>, message: FlakyMsg) -> HandlerResult {
        Err(HandlerError::msg(match message {
            FlakyMsg::Work => "boom",
            FlakyMsg::Heal => "no cure",
        }))
    }
}

/// Every outcome of `query`, page by page.
async fn listed(system: &ActorSystem, mut query: OutcomesQuery) -> Vec<OutcomeRecord> {
    let mut all = Vec::new();
    loop {
        let page = system.outcomes(&query).await.unwrap();
        all.extend(page.items);
        query.cursor = page.next;
        if query.cursor.is_none() {
            return all;
        }
    }
}

/// The listing is the dry run of a bulk retry and of a bulk dismissal: with the same filter they touch exactly the
/// messages it showed.
#[tokio::test(start_paused = true)]
async fn a_bulk_retry_and_a_dismissal_touch_exactly_what_the_list_with_their_filter_shows() {
    type Filter = fn(OutcomesQuery, Timestamp) -> OutcomesQuery;
    let filters: [(&str, Filter); 8] = [
        ("everything", |q, _| q),
        ("prefix", |q, _| q.prefix("flaky/a")),
        ("address", |q, _| q.address(&"flaky/a".parse().unwrap())),
        ("type", |q, _| q.message_type("Heal")),
        ("error", |q, _| q.error_contains("no cure")),
        ("since", |q, second| q.since(second)),
        ("until", |q, second| q.until(second)),
        ("several", |q, second| q.prefix("flaky/a").message_type("Work").error_contains("boom").until(second)),
    ];
    let mut counts = Vec::new();
    for dismiss in [false, true] {
        for (name, filter) in filters {
            let test = TestActors::builder().with(|n| n.host(StubbornActor)).build().await.unwrap();
            let system = test.system();
            let actors = ["a", "ab", "b"].map(|id| Flaky { id: id.into() });
            for flaky in &actors {
                test.create(flaky, &FlakyState::default()).await;
            }
            let mut second = test.now();
            for _ in 0..2 {
                test.advance_time_by(Duration::from_secs(60)).await;
                second = test.now();
                for flaky in &actors {
                    test.send(flaky, FlakyMsg::Work).await;
                    test.send(flaky, FlakyMsg::Heal).await;
                }
                test.run_until_idle().await;
            }
            // Of the first round one is retried, whose copy fails too, and one is dismissed.
            let work = OutcomesQuery::new().address(&actors[0].address().unwrap()).message_type("Work");
            let retried = listed(system, work).await.remove(0).message_id;
            assert!(matches!(system.retry_message(&retried).await.unwrap(), RetryResult::Accepted(_)));
            test.run_until_idle().await;
            let heal = OutcomesQuery::new().address(&actors[1].address().unwrap()).message_type("Heal");
            let dismissed = listed(system, heal).await.remove(0).message_id;
            let one = FailureSelection::Ids(vec![dismissed.clone()]);
            assert_eq!(system.bulk_dismiss(one).await.unwrap(), BulkResult { affected: 1, more: false });

            let query = filter(OutcomesQuery::new(), second);
            let shown = listed(system, query.clone().status(OutcomeStatus::Failed).handled(false)).await;
            let shown: Vec<_> = shown.into_iter().map(|o| o.message_id).collect();
            assert!(!shown.contains(&retried) && !shown.contains(&dismissed), "{name}");
            let before = listed(system, OutcomesQuery::new()).await;
            let selection = FailureSelection::Matching(query);
            let result =
                if dismiss { system.bulk_dismiss(selection).await } else { system.bulk_retry(selection).await };
            assert_eq!(result.unwrap(), BulkResult { affected: shown.len() as u64, more: false }, "{name}");
            let after = listed(system, OutcomesQuery::new()).await;
            assert_eq!(after.len(), before.len(), "{name}: nothing was deleted, and no copy ran yet");
            let touched = before.iter().zip(&after).filter(|(before, after)| before != after);
            let touched: Vec<_> = touched
                .map(|(before, after)| {
                    let handled = if dismiss { after.dismissed_at.is_some() } else { after.retried_by.is_some() };
                    assert!(handled, "{name}: {after:?}");
                    before.message_id.clone()
                })
                .collect();
            assert_eq!(touched, shown, "{name}");
            let mut copies = 0;
            for flaky in &actors {
                copies += test.pending(flaky).await.len();
            }
            assert_eq!(copies, if dismiss { 0 } else { shown.len() }, "{name}");
            counts.push(shown.len());
        }
    }
    assert_eq!(counts[..8], [11, 7, 4, 5, 5, 7, 4, 1], "what each filter showed");
    assert_eq!(counts[..8], counts[8..]);
}

/// A failure that somebody has seen leaves the filter for good, and its id still sends it.
#[tokio::test(start_paused = true)]
async fn a_dismissed_failure_is_not_retried_by_filter_and_is_retried_by_its_id() {
    let (test, flaky) = failing().await;
    let work = test.send(&flaky, FlakyMsg::Work).await;
    test.run_until_idle().await;
    test.send(&flaky, FlakyMsg::Heal).await;
    test.run_until_idle().await;
    let system = test.system();
    assert_eq!(system.bulk_dismiss(all()).await.unwrap().affected, 1);
    assert!(test.outcome(&work).await.unwrap().dismissed_at.is_some());
    assert_eq!(system.bulk_dismiss(all()).await.unwrap().affected, 0, "dismissed once");
    assert_eq!(system.bulk_retry(all()).await.unwrap().affected, 0, "the filter skips it");
    assert!(test.pending(&flaky).await.is_empty());
    let by_id = system.bulk_retry(FailureSelection::Ids(vec![work.id.clone()])).await.unwrap();
    assert_eq!(by_id.affected, 1);
    test.run_until_idle().await;
    assert_eq!(worked(&test, &flaky).await, 1);
}

#[tokio::test(start_paused = true)]
async fn a_dismissal_by_filter_takes_a_thousand_and_tells_that_more_remain() {
    let (test, flaky) = failing().await;
    for _ in 0..BULK_LIMIT + 1 {
        test.send(&flaky, FlakyMsg::Work).await;
    }
    test.run_until_idle().await;
    let mut results = Vec::new();
    for _ in 0..3 {
        let result = test.system().bulk_dismiss(all()).await.unwrap();
        results.push((result.affected, result.more));
    }
    assert_eq!(results, [(BULK_LIMIT as u64, true), (1, false), (0, false)]);
}

/// Only open failures go by a query, so one that asks for others is refused, as is one the list refuses.
#[tokio::test(start_paused = true)]
async fn a_query_for_other_than_open_failures_and_too_many_ids_are_refused() {
    let (test, _) = failing().await;
    let system = test.system();
    let too_many = (0..=BULK_LIMIT).map(|_| MessageId::random()).collect();
    let refused = [
        FailureSelection::Matching(work().status(OutcomeStatus::Cancelled)),
        FailureSelection::Matching(work().handled(true)),
        FailureSelection::Matching(work().error_contains("")),
        FailureSelection::Matching(work().address(&"flaky/f".parse().unwrap())),
        FailureSelection::Ids(too_many),
    ];
    for selection in refused {
        let retry = system.bulk_retry(selection.clone()).await;
        assert!(matches!(retry, Err(OpError::Invalid(_))), "{selection:?}: {retry:?}");
        let dismiss = system.bulk_dismiss(selection.clone()).await;
        assert!(matches!(dismiss, Err(OpError::Invalid(_))), "{selection:?}: {dismiss:?}");
    }
    let spelled_out = work().status(OutcomeStatus::Failed).handled(false).newest_first();
    assert_eq!(system.bulk_retry(FailureSelection::Matching(spelled_out)).await.unwrap().affected, 0);
}
