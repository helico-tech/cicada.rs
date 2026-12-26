//! What the views of flow runs read: whether each of many instances has a turn before it, and many snapshots at once.

use serde_json::json;

use crate::address::ActorAddress;
use crate::store::{
    Backend, CancelResult, DeleteResult, Delivery, EndedWake, EnqueueResult, MessageId, NextTurn, NextTurnOf,
    OutcomeStatus, OutgoingMessage, PendingWake, RetryUnless, TurnOutcome,
};
use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::FixtureFactory;
use crate::tests::conformance::s1_to_s10::{RETENTION_TICKS, tick_retention};

/// The message types that start a turn worth waiting for in these cases.
const WAKES: [&str; 2] = ["Go", "Stop"];

/// The question about `actor`, whose newest `Go` or `Stop` counts once neither waits.
fn of(actor: &ActorAddress) -> NextTurnOf {
    NextTurnOf { actor: actor.clone(), wakes: &WAKES, ends: &WAKES }
}

/// The answer about one instance.
async fn next(store: &dyn Backend, actor: &ActorAddress) -> Option<NextTurn> {
    store.next_turns(&[of(actor)]).await.unwrap().remove(actor)
}

fn go(to: &ActorAddress) -> OutgoingMessage {
    OutgoingMessage::new(to.clone(), "Go", json!({}))
}

/// next turns - each instance gets its version, its pause, its running turn and its first message that wakes it
pub async fn next_turns_tell_what_waits_in_the_mailbox_of_each_instance<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let quiet = t.new_actor(&TYPE, json!({})).await;
        let version = store.get(&quiet).await.unwrap().unwrap().version;
        let nothing = NextTurn { version, paused: false, running: false, wake: None, ended: None };
        assert_eq!(next(&*store, &quiet).await, Some(nothing.clone()));

        // A message of another type is no turn worth waiting for, and the earliest of the asked types counts.
        t.send_at(&quiet, Delivery::After(LONG_LEASE)).await;
        assert_eq!(next(&*store, &quiet).await, Some(nothing.clone()));
        let later = |ty: &str, hours: u32| OutgoingMessage {
            delivery: Delivery::After(LONG_LEASE * hours),
            ..OutgoingMessage::new(quiet.clone(), ty, json!({}))
        };
        let stop = enqueue_ok(&*store, later("Stop", 3)).await;
        let first = enqueue_ok(&*store, later("Go", 2)).await;
        let due = |at| Some(PendingWake { deliver_at: at, failures: 0, last_error: None });
        let expected = NextTurn { wake: due(first.deliver_at), ..nothing.clone() };
        assert_eq!(next(&*store, &quiet).await, Some(expected));
        assert_matches!(store.cancel(&first.id).await.unwrap(), CancelResult::Cancelled(_));
        let expected = NextTurn { wake: due(stop.deliver_at), ..nothing.clone() };
        assert_eq!(next(&*store, &quiet).await, Some(expected), "one that waits hides those that ended");
        let only_go = NextTurnOf { wakes: &["Go"], ends: &[], ..of(&quiet) };
        assert_eq!(store.next_turns(&[only_go]).await.unwrap()[&quiet], nothing, "nothing it did not ask for");

        // The turn that runs, its failure that is tried again, and the pause.
        let failing = t.new_actor(&OTHER, json!({})).await;
        let sent = enqueue_ok(&*store, go(&failing)).await;
        let claim = single(t.claim_with(&[&OTHER], &NODE_A, LONG_LEASE, 10).await);
        let running = next(&*store, &failing).await.unwrap();
        assert!(running.running && running.wake == due(sent.deliver_at), "{running:?}");
        let again = TurnOutcome::Rescheduled { delivery: Delivery::Now, error: "not yet".into() };
        t.commit_ok(ending(&claim, again)).await;
        assert!(store.set_paused(&failing, true).await.unwrap());
        let retried = next(&*store, &failing).await.unwrap();
        assert!(retried.paused && !retried.running && retried.ended.is_none(), "{retried:?}");
        let wake = retried.wake.unwrap();
        assert_eq!((wake.failures, wake.last_error.as_deref()), (1, Some("not yet")));

        // Many in one call, the absent one left out.
        let absent = address("conformance/absent");
        let all = store.next_turns(&[of(&failing), of(&absent), of(&quiet)]).await.unwrap();
        assert_eq!(all.into_keys().collect::<Vec<_>>(), {
            let mut both = vec![failing, quiet];
            both.sort();
            both
        });
        assert!(store.next_turns(&[]).await.unwrap().is_empty());
    })
    .await
}

/// next turns - without a message that waits, the newest outcome of the first type that has one tells how it ended,
/// until its retention
pub async fn next_turns_tell_how_the_newest_message_ended<B: FixtureFactory>(backend: &B) {
    let retention = tick_retention(backend);
    store_test_with(backend, retention, DEFAULT_TIMEOUT, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({"n": 0})).await;
        let first = enqueue_ok(&*store, go(&a)).await;
        t.commit_ok(ending(&t.claim_one_long().await, TurnOutcome::Failed("boom".into()))).await;
        let finished_at = outcome_record(&*store, &first.id).await.unwrap().finished_at;
        let failed = EndedWake {
            message: first.id.clone(),
            status: OutcomeStatus::Failed,
            error: Some("boom".into()),
            finished_at,
            retried: false,
        };
        assert_eq!(next(&*store, &a).await.unwrap().ended, Some(failed.clone()));

        // One of another type that ends later does not count; the copy of a retry does, as it is newer. Two that end at
        // one moment count in the order they were sent.
        t.send(&a).await;
        t.commit_ok(done(&t.claim_one_long().await)).await;
        assert_eq!(next(&*store, &a).await.unwrap().ended, Some(failed.clone()));
        let copy = store.enqueue_retry(&first.id, go(&a), RetryUnless::Handled).await.unwrap();
        assert_matches!(copy, Some(EnqueueResult::Enqueued(_)));
        assert_eq!(next(&*store, &a).await.unwrap().ended, None, "the copy waits");
        let last = enqueue_ok(&*store, go(&a)).await;
        assert_eq!(store.purge(&a).await.unwrap(), Some(2));
        let ended = next(&*store, &a).await.unwrap().ended.unwrap();
        assert_eq!((&ended.message, ended.status, ended.error), (&last.id, OutcomeStatus::Purged, None));

        // The first type that has an outcome wins, however old.
        let stop = enqueue_ok(&*store, OutgoingMessage::new(a.clone(), "Stop", json!({}))).await;
        assert_matches!(store.cancel(&stop.id).await.unwrap(), CancelResult::Cancelled(_));
        let in_order = |ends| NextTurnOf { ends, ..of(&a) };
        for (ends, expected) in [(&["Go", "Stop"], &last.id), (&["Stop", "Go"], &stop.id), (&["None", "Go"], &last.id)]
        {
            let ended = store.next_turns(&[in_order(ends)]).await.unwrap()[&a].ended.clone();
            assert_eq!(ended.unwrap().message, *expected, "{ends:?}");
        }
        // Without its copy, the mark of a retry is all that is left of it.
        let marked = t.new_actor(&TYPE, json!({})).await;
        let original = enqueue_ok(&*store, go(&marked)).await;
        assert_matches!(store.cancel(&original.id).await.unwrap(), CancelResult::Cancelled(_));
        store
            .enqueue_retry(&original.id, OutgoingMessage::new(marked.clone(), "Stop", json!({})), RetryUnless::Handled)
            .await
            .unwrap();
        let only_go = NextTurnOf { wakes: &["Go"], ends: &["Go"], ..of(&marked) };
        let ended = store.next_turns(&[only_go]).await.unwrap()[&marked].ended.clone().unwrap();
        assert!(ended.retried && ended.message == original.id, "{ended:?}");

        // An instance created again has no part in the messages of the one before it.
        assert_matches!(store.delete(&marked, &MessageId::random()).await.unwrap(), DeleteResult::Deleted { .. });
        t.advance_ticks(1).await;
        t.new_actor_named(&TYPE, marked.key(), json!({})).await;
        assert_eq!(next(&*store, &marked).await.unwrap().ended, None);

        t.advance_ticks(RETENTION_TICKS + 1).await;
        assert_eq!(next(&*store, &a).await.unwrap().ended, None);
    })
    .await
}

/// next turns - the pending and the finished messages of another instance never count
pub async fn next_turns_leave_out_the_messages_of_another_instance<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let (mine, other) = (t.new_actor(&TYPE, json!({})).await, t.new_actor(&TYPE, json!({})).await);
        let cancelled = enqueue_ok(&*store, go(&other)).await;
        assert_matches!(store.cancel(&cancelled.id).await.unwrap(), CancelResult::Cancelled(_));
        let nothing = next(&*store, &mine).await.unwrap();
        assert!(nothing.wake.is_none() && nothing.ended.is_none(), "{nothing:?}");
        assert_eq!(next(&*store, &other).await.unwrap().ended.unwrap().message, cancelled.id);
        enqueue_ok(&*store, go(&other)).await;
        let all = store.next_turns(&[of(&mine), of(&other)]).await.unwrap();
        assert_eq!(all[&mine], nothing);
        assert!(all[&other].wake.is_some());
    })
    .await
}

/// instances - many instances are read at once by address, those that exist
pub async fn instances_get_many_returns_the_snapshots_get_returns_and_leaves_out_the_absent<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({"n": 1})).await;
        let b = t.new_actor(&OTHER, json!({"n": 2})).await;
        t.new_actor(&TYPE, json!({"n": 3})).await;
        let mut read = store.get_many(&[b.clone(), address("conformance/absent"), a.clone()]).await.unwrap();
        read.sort_by(|x, y| x.address.cmp(&y.address));
        let mut one_by_one = vec![store.get(&a).await.unwrap().unwrap(), store.get(&b).await.unwrap().unwrap()];
        one_by_one.sort_by(|x, y| x.address.cmp(&y.address));
        assert_eq!(read, one_by_one);
        assert!(store.get_many(&[]).await.unwrap().is_empty());
    })
    .await
}
