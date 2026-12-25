//! A version per type (ADR 0100): a registration with another hash replaces the registered one when neither of its
//! version and base version is lower and one is higher, in one atomic step, and conflicts otherwise, naming the rule.
//! A claim and the next due time admit an actor only when the claimer's hash for its type is the registered one.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::address::TypeName;
use crate::store::{CommitResult, RegisterResult, TypeDef};
use serde_json::json;

use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};

/// The registration of `name`, which the case made.
async fn registration_of<F: StoreFixture>(t: &Env<F>, name: &TypeName) -> TypeDef {
    t.store().list_types().await.unwrap().into_iter().find(|d| &d.name == name).expect("registered")
}

/// type_versions - a higher version or base version replaces the registration, also with an actor of the type, and
/// registering the replacing contract again is registered as it is
pub async fn type_versions_a_higher_version_replaces_the_registration<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let v1 = versioned_def(&TYPE, "fixture", 1, 0);
        assert_eq!(store.register(v1.clone()).await.unwrap(), RegisterResult::Registered(v1.clone()));
        let a = t.new_actor(&TYPE, json!({})).await;
        let v2 = versioned_def(&TYPE, "h2", 2, 0);
        let replaced = store.register(v2.clone()).await.unwrap();
        assert_eq!(replaced, RegisterResult::Replaced { previous: v1, registered: v2.clone() });
        assert_eq!(registration_of(t, &TYPE).await, v2);
        assert_eq!(store.register(v2.clone()).await.unwrap(), RegisterResult::Registered(v2.clone()));
        let base = versioned_def(&TYPE, "h3", 2, 1);
        let replaced = store.register(base.clone()).await.unwrap();
        assert_eq!(replaced, RegisterResult::Replaced { previous: v2, registered: base.clone() });
        assert_eq!(registration_of(t, &TYPE).await, base);
        assert!(store.get(&a).await.unwrap().is_some(), "the actor stays");
    })
    .await
}

/// type_versions - a lower version, the same versions with another hash, and one number higher with the other lower
/// conflict with a reason that names the rule, and leave the registration as it is
pub async fn type_versions_a_lower_or_equal_version_conflicts_and_names_the_rule<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let registered = versioned_def(&TYPE, "h1", 2, 1);
        store.register(registered.clone()).await.unwrap();
        for (other, rule) in [
            (versioned_def(&TYPE, "h2", 1, 1), "version 2 is registered, this contract has 1"),
            (versioned_def(&TYPE, "h2", 1, 2), "version 2 is registered, this contract has 1"),
            (versioned_def(&TYPE, "h2", 3, 0), "base version 1 is registered, this contract has 0"),
            (versioned_def(&TYPE, "h2", 2, 1), "raise VERSION, or give the type a new name"),
        ] {
            let result = store.register(other.clone()).await.unwrap();
            let reason = expect_matches!(result, RegisterResult::Conflict { existing, reason } => {
                assert_eq!(existing, registered);
                reason
            });
            assert!(reason.contains(TYPE.as_str()) && reason.contains(rule), "{other:?}: {reason}");
            assert_eq!(registration_of(t, &TYPE).await, registered, "{other:?}");
        }
    })
    .await
}

/// type_versions - concurrent replaces end with the highest numbers registered, and a replace that lands after a
/// higher one conflicts
pub async fn type_versions_concurrent_replaces_end_at_the_highest_version<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        for round in 0..5 {
            let name = type_name(&format!("versions-{round}"));
            t.store().register(versioned_def(&name, "v1", 1, 0)).await.unwrap();
            let defs: Arc<Vec<TypeDef>> =
                Arc::new((2..=5).map(|v| versioned_def(&name, &format!("v{v}"), v, 0)).collect());
            let results = t
                .concurrently(defs.len(), |i, peer| {
                    let defs = defs.clone();
                    async move { peer.register(defs[i].clone()).await.unwrap() }
                })
                .await;
            assert_eq!(registration_of(t, &name).await, defs[3], "round {round}: the highest ends registered");
            for result in &results {
                match result {
                    RegisterResult::Replaced { previous, registered } => {
                        assert!(previous.version < registered.version, "{result:?}");
                    }
                    RegisterResult::Conflict { existing, reason } => {
                        assert!(reason.contains("is registered, this contract has"), "{reason}");
                        assert!(existing.version > 1, "{result:?}");
                    }
                    RegisterResult::Registered(_) => panic!("every version differs: {result:?}"),
                }
            }
        }
        // In order: 3 first, then 2 conflicts.
        let name = type_name("versions-ordered");
        let store = t.store();
        store.register(versioned_def(&name, "v1", 1, 0)).await.unwrap();
        assert!(matches!(
            store.register(versioned_def(&name, "v3", 3, 0)).await.unwrap(),
            RegisterResult::Replaced { .. }
        ));
        let late = store.register(versioned_def(&name, "v2", 2, 0)).await.unwrap();
        assert!(matches!(&late, RegisterResult::Conflict { existing, .. } if existing.version == 3), "{late:?}");
    })
    .await
}

/// type_versions - after a replace, a claim and the next due time with the old hash admit and count nothing of the
/// type while other types go on, a turn claimed before the replace commits, and the new hash claims the waiting
/// messages
pub async fn type_versions_a_claim_with_an_old_hash_admits_nothing_of_a_replaced_type<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let running = t.new_actor(&TYPE, json!({})).await;
        let waiting = t.new_actor(&TYPE, json!({})).await;
        let other = t.new_actor(&OTHER, json!({})).await;
        let running_message = t.send(&running).await;
        let turn = t.claim_one().await;
        assert_eq!(turn.message.id, running_message.id);
        t.send(&waiting).await;
        t.send(&other).await;
        t.send(&running).await;

        let v2 = versioned_def(&TYPE, "v2", 2, 0);
        assert!(matches!(store.register(v2).await.unwrap(), RegisterResult::Replaced { .. }));
        let old: BTreeMap<TypeName, String> = claim_types(&[&TYPE, &OTHER]);
        assert_eq!(store.next_due_at(&claim_types(&[&TYPE]), &NODE_A).await.unwrap(), None, "nothing counts");
        let claimed = store.claim_due(&old, &NODE_A, t.ttl(), 10).await.unwrap();
        assert_eq!(claimed.iter().map(|c| &c.actor).collect::<Vec<_>>(), [&other], "only the other type");

        let committed = store.commit(done(&turn)).await.unwrap();
        assert!(matches!(committed, CommitResult::Committed { .. }), "a running turn commits: {committed:?}");

        let new = BTreeMap::from([(TYPE.clone(), "v2".to_owned())]);
        assert!(store.next_due_at(&new, &NODE_A).await.unwrap().is_some());
        let mut claimed: Vec<_> = store.claim_due(&new, &NODE_B, t.ttl(), 10).await.unwrap();
        claimed.sort_by(|a, b| a.actor.cmp(&b.actor));
        let mut expected = vec![&running, &waiting];
        expected.sort();
        assert_eq!(claimed.iter().map(|c| &c.actor).collect::<Vec<_>>(), expected, "the new hash claims them");
        assert!(
            store
                .claim_due(&BTreeMap::from([(OTHER.clone(), "v2".to_owned())]), &NODE_A, t.ttl(), 10)
                .await
                .unwrap()
                .is_empty(),
            "a hash that is not the registered one admits nothing"
        );
    })
    .await
}

/// type_versions - registering over a contract replaces it also at the same version and at a lower one, keeps the
/// actors, admits claims with the new hash only, and registers a new name or an equal hash as usual (ADR 0114)
pub async fn type_versions_registering_over_replaces_any_other_contract<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let mut previous = versioned_def(&TYPE, "h1", 2, 1);
        store.register(previous.clone()).await.unwrap();
        let a = t.new_actor(&TYPE, json!({})).await;
        t.send(&a).await;
        for def in [
            versioned_def(&TYPE, "same", 2, 1),
            versioned_def(&TYPE, "lower", 1, 1),
            versioned_def(&TYPE, "lower-base", 1, 0),
            versioned_def(&TYPE, "higher", 3, 0),
        ] {
            let replaced = store.register_over(def.clone()).await.unwrap();
            assert_eq!(replaced, RegisterResult::Replaced { previous, registered: def.clone() });
            assert_eq!(registration_of(t, &TYPE).await, def);
            assert_eq!(store.register_over(def.clone()).await.unwrap(), RegisterResult::Registered(def.clone()));
            previous = def;
        }
        let claim = |hash: &str| BTreeMap::from([(TYPE.clone(), hash.to_owned())]);
        assert!(store.claim_due(&claim("lower"), &NODE_A, t.ttl(), 10).await.unwrap().is_empty(), "a replaced hash");
        let claimed = store.claim_due(&claim("higher"), &NODE_A, t.ttl(), 10).await.unwrap();
        assert_eq!(claimed.iter().map(|c| &c.actor).collect::<Vec<_>>(), [&a], "the actor and its message stay");

        let new = versioned_def(&type_name("versions-over-new"), "n1", 1, 0);
        assert_eq!(store.register_over(new.clone()).await.unwrap(), RegisterResult::Registered(new.clone()));
        assert_eq!(registration_of(t, &new.name).await, new);
    })
    .await
}
