//! The replace of a state from outside a turn (ADR 0143): what it writes and keeps, each refusal, and what becomes of a
//! turn whose lease ran out before it.

use std::collections::BTreeMap;

use serde_json::json;

use crate::store::{
    ActorCreate, ActorRecord, CommitRequest, CommitResult, MessageStatus, RenewResult, ReplaceStateResult, StateChange,
};

use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::FixtureFactory;

/// replace state - the state is the new one and the version one higher; everything else of the instance, its mailbox
/// and its children stay, and the next turn reads the new state
pub async fn replace_state_writes_the_state_and_the_next_version_and_keeps_everything_else<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let parent = t.new_actor(&OTHER, json!({})).await;
        t.send(&parent).await;
        let claim = t.claim_one_types(&[&OTHER]).await;
        t.register_type(&TYPE).await;
        let a = address("conformance/repaired");
        let create = ActorCreate {
            address: a.clone(),
            state: json!({"n": 0}),
            child: true,
            pinned_to: Some(NODE_A.clone()),
            labels: BTreeMap::from([("team".to_owned(), "red".to_owned())]),
        };
        t.commit_ok(CommitRequest { creates: vec![create], ..done(&claim) }).await;
        t.send(&a).await;
        let claim = t.claim_one_node(&NODE_A).await;
        let b = address("conformance/child");
        let child =
            ActorCreate { address: b.clone(), state: json!({}), child: true, pinned_to: None, labels: BTreeMap::new() };
        t.commit_ok(CommitRequest { creates: vec![child], ..done(&claim) }).await;
        assert!(store.set_paused(&a, true).await.unwrap());
        let waiting = [t.send(&a).await, t.send(&a).await];
        let before = store.get(&a).await.unwrap().expect("there");
        assert!(before.last_turn_at.is_some() && before.paused && before.parent.is_some());

        t.advance_ticks(1).await;
        let replaced = store.replace_state(&a, json!({"n": 7, "text": "é"}), before.version).await.unwrap();
        let after = ActorRecord { state: json!({"n": 7, "text": "é"}), version: before.version + 1, ..before.clone() };
        assert_eq!(replaced, ReplaceStateResult::Replaced(after.clone()));
        assert_eq!(store.get(&a).await.unwrap(), Some(after.clone()));
        assert_eq!(t.pending(&a).await, waiting, "the mailbox stays as it was");
        assert_eq!(store.children(&a, None, 10).await.unwrap().items, [b]);

        assert!(store.set_paused(&a, false).await.unwrap());
        let claim = t.claim_one_node(&NODE_A).await;
        assert_eq!((claim.state, claim.version), (after.state, after.version), "the next turn reads the new state");
        assert_eq!((claim.message.id, claim.message.lost_claims), (waiting[0].id.clone(), 0));
    })
    .await
}

/// replace state - an absent instance, a running turn (whatever the version) and another version are refused, in that
/// order, and nothing is written; the running turn commits
pub async fn replace_state_refuses_an_absent_instance_a_running_turn_and_another_version<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({"n": 0})).await;
        let absent = store.replace_state(&address("conformance/absent"), json!({}), 0).await.unwrap();
        assert_eq!(absent, ReplaceStateResult::NoSuchInstance);
        assert_eq!(store.get(&address("conformance/absent")).await.unwrap(), None, "a replace creates nothing");

        t.send(&a).await;
        let claim = t.claim_one_long().await;
        for version in [0, 5] {
            let running = store.replace_state(&a, json!({"n": 9}), version).await.unwrap();
            assert_eq!(running, ReplaceStateResult::TurnRunning);
        }
        t.commit_ok(CommitRequest { state: StateChange::NewState(json!({"n": 1})), ..done(&claim) }).await;

        for version in [-1, 0, 2, i64::MAX] {
            let changed = store.replace_state(&a, json!({"n": 9}), version).await.unwrap();
            assert_eq!(changed, ReplaceStateResult::VersionChanged(1), "expected {version}");
        }
        let record = store.get(&a).await.unwrap().expect("there");
        assert_eq!((record.state, record.version), (json!({"n": 1}), 1));
    })
    .await
}

/// replace state - a turn whose lease ran out can neither commit nor renew after it; its message stays, and its claim
/// is lost, once
pub async fn replace_state_a_turn_whose_lease_ran_out_cannot_commit_over_it_and_its_claim_is_lost<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({"n": 0})).await;
        let m = t.send(&a).await;
        let stale = t.claim_one_expired(&NODE_A).await;
        assert!(matches!(store.replace_state(&a, json!({"n": 7}), 0).await.unwrap(), ReplaceStateResult::Replaced(_)));

        let late = CommitRequest { state: StateChange::NewState(json!({"n": 1})), ..done(&stale) };
        assert_eq!(t.commit(late).await, CommitResult::LeaseLost);
        assert_eq!(store.renew(&a, stale.epoch, LONG_LEASE).await.unwrap(), RenewResult::LeaseLost);
        let record = store.get(&a).await.unwrap().expect("there");
        assert_eq!((record.state, record.version), (json!({"n": 7}), 1), "the repair stays");
        let Some(MessageStatus::Pending(waiting)) = store.status(&m.id).await.unwrap() else {
            panic!("the message waits")
        };
        assert_eq!(waiting.lost_claims, 1, "the claim is lost");

        let again = store.replace_state(&a, json!({"n": 8}), 1).await.unwrap();
        assert!(matches!(again, ReplaceStateResult::Replaced(_)));
        let next = t.claim_one_long_node(&NODE_B).await;
        assert_eq!((next.message.id.clone(), next.message.lost_claims), (m.id, 1), "counted once");
        assert_eq!(next.state, json!({"n": 8}));
        t.commit_ok(done(&next)).await;
    })
    .await
}

/// replace state - one refused for its version leaves a lease that ran out as it is: that turn may still commit, and
/// its claim is not lost
pub async fn replace_state_refused_for_its_version_leaves_a_lease_that_ran_out<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({"n": 0})).await;
        t.send(&a).await;
        let late = t.claim_one_expired(&NODE_A).await;
        let refused = store.replace_state(&a, json!({"n": 7}), 3).await.unwrap();
        assert_eq!(refused, ReplaceStateResult::VersionChanged(0));
        assert_eq!(t.pending(&a).await[0].lost_claims, 0);
        t.commit_ok(CommitRequest { state: StateChange::NewState(json!({"n": 1})), ..done(&late) }).await;
        assert_eq!(store.get(&a).await.unwrap().expect("there").state, json!({"n": 1}));
    })
    .await
}

/// replace state - of many at once that expect the same version one writes, and the others find its version
pub async fn replace_state_of_many_at_once_with_one_version_writes_once<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let a = t.new_actor(&TYPE, json!({"n": 0})).await;
        let results = t
            .concurrently(8, |i, store| {
                let a = a.clone();
                async move { store.replace_state(&a, json!({"n": i}), 0).await.unwrap() }
            })
            .await;
        let written: Vec<_> = results
            .iter()
            .filter_map(|r| match r {
                ReplaceStateResult::Replaced(record) => Some(record.clone()),
                other => {
                    assert_eq!(*other, ReplaceStateResult::VersionChanged(1));
                    None
                }
            })
            .collect();
        assert_eq!(written.len(), 1);
        assert_eq!(t.store().get(&a).await.unwrap().as_ref(), written.first());
    })
    .await
}
