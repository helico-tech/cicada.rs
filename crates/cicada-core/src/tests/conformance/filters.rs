//! The filters of the listings of outcomes and of pending messages (ADR 0130): each one alone and with others, in pages of
//! every size, and the page that looked at its bound.

use std::time::Duration;

use serde_json::json;

use crate::address::ActorAddress;
use crate::runtime::{ActorSystem, OpError};
use crate::store::{
    Backend, CancelResult, CommitRequest, CommitResult, Delivery, EnqueueResult, Message, MessageFilter, MessageId,
    MessageStatus, NodeId, OutcomeStatus, OutcomesQuery, OutgoingMessage, RetryUnless, StateChange, Store, StoreError,
    TurnOutcome,
};
use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};
use crate::tests::conformance::s1_to_s10::{RETENTION_TICKS, tick_retention};
use crate::watch::FailureCause;

/// A message of the type `ty`, with a correlation id unless it is empty.
fn message(to: &ActorAddress, ty: &str, correlation_id: &str) -> OutgoingMessage {
    let correlation_id = (!correlation_id.is_empty()).then(|| correlation_id.to_owned());
    OutgoingMessage { correlation_id, ..OutgoingMessage::new(to.clone(), ty, json!({})) }
}

/// Runs `message` on `node` and ends it with `error`, or done; returns its id.
async fn ended<F: StoreFixture>(t: &Env<F>, message: OutgoingMessage, node: &NodeId, error: Option<&str>) -> MessageId {
    let sent = enqueue_ok(&*t.store(), message).await;
    let claim = single(t.claim_with(&[&TYPE, &OTHER], node, LONG_LEASE, 10).await);
    assert_eq!(claim.message.id, sent.id);
    let outcome = error.map_or(TurnOutcome::Done, |error| TurnOutcome::Failed(error.into()));
    t.commit_ok(ending(&claim, outcome)).await;
    sent.id
}

/// The ids of every outcome of `query`, from old to new, and how many pages it took. Reads them in pages of 1, 2 and
/// 100 and in both orders, which give the same outcomes.
async fn outcomes(store: &dyn Backend, query: &OutcomesQuery) -> Vec<MessageId> {
    let mut all = Vec::new();
    for limit in [1, 2, 100] {
        for newest_first in [false, true] {
            let mut query = OutcomesQuery { newest_first, ..query.clone().limit(limit) };
            let mut ids = Vec::new();
            loop {
                let page = store.outcomes(&query).await.unwrap();
                assert!(page.items.len() <= limit);
                assert!(query.bound().is_some() || page.next.is_none() || page.items.len() == limit, "{query:?}");
                ids.extend(page.items.into_iter().map(|o| o.message_id));
                let Some(next) = page.next else { break };
                query = query.after(next);
            }
            if newest_first {
                ids.reverse();
            }
            all.push(ids);
        }
    }
    assert!(all.iter().all(|ids| *ids == all[0]), "{query:?}: {all:?}");
    all.swap_remove(0)
}

/// The ids of every message of `filter`, in the order of the listing, read in pages of 1, 2 and 100.
async fn messages(store: &dyn Backend, filter: &MessageFilter) -> Vec<MessageId> {
    let mut all = Vec::new();
    for limit in [1, 2, 100] {
        let (mut ids, mut cursor) = (Vec::new(), None);
        loop {
            let page = store.list_pending(filter, cursor.as_ref(), limit).await.unwrap();
            assert!(page.items.len() <= limit);
            assert!(filter.bound().is_some() || page.next.is_none() || page.items.len() == limit, "{filter:?}");
            ids.extend(page.items.into_iter().map(|m| m.id));
            cursor = page.next;
            if cursor.is_none() {
                break;
            }
        }
        all.push(ids);
    }
    assert!(all.iter().all(|ids| *ids == all[0]), "{filter:?}: {all:?}");
    all.swap_remove(0)
}

/// outcomes - each filter takes exactly its outcomes, alone and with the others, in pages and in both orders
pub async fn outcomes_are_listed_by_each_filter_with_pages_in_both_orders<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let b = t.new_actor_named(&OTHER, "b", json!({})).await;
        let step = async || t.advance(Duration::from_millis(2)).await;
        let started = store.now().await.unwrap();
        step().await;
        let mut ids = Vec::new();
        for (to, ty, correlation, node, error) in [
            (&a, "Work", "c1", &NODE_A, Some("connection refused: 100% [db_1]")),
            (&b, "Work", "c2", &NODE_B, Some("Connection reset")),
            (&a, "Work", "c1", &NODE_B, None),
            (&a, "Other", "", &NODE_A, Some("connection refused: é")),
            (&b, "Work", "c1", &NODE_A, Some("boom")),
        ] {
            ids.push(ended(t, message(to, ty, correlation), node, error).await);
            step().await;
        }
        // One that no turn ended, with the correlation id of the others.
        let pending = enqueue_ok(&*store, message(&a, "Work", "c1")).await;
        assert!(matches!(store.cancel(&pending.id).await.unwrap(), CancelResult::Cancelled(_)));
        ids.push(pending.id);
        // The second failure is retried, whose copy is done, and the fourth is dismissed.
        step().await;
        let copy = OutgoingMessage { caused_by: Some(ids[1].clone()), ..message(&b, "Work", "c2") };
        let sent = store.enqueue_retry(&ids[1], copy, RetryUnless::Handled).await.unwrap();
        let Some(EnqueueResult::Enqueued(copy)) = sent else { panic!("expected a copy, got {sent:?}") };
        let claim = t.claim_one_types(&[&OTHER]).await;
        t.commit_ok(done(&claim)).await;
        ids.push(copy.id.clone());
        assert_eq!(store.dismiss(&ids[3..4]).await.unwrap(), 1);
        let dismissed_at = outcome_record(&*store, &ids[3]).await.unwrap().dismissed_at;
        assert!(dismissed_at.is_some());

        let all = OutcomesQuery::new;
        let failed = || all().status(OutcomeStatus::Failed);
        let at = |n: usize| {
            let (store, ids) = (&store, &ids);
            async move { outcome_record(&**store, &ids[n]).await.unwrap().finished_at }
        };
        let cases = [
            ("everything", all(), vec![0, 1, 2, 3, 4, 5, 6]),
            ("until", all().until(at(2).await), vec![0, 1]),
            ("since and until", all().since(at(1).await).until(at(4).await), vec![1, 2, 3]),
            ("until the start", all().until(started), vec![]),
            ("until before since", all().since(at(4).await).until(at(1).await), vec![]),
            ("open failures", failed().handled(false), vec![0, 4]),
            ("handled failures", failed().handled(true), vec![1, 3]),
            ("handled", all().handled(true), vec![1, 3]),
            ("not handled", all().handled(false), vec![0, 2, 4, 5, 6]),
            ("open failures of one actor", failed().handled(false).address(&a), vec![0]),
            ("open failures under a prefix", failed().handled(false).prefix("other/"), vec![4]),
            ("open failures since", failed().handled(false).since(at(1).await), vec![4]),
            ("a type", all().message_type("Work"), vec![0, 1, 2, 4, 5, 6]),
            ("a type compared exactly", all().message_type("work"), vec![]),
            ("a type of one actor", all().message_type("Work").address(&a), vec![0, 2, 5]),
            ("a correlation id", all().correlation_id("c1"), vec![0, 2, 4, 5]),
            ("part of a correlation id", all().correlation_id("c"), vec![]),
            ("a correlation id under a prefix", all().correlation_id("c1").prefix("other/"), vec![4]),
            ("a correlation id of one actor", all().correlation_id("c1").address(&a), vec![0, 2, 5]),
            ("a correlation id that failed", failed().correlation_id("c1"), vec![0, 4]),
            ("a correlation id that is open", failed().handled(false).correlation_id("c1"), vec![0, 4]),
            ("a correlation id until", all().correlation_id("c1").until(at(4).await), vec![0, 2]),
            ("a text in the error", all().error_contains("connection refused"), vec![0, 3]),
            ("case included", all().error_contains("Connection"), vec![1]),
            ("no pattern: percent", all().error_contains("100% ["), vec![0]),
            ("no pattern: underscore", all().error_contains("b_1"), vec![0]),
            ("no pattern: underscore for any", all().error_contains("db-1"), vec![]),
            ("beyond ASCII", all().error_contains("é"), vec![3]),
            ("a node", all().node(&NODE_A), vec![0, 3, 4, 6]),
            ("the other node", all().node(&NODE_B), vec![1, 2]),
            ("a node without outcomes", all().node(&node("nobody")), vec![]),
            (
                "several at once",
                failed().handled(false).message_type("Work").node(&NODE_A).error_contains("o").correlation_id("c1"),
                vec![0, 4],
            ),
        ];
        for (what, query, expected) in cases {
            let expected: Vec<MessageId> = expected.into_iter().map(|n: usize| ids[n].clone()).collect();
            assert_eq!(outcomes(&*store, &query).await, expected, "{what}");
        }

        // The marks are in the record, wherever it is read.
        let retried = outcome_record(&*store, &ids[1]).await.unwrap();
        assert_eq!((retried.retried_by, retried.dismissed_at), (Some(copy.id), None));
        let listed = store.outcomes(&failed().handled(true)).await.unwrap().items;
        assert_eq!((listed[1].retried_by.as_ref(), listed[1].dismissed_at), (None, dismissed_at));
        assert_eq!(store.outcomes(&failed().handled(false).limit(1)).await.unwrap().items[0].dismissed_at, None);
    })
    .await
}

/// outcomes - a page that has looked at its bound ends there, short or empty, and continues after the last one it looked
/// at, also in the order of the newest first
pub async fn outcomes_a_page_that_looked_at_its_bound_is_short_and_has_a_next<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let mut ids = Vec::new();
        // Of the seven outcomes, the first, the fifth and the sixth are the ones to find.
        for n in 0..7 {
            let (ty, error) = if [0, 4, 5].contains(&n) { ("Rare", "rare one") } else { ("Common", "common") };
            ids.push(ended(t, message(&a, ty, "c"), &NODE_A, Some(error)).await);
            t.advance(Duration::from_millis(1)).await;
        }
        assert_eq!(store.dismiss(&ids[..1]).await.unwrap(), 1);
        let found = [ids[0].clone(), ids[4].clone(), ids[5].clone()];
        for filter in [
            OutcomesQuery::new().message_type("Rare"),
            OutcomesQuery::new().error_contains("rare"),
            OutcomesQuery::new().message_type("Rare").address(&a),
            OutcomesQuery::new().message_type("Rare").prefix("conformance/a"),
            OutcomesQuery::new().message_type("Rare").correlation_id("c"),
            OutcomesQuery::new().message_type("Rare").status(OutcomeStatus::Failed),
        ] {
            let pages = async |newest_first: bool, limit: usize| {
                let mut query = OutcomesQuery { newest_first, look_at: Some(2), ..filter.clone().limit(limit) };
                let mut pages = Vec::new();
                loop {
                    let page = store.outcomes(&query).await.unwrap();
                    pages.push(page.items.into_iter().map(|o| o.message_id).collect::<Vec<_>>());
                    let Some(next) = page.next else { return pages };
                    query = query.after(next);
                }
            };
            let [first, fifth, sixth] = found.clone();
            // Each page looks at two, so the second finds nothing and has a `next` all the same.
            let expected = [vec![first.clone()], vec![], vec![fifth.clone(), sixth.clone()], vec![]];
            assert_eq!(pages(false, 10).await, expected, "{filter:?}");
            let expected = [vec![sixth.clone()], vec![fifth.clone()], vec![], vec![first.clone()]];
            assert_eq!(pages(true, 10).await, expected, "{filter:?}");
            // A page that is full before it reaches the bound continues after its last item.
            let expected = [vec![first], vec![], vec![fifth], vec![sixth], vec![]];
            assert_eq!(pages(false, 1).await, expected, "{filter:?}");
        }

        // The bound counts what the indexes leave: the open failures are found among themselves.
        let open = OutcomesQuery::new().status(OutcomeStatus::Failed).handled(false).error_contains("rare");
        let page = store.outcomes(&OutcomesQuery { look_at: Some(4), ..open.newest_first() }).await.unwrap();
        assert_eq!(page.items.len(), 2);
        // Without such a filter there is no bound.
        let page = store.outcomes(&OutcomesQuery { look_at: Some(2), ..OutcomesQuery::new() }).await.unwrap();
        assert_eq!((page.items.len(), page.next), (7, None));
    })
    .await
}

/// outcomes - the node and the start are those of the turn that ended the message; a message that no turn ended has
/// neither, and a running one has the start of its claim
pub async fn outcomes_have_the_node_and_the_start_of_the_turn_that_ended_them<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let first = t.send(&a).await;
        // An earlier attempt on another node, whose lease ran out, is not the one that ended it.
        let lost = t.claim_one_expired(&NODE_B).await;
        let claim = t.claim_one_long_node(&NODE_A).await;
        assert!(claim.claimed_at > lost.claimed_at);
        let started = Some(claim.claimed_at);
        let status = store.status(&first.id).await.unwrap();
        let running = match status {
            Some(MessageStatus::Running { node, started_at, .. }) => (node, started_at),
            other => panic!("expected Running, got {other:?}"),
        };
        assert_eq!(running, (NODE_A.clone(), started));
        store.renew(&a, claim.epoch, LONG_LEASE).await.unwrap();
        assert_eq!(store.running_turn(&a).await.unwrap().unwrap().started_at, started, "a renewal does not move it");
        let turns = store.running_turns(None, "", None, 10).await.unwrap().items;
        assert_eq!(turns[0].started_at, started);

        // The turn cancels a message, which no turn ended.
        let cancelled = t.send(&a).await;
        t.commit_ok(CommitRequest { cancels: vec![cancelled.id.clone()], ..done(&claim) }).await;
        let ran = async |id: &MessageId| {
            let record = outcome_record(&*store, id).await.unwrap();
            (record.node, record.started_at)
        };
        assert_eq!(ran(&first.id).await, (Some(NODE_A.clone()), started));
        assert_eq!(ran(&cancelled.id).await, (None, None));
        let listed = store.outcomes(&OutcomesQuery::new().node(&NODE_A)).await.unwrap().items;
        assert_eq!((listed.len(), listed[0].started_at), (1, started));

        // A delete purges, on no node, also the message of a turn that runs.
        let purged = t.send(&a).await;
        t.claim_one_long().await;
        store.delete(&a, &MessageId::random()).await.unwrap();
        assert_eq!(ran(&purged.id).await, (None, None));

        // A turn that stops its actor ran on its node; what it purges did not.
        let b = t.new_actor(&TYPE, json!({})).await;
        let (stop, rest) = (t.send(&b).await, t.send(&b).await);
        let claim = t.claim_one_node(&NODE_B).await;
        t.commit_ok(CommitRequest { state: StateChange::Stop, ..done(&claim) }).await;
        assert_eq!(ran(&stop.id).await, (Some(NODE_B.clone()), Some(claim.claimed_at)));
        assert_eq!(ran(&rest.id).await, (None, None));

        // The claim that finds the claim limit runs nothing: its node is not where the message ran.
        let c = t.new_actor(&TYPE, json!({})).await;
        let limited = t.send(&c).await;
        let failed = ending(&t.claim_one_node(&NODE_B).await, TurnOutcome::Failed("claim limit: 1 lost claims".into()));
        t.commit_ok(failed.with_cause(FailureCause::ClaimLimit)).await;
        assert_eq!(ran(&limited.id).await, (None, None));
    })
    .await
}

/// The epoch of the claims of [`older_claims_have_no_start`].
pub(crate) const OLD_EPOCH: i64 = 1_000_000;

/// Runs beside nodes that write no start, as those of 0.41.0. `old_claim` claims an actor as such a node does, for its
/// first message and with [`OLD_EPOCH`]. Whatever ended the lease on a newer node, it cleared the start of that turn.
/// The start of a turn whose lease ran out stays, when the old node is the next to claim the actor.
pub(crate) async fn older_claims_have_no_start(store: &dyn Backend, old_claim: impl AsyncFn(&ActorAddress)) {
    store.register(type_def(&TYPE, "fixture")).await.unwrap();
    let ttl = Duration::from_millis(200);
    for end in ["commit", "reschedule", "release", "cancel", "purge", "lost"] {
        let actor = ActorAddress::parse(&format!("{}/{end}", *TYPE)).unwrap();
        store.create(&actor, json!({}), None).await.unwrap();
        let sent = enqueue_ok(store, message(&actor, "Msg", "")).await;
        let claim = single(claim_on(store, &[&TYPE], &NODE_A, ttl, 10).await);
        if ["cancel", "purge", "lost"].contains(&end) {
            tokio::time::sleep(ttl * 2).await;
        }
        let again = Delivery::At(claim.claimed_at);
        match end {
            "commit" => drop(store.commit(done(&claim)).await.unwrap()),
            "reschedule" => {
                let outcome = TurnOutcome::Rescheduled { delivery: again, error: "again".into() };
                drop(store.commit(ending(&claim, outcome)).await.unwrap());
            }
            "release" => store.release(&actor, claim.epoch).await.unwrap(),
            "cancel" => assert!(matches!(store.cancel(&sent.id).await.unwrap(), CancelResult::Cancelled(_))),
            "purge" => assert_eq!(store.purge(&actor).await.unwrap(), Some(1)),
            _ => {}
        }
        if ["commit", "cancel", "purge"].contains(&end) {
            enqueue_ok(store, message(&actor, "Msg", "")).await;
        }
        old_claim(&actor).await;
        let left = (end == "lost").then_some(claim.claimed_at);
        let turn = store.running_turn(&actor).await.unwrap().expect("the old node runs it");
        assert_eq!(turn.started_at, left, "after {end}");
        let request = CommitRequest::new(actor, OLD_EPOCH, turn.message_id.clone(), TurnOutcome::Done);
        assert!(matches!(store.commit(request).await.unwrap(), CommitResult::Committed { .. }), "after {end}");
        let ended = outcome_record(store, &turn.message_id).await.unwrap();
        assert_eq!((ended.node, ended.started_at), (Some(turn.node), left), "after {end}");
    }
}

/// outcomes - an outcome made again under an id whose earlier outcome was retried and dismissed has neither mark
pub async fn outcomes_made_again_under_an_old_id_have_neither_mark<B: FixtureFactory>(backend: &B) {
    // The retention of the store is over while the outcome is still there: nothing has swept it.
    store_test_with(backend, tick_retention(backend), DEFAULT_TIMEOUT, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let failed = async || {
            t.send_id(&a, MessageId::new("again").unwrap()).await;
            let claim = t.claim_one().await;
            t.commit_ok(ending(&claim, TurnOutcome::Failed("boom".into()))).await;
            outcome_record(&*store, &claim.message.id).await.unwrap()
        };
        let old = failed().await;
        let copy = OutgoingMessage { caused_by: Some(old.message_id.clone()), ..message(&a, "Msg", "") };
        store.enqueue_retry(&old.message_id, copy, RetryUnless::Handled).await.unwrap().expect("a copy");
        let claim = t.claim_one().await;
        t.commit_ok(done(&claim)).await;
        assert_eq!(store.dismiss(std::slice::from_ref(&old.message_id)).await.unwrap(), 1);
        t.advance_ticks(RETENTION_TICKS + 1).await;

        let new = failed().await;
        assert!(new.finished_at > old.finished_at);
        assert_eq!((new.retried_by, new.dismissed_at), (None, None));
        let open = OutcomesQuery::new().status(OutcomeStatus::Failed).handled(false);
        assert_eq!(outcomes(&*store, &open).await, [old.message_id]);
    })
    .await
}

/// outcomes and messages - a filter that is empty, too long or holds a NUL is refused, and so is a cursor of the other
/// order of messages
pub async fn outcomes_and_messages_refuse_a_filter_that_nothing_can_match<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let system = ActorSystem::builder(Store::from_backend(t.store())).build();
        let long = |n: usize| "é".repeat(n);
        let outcomes = OutcomesQuery::new;
        for query in [
            outcomes().message_type(""),
            outcomes().message_type(long(201)),
            outcomes().correlation_id(""),
            outcomes().correlation_id(long(1001)),
            outcomes().error_contains(""),
            outcomes().error_contains(long(201)),
            outcomes().error_contains("a\0b"),
            outcomes().until(chrono::DateTime::<chrono::Utc>::MAX_UTC),
        ] {
            assert!(matches!(system.outcomes(&query).await, Err(OpError::Invalid(_))), "{query:?}");
        }
        for query in [outcomes().message_type(long(200)), outcomes().correlation_id(long(1000))] {
            assert_eq!(system.outcomes(&query).await.unwrap().items.len(), 0);
        }
        let messages = MessageFilter::new;
        for filter in [
            messages().message_type(""),
            messages().message_type(long(201)),
            messages().correlation_id(""),
            messages().correlation_id("a\0b"),
        ] {
            let listed = system.list_pending(filter.clone(), None, 10).await;
            assert!(matches!(listed, Err(OpError::Invalid(_))), "{filter:?}");
        }

        for _ in 0..2 {
            let a = t.new_actor(&TYPE, json!({})).await;
            t.send(&a).await;
        }
        let (pending, overdue) = (messages(), messages().overdue());
        for (from, to) in [(&pending, &overdue), (&overdue, &pending)] {
            let cursor = store.list_pending(from, None, 1).await.unwrap().next.expect("another page");
            assert!(
                matches!(store.list_pending(to, Some(&cursor), 1).await, Err(StoreError::Invalid(_))),
                "{cursor:?}"
            );
        }
    })
    .await
}

/// messages - each filter takes exactly its messages, alone and with the others, in the order of the mailboxes
pub async fn messages_are_listed_by_each_filter_with_pages<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let b = t.new_actor_named(&TYPE, "b", json!({})).await;
        let other = t.new_actor_named(&OTHER, "o", json!({})).await;
        let mut ids = Vec::new();
        for (to, ty, correlation) in [
            (&a, "Work", "c1"),
            (&a, "Tidy", "c2"),
            (&a, "Work", ""),
            (&b, "Work", "c1"),
            (&b, "Tidy", "c1"),
            (&other, "Work", "c1"),
        ] {
            ids.push(enqueue_ok(&*store, message(to, ty, correlation)).await.id);
        }
        let all = MessageFilter::new;
        let cases = [
            (all(), vec![0, 1, 2, 3, 4, 5]),
            (all().message_type("Work"), vec![0, 2, 3, 5]),
            (all().message_type("work"), vec![]),
            (MessageFilter::prefix("conformance/").message_type("Work"), vec![0, 2, 3]),
            (all().correlation_id("c1"), vec![0, 3, 4, 5]),
            (all().correlation_id("c"), vec![]),
            (MessageFilter::prefix("conformance/b").correlation_id("c1"), vec![3, 4]),
            (all().correlation_id("c1").message_type("Work"), vec![0, 3, 5]),
        ];
        let check = async |when: &str, gone: Option<usize>| {
            for (filter, expected) in &cases {
                let left = expected.iter().filter(|n| Some(**n) != gone);
                let expected: Vec<MessageId> = left.map(|n: &usize| ids[*n].clone()).collect();
                assert_eq!(messages(&*store, filter).await, expected, "{when}: {filter:?}");
            }
        };
        check("pending", None).await;
        let claims = t.claim_limit(10).await;
        check("running", None).await;
        t.commit_ok(done(claims.iter().find(|c| c.actor == a).unwrap())).await;
        check("the first has ended", Some(0)).await;
    })
    .await
}

/// messages - a page that has looked at its bound ends there, short or empty, and continues after the last one it looked
/// at, a message or with `overdue` an actor
pub async fn messages_a_page_that_looked_at_its_bound_is_short_and_has_a_next<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let mut ids = Vec::new();
        for n in 0..7 {
            let actor = t.new_actor_named(&TYPE, &format!("a{n}"), json!({})).await;
            let ty = if [0, 4, 5].contains(&n) { "Rare" } else { "Common" };
            ids.push(enqueue_ok(&*store, message(&actor, ty, "c")).await.id);
            t.advance(Duration::from_millis(1)).await;
        }
        let rare = || MessageFilter::new().message_type("Rare");
        for filter in [rare(), rare().correlation_id("c"), rare().overdue(), rare().overdue().correlation_id("c")] {
            let filter = MessageFilter { look_at: Some(2), ..filter };
            for (limit, expected) in
                [(10, vec![vec![0], vec![], vec![4, 5], vec![]]), (1, vec![vec![0], vec![], vec![4], vec![5], vec![]])]
            {
                let (mut pages, mut cursor) = (Vec::new(), None);
                loop {
                    let page = store.list_pending(&filter, cursor.as_ref(), limit).await.unwrap();
                    let index = |m: &Message| ids.iter().position(|id| *id == m.id).unwrap();
                    pages.push(page.items.iter().map(index).collect::<Vec<_>>());
                    cursor = page.next;
                    if cursor.is_none() {
                        break;
                    }
                }
                assert_eq!(pages, expected, "{filter:?}");
            }
        }
        let overdue = MessageFilter { look_at: Some(2), ..MessageFilter::new().overdue() };
        assert_eq!(store.list_pending(&overdue, None, 10).await.unwrap().items.len(), 7, "no bound without a filter");
    })
    .await
}

/// messages - the overdue ones are the message that each actor would run next, when it is due and neither running nor
/// held by a pause, the longest overdue first
pub async fn messages_overdue_are_the_next_of_each_actor_that_nobody_runs_the_longest_due_first<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let store = t.store();
        let overdue = MessageFilter::new().overdue();
        assert!(messages(&*store, &overdue).await.is_empty());
        let mut firsts = Vec::new();
        // The later an actor is in the order of address, the longer it waits.
        for key in ["e", "d", "c", "b", "a"] {
            let actor = t.new_actor_named(&TYPE, key, json!({})).await;
            let first = enqueue_ok(&*store, message(&actor, if key == "d" { "Tidy" } else { "Work" }, key)).await;
            t.send(&actor).await; // the next one waits for the first
            firsts.push((actor, first.id));
            t.advance(Duration::from_millis(1)).await;
        }
        let later = t.new_actor_named(&TYPE, "later", json!({})).await;
        t.send_at(&later, Delivery::After(Duration::from_secs(3600))).await;
        t.new_actor_named(&TYPE, "empty", json!({})).await;
        let other = t.new_actor_named(&OTHER, "o", json!({})).await;
        let others = t.send(&other).await;

        let of = |keys: &[usize]| keys.iter().map(|n| firsts[*n].1.clone()).collect::<Vec<_>>();
        let in_type = MessageFilter::prefix("conformance/").overdue();
        assert_eq!(messages(&*store, &in_type).await, of(&[0, 1, 2, 3, 4]));
        assert_eq!(messages(&*store, &MessageFilter::prefix("other/").overdue()).await, [others.id]);
        assert_eq!(messages(&*store, &in_type.clone().message_type("Work")).await, of(&[0, 2, 3, 4]));
        assert_eq!(messages(&*store, &in_type.clone().message_type("Msg")).await, of(&[]), "the second does not count");
        assert_eq!(messages(&*store, &in_type.clone().correlation_id("c")).await, of(&[2]));

        // Paused, deleted and running actors are not waiting for capacity; an expired lease holds nothing back.
        store.set_paused(&firsts[1].0, true).await.unwrap();
        store.delete(&firsts[2].0, &MessageId::random()).await.unwrap();
        let claims = t.claim_with(&[&TYPE], &NODE_A, t.ttl(), 1).await;
        assert_eq!(claims.len(), 1);
        let running = firsts.iter().position(|(actor, _)| *actor == claims[0].actor).unwrap();
        let left: Vec<usize> = [0, 3, 4].into_iter().filter(|n| *n != running).collect();
        assert_eq!(messages(&*store, &in_type).await, of(&left));
        t.expire_lease().await;
        assert_eq!(messages(&*store, &in_type).await, of(&[0, 3, 4]));
        store.set_paused(&firsts[1].0, false).await.unwrap();
        assert_eq!(messages(&*store, &in_type).await, of(&[0, 1, 3, 4]));
    })
    .await
}
