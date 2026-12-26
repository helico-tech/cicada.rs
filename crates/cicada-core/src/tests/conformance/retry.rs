//! An operator's retry: the copy, and the mark on the failed outcome that keeps a retry by filter from sending it twice.

use crate::ActorSystem;
use crate::address::ActorAddress;
use crate::prelude::*;
use crate::runtime::{BulkSelection, RetryResult};
use crate::store::{
    Backend, EnqueueResult, Message, MessageId, OutcomeStatus, OutcomesQuery, OutgoingMessage, PageCursor, Store,
    TurnOutcome,
};
use serde_json::json;
use std::time::Duration;

use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};
use crate::tests::runtime::bulk_retry::{Flaky, FlakyActor, FlakyMsg, FlakyState, all};

/// The copy a retry of `original` sends.
fn copy_of(original: &Message) -> OutgoingMessage {
    OutgoingMessage {
        caused_by: Some(original.id.clone()),
        retention: original.retention.clone(),
        ..OutgoingMessage::new(original.to.clone(), "Msg", original.payload.clone())
    }
}

/// Retries `original` once and returns the copy.
async fn retry(store: &dyn Backend, original: &Message) -> Message {
    match store.enqueue_retry(&original.id, copy_of(original), true).await.unwrap() {
        Some(EnqueueResult::Enqueued(copy)) => copy,
        other => panic!("expected a copy, got {other:?}"),
    }
}

/// Sends a message to `to` that is removed when done, and fails it.
async fn failed<F: StoreFixture>(t: &Env<F>, to: &ActorAddress) -> Message {
    let message = OutgoingMessage {
        retention: Some(Retention::REMOVE_ON_DONE),
        ..OutgoingMessage::new(to.clone(), "Msg", json!({}))
    };
    let message = enqueue_ok(&*t.store(), message).await;
    end(t, &message, TurnOutcome::Failed("boom".into())).await;
    message
}

/// Claims `message` and commits it with `outcome`.
async fn end<F: StoreFixture>(t: &Env<F>, message: &Message, outcome: TurnOutcome) {
    let c = t.claim_one_long().await;
    assert_eq!(c.message.id, message.id);
    t.commit_ok(ending(&c, outcome)).await;
}

/// The unretried failures under `prefix`, read in pages of one.
async fn unretried(store: &dyn Backend, prefix: &str) -> Vec<MessageId> {
    let mut ids = Vec::new();
    let mut cursor: Option<PageCursor> = None;
    loop {
        let page = store.unretried_failures(prefix, cursor.as_ref(), 1).await.unwrap();
        ids.extend(page.items.into_iter().map(|o| o.message_id));
        match page.next {
            Some(next) => cursor = Some(next),
            None => return ids,
        }
    }
}

/// retry - a retry by filter does not send a message again once its copy ended done and left no record
pub async fn retry_a_filter_does_not_send_again_what_its_copy_ended_without_a_record<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let system = ActorSystem::builder(Store::from_backend(t.store())).host(FlakyActor).build();
        let idle = async || while system.run_due_turns(10).await.unwrap() > 0 {};
        let flaky = Flaky { id: "f".into() };
        system.create(&flaky, &FlakyState { fail: true, worked: 0 }).await.unwrap();
        let removed = SendOptions::new().retention(Retention::REMOVE_ON_DONE);
        system.send_with(&flaky, FlakyMsg::Work, removed).await.unwrap();
        idle().await; // fails for good
        system.send(&flaky, FlakyMsg::Heal).await.unwrap();
        idle().await;
        assert_eq!(system.bulk_retry(all()).await.unwrap().affected, 1, "the failed work is retried once");
        idle().await; // the copy ends done; its record is hidden at once
        assert_eq!(system.bulk_retry(all()).await.unwrap().affected, 0, "not a second time");
        idle().await;
        let state = t.store().get(&ActorRef::address(&flaky).unwrap()).await.unwrap().expect("exists").state;
        assert_eq!(state, json!({"fail": false, "worked": 1}));
    })
    .await
}

/// retry - a marked failure leaves the listing of unretried ones for good, a copy that failed again enters it, and the
/// listing of outcomes keeps both
pub async fn retry_a_marked_failure_leaves_the_unretried_listing_and_a_copy_that_failed_enters_it<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let (first, second, third) = (failed(t, &a).await, failed(t, &a).await, failed(t, &a).await);
        let done_one = t.send(&a).await;
        end(t, &done_one, TurnOutcome::Done).await;
        assert_eq!(unretried(&*store, "").await.len(), 3, "only failures");
        assert!(unretried(&*store, "other/").await.is_empty(), "only under the prefix");

        let copy = retry(&*store, &first).await;
        assert_eq!((copy.caused_by.as_ref(), copy.attempt), (Some(&first.id), 0));
        end(t, &copy, TurnOutcome::Done).await; // removed at once
        assert_eq!(outcome_record(&*store, &copy.id).await, None);
        let copy = retry(&*store, &second).await;
        end(t, &copy, TurnOutcome::Failed("again".into())).await;
        store.sweep_expired().await.unwrap();
        if t.fixture.supports_reopen() {
            t.reopen().await;
        }
        let store = t.store();
        let mut expected = vec![third.id.clone(), copy.id.clone()];
        let mut left = unretried(&*store, "conformance/").await;
        expected.sort();
        left.sort();
        assert_eq!(left, expected, "the one never retried and the copy that failed again");

        for original in [&first, &second] {
            assert_eq!(store.enqueue_retry(&original.id, copy_of(original), true).await.unwrap(), None);
        }
        assert!(t.pending(&a).await.is_empty(), "nothing was sent");
        let again = store.enqueue_retry(&first.id, copy_of(&first), false).await.unwrap();
        assert_matches!(again, Some(EnqueueResult::Enqueued(_)), "without once a marked one is sent again");
        assert_eq!(unretried(&*store, "").await.len(), 2, "and stays marked");
        let listed = store.outcomes(&OutcomesQuery::new().status(OutcomeStatus::Failed)).await.unwrap();
        assert_eq!(listed.items.len(), 4, "the outcomes listing leaves none out");
    })
    .await
}

/// retry - nodes that retry one failure at the same time send one copy
pub async fn retry_once_racing_from_many_nodes_sends_one_copy<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let a = t.new_actor(&TYPE, json!({})).await;
        for _ in 0..10 {
            let original = failed(t, &a).await;
            let answers = t
                .concurrently(4, |_, peer| {
                    let original = original.clone();
                    async move { peer.enqueue_retry(&original.id, copy_of(&original), true).await.unwrap() }
                })
                .await;
            assert_eq!(answers.iter().flatten().count(), 1, "{answers:?}");
            let copy = t.pending(&a).await.remove(0);
            end(t, &copy, TurnOutcome::Done).await;
            assert!(t.pending(&a).await.is_empty(), "one copy");
        }
    })
    .await
}

/// retry - of an outcome that is gone nothing is sent, and a refused copy leaves no mark
pub async fn retry_of_an_absent_instance_or_outcome_marks_and_sends_nothing<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let original = failed(t, &a).await;
        assert_eq!(store.enqueue_retry(&MessageId::random(), copy_of(&original), true).await.unwrap(), None);
        assert!(t.pending(&a).await.is_empty(), "nothing was sent");
        store.delete(&a, &MessageId::random()).await.unwrap();
        let refused = store.enqueue_retry(&original.id, copy_of(&original), true).await.unwrap();
        assert_eq!(refused, Some(EnqueueResult::NoSuchInstance));
        assert_eq!(unretried(&*store, "").await, [original.id], "it can be retried once the instance is back");
    })
    .await
}

/// retry - the copy keeps the sender of the original, its correlation id, headers and policies, and names the original
/// as its cause; the store gives both back so in the mailbox and in the outcome, and one without a sender stays so
pub async fn retry_the_copy_keeps_the_sender_and_all_that_was_sent_with_the_original<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let system = ActorSystem::builder(Store::from_backend(t.store())).build();
        let (a, sender) = (t.new_actor(&TYPE, json!({})).await, t.new_actor(&TYPE, json!({})).await);
        let sent = |from| OutgoingMessage {
            from,
            correlation_id: Some("c-1".to_owned()),
            headers: [("trace".to_owned(), "t-1".to_owned())].into(),
            retry: Some(RetryPolicy::fixed(3, Duration::from_secs(1))),
            retention: Some(Retention::REMOVE_ON_DONE),
            caused_by: Some(MessageId::random()),
            ..OutgoingMessage::new(a.clone(), "Msg", json!({"n": 1}))
        };
        for from in [Some(sender), Some(a.clone()), None] {
            let original = enqueue_ok(&*t.store(), sent(from.clone())).await;
            end(t, &original, TurnOutcome::Failed("boom".into())).await;
            let by_id = system.retry_message(&original.id).await.unwrap();
            let RetryResult::Accepted(by_id) = by_id else { panic!("not retried: {by_id:?}") };
            end(t, &by_id, TurnOutcome::Failed("again".into())).await;
            let failures = BulkSelection::Filter { prefix: "conformance/".to_owned(), message_type: None };
            assert_eq!(system.bulk_retry(failures).await.unwrap().affected, 1, "the copy that failed");
            let by_filter = t.pending(&a).await.remove(0);
            for (copy, of) in [(&by_id, &original), (&by_filter, &by_id)] {
                let kept = Message {
                    id: copy.id.clone(),
                    seq: copy.seq,
                    deliver_at: copy.deliver_at,
                    caused_by: Some(of.id.clone()),
                    ..original.clone()
                };
                assert_eq!((copy, &copy.from), (&kept, &from));
                assert_ne!(copy.id, of.id);
            }
            let ended = outcome_record(&*t.store(), &by_id.id).await.expect("the outcome is kept");
            assert_eq!(ended.envelope.from, from);
            end(t, &by_filter, TurnOutcome::Done).await;
        }
    })
    .await
}
