//! The counts per type and in total, and the filter of the listings for paused actors (ADR 0137).

use std::collections::BTreeMap;

use serde_json::json;

use crate::address::{ActorAddress, TypeName};
use crate::store::{
    ActorFilter, Backend, Delivery, EnqueueResult, MessageId, OutcomeStatus, OutcomesQuery, OutgoingMessage,
    RemoveTypeResult, RetryUnless, StoreStats, TurnOutcome, TypeStats,
};
use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};

/// Sends a message to `to`, which has no other due one, and ends it as failed.
async fn failed<F: StoreFixture>(t: &Env<F>, to: &ActorAddress) -> MessageId {
    let sent = t.send(to).await;
    let claim = single(t.claim_with(&[to.type_name()], &NODE_A, LONG_LEASE, 10).await);
    assert_eq!(claim.message.id, sent.id);
    t.commit_ok(ending(&claim, TurnOutcome::Failed("boom".into()))).await;
    sent.id
}

/// The counts under `prefix`, after checking them against each other and against the listing of the open failures.
async fn stats(store: &dyn Backend, prefix: &str) -> StoreStats {
    let stats = store.stats(prefix).await.unwrap();
    let sum = |count: fn(&TypeStats) -> u64| stats.types.values().map(count).sum::<u64>();
    let total = [stats.actors, stats.paused, stats.running, stats.pending, stats.due, stats.failed, stats.open_failed];
    let sums =
        [sum(|t| t.actors), sum(|t| t.paused), sum(|t| t.running), sum(|t| t.pending), sum(|t| t.due)].into_iter();
    assert_eq!(total.to_vec(), sums.chain([sum(|t| t.failed), sum(|t| t.open_failed)]).collect::<Vec<_>>());
    assert_eq!(stats.oldest_due, stats.types.values().filter_map(|t| t.oldest_due).min());
    let open = OutcomesQuery::new().prefix(prefix).status(OutcomeStatus::Failed).handled(false);
    assert_eq!(stats.open_failed, store.outcomes(&open).await.unwrap().items.len() as u64);
    stats
}

/// stats - every count is given per type and in total, also for a type that is no longer registered but has failures
pub async fn stats_count_per_type_also_for_one_that_is_no_longer_registered<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        // Its name starts with that of the first type.
        let longer = type_name("conformance.b");
        let a = t.new_actor(&TYPE, json!({})).await;
        let b = t.new_actor(&TYPE, json!({})).await;
        let c = t.new_actor(&longer, json!({})).await;
        let gone = t.new_actor(&OTHER, json!({})).await;

        failed(t, &gone).await;
        let dismissed = failed(t, &gone).await;
        assert_eq!(store.dismiss(std::slice::from_ref(&dismissed)).await.unwrap(), 1);
        store.delete(&gone, &MessageId::random()).await.unwrap();
        assert_eq!(store.remove_type(&OTHER).await.unwrap(), RemoveTypeResult::Removed);

        let retried = failed(t, &a).await;
        let copy = OutgoingMessage::new(a.clone(), "Msg", json!({}));
        let first = match store.enqueue_retry(&retried, copy, RetryUnless::Handled).await.unwrap() {
            Some(EnqueueResult::Enqueued(first)) => first,
            other => panic!("expected a copy, got {other:?}"),
        };
        // The message being handled counts as pending and as due, and so do those of a paused actor.
        assert_eq!(t.claim_with(&[&TYPE], &NODE_A, LONG_LEASE, 10).await.len(), 1);
        assert!(store.set_paused(&b, true).await.unwrap());
        t.send(&b).await;
        t.send_at(&b, Delivery::After(LONG_LEASE)).await;
        // A lease that ran out is no running turn, and nothing of this type is due.
        let expired = t.send(&c).await;
        assert_eq!(t.claim_with(&[&longer], &NODE_B, t.ttl(), 10).await.len(), 1);
        t.expire_lease().await;
        store.cancel(&expired.id).await.unwrap();
        t.send_at(&c, Delivery::After(LONG_LEASE)).await;

        let ours = TypeStats {
            actors: 2,
            paused: 1,
            running: 1,
            pending: 3,
            due: 2,
            oldest_due: Some(first.deliver_at),
            failed: 1,
            open_failed: 0,
        };
        let of_longer = TypeStats { actors: 1, pending: 1, ..TypeStats::default() };
        let of_gone = TypeStats { failed: 2, open_failed: 1, ..TypeStats::default() };
        let types = |of: &[(&TypeName, TypeStats)]| -> BTreeMap<TypeName, TypeStats> {
            of.iter().map(|(name, counts)| ((*name).clone(), *counts)).collect()
        };
        let all = stats(&*store, "").await;
        assert_eq!(all.types, types(&[(&TYPE, ours), (&longer, of_longer), (&OTHER, of_gone)]));
        assert_eq!((all.actors, all.failed, all.open_failed), (3, 3, 1));

        // A prefix without a slash takes more than one type, and one actor counts alone.
        assert_eq!(stats(&*store, "conf").await.types, types(&[(&TYPE, ours), (&longer, of_longer)]));
        assert_eq!(stats(&*store, "conformance/").await.types, types(&[(&TYPE, ours)]));
        assert_eq!(stats(&*store, gone.as_str()).await.types, types(&[(&OTHER, of_gone)]));
        let one = stats(&*store, b.as_str()).await;
        assert_eq!((one.actors, one.paused, one.running, one.pending, one.due), (1, 1, 0, 2, 1));
        assert_eq!(stats(&*store, "nothing/").await, StoreStats::default());
    })
    .await
}

/// paused filter - the listings give the paused actors, or the others, under the prefix and with the labels asked for,
/// in the order and the pages of a listing without it
pub async fn paused_filter_lists_the_paused_actors_or_the_others<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        t.register_type(&TYPE).await;
        t.register_type(&OTHER).await;
        let red = BTreeMap::from([("team".to_owned(), "red".to_owned())]);
        let mut all = Vec::new();
        for n in 0..12 {
            let actor = ActorAddress::of(if n < 8 { &TYPE } else { &OTHER }, &format!("k{n:02}")).unwrap();
            let labels = if n % 2 == 0 { red.clone() } else { BTreeMap::new() };
            store.create_with(&actor, json!({}), None, &labels).await.unwrap();
            if n % 3 == 0 {
                assert!(store.set_paused(&actor, true).await.unwrap());
            }
            all.push(actor);
        }
        // Paused and resumed is not paused.
        store.set_paused(&all[1], true).await.unwrap();
        store.set_paused(&all[1], false).await.unwrap();

        let listed = async |filter: ActorFilter| {
            let mut pages = Vec::new();
            for limit in [1, 2, 100] {
                let (mut found, mut cursor) = (Vec::new(), None);
                loop {
                    let page = store.list(&filter, cursor.as_ref(), limit).await.unwrap();
                    let records = store.list_records(&filter, cursor.as_ref(), limit).await.unwrap();
                    assert_eq!(records.next, page.next);
                    assert!(records.items.iter().all(|r| filter.paused.is_none_or(|paused| paused == r.paused)));
                    assert!(records.items.iter().map(|r| &r.address).eq(&page.items));
                    found.extend(page.items);
                    cursor = page.next;
                    if cursor.is_none() {
                        break;
                    }
                }
                pages.push(found);
            }
            assert!(pages.iter().all(|found| *found == pages[0]), "{filter:?}: {pages:?}");
            pages.swap_remove(0)
        };
        let of = |wanted: &[usize]| wanted.iter().map(|n| all[*n].clone()).collect::<Vec<_>>();
        let any = ActorFilter::new;
        assert_eq!(listed(any()).await, all);
        assert_eq!(listed(any().paused(true)).await, of(&[0, 3, 6, 9]));
        assert_eq!(listed(any().paused(false)).await, of(&[1, 2, 4, 5, 7, 8, 10, 11]));
        assert_eq!(listed(ActorFilter::prefix("other/").paused(true)).await, of(&[9]));
        assert_eq!(listed(ActorFilter::prefix("other/").paused(false)).await, of(&[8, 10, 11]));
        assert_eq!(listed(any().label("team", "red").paused(true)).await, of(&[0, 6]));
        assert_eq!(listed(any().label("team", "red").paused(false)).await, of(&[2, 4, 8, 10]));
        assert!(listed(ActorFilter::prefix("nothing/").paused(true)).await.is_empty());
    })
    .await
}
