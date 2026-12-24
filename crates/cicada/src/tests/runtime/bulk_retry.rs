//! Retrying by filter: what counts as retried already, in virtual time. The conformance suite checks the mark behind it
//! on every store.

use crate::prelude::*;
use crate::runtime::{BULK_LIMIT, BulkSelection, RetryResult};
use crate::store::MessageStatus;
use crate::testing::TestActors;
use serde::{Deserialize, Serialize};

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
pub(crate) fn all() -> BulkSelection {
    BulkSelection::Filter { prefix: "flaky/".into(), message_type: Some("Work".into()) }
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
