//! A type whose contract has a first state (ADR 0118): a message to an absent instance creates it, in the transaction
//! that accepts the message.

use std::collections::BTreeSet;
use std::sync::LazyLock;
use std::time::Duration;

use futures::StreamExt;
use serde_json::{Value, json};

use crate::address::{ActorAddress, TypeName};
use crate::change::{ActorChange, ActorChanges};
use crate::store::projection::ReplaceResult;
use crate::store::{
    ActorCreate, Backend, CommitRequest, CommitResult, Control, ControlEffect, CreateResult, Delivery, EnqueueResult,
    MessageId, OutcomeStatus, OutgoingMessage, RetryUnless, StateChange, TurnOutcome, TypeDef,
};
use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};

/// A type with a first state; [`TYPE`] has none.
static COUNTER: LazyLock<TypeName> = LazyLock::new(|| type_name("counter"));

fn first() -> Value {
    json!({"total": 0, "ratio": 1.0, "tags": []})
}

/// Registers [`COUNTER`] and returns the address of an instance that does not exist.
async fn absent_counter<F: StoreFixture>(t: &Env<F>) -> ActorAddress {
    let def = type_def(&COUNTER, "fixture");
    let mut contract = def.contract.clone();
    contract["createOnSend"] = first();
    t.store().register(TypeDef { contract, ..def }).await.unwrap();
    address("counter/a")
}

async fn state_of(store: &dyn Backend, a: &ActorAddress) -> Value {
    store.get(a).await.unwrap().expect("exists").state
}

fn message(to: &ActorAddress) -> OutgoingMessage {
    OutgoingMessage::new(to.clone(), "Msg", json!(1))
}

/// create on send - a send to an absent instance creates it with the first state and delivers the message
pub async fn create_on_send_creates_the_absent_instance_and_delivers<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = absent_counter(t).await;
        let sent = t.send(&a).await;
        let created = store.get(&a).await.unwrap().expect("created");
        assert_eq!((&created.state, created.version), (&first(), 0));
        assert_eq!((created.parent, created.pinned_to), (None, None));
        assert!(created.labels.is_empty() && !created.paused);
        assert_eq!(t.pending(&a).await, std::slice::from_ref(&sent));

        let second = t.send(&a).await;
        let claim = single(t.claim_with(&[&COUNTER], &NODE_A, LONG_LEASE, 10).await);
        assert_eq!((&claim.state, &claim.message.id), (&first(), &sent.id));
        let state = StateChange::NewState(json!({"total": 1}));
        t.commit_ok(CommitRequest { state, ..done(&claim) }).await;
        t.send(&a).await;
        assert_eq!(state_of(&*store, &a).await, json!({"total": 1}), "a later send leaves the state");
        assert_eq!(t.pending(&a).await[0].id, second.id);
        assert_matches!(store.create(&a, json!({}), None).await.unwrap(), CreateResult::Exists(_));
    })
    .await
}

/// create on send - a delayed message creates the instance at once and is delivered when it is due
pub async fn create_on_send_a_delayed_send_creates_at_once<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let a = absent_counter(t).await;
        t.send_at(&a, Delivery::After(t.ticks(3))).await;
        assert_eq!(state_of(&*t.store(), &a).await, first());
        assert!(t.claim_types(&[&COUNTER]).await.is_empty(), "not due yet");
        t.advance_ticks(4).await;
        assert_eq!(t.claim_one_types(&[&COUNTER]).await.actor, a);
    })
    .await
}

/// create on send - sends at the same moment create one instance and all are delivered
pub async fn create_on_send_concurrent_sends_create_one_instance_and_keep_every_message<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        absent_counter(t).await;
        for round in 0..10 {
            let a = address(&format!("counter/race{round}"));
            let answers = t
                .concurrently(8, |_, peer| {
                    let message = message(&a);
                    async move { peer.enqueue(message).await.unwrap() }
                })
                .await;
            assert!(answers.iter().all(|r| matches!(r, EnqueueResult::Enqueued(_))), "{answers:?}");
            assert_eq!(t.pending(&a).await.len(), 8);
            assert_eq!(state_of(&*t.store(), &a).await, first());
        }
    })
    .await
}

/// create on send - a deleted instance starts a new life at the next send, but not for a repeated id
pub async fn create_on_send_a_repeated_id_creates_nothing_and_a_new_one_starts_a_new_life<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = absent_counter(t).await;
        let sent = t.send(&a).await;
        let claim = single(t.claim_with(&[&COUNTER], &NODE_A, LONG_LEASE, 10).await);
        let state = StateChange::NewState(json!({"total": 9}));
        t.commit_ok(CommitRequest { state, ..done(&claim) }).await;
        store.delete(&a, &MessageId::random()).await.unwrap();

        let again = OutgoingMessage { id: sent.id.clone(), ..message(&a) };
        assert_eq!(store.enqueue(again).await.unwrap(), EnqueueResult::Duplicate(sent.id));
        assert_eq!(store.get(&a).await.unwrap(), None);

        t.send(&a).await;
        assert_eq!(state_of(&*store, &a).await, first());
        let next = single(t.claim_with(&[&COUNTER], &NODE_A, LONG_LEASE, 10).await);
        assert!(next.epoch > claim.epoch);
    })
    .await
}

/// create on send - a refused message leaves no instance behind
pub async fn create_on_send_a_refused_message_creates_nothing<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = absent_counter(t).await;
        let beyond = Delivery::After(Duration::from_secs(u64::MAX / 2));
        assert!(store.enqueue(OutgoingMessage { delivery: beyond, ..message(&a) }).await.is_err());
        assert_eq!(store.get(&a).await.unwrap(), None);
        // A type without a first state, and one that is not registered.
        t.register_type(&TYPE).await;
        for to in ["conformance/absent", "unregistered/absent"] {
            assert_eq!(store.enqueue(message(&address(to))).await.unwrap(), EnqueueResult::NoSuchInstance);
            assert_eq!(store.get(&address(to)).await.unwrap(), None);
        }
    })
    .await
}

/// create on send - a commit's send to an absent instance creates it, and a rejected commit creates none
pub async fn create_on_send_a_commit_creates_the_targets_of_its_sends<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let to = absent_counter(t).await;
        let a = t.new_actor(&TYPE, json!({})).await;
        t.send(&a).await;
        let claim = t.claim_one_long().await;
        let sends = vec![message(&to), message(&address("conformance/absent"))];
        let refused = t.commit(CommitRequest { sends, ..done(&claim) }).await;
        assert_matches!(refused, CommitResult::Rejected(_));
        assert_eq!(store.get(&to).await.unwrap(), None, "nothing of a rejected commit applies");

        // Two messages to one absent instance, one to another that the turn creates itself, and the turn stops.
        let own = address("counter/own");
        let create = ActorCreate {
            address: own.clone(),
            state: json!({"total": 5}),
            child: false,
            pinned_to: None,
            labels: Default::default(),
        };
        let sends = vec![message(&to), message(&to), message(&own)];
        let commit = CommitRequest { creates: vec![create], sends, state: StateChange::Stop, ..done(&claim) };
        assert_eq!(t.commit_ok(commit).await.sent.len(), 3);
        let created = store.get(&to).await.unwrap().expect("created");
        assert_eq!((created.state, created.parent), (first(), None), "independent, so the stop leaves it");
        assert_eq!(t.pending(&to).await.len(), 2);
        assert_eq!(state_of(&*store, &own).await, json!({"total": 5}), "an explicit create wins");
    })
    .await
}

/// create on send - a commit that deletes an instance and sends to it starts a new life, which its pause applies to
pub async fn create_on_send_a_commit_that_deletes_and_sends_starts_a_new_life<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let to = absent_counter(t).await;
        assert_eq!(store.create(&to, json!({"total": 9}), None).await.unwrap(), CreateResult::Created);
        let old = t.send(&to).await;
        let a = t.new_actor(&TYPE, json!({})).await;
        t.send(&a).await;
        let claim = t.claim_one_long().await;
        let fresh = address("counter/fresh");
        let control = |actor: &ActorAddress, effect| Control { actor: actor.clone(), effect };
        let controls = vec![control(&to, ControlEffect::Delete), control(&fresh, ControlEffect::Pause)];
        let sends = vec![message(&to), message(&fresh)];
        let sent = t.commit_ok(CommitRequest { controls, sends, ..done(&claim) }).await.sent;
        assert_eq!(state_of(&*store, &to).await, first());
        assert_eq!(t.pending(&to).await, [sent[0].clone()]);
        assert_eq!(outcome_record(&*store, &old.id).await.map(|o| o.status), Some(OutcomeStatus::Purged));
        assert!(store.get(&fresh).await.unwrap().expect("created").paused);
    })
    .await
}

/// create on send - each instance a message creates has a life of its own, from outside and in a commit, also in place
/// of a deleted one: projection rows made of an earlier life are refused
pub async fn create_on_send_every_created_instance_has_a_life_of_its_own<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let to = absent_counter(t).await;
        let life = async |a: &ActorAddress| store.projection_source(a).await.unwrap().expect("exists").1;
        t.send(&to).await;
        let sent = life(&to).await;
        t.send(&to).await;
        assert_eq!(life(&to).await, sent, "a message to an instance that is there changes nothing");
        store.delete(&to, &MessageId::new("delete").unwrap()).await.unwrap();
        t.send(&to).await;
        let again = life(&to).await;

        let a = t.new_actor(&TYPE, json!({})).await;
        t.send(&a).await;
        let claim = t.claim_one_long().await;
        let fresh = address("counter/fresh");
        let controls = vec![Control { actor: to.clone(), effect: ControlEffect::Delete }];
        t.commit_ok(CommitRequest { controls, sends: vec![message(&to), message(&fresh)], ..done(&claim) }).await;
        let lives = [sent, again, life(&to).await, life(&fresh).await];
        let ids: BTreeSet<i64> = lives.iter().map(|life| life.id).collect();
        assert!(ids.len() == 4 && !ids.contains(&0), "{lives:?}");
        for old in [sent, again] {
            let result = store.replace_rows("counter.list", 1, &to, old, 0, vec![]).await.unwrap();
            assert_eq!(result, ReplaceResult::Stale);
        }
        let current = store.replace_rows("counter.list", 1, &to, lives[2], 0, vec![]).await.unwrap();
        assert_eq!(current, ReplaceResult::Replaced);
    })
    .await
}

/// create on send - commits and sends that race to one absent instance create it once and lose nothing
pub async fn create_on_send_commits_and_sends_race_to_one_instance<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        absent_counter(t).await;
        for round in 0..10 {
            let to = address(&format!("counter/race{round}"));
            let mut claims = Vec::new();
            for _ in 0..4 {
                let a = t.new_actor(&TYPE, json!({})).await;
                t.send(&a).await;
                claims.push(t.claim_one_long().await);
            }
            t.concurrently(8, |i, peer| {
                let commit = claims.get(i).map(|c| CommitRequest { sends: vec![message(&to)], ..done(c) });
                let message = message(&to);
                async move {
                    match commit {
                        Some(commit) => drop(committed(peer.commit(commit).await.unwrap())),
                        None => drop(enqueue_ok(&*peer, message).await),
                    }
                }
            })
            .await;
            assert_eq!(t.pending(&to).await.len(), 8);
        }
    })
    .await
}

/// create on send - an operator's retry creates the absent instance too, once when nodes race
pub async fn create_on_send_a_retry_creates_the_absent_instance<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = absent_counter(t).await;
        for unless in [RetryUnless::Handled, RetryUnless::Retried, RetryUnless::Never] {
            let original = t.send(&a).await;
            let claim = single(t.claim_with(&[&COUNTER], &NODE_A, LONG_LEASE, 10).await);
            t.commit_ok(ending(&claim, TurnOutcome::Failed("boom".into()))).await;
            store.delete(&a, &MessageId::random()).await.unwrap();
            let answers = t
                .concurrently(4, |_, peer| {
                    let (id, copy) = (original.id.clone(), message(&a));
                    async move { peer.enqueue_retry(&id, copy, unless).await.unwrap() }
                })
                .await;
            let copies = answers.iter().filter(|r| matches!(r, Some(EnqueueResult::Enqueued(_)))).count();
            assert_eq!(copies, if unless == RetryUnless::Never { 4 } else { 1 }, "{answers:?}");
            assert_eq!(t.pending(&a).await.len(), copies);

            store.delete(&a, &MessageId::random()).await.unwrap();
            assert_eq!(
                store.enqueue_retry(&original.id, message(&a), RetryUnless::Handled).await.unwrap(),
                None,
                "marked"
            );
            assert_eq!(store.get(&a).await.unwrap(), None, "a retry that sends nothing creates nothing");
        }
    })
    .await
}

/// create on send - the change feed reports an instance that a send or a commit created, and only that
pub async fn create_on_send_the_change_feed_reports_the_created_instance<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let to = absent_counter(t).await;
        let a = t.new_actor(&TYPE, json!({})).await;
        t.send(&a).await;
        let claim = t.claim_one_long().await;
        let mut changes = ActorChanges::new(t.store().changes(), "counter/");
        let mut next =
            async || tokio::time::timeout(Duration::from_secs(30), changes.next()).await.expect("an item in time");
        assert_eq!(next().await, Some(ActorChange::Resync));
        t.send(&to).await;
        t.send(&to).await; // creates nothing, so it reports nothing
        let second = address("counter/b");
        t.commit_ok(CommitRequest { sends: vec![message(&second)], ..done(&claim) }).await;
        for created in [to, second] {
            let address = expect_matches!(next().await, Some(ActorChange::Changed { address, .. }) => address);
            assert_eq!(address, created);
        }
    })
    .await
}
