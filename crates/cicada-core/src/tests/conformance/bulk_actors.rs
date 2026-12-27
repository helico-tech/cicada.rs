//! Pausing, resuming and deleting many actors in one call (ADR 0144): which ones it takes, how many it counts, and
//! whether more are left.

use std::collections::BTreeMap;

use serde_json::json;

use crate::address::ActorAddress;
use crate::runtime::{ActorSystem, BulkResult, OpError};
use crate::store::{
    ActorCreate, ActorFilter, ActorSelection, Backend, CommitRequest, CreateResult, OutcomeStatus, RemoveTypeResult,
    Store, StoreError,
};

use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};

/// The actors under `prefix`.
fn under(prefix: &str) -> ActorSelection {
    ActorSelection::Matching(ActorFilter::prefix(prefix))
}

/// Creates the instance of [`TYPE`] with `key`, with the label `team` when it is not empty.
async fn actor_of<F: StoreFixture>(t: &Env<F>, key: &str, team: &str) -> ActorAddress {
    t.register_type(&TYPE).await;
    let address = ActorAddress::of(&TYPE, key).expect("a valid address");
    let labels = BTreeMap::from([("team".to_owned(), team.to_owned())]);
    let labels = if team.is_empty() { BTreeMap::new() } else { labels };
    assert_eq!(t.store().create_with(&address, json!({}), None, &labels).await.unwrap(), CreateResult::Created);
    address
}

/// The keys of the paused actors.
async fn paused(store: &dyn Backend) -> Vec<String> {
    let page = store.list(&ActorFilter::new().paused(true), None, 1000).await.unwrap();
    page.items.iter().map(|a| a.key().to_owned()).collect()
}

/// Lets a turn of `parent` create `child` below it.
async fn give_birth<F: StoreFixture>(t: &Env<F>, parent: &ActorAddress, child: &ActorAddress) {
    t.send(parent).await;
    let claim = t.claim_one_long_node(&NODE_A).await;
    assert_eq!(&claim.actor, parent);
    let create =
        ActorCreate { address: child.clone(), state: json!({}), child: true, pinned_to: None, labels: BTreeMap::new() };
    t.commit_ok(CommitRequest { creates: vec![create], ..done(&claim) }).await;
}

/// bulk pause - it holds the actors under the prefix that have the labels, and counts those it changed; a resume lets
/// their messages run again
pub async fn bulk_pause_holds_what_the_filter_takes_and_a_resume_releases_it<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let mut sent = Vec::new();
        for (key, team) in [("acme-1", "red"), ("acme-2", "blue"), ("acme-3", "red"), ("bolt-1", "red")] {
            sent.push(t.send(&actor_of(t, key, team).await).await);
        }
        t.new_actor_named(&OTHER, "acme-1", json!({})).await;
        let red = || ActorSelection::Matching(ActorFilter::prefix("conformance/acme-").label("team", "red"));
        assert!(store.set_paused(&address("conformance/acme-1"), true).await.unwrap());
        let before = store.get(&address("conformance/acme-1")).await.unwrap();

        assert_eq!(store.set_paused_many(&red(), true, 10).await.unwrap(), (1, false), "one was paused already");
        assert_eq!(paused(&*store).await, ["acme-1", "acme-3"]);
        assert_eq!(store.get(&address("conformance/acme-1")).await.unwrap(), before);
        assert_eq!(store.set_paused_many(&red(), true, 10).await.unwrap(), (0, false));
        assert_eq!(store.set_paused_many(&under("conformance/none"), true, 10).await.unwrap(), (0, false));
        let claims = t.claim_with(&[&TYPE], &NODE_A, LONG_LEASE, 10).await;
        let mut ran: Vec<_> = claims.iter().map(|c| c.actor.key()).collect();
        ran.sort_unstable();
        assert_eq!(ran, ["acme-2", "bolt-1"]);

        let labelled = ActorSelection::Matching(ActorFilter::new().label("team", "red"));
        assert_eq!(store.set_paused_many(&labelled, false, 10).await.unwrap(), (2, false), "labels alone");
        assert!(paused(&*store).await.is_empty());
        let claims = t.claim_with(&[&TYPE], &NODE_A, LONG_LEASE, 10).await;
        let mut ran: Vec<_> = claims.into_iter().map(|c| c.message.id).collect();
        ran.sort_unstable();
        let mut held = vec![sent[0].id.clone(), sent[2].id.clone()];
        held.sort_unstable();
        assert_eq!(ran, held, "the messages that waited");
    })
    .await
}

/// bulk pause - by addresses it skips one that does not exist, counts a repeated one once, and leaves the others alone
pub async fn bulk_pause_by_addresses_skips_the_absent_and_counts_once<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let (a, b) = (actor_of(t, "a", "").await, actor_of(t, "b", "").await);
        actor_of(t, "c", "").await;
        let absent = address("conformance/absent");
        let these = ActorSelection::Addresses(vec![b.clone(), absent.clone(), a.clone(), b.clone()]);
        assert_eq!(store.set_paused_many(&these, true, 10).await.unwrap(), (2, false));
        assert_eq!(paused(&*store).await, ["a", "b"]);
        assert_eq!(store.get(&absent).await.unwrap(), None);
        let one = ActorSelection::Addresses(vec![b]);
        assert_eq!(store.set_paused_many(&one, false, 10).await.unwrap(), (1, false));
        assert_eq!(paused(&*store).await, ["a"]);
        assert_eq!(store.set_paused_many(&these, false, 10).await.unwrap(), (1, false), "the other runs already");
    })
    .await
}

/// bulk pause - the first ones in address order up to the limit, and more as long as one is left; the call repeated
/// goes on behind them
pub async fn bulk_pause_stops_at_its_limit_and_goes_on_when_it_is_repeated<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        for key in ["e", "b", "d", "a", "c", "f"] {
            actor_of(t, key, "").await;
        }
        let all = under("conformance/");
        assert_eq!(store.set_paused_many(&all, true, 4).await.unwrap(), (4, true));
        assert_eq!(paused(&*store).await, ["a", "b", "c", "d"]);
        assert_eq!(store.set_paused_many(&all, true, 2).await.unwrap(), (2, false), "exactly the rest");
        for left in [5, 4, 3, 2, 1, 0] {
            assert_eq!(store.set_paused_many(&all, false, 1).await.unwrap(), (1, left > 0));
            assert_eq!(paused(&*store).await.len(), left);
        }
        let refused = store.set_paused_many(&all, true, 0).await;
        assert!(matches!(refused, Err(StoreError::Invalid(_))), "{refused:?}");
    })
    .await
}

/// bulk pause - a parent and its child in one call are both held, each by itself: a pause of the parent holds no child
pub async fn bulk_pause_of_a_parent_and_its_child_holds_each_by_itself<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let (parent, child) = (actor_of(t, "tree", "").await, address("conformance/tree-child"));
        give_birth(t, &parent, &child).await;
        let family = under("conformance/tree");
        assert_eq!(store.set_paused_many(&family, true, 10).await.unwrap(), (2, false));
        assert_eq!(paused(&*store).await, ["tree", "tree-child"]);
        let only = ActorSelection::Addresses(vec![parent]);
        assert_eq!(store.set_paused_many(&only, false, 10).await.unwrap(), (1, false));
        assert_eq!(paused(&*store).await, ["tree-child"]);
    })
    .await
}

/// bulk pause - a running turn finishes, as after the pause of one actor
pub async fn bulk_pause_lets_a_running_turn_finish<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let a = actor_of(t, "a", "").await;
        let (running, waiting) = (t.send(&a).await, t.send(&a).await);
        let claim = t.claim_one_long().await;
        assert_eq!(t.store().set_paused_many(&under("conformance/"), true, 10).await.unwrap(), (1, false));
        t.commit_ok(done(&claim)).await;
        let ended = outcome_record(&*t.store(), &running.id).await.expect("ended");
        assert_eq!(ended.status, OutcomeStatus::Done);
        assert!(t.claim_with(&[&TYPE], &NODE_A, LONG_LEASE, 10).await.is_empty());
        assert_eq!(t.pending(&a).await, [waiting]);
    })
    .await
}

/// bulk pause - of many calls at once each actor counts for one of them, and none is left out
pub async fn bulk_pause_of_many_at_once_counts_each_actor_once<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        for n in 0..12 {
            actor_of(t, &format!("a{n:02}"), "").await;
        }
        let did = t
            .concurrently(8, |_, store| async move {
                store.set_paused_many(&under("conformance/"), true, 3).await.unwrap().0
            })
            .await;
        assert_eq!(did.iter().sum::<u64>(), 12, "{did:?}");
        assert_eq!(paused(&*t.store()).await.len(), 12);
    })
    .await
}

/// bulk delete - a parent and its child in one page: the child goes with its parent and is not counted, whichever
/// comes first in the page; a child outside the filter goes too, and everything else stays
pub async fn bulk_delete_takes_a_parent_and_its_child_in_one_page<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let system = ActorSystem::builder(Store::from_backend(t.store())).build();
        let parent = actor_of(t, "x-tree", "").await;
        for child in ["conformance/x-tree-1", "conformance/y"] {
            give_birth(t, &parent, &address(child)).await;
        }
        // This child comes before its parent, so it is deleted by itself.
        let late = actor_of(t, "x-z", "").await;
        give_birth(t, &late, &address("conformance/x-a")).await;
        actor_of(t, "z", "").await;

        let waiting = t.send(&address("conformance/x-tree-1")).await;
        let did = system.bulk_delete_actors(under("conformance/x-")).await.unwrap();
        assert_eq!(did, BulkResult { affected: 3, more: false }, "x-a, x-tree and x-z");
        let left = store.list(&ActorFilter::new(), None, 10).await.unwrap().items;
        assert_eq!(left, [address("conformance/z")]);
        let outcome = outcome_record(&*store, &waiting.id).await.expect("ended");
        assert_eq!(outcome.status, OutcomeStatus::Purged);
        let again = system.bulk_delete_actors(under("conformance/x-")).await.unwrap();
        assert_eq!(again, BulkResult { affected: 0, more: false });
    })
    .await
}

/// bulk delete - by addresses it skips the absent ones, and by labels it takes only those that have them; an empty
/// selection deletes nothing
pub async fn bulk_delete_by_addresses_or_labels_leaves_the_others<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let system = ActorSystem::builder(Store::from_backend(t.store())).build();
        for (key, team) in [("a", "red"), ("b", "blue"), ("c", "red"), ("d", "")] {
            actor_of(t, key, team).await;
        }
        for nothing in [under(""), ActorSelection::Addresses(vec![])] {
            let refused = system.bulk_delete_actors(nothing).await;
            assert!(matches!(refused, Err(OpError::Invalid(_))), "{refused:?}");
        }
        let these = vec![address("conformance/d"), address("conformance/absent"), address("conformance/d")];
        let did = system.bulk_delete_actors(ActorSelection::Addresses(these)).await.unwrap();
        assert_eq!(did, BulkResult { affected: 1, more: false });
        let red = ActorSelection::Matching(ActorFilter::new().label("team", "red"));
        assert_eq!(system.bulk_delete_actors(red).await.unwrap(), BulkResult { affected: 2, more: false });
        assert_eq!(t.store().list(&ActorFilter::new(), None, 10).await.unwrap().items, [address("conformance/b")]);
        assert_eq!(t.store().remove_type(&TYPE).await.unwrap(), RemoveTypeResult::InUse);
        assert_eq!(system.bulk_delete_actors(under("conformance/")).await.unwrap().affected, 1);
        assert_eq!(t.store().remove_type(&TYPE).await.unwrap(), RemoveTypeResult::Removed);
    })
    .await
}
