//! Labels (ADR 0098): an actor's labels are set at its create and never change; a create of an actor that exists keeps
//! its labels; a child gets its parent's stored labels and its own, its own value winning, merged by the commit; more
//! than 16 after the merge rejects the commit, whether the child exists or not; an independent create inherits nothing;
//! a new life of an address has the labels of its new create.

use std::collections::BTreeMap;

use crate::address::ActorAddress;
use crate::store::{
    ActorCreate, Backend, CommitRequest, CommitResult, CreateResult, DeleteResult, MessageId, StoreError,
};
use serde_json::json;

use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};

type Labels = BTreeMap<String, String>;

fn labels(pairs: &[(&str, &str)]) -> Labels {
    pairs.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect()
}

/// `n` labels `<prefix>0` … with the value `v`.
fn many(prefix: &str, n: usize) -> Labels {
    (0..n).map(|i| (format!("{prefix}{i}"), "v".to_owned())).collect()
}

fn other(key: &str) -> ActorAddress {
    ActorAddress::of(&OTHER, key).expect("a valid address")
}

fn create(address: &ActorAddress, child: bool, own: Labels) -> ActorCreate {
    ActorCreate { address: address.clone(), state: json!({}), child, pinned_to: None, labels: own }
}

/// The labels of `actor` as `get` reads them, after checking that `list_records` reads the same.
async fn labels_of(store: &dyn Backend, actor: &ActorAddress) -> Labels {
    let got = store.get(actor).await.unwrap().expect("the actor is there").labels;
    let listed = store.list_records(&actor.as_str().into(), None, 100).await.unwrap().items;
    let record = listed.iter().find(|r| r.address == *actor).expect("listed");
    assert_eq!(record.labels, got, "list_records reads what get reads");
    got
}

/// Creates `actor` of [`TYPE`] from outside with `own` labels.
async fn new_labelled<F: StoreFixture>(t: &Env<F>, key: &str, own: &Labels) -> ActorAddress {
    t.register_type(&TYPE).await;
    t.register_type(&OTHER).await;
    let address = ActorAddress::of(&TYPE, key).expect("a valid address");
    assert_eq!(t.store().create_with(&address, json!({}), None, own).await.unwrap(), CreateResult::Created);
    address
}

/// A claimed turn of `actor`, the only due instance of its type.
async fn turn_of<F: StoreFixture>(t: &Env<F>, actor: &ActorAddress) -> crate::store::Claim {
    t.send(actor).await;
    let c = t.claim_one_types(&[actor.type_name()]).await;
    assert_eq!(&c.actor, actor, "the only due instance of its type");
    c
}

/// labels - a create from outside records its labels, one without has none, a create of an actor that exists keeps
/// its labels, and labels beyond their bounds are invalid before anything is created
pub async fn labels_a_create_records_its_labels_and_a_repeat_keeps_the_first_ones<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let own = labels(&[("repo", "monorepo"), ("kind", "run")]);
        let a = new_labelled(t, "a", &own).await;
        assert_eq!(labels_of(&*store, &a).await, own);
        let plain = t.new_actor(&TYPE, json!({})).await;
        assert_eq!(labels_of(&*store, &plain).await, Labels::new(), "none without labels");

        let again = store.create_with(&a, json!({"other": 1}), None, &labels(&[("repo", "x")])).await.unwrap();
        let CreateResult::Exists(existing) = again else { panic!("expected Exists, got {again:?}") };
        assert_eq!(existing.labels, own, "the existing actor's own labels");
        assert_eq!(store.create(&a, json!({}), None).await.unwrap(), CreateResult::Exists(existing));
        assert_eq!(labels_of(&*store, &a).await, own, "a create of an actor that exists keeps its labels");

        let bad = ActorAddress::of(&TYPE, "bad").unwrap();
        let mut beyond = vec![labels(&[("Repo", "x")]), labels(&[("repo", "")]), labels(&[("repo", "a\nb")])];
        beyond.push(labels(&[("repo", &"v".repeat(101))]));
        beyond.push(many("l", 17));
        for wrong in beyond {
            assert!(
                matches!(store.create_with(&bad, json!({}), None, &wrong).await, Err(StoreError::Invalid(_))),
                "{wrong:?}"
            );
        }
        assert_eq!(store.get(&bad).await.unwrap(), None, "nothing is created");
        let at_limit = many("l", 16);
        assert_eq!(store.create_with(&bad, json!({}), None, &at_limit).await.unwrap(), CreateResult::Created);
        assert_eq!(labels_of(&*store, &bad).await, at_limit);
    })
    .await
}

/// labels - a commit's create records its labels, one of an actor that exists keeps that actor's, and creates of one
/// address with other labels make the commit invalid
pub async fn labels_commit_creates_carry_their_labels_and_disagreeing_ones_are_invalid<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let p = new_labelled(t, "p", &Labels::new()).await;
        let existing = other("existing");
        assert_eq!(
            store.create_with(&existing, json!({}), None, &labels(&[("first", "1")])).await.unwrap(),
            CreateResult::Created
        );
        let fresh = other("fresh");
        let c = turn_of(t, &p).await;
        let disagreeing = CommitRequest {
            creates: vec![create(&fresh, false, labels(&[("a", "1")])), create(&fresh, false, labels(&[("a", "2")]))],
            ..done(&c)
        };
        assert!(matches!(store.commit(disagreeing).await, Err(StoreError::Invalid(_))), "disagreeing labels");
        let bad = CommitRequest { creates: vec![create(&fresh, false, labels(&[("a", "")]))], ..done(&c) };
        assert!(matches!(store.commit(bad).await, Err(StoreError::Invalid(_))), "an empty value");
        let fine = CommitRequest {
            creates: vec![
                create(&fresh, false, labels(&[("a", "1")])),
                create(&fresh, false, labels(&[("a", "1")])),
                create(&existing, false, labels(&[("second", "2")])),
            ],
            ..done(&c)
        };
        t.commit_ok(fine).await;
        assert_eq!(labels_of(&*store, &fresh).await, labels(&[("a", "1")]));
        assert_eq!(labels_of(&*store, &existing).await, labels(&[("first", "1")]), "an existing actor keeps its own");
    })
    .await
}

/// labels - a child has its parent's labels and its own, its own value winning; a grandchild inherits through its
/// parent's row; an independent create inherits nothing
pub async fn labels_a_child_inherits_and_overrides_and_an_independent_actor_inherits_nothing<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let parent = new_labelled(t, "run", &labels(&[("repo", "monorepo"), ("kind", "run")])).await;
        let child = other("fetch");
        let free = other("free");
        let c = turn_of(t, &parent).await;
        let request = CommitRequest {
            creates: vec![create(&child, true, labels(&[("kind", "fetch")])), create(&free, false, Labels::new())],
            ..done(&c)
        };
        t.commit_ok(request).await;
        assert_eq!(labels_of(&*store, &child).await, labels(&[("repo", "monorepo"), ("kind", "fetch")]));
        assert_eq!(labels_of(&*store, &free).await, Labels::new(), "an independent create inherits nothing");

        let grandchild = other("agent");
        let c = turn_of(t, &child).await;
        t.commit_ok(CommitRequest { creates: vec![create(&grandchild, true, Labels::new())], ..done(&c) }).await;
        assert_eq!(labels_of(&*store, &grandchild).await, labels(&[("repo", "monorepo"), ("kind", "fetch")]));
    })
    .await
}

/// labels - a child create whose own labels and its parent's are more than 16 rejects the commit, nothing of it is
/// applied, and the same holds when the child exists already; 16 in all are accepted
pub async fn labels_more_than_16_after_the_merge_reject_the_commit_whether_the_child_exists_or_not<
    B: FixtureFactory,
>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let parent = new_labelled(t, "p", &many("p", 12)).await;
        let child = other("c");
        let sibling = other("s");
        let c = turn_of(t, &parent).await;
        let over = CommitRequest {
            creates: vec![create(&sibling, false, Labels::new()), create(&child, true, many("c", 5))],
            ..done(&c)
        };
        assert!(matches!(t.commit(over.clone()).await, CommitResult::Rejected(_)), "17 after the merge");
        assert_eq!(store.get(&child).await.unwrap(), None, "nothing of the commit is applied");
        assert_eq!(store.get(&sibling).await.unwrap(), None, "nothing of the commit is applied");

        // 4 new and 1 of the parent's names: 16 in all.
        let mut sixteen = many("c", 4);
        sixteen.insert("p0".to_owned(), "own".to_owned());
        t.commit_ok(CommitRequest { creates: vec![create(&child, true, sixteen.clone())], ..done(&c) }).await;
        let mut merged = many("p", 12);
        merged.extend(sixteen);
        assert_eq!(labels_of(&*store, &child).await, merged);

        let c = turn_of(t, &parent).await;
        let again = CommitRequest { creates: vec![create(&child, true, many("c", 5))], ..done(&c) };
        assert!(matches!(t.commit(again).await, CommitResult::Rejected(_)), "the child exists already");
        assert_eq!(labels_of(&*store, &child).await, merged, "its labels stay");
    })
    .await
}

/// labels - a delete and a create of an address from outside start a new life with the labels of the new create
pub async fn labels_a_new_life_has_the_labels_of_its_new_create<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = new_labelled(t, "a", &labels(&[("life", "old")])).await;
        let deleted = store.delete(&a, &MessageId::new("delete-a").unwrap()).await.unwrap();
        assert!(matches!(deleted, DeleteResult::Deleted { .. }), "{deleted:?}");
        let new = labels(&[("life", "new")]);
        assert_eq!(store.create_with(&a, json!({}), None, &new).await.unwrap(), CreateResult::Created);
        assert_eq!(labels_of(&*store, &a).await, new);
    })
    .await
}
