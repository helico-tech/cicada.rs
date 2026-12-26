//! An operator's retry: the copy, and the mark on the failed outcome that keeps a retry by filter from sending it twice.

use crate::ActorSystem;
use crate::address::ActorAddress;
use crate::prelude::*;
use crate::runtime::{FailureSelection, RetryResult};
use crate::store::{
    Backend, CommitRequest, CommitResult, EnqueueResult, Message, MessageId, OutcomeRecord, OutcomeStatus,
    OutcomesQuery, OutgoingMessage, RetryUnless, Store, TurnOutcome,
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
    match store.enqueue_retry(&original.id, copy_of(original), RetryUnless::Handled).await.unwrap() {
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

/// The open failures under `prefix`, read in pages of one.
async fn open(store: &dyn Backend, prefix: &str) -> Vec<MessageId> {
    let mut query = OutcomesQuery::new().prefix(prefix).status(OutcomeStatus::Failed).handled(false).limit(1);
    let mut ids = Vec::new();
    loop {
        let page = store.outcomes(&query).await.unwrap();
        ids.extend(page.items.into_iter().map(|o| o.message_id));
        query.cursor = page.next;
        if query.cursor.is_none() {
            return ids;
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

/// retry - a marked failure leaves the listing of open ones for good, a copy that failed again enters it, and the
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
        assert_eq!(open(&*store, "").await.len(), 3, "only failures");
        assert!(open(&*store, "other/").await.is_empty(), "only under the prefix");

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
        let mut left = open(&*store, "conformance/").await;
        expected.sort();
        left.sort();
        assert_eq!(left, expected, "the one never retried and the copy that failed again");

        for original in [&first, &second] {
            assert_eq!(store.enqueue_retry(&original.id, copy_of(original), RetryUnless::Handled).await.unwrap(), None);
        }
        assert!(t.pending(&a).await.is_empty(), "nothing was sent");
        let again = store.enqueue_retry(&first.id, copy_of(&first), RetryUnless::Never).await.unwrap();
        assert_matches!(again, Some(EnqueueResult::Enqueued(_)), "without once a marked one is sent again");
        assert_eq!(open(&*store, "").await.len(), 2, "and stays marked");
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
                    async move { peer.enqueue_retry(&original.id, copy_of(&original), RetryUnless::Handled).await.unwrap() }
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
        assert_eq!(
            store.enqueue_retry(&MessageId::random(), copy_of(&original), RetryUnless::Handled).await.unwrap(),
            None
        );
        assert!(t.pending(&a).await.is_empty(), "nothing was sent");
        store.delete(&a, &MessageId::random()).await.unwrap();
        let refused = store.enqueue_retry(&original.id, copy_of(&original), RetryUnless::Handled).await.unwrap();
        assert_eq!(refused, Some(EnqueueResult::NoSuchInstance));
        assert_eq!(open(&*store, "").await, [original.id], "it can be retried once the instance is back");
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
            let failures = FailureSelection::Matching(OutcomesQuery::new().prefix("conformance/"));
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

/// retry - a dismissal marks each visible failure once and nothing else; it takes the failure from the open ones, and
/// its id still catches duplicates
pub async fn retry_a_dismissal_marks_visible_failures_once_and_keeps_their_ids<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let (first, second, retried) = (failed(t, &a).await, failed(t, &a).await, failed(t, &a).await);
        let copy = retry(&*store, &retried).await;
        end(t, &copy, TurnOutcome::Cancelled).await;
        let done = t.send(&a).await;
        end(t, &done, TurnOutcome::Done).await;
        let gone = OutgoingMessage {
            retention: Some(Retention::REMOVE_ON_FAILED),
            ..OutgoingMessage::new(a.clone(), "Msg", json!({}))
        };
        let gone = enqueue_ok(&*store, gone).await;
        end(t, &gone, TurnOutcome::Failed("boom".into())).await;
        let pending = t.send(&a).await;

        assert_eq!(store.dismiss(&[]).await.unwrap(), 0);
        let other = [&copy.id, &done.id, &gone.id, &pending.id, &MessageId::random()].map(Clone::clone);
        assert_eq!(store.dismiss(&other).await.unwrap(), 0, "no failure, or none that can be seen");
        assert_eq!(outcome_record(&*store, &copy.id).await.unwrap().dismissed_at, None);
        let before = outcome_record(&*store, &first.id).await.unwrap();
        let ids = [&first.id, &pending.id, &first.id, &retried.id].map(Clone::clone);
        assert_eq!(store.dismiss(&ids).await.unwrap(), 2, "each once, also one that was retried");
        if t.fixture.supports_reopen() {
            t.reopen().await;
        }
        let store = t.store();
        let marked = outcome_record(&*store, &first.id).await.unwrap();
        let at = marked.dismissed_at.expect("marked");
        assert!(at >= before.finished_at, "{at}");
        assert_eq!(marked, OutcomeRecord { dismissed_at: Some(at), ..before }, "and nothing else changed");
        assert_eq!(store.dismiss(&ids).await.unwrap(), 0, "dismissed before");
        assert_eq!(outcome_record(&*store, &first.id).await.unwrap().dismissed_at, Some(at), "the first time stays");
        assert_eq!(open(&*store, "").await, [second.id], "the other one stays open");

        let again = OutgoingMessage { id: first.id.clone(), ..copy_of(&first) };
        assert_matches!(store.enqueue(again).await.unwrap(), EnqueueResult::Duplicate(_));
    })
    .await
}

/// retry - of a dismissed failure a retry by filter sends nothing, one by id or once does
pub async fn retry_a_dismissed_failure_is_sent_again_by_its_id_only<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        for unless in [RetryUnless::Never, RetryUnless::Retried] {
            let original = failed(t, &a).await;
            assert_eq!(store.dismiss(std::slice::from_ref(&original.id)).await.unwrap(), 1);
            let refused = store.enqueue_retry(&original.id, copy_of(&original), RetryUnless::Handled).await.unwrap();
            assert_eq!(refused, None);
            assert!(t.pending(&a).await.is_empty(), "nothing was sent");
            let sent = store.enqueue_retry(&original.id, copy_of(&original), unless).await.unwrap();
            let Some(EnqueueResult::Enqueued(copy)) = sent else { panic!("{unless:?}: {sent:?}") };
            let marked = outcome_record(&*store, &original.id).await.unwrap();
            assert!(marked.dismissed_at.is_some(), "{unless:?}");
            assert_eq!(marked.retried_by.as_ref(), Some(&copy.id), "{unless:?}");
            end(t, &copy, TurnOutcome::Done).await;
        }
    })
    .await
}

/// retry - a commit that sends failed messages again marks them with the copies; only failures, and only when it goes
/// through
pub async fn retry_a_commit_marks_the_failures_it_sends_again<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let (a, letters) = (t.new_actor(&TYPE, json!({})).await, t.new_actor(&TYPE, json!({})).await);
        let (failure, dismissed) = (failed(t, &a).await, failed(t, &a).await);
        assert_eq!(store.dismiss(std::slice::from_ref(&dismissed.id)).await.unwrap(), 1);
        let cancelled = t.send(&a).await;
        end(t, &cancelled, TurnOutcome::Cancelled).await;

        t.send(&letters).await;
        let c = t.claim_one_long().await;
        let copies: Vec<_> = [&failure, &dismissed, &cancelled].map(copy_of).into();
        let retried = [&failure, &dismissed, &cancelled].map(|m| m.id.clone()).into_iter();
        let retried = retried.zip(copies.iter().map(|copy| copy.id.clone())).collect();
        let request = CommitRequest { sends: copies.clone(), retried, ..ending(&c, TurnOutcome::Done) };
        let late = CommitRequest { epoch: c.epoch + 1, ..request.clone() };
        assert_eq!(store.commit(late).await.unwrap(), CommitResult::LeaseLost);
        let absent = OutgoingMessage::new(ActorAddress::parse("conformance/nobody").unwrap(), "Msg", json!({}));
        let sends = [&copies[..], &[absent]].concat();
        let refused = store.commit(CommitRequest { sends, ..request.clone() }).await.unwrap();
        assert_matches!(refused, CommitResult::Rejected(_));
        assert_eq!(open(&*store, "").await, std::slice::from_ref(&failure.id), "a commit that fails marks nothing");

        t.commit_ok(request).await;
        for (original, copy) in [(&failure, &copies[0]), (&dismissed, &copies[1])] {
            let marked = outcome_record(&*store, &original.id).await.unwrap();
            assert_eq!(marked.retried_by.as_ref(), Some(&copy.id));
        }
        assert_eq!(outcome_record(&*store, &cancelled.id).await.unwrap().retried_by, None, "no failure");
        assert!(open(&*store, "").await.is_empty());
        assert_eq!(t.pending(&a).await.len(), 3);
    })
    .await
}

/// retry - nodes that dismiss and retry the same failures at the same time: each failure is dismissed once and sent at
/// most once, and one that was not sent had been dismissed before
pub async fn retry_dismissals_and_retries_racing_from_many_nodes_each_mark_once<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let a = t.new_actor(&TYPE, json!({})).await;
        for _ in 0..10 {
            let originals = [failed(t, &a).await, failed(t, &a).await, failed(t, &a).await];
            let answers = t
                .concurrently(4, |node, peer| {
                    let mut originals = originals.clone();
                    if node >= 2 {
                        originals.reverse(); // the locks in another order
                    }
                    async move {
                        if node % 2 == 0 {
                            let ids = originals.map(|m| m.id);
                            return (peer.dismiss(&ids).await.unwrap(), Vec::new());
                        }
                        let mut sent = Vec::new();
                        for original in &originals {
                            let copy = copy_of(original);
                            let id = copy.id.clone();
                            let answer = peer.enqueue_retry(&original.id, copy, RetryUnless::Handled).await.unwrap();
                            if answer.is_some() {
                                sent.push((original.id.clone(), id));
                            }
                        }
                        (0, sent)
                    }
                })
                .await;
            assert_eq!(answers.iter().map(|(dismissed, _)| dismissed).sum::<u64>(), 3, "{answers:?}");
            let sent: Vec<_> = answers.into_iter().flat_map(|(_, sent)| sent).collect();
            let store = t.store();
            for original in &originals {
                let copies: Vec<_> = sent.iter().filter(|(of, _)| *of == original.id).map(|(_, copy)| copy).collect();
                assert!(copies.len() <= 1, "{copies:?}");
                let marked = outcome_record(&*store, &original.id).await.unwrap();
                assert!(marked.dismissed_at.is_some());
                assert_eq!(marked.retried_by.as_ref(), copies.first().copied());
            }
            assert_eq!(t.pending(&a).await.len(), sent.len(), "every copy is there once");
            for copy in t.pending(&a).await {
                end(t, &copy, TurnOutcome::Done).await;
            }
            assert!(open(&*store, "").await.is_empty());
        }
    })
    .await
}
