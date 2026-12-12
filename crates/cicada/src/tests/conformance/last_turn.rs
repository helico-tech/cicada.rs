//! The time of an actor's last turn (ADR 0094): every committed commit of the actor's own turn sets `last_turn_at` to
//! its store time, the `finished_at` of the outcome it writes, whatever it ends with; nothing else changes it, and a new
//! life of an address starts with none. A claim-limit failure is a `failed` commit to the store, so the failure case
//! covers it.

use crate::address::ActorAddress;
use crate::store::{
    ActorCreate, Backend, CancelResult, CommitRequest, CommitResult, Control, ControlEffect, DeleteResult, Delivery,
    MessageId, OutgoingMessage, TurnOutcome,
};
use crate::time::Timestamp;
use serde_json::json;

use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::FixtureFactory;

/// The last turn time of `actor` as `get` reads it, after checking that `list_records` reads the same.
async fn last_turn(store: &dyn Backend, actor: &ActorAddress) -> Option<Timestamp> {
    let got = store.get(actor).await.unwrap().expect("the actor is there").last_turn_at;
    let listed = store.list_records(&actor.as_str().into(), None, 100).await.unwrap().items;
    let record = listed.iter().find(|r| r.address == *actor).expect("listed");
    assert_eq!(record.last_turn_at, got, "list_records reads what get reads");
    got
}

/// The `finished_at` of the outcome of `id`.
async fn finished_at(store: &dyn Backend, id: &MessageId) -> Timestamp {
    outcome_record(store, id).await.expect("an outcome").finished_at
}

fn control(effect: ControlEffect, actor: &ActorAddress) -> Control {
    Control { effect, actor: actor.clone() }
}

/// last turn - a new actor has none; a done commit sets it to its outcome's `finished_at`, and another actor's turn
/// leaves it
pub async fn last_turn_a_new_actor_has_none_and_a_done_commit_sets_it_to_the_time_of_its_outcome<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let b = t.new_actor(&OTHER, json!({})).await;
        assert_eq!(last_turn(&*store, &a).await, None, "a new actor has none");
        let m = t.send(&a).await;
        let c = t.claim_one().await;
        assert_eq!(last_turn(&*store, &a).await, None, "a claim sets nothing");
        t.commit_ok(done(&c)).await;
        let at = finished_at(&*store, &m.id).await;
        assert_eq!(last_turn(&*store, &a).await, Some(at), "the time of the commit");
        assert_eq!(last_turn(&*store, &b).await, None, "another actor has none");

        t.advance_ticks(1).await;
        let n = t.send(&b).await;
        let c = t.claim_one_types(&[&OTHER]).await;
        t.commit_ok(done(&c)).await;
        let later = finished_at(&*store, &n.id).await;
        assert!(later > at, "{later:?} after {at:?}");
        assert_eq!(last_turn(&*store, &b).await, Some(later));
        assert_eq!(last_turn(&*store, &a).await, Some(at), "another actor's turn leaves it");
    })
    .await
}

/// last turn - a reschedule, a failure, an operator's cancel of the running turn and a turn that pauses its own actor
/// each set it to the time of their commit
pub async fn last_turn_a_reschedule_a_failure_a_cancelled_turn_and_a_turn_that_pauses_itself_set_it<
    B: FixtureFactory,
>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let m = t.send(&a).await;
        let c = t.claim_one().await;
        let retry = TurnOutcome::Rescheduled { delivery: Delivery::Now, error: "boom".to_owned() };
        t.commit_ok(ending(&c, retry)).await;
        assert_eq!(outcome_record(&*store, &m.id).await, None, "a reschedule writes no outcome");
        let again = t.pending(&a).await.remove(0);
        assert_eq!(again.id, m.id);
        let rescheduled = last_turn(&*store, &a).await.expect("a reschedule sets it");
        assert_eq!(rescheduled, again.deliver_at, "the commit's store time, at which the retry is due");

        t.advance_ticks(1).await;
        let c = t.claim_one().await;
        t.commit_ok(ending(&c, TurnOutcome::Failed("boom".to_owned()))).await;
        let failed = finished_at(&*store, &m.id).await;
        assert!(failed > rescheduled);
        assert_eq!(last_turn(&*store, &a).await, Some(failed), "a failure sets it");

        t.advance_ticks(1).await;
        let m = t.send(&a).await;
        let c = t.claim_one_long().await;
        assert!(store.request_cancel(&a).await.unwrap());
        t.commit_ok(ending(&c, TurnOutcome::Cancelled)).await;
        let cancelled = finished_at(&*store, &m.id).await;
        assert!(cancelled > failed);
        assert_eq!(last_turn(&*store, &a).await, Some(cancelled), "a cancelled turn sets it");

        t.advance_ticks(1).await;
        let m = t.send(&a).await;
        let c = t.claim_one().await;
        t.commit_ok(CommitRequest { controls: vec![control(ControlEffect::Pause, &a)], ..done(&c) }).await;
        let paused = finished_at(&*store, &m.id).await;
        assert!(paused > cancelled);
        assert!(store.get(&a).await.unwrap().expect("there").paused);
        assert_eq!(last_turn(&*store, &a).await, Some(paused), "a turn that pauses its own actor commits");
    })
    .await
}

/// last turn - a claim, a renewal, a release, a lease that runs out and is claimed again, a fenced and a rejected
/// commit, a cancel of a pending message, a purge, a pause from outside and another actor's pause leave it; the next
/// committed turn sets it
pub async fn last_turn_work_that_is_no_committed_turn_of_the_actor_leaves_it<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let p = t.new_actor(&OTHER, json!({})).await;
        let m = t.send(&a).await;
        let c = t.claim_one().await;
        t.commit_ok(done(&c)).await;
        let at = finished_at(&*store, &m.id).await;
        assert_eq!(last_turn(&*store, &a).await, Some(at));
        t.advance_ticks(1).await;

        let held = t.send(&a).await;
        let released = t.claim_one().await;
        store.release(&a, released.epoch).await.unwrap();
        assert_eq!(last_turn(&*store, &a).await, Some(at), "a release");
        let lost = t.claim_one().await;
        t.expire_lease().await;
        let current = t.claim_one_long_node(&NODE_B).await;
        assert_eq!(current.message.id, held.id);
        assert_eq!(last_turn(&*store, &a).await, Some(at), "a lease that ran out and was claimed again");
        assert_eq!(t.commit(done(&lost)).await, CommitResult::LeaseLost);
        assert_eq!(last_turn(&*store, &a).await, Some(at), "a fenced commit");
        let absent = ActorAddress::of(&TYPE, "absent").expect("a valid address");
        let rejected = CommitRequest { sends: vec![OutgoingMessage::new(absent, "Msg", json!({}))], ..done(&current) };
        assert_matches!(t.commit(rejected).await, CommitResult::Rejected(_));
        assert_eq!(last_turn(&*store, &a).await, Some(at), "a rejected commit");
        store.renew(&a, current.epoch, LONG_LEASE).await.unwrap();
        assert_eq!(last_turn(&*store, &a).await, Some(at), "a renewal");

        let waiting = t.send(&a).await;
        assert_matches!(store.cancel(&waiting.id).await.unwrap(), CancelResult::Cancelled(_));
        assert_eq!(last_turn(&*store, &a).await, Some(at), "a cancel of a pending message");
        t.send(&a).await;
        assert_eq!(store.purge(&a).await.unwrap(), Some(1));
        assert_eq!(last_turn(&*store, &a).await, Some(at), "a purge");
        assert!(store.set_paused(&a, true).await.unwrap());
        assert!(store.set_paused(&a, false).await.unwrap());
        assert_eq!(last_turn(&*store, &a).await, Some(at), "a pause and a resume from outside");

        let n = t.send(&p).await;
        let by_p = t.claim_one_types(&[&OTHER]).await;
        assert_eq!(by_p.actor, p);
        t.commit_ok(CommitRequest { controls: vec![control(ControlEffect::Pause, &a)], ..done(&by_p) }).await;
        assert!(store.get(&a).await.unwrap().expect("there").paused, "p paused a");
        assert_eq!(last_turn(&*store, &a).await, Some(at), "another actor's pause");
        assert_eq!(last_turn(&*store, &p).await, Some(finished_at(&*store, &n.id).await), "p's own turn counts");

        t.commit_ok(done(&current)).await;
        let next = finished_at(&*store, &held.id).await;
        assert!(next > at);
        assert_eq!(last_turn(&*store, &a).await, Some(next), "the next committed turn");
    })
    .await
}

/// last turn - an actor deleted and created again, also in one commit, starts with none
pub async fn last_turn_a_new_life_of_an_address_starts_with_none<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let p = t.new_actor(&OTHER, json!({})).await;
        let turn = async |t: &Env<B::Fixture>| {
            t.send(&a).await;
            let c = t.claim_one().await;
            t.commit_ok(done(&c)).await;
            assert!(last_turn(&*t.store(), &a).await.is_some(), "a turn of this life");
        };
        turn(t).await;
        let event = MessageId::new("e1").expect("a valid id");
        assert_matches!(store.delete(&a, &event).await.unwrap(), DeleteResult::Deleted { .. });
        assert_eq!(store.create(&a, json!({}), None).await.unwrap(), crate::store::CreateResult::Created);
        assert_eq!(last_turn(&*store, &a).await, None, "a delete and a create");

        turn(t).await;
        t.send(&p).await;
        let c = t.claim_one_types(&[&OTHER]).await;
        let restart = CommitRequest {
            controls: vec![control(ControlEffect::Delete, &a)],
            creates: vec![ActorCreate {
                address: a.clone(),
                state: json!({}),
                child: false,
                pinned_to: None,
                labels: Default::default(),
            }],
            ..done(&c)
        };
        t.commit_ok(restart).await;
        assert_eq!(last_turn(&*store, &a).await, None, "a restart in one commit");
        assert!(last_turn(&*store, &p).await.is_some(), "the restarting actor's own turn counts");
    })
    .await
}
