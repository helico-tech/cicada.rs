//! Projections (ADR 0102): an actor's rows are replaced only by a result of its current snapshot and never for a
//! version below a complete one; the store names the actors a version is behind on and removes an actor's projection
//! data with the actor; a complete version removes the older ones; rows are read by filters, an order and pages; a
//! removal takes every version of a name.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::address::{ActorAddress, TypeName};
use crate::store::projection::{
    Behind, CompleteResult, CountRows, Group, Life, ProjectionRow, ProjectionVersion, ReadRows, RemoveResult,
    ReplaceResult, RowsFilter, StoredProjection, StoredRow,
};
use crate::store::{
    ActorCreate, Backend, CommitRequest, Control, ControlEffect, CreateResult, MessageId, Page, StateChange, Store,
    StoreError,
};
use crate::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};

const NAME: &str = "conformance.list";

/// A row with `key`, `ord` and the filter `state`.
fn row(key: &str, ord: i64, state: &str) -> ProjectionRow {
    let filters: Map<String, Value> = [("state".to_owned(), json!(state))].into_iter().collect();
    ProjectionRow { key: key.into(), ord, filters, row: json!({"key": key, "state": state}) }
}

/// The filter of the rows that have one of the values in each of the fields.
fn fields(of: &[(&str, &[&str])]) -> RowsFilter {
    let values = |values: &[&str]| values.iter().map(|value| (*value).to_owned()).collect();
    RowsFilter {
        fields: of.iter().map(|(name, any)| ((*name).to_owned(), values(any))).collect(),
        ..Default::default()
    }
}

/// The snapshot of `actor` a runner would have read: its life and version.
async fn snapshot(store: &dyn Backend, actor: &ActorAddress) -> (Life, i64) {
    let (record, life) = store.projection_source(actor).await.unwrap().expect("the actor exists");
    (life, record.version)
}

/// Writes `rows` for `actor` in `version` of [`NAME`], made from its current snapshot.
async fn write(store: &dyn Backend, version: u32, actor: &ActorAddress, rows: Vec<ProjectionRow>) -> ReplaceResult {
    let (life, at) = snapshot(store, actor).await;
    store.replace_rows(NAME, version, actor, life, at, rows).await.unwrap()
}

/// Commits a turn of `actor` that writes a new state, so its version goes up by 1.
async fn bump<F: StoreFixture>(t: &Env<F>, actor: &ActorAddress) {
    t.send(actor).await;
    let c = single(t.claim_with(&[actor.type_name()], &NODE_A, LONG_LEASE, 10).await);
    assert_eq!(&c.actor, actor);
    t.commit_ok(CommitRequest { state: StateChange::NewState(json!({"n": c.epoch})), ..done(&c) }).await;
}

/// Every row of `version` of [`NAME`], ascending; `None` when the version is not recorded.
async fn all_rows(store: &dyn Backend, version: u32) -> Option<Vec<StoredRow>> {
    match store.read_rows(NAME, version, &RowsFilter::default(), false, None, 1000).await.unwrap() {
        ReadRows::Rows(page) => Some(page.items),
        ReadRows::Superseded => None,
    }
}

/// The keys of the rows of `actor` in `version` of [`NAME`].
async fn keys_of(store: &dyn Backend, version: u32, actor: &ActorAddress) -> Vec<String> {
    let rows = all_rows(store, version).await.unwrap_or_default();
    rows.into_iter().filter(|r| &r.source == actor).map(|r| r.key).collect()
}

/// The actors version `version` of [`NAME`] is behind on among those of [`TYPE`].
async fn behind(store: &dyn Backend, version: u32) -> Vec<ActorAddress> {
    let types = BTreeSet::from([TYPE.clone()]);
    let page: Page<Behind> = store.projection_lag(NAME, version, &types, None, 100).await.unwrap();
    page.items.into_iter().map(|b| b.address).collect()
}

fn versions(list: &[(u32, bool)]) -> Vec<ProjectionVersion> {
    list.iter().map(|(version, complete)| ProjectionVersion { version: *version, complete: *complete }).collect()
}

fn page(result: ReadRows) -> Page<StoredRow> {
    match result {
        ReadRows::Rows(page) => page,
        ReadRows::Superseded => panic!("expected rows, got Superseded"),
    }
}

/// projections - rows of the actor's current snapshot replace its earlier ones, and only those remain
pub async fn projections_a_current_result_replaces<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        for _ in 0..3 {
            bump(t, &a).await;
        }
        assert_eq!(snapshot(&*store, &a).await.1, 3);
        assert_eq!(
            write(&*store, 1, &a, vec![row("v3a", 1, "open"), row("v3b", 2, "open")]).await,
            ReplaceResult::Replaced
        );
        bump(t, &a).await;
        assert_eq!(write(&*store, 1, &a, vec![row("v4", 1, "done")]).await, ReplaceResult::Replaced);
        assert_eq!(keys_of(&*store, 1, &a).await, ["v4"]);
        assert_eq!(store.projection_versions(NAME).await.unwrap(), versions(&[(1, false)]), "recorded, incomplete");
    })
    .await
}

/// projections - rows made from a snapshot older than the one last written, from a version above the actor's, from
/// an earlier life of the actor, or of a deleted actor are refused and write nothing
pub async fn projections_an_older_result_another_life_or_a_gone_actor_writes_nothing<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let (life, _) = snapshot(&*store, &a).await;
        let ahead = store.replace_rows(NAME, 1, &a, life, 1, vec![row("ahead", 1, "open")]).await.unwrap();
        assert_eq!(ahead, ReplaceResult::Stale, "a version above the actor's");
        assert_eq!(all_rows(&*store, 1).await, None, "nothing written, not even the version");
        for _ in 0..4 {
            bump(t, &a).await;
        }
        assert_eq!(write(&*store, 1, &a, vec![row("v4", 1, "open")]).await, ReplaceResult::Replaced);
        let older = store.replace_rows(NAME, 1, &a, life, 3, vec![row("v3", 1, "open")]).await.unwrap();
        assert_eq!(older, ReplaceResult::Stale, "older than the rows written");
        assert_eq!(keys_of(&*store, 1, &a).await, ["v4"]);
        assert_eq!(write(&*store, 2, &a, vec![]).await, ReplaceResult::Replaced, "another projection version");
        let other_version = store.replace_rows(NAME, 2, &a, life, 3, vec![row("v3", 1, "open")]).await.unwrap();
        assert_eq!(other_version, ReplaceResult::Stale, "each version keeps what it wrote");

        // Another life: rows of the old one arrive after a delete and a create, a tick later.
        t.advance_ticks(1).await;
        store.delete(&a, &MessageId::new("delete-a").unwrap()).await.unwrap();
        t.new_actor_named(&TYPE, "a", json!({})).await;
        assert_ne!(snapshot(&*store, &a).await.0, life, "another life");
        let old_life = store.replace_rows(NAME, 1, &a, life, 0, vec![row("old", 1, "open")]).await.unwrap();
        assert_eq!(old_life, ReplaceResult::Stale, "another life");
        assert!(keys_of(&*store, 1, &a).await.is_empty());

        let b = t.new_actor(&TYPE, json!({})).await;
        let (life, version) = snapshot(&*store, &b).await;
        store.delete(&b, &MessageId::new("delete-b").unwrap()).await.unwrap();
        let gone = store.replace_rows(NAME, 1, &b, life, version, vec![row("k", 1, "open")]).await.unwrap();
        assert_eq!(gone, ReplaceResult::Gone);
        assert!(keys_of(&*store, 1, &b).await.is_empty());
    })
    .await
}

/// projections - a busy actor gets the rows of a snapshot older than its own but newer than the last written, and
/// stays behind until a write catches its version
pub async fn projections_a_busy_actor_gets_rows_of_an_older_snapshot<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let (life, _) = snapshot(&*store, &a).await;
        bump(t, &a).await;
        bump(t, &a).await;
        assert_eq!(write(&*store, 1, &a, vec![row("v2", 1, "open")]).await, ReplaceResult::Replaced);
        for _ in 0..3 {
            bump(t, &a).await;
        }
        assert_eq!(snapshot(&*store, &a).await.1, 5);
        let busy = store.replace_rows(NAME, 1, &a, life, 4, vec![row("v4", 1, "open")]).await.unwrap();
        assert_eq!(busy, ReplaceResult::Replaced);
        assert_eq!(keys_of(&*store, 1, &a).await, ["v4"]);
        assert_eq!(behind(&*store, 1).await, std::slice::from_ref(&a), "still behind");
        let again = store.replace_rows(NAME, 1, &a, life, 4, vec![row("v4", 1, "open")]).await.unwrap();
        assert_eq!(again, ReplaceResult::Unchanged { before: 4 }, "the same snapshot again");
        assert_eq!(write(&*store, 1, &a, vec![row("v5", 1, "open")]).await, ReplaceResult::Replaced);
        assert!(behind(&*store, 1).await.is_empty(), "caught up");
    })
    .await
}

/// projections - rows equal to those the actor has write only the version they are of; a difference in the number of
/// rows, a key, an order, a filter field or the row itself replaces them
pub async fn projections_rows_that_stay_the_same_write_only_the_version<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let numbers = ProjectionRow { row: json!({"f": 0.1, "e": 1e2, "i": 7, "n": null}), ..row("n", 3, "open") };
        let same = || vec![row("x", 1, "open"), row("y", 2, "done"), numbers.clone()];
        let mut reordered = same();
        reordered.reverse();
        assert_eq!(write(&*store, 1, &a, same()).await, ReplaceResult::Replaced);
        bump(t, &a).await;
        assert_eq!(write(&*store, 1, &a, reordered).await, ReplaceResult::Unchanged { before: 0 });
        assert!(behind(&*store, 1).await.is_empty(), "its version is written");
        assert_eq!(all_rows(&*store, 1).await.unwrap().len(), 3);
        assert_eq!(write(&*store, 1, &a, same()).await, ReplaceResult::Unchanged { before: 1 }, "of one snapshot");
        assert_eq!(write(&*store, 2, &a, same()).await, ReplaceResult::Replaced, "each version has its own rows");

        let mut filters = row("x", 1, "open");
        filters.filters.insert("state".into(), json!("shut"));
        let mut content = row("x", 1, "open");
        content.row = json!({"key": "x", "state": "open", "more": 1});
        let others = [
            ("an order", vec![row("x", 9, "open"), row("y", 2, "done")]),
            ("a filter field", vec![filters, row("y", 2, "done")]),
            ("the row", vec![content, row("y", 2, "done")]),
            ("a key", vec![row("z", 1, "open"), row("y", 2, "done")]),
            ("fewer rows", vec![row("x", 1, "open")]),
            ("more rows", vec![row("x", 1, "open"), row("y", 2, "done"), row("z", 3, "done")]),
            ("no rows", vec![]),
        ];
        for (what, rows) in others {
            write(&*store, 1, &a, vec![row("x", 1, "open"), row("y", 2, "done")]).await;
            assert_eq!(write(&*store, 1, &a, rows.clone()).await, ReplaceResult::Replaced, "{what}");
            assert_eq!(write(&*store, 1, &a, rows).await, ReplaceResult::Unchanged { before: 1 }, "{what}, again");
        }

        write(&*store, 1, &a, same()).await;
        store.delete(&a, &MessageId::new("delete-a").unwrap()).await.unwrap();
        t.new_actor_named(&TYPE, "a", json!({})).await;
        assert_eq!(write(&*store, 1, &a, same()).await, ReplaceResult::Replaced, "another life has no rows yet");
    })
    .await
}

/// projections - of writers of one snapshot at once one replaces and the others find its rows, and one set remains
pub async fn projections_two_writers_of_one_snapshot_leave_one_set<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let a = t.new_actor(&TYPE, json!({})).await;
        bump(t, &a).await;
        let (life, version) = snapshot(&*t.store(), &a).await;
        for round in 0..5 {
            let target = a.clone();
            let results = t
                .concurrently(4, move |_, peer| {
                    let a = target.clone();
                    async move {
                        let rows = (0..50).map(|i| row(&format!("k{i:02}"), i + round, "open")).collect();
                        peer.replace_rows(NAME, 1, &a, life, version, rows).await.unwrap()
                    }
                })
                .await;
            let replaced = results.iter().filter(|r| **r == ReplaceResult::Replaced).count();
            let unchanged = results.iter().filter(|r| **r == ReplaceResult::Unchanged { before: version }).count();
            assert_eq!((replaced, unchanged), (1, 3), "{results:?}");
            let keys = keys_of(&*t.store(), 1, &a).await;
            assert_eq!(keys, (0..50).map(|i| format!("k{i:02}")).collect::<Vec<_>>());
        }
    })
    .await
}

/// projections - rows for a version below a complete one are refused and write nothing
pub async fn projections_a_superseded_version_writes_nothing<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        assert_eq!(store.complete_projection(NAME, 2).await.unwrap(), CompleteResult::Completed);
        assert_eq!(write(&*store, 1, &a, vec![row("k", 1, "open")]).await, ReplaceResult::Superseded);
        assert_eq!(store.projection_versions(NAME).await.unwrap(), versions(&[(2, true)]));
        assert_eq!(write(&*store, 3, &a, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced, "a higher one");
        assert_eq!(write(&*store, 2, &a, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced, "the complete one");
    })
    .await
}

/// projections - the lag of a version holds the actors never handled and those changed since, not the unchanged
/// ones, in address order and pages, and only of the given types
pub async fn projections_the_lag_names_new_and_changed_actors<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let new = t.new_actor_named(&TYPE, "a-new", json!({})).await;
        let changed = t.new_actor_named(&TYPE, "b-changed", json!({})).await;
        let same = t.new_actor_named(&TYPE, "c-same", json!({})).await;
        t.register_type(&OTHER).await;
        t.new_actor_named(&OTHER, "elsewhere", json!({})).await;
        assert_eq!(write(&*store, 1, &changed, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        assert_eq!(write(&*store, 1, &same, vec![]).await, ReplaceResult::Replaced, "no rows is handled too");
        bump(t, &changed).await;
        assert_eq!(behind(&*store, 1).await, [new.clone(), changed.clone()]);
        let types = BTreeSet::from([TYPE.clone()]);
        let first = store.projection_lag(NAME, 1, &types, None, 1).await.unwrap();
        let (_, version) = snapshot(&*store, &new).await;
        assert_eq!(first.items, [Behind { address: new.clone(), version }]);
        let second = store.projection_lag(NAME, 1, &types, first.next.as_ref(), 1).await.unwrap();
        assert_eq!(second.items.iter().map(|b| &b.address).collect::<Vec<_>>(), [&changed]);
        assert_eq!(second.items[0].version, 1);
        assert_eq!(second.next, None, "the last page");
        assert_eq!(behind(&*store, 2).await, [new, changed, same], "a new version is behind on every actor");
        assert!(store.projection_lag(NAME, 1, &BTreeSet::new(), None, 10).await.unwrap().items.is_empty());
    })
    .await
}

/// projections - the types with a handled actor are found in every version, among the given ones, until their last
/// handled actor is deleted
pub async fn projections_the_types_with_a_handled_actor<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        // Names that start with that of another type, up to the characters beside the `/` of an address.
        let names = ["kind", "kind.sub", "kind0", "kin"].map(|name| TypeName::parse(name).unwrap());
        let [kind, sub, zero, kin] = &names;
        let all = BTreeSet::from(names.clone());
        for name in &names {
            t.register_type(name).await;
        }
        let found = async |among: &BTreeSet<TypeName>| store.projection_types(NAME, among).await.unwrap();
        assert!(found(&all).await.is_empty(), "no version at all");
        let a = t.new_actor_named(sub, "a", json!({})).await;
        let b = t.new_actor_named(zero, "b", json!({})).await;
        t.new_actor_named(kind, "never", json!({})).await;
        assert_eq!(write(&*store, 1, &a, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        assert_eq!(write(&*store, 2, &b, vec![]).await, ReplaceResult::Replaced, "no rows is handled too");
        assert_eq!(found(&all).await, BTreeSet::from([sub.clone(), zero.clone()]));
        assert_eq!(found(&BTreeSet::from([sub.clone(), kin.clone()])).await, BTreeSet::from([sub.clone()]));
        assert!(found(&BTreeSet::new()).await.is_empty());
        assert!(store.projection_types("test.other", &all).await.unwrap().is_empty(), "another projection");
        store.delete(&a, &MessageId::random()).await.unwrap();
        assert_eq!(found(&all).await, BTreeSet::from([zero.clone()]));
    })
    .await
}

/// projections - a commit that deletes a handled actor and creates it again removes its old rows and handled
/// snapshot, on every store
pub async fn projections_deleted_and_created_in_one_commit<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let p = t.new_actor_named(&TYPE, "p", json!({})).await;
        let x = t.new_actor_named(&TYPE, "x", json!({})).await;
        assert_eq!(write(&*store, 1, &x, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        restart(t, &p, &x).await;
        assert!(keys_of(&*store, 1, &x).await.is_empty(), "its old rows are gone");
        assert_eq!(behind(&*store, 1).await, [p, x], "and so is its handled snapshot");
    })
    .await
}

/// Deletes `x` and creates it again in one commit of a turn of `p`, which has no other message.
async fn restart<F: StoreFixture>(t: &Env<F>, p: &ActorAddress, x: &ActorAddress) {
    t.send(p).await;
    let c = t.claim_one().await;
    assert_eq!(&c.actor, p);
    let create =
        ActorCreate { address: x.clone(), state: json!({}), child: false, pinned_to: None, labels: Default::default() };
    let restart = CommitRequest {
        controls: vec![Control { effect: ControlEffect::Delete, actor: x.clone() }],
        creates: vec![create],
        ..done(&c)
    };
    t.commit_ok(restart).await;
}

/// Asserts that a result of the life that ended, at `old`, writes nothing for the new life of `x`, which was created
/// at `created_at`: neither before the new life has rows nor after.
async fn a_late_result_writes_nothing<F: StoreFixture>(
    t: &Env<F>,
    x: &ActorAddress,
    old: (Life, i64),
    created_at: Timestamp,
) {
    t.fixture.set_created_at(x, created_at).await;
    let store = t.store();
    assert_eq!(store.get(x).await.unwrap().unwrap().created_at, created_at);
    let late = || async { store.replace_rows(NAME, 1, x, old.0, old.1, vec![row("old", 1, "open")]).await.unwrap() };
    assert_eq!(late().await, ReplaceResult::Stale, "before the new life has rows");
    assert_eq!(all_rows(&*store, 1).await.unwrap_or_default(), [], "nothing written");
    assert!(behind(&*store, 1).await.contains(x), "a scan finds the new life");
    assert_eq!(write(&*store, 1, x, vec![row("new", 1, "open")]).await, ReplaceResult::Replaced);
    assert_eq!(late().await, ReplaceResult::Stale, "after the new life has rows");
    assert_eq!(keys_of(&*store, 1, x).await, ["new"]);
    assert!(!behind(&*store, 1).await.contains(x), "the new life is handled");
}

/// projections - a late result of a deleted actor writes nothing for the one created again at the same creation time
pub async fn projections_a_late_result_of_another_life_at_the_same_time_writes_nothing<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let x = t.new_actor_named(&TYPE, "x", json!({})).await;
        let old = snapshot(&*t.store(), &x).await;
        let created_at = t.store().get(&x).await.unwrap().unwrap().created_at;
        t.store().delete(&x, &MessageId::new("delete-x").unwrap()).await.unwrap();
        t.new_actor_named(&TYPE, "x", json!({})).await;
        a_late_result_writes_nothing(t, &x, old, created_at).await;
    })
    .await
}

/// projections - the same when the clock stepped back between the two lives. A store that keeps its time monotonic gives
/// the next life the same creation time. One that reads the clock (PostgreSQL) gives it an earlier one, and a life after
/// that, once the clock has caught up, can get the creation time of the first: that is the case only the number tells.
pub async fn projections_a_late_result_of_another_life_after_a_step_back_writes_nothing<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        t.advance_ticks(1).await;
        let x = t.new_actor_named(&TYPE, "x", json!({})).await;
        let old = snapshot(&*t.store(), &x).await;
        let created_at = t.store().get(&x).await.unwrap().unwrap().created_at;
        t.store().delete(&x, &MessageId::new("delete-x").unwrap()).await.unwrap();
        if t.fixture.supports_clock_step_back() {
            t.fixture.step_back(t.ticks(1)).await;
        }
        t.new_actor_named(&TYPE, "x", json!({})).await;
        let again = t.store().get(&x).await.unwrap().unwrap().created_at;
        if t.fixture.supports_clock_step_back() {
            assert_eq!(again, created_at, "the store holds its time still until the clock has caught up");
            a_late_result_writes_nothing(t, &x, old, again).await;
        } else {
            a_late_result_writes_nothing(t, &x, old, minus(created_at, t.ticks(1))).await;
        }
        t.store().delete(&x, &MessageId::new("delete-x-again").unwrap()).await.unwrap();
        t.new_actor_named(&TYPE, "x", json!({})).await;
        a_late_result_writes_nothing(t, &x, old, created_at).await;
    })
    .await
}

/// projections - the same when one commit deletes the actor and creates it again, which PostgreSQL does in its row
pub async fn projections_a_late_result_of_an_actor_restarted_in_one_commit_writes_nothing<B: FixtureFactory>(
    backend: &B,
) {
    store_test(backend, async |t| {
        let p = t.new_actor_named(&TYPE, "p", json!({})).await;
        let x = t.new_actor_named(&TYPE, "x", json!({})).await;
        let created_at = t.store().get(&x).await.unwrap().unwrap().created_at;
        // Twice: the first restart follows a create, the second one another restart.
        for _ in 0..2 {
            let old = snapshot(&*t.store(), &x).await;
            restart(t, &p, &x).await;
            a_late_result_writes_nothing(t, &x, old, created_at).await;
        }
    })
    .await
}

/// projections - the lag names an actor of another life than the handled one, also at the same creation time and
/// version
pub async fn projections_the_lag_names_another_life_at_the_same_time<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        if !assume(t.fixture.supports_removing_rows(), "needs a removal past the store") {
            return;
        }
        let store = t.store();
        let x = t.new_actor_named(&TYPE, "x", json!({})).await;
        let created_at = store.get(&x).await.unwrap().unwrap().created_at;
        assert_eq!(write(&*store, 1, &x, vec![row("old", 1, "open")]).await, ReplaceResult::Replaced);
        // The row alone goes, as a delete by hand does: the handled snapshot of the old life stays.
        t.fixture.remove_row(&x).await;
        t.new_actor_named(&TYPE, "x", json!({})).await;
        t.fixture.set_created_at(&x, created_at).await;
        assert_eq!(behind(&*store, 1).await, std::slice::from_ref(&x));
        assert_eq!(write(&*store, 1, &x, vec![row("new", 1, "open")]).await, ReplaceResult::Replaced);
        assert!(behind(&*store, 1).await.is_empty());
        assert_eq!(keys_of(&*store, 1, &x).await, ["new"]);
    })
    .await
}

/// projections - every create gives its actor a life of its own: from outside, several of one commit, and a restart
pub async fn projections_every_create_starts_a_life_of_its_own<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let p = t.new_actor_named(&TYPE, "p", json!({})).await;
        let q = t.new_actor_named(&TYPE, "q", json!({})).await;
        let mut lives = vec![snapshot(&*store, &p).await.0, snapshot(&*store, &q).await.0];
        t.send(&p).await;
        let c = t.claim_one().await;
        let made: Vec<ActorAddress> = (0..4).map(|i| ActorAddress::of(&TYPE, &format!("made-{i}")).unwrap()).collect();
        let creates = made.iter().chain([&q]).enumerate().map(|(i, address)| ActorCreate {
            address: address.clone(),
            state: json!({}),
            child: i % 2 == 0,
            pinned_to: None,
            labels: Default::default(),
        });
        let commit = CommitRequest {
            controls: vec![Control { effect: ControlEffect::Delete, actor: q.clone() }],
            creates: creates.collect(),
            ..done(&c)
        };
        t.commit_ok(commit).await;
        for actor in made.iter().chain([&q]) {
            lives.push(snapshot(&*store, actor).await.0);
        }
        let mut ids: Vec<i64> = lives.iter().map(|life| life.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 7, "{lives:?}");
        assert!(ids[0] > 0, "0 is the life of an actor from before the numbers: {lives:?}");
    })
    .await
}

/// projections - a life goes on over claims, commits, creates that find the actor and a restart of the store: a
/// result read before them is of the same life
pub async fn projections_a_life_goes_on_over_claims_repeated_creates_and_a_reopen<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let p = t.new_actor_named(&OTHER, "p", json!({})).await;
        let x = t.new_actor_named(&TYPE, "x", json!({})).await;
        let old = snapshot(&*t.store(), &x).await;
        bump(t, &x).await;
        assert!(matches!(t.store().create(&x, json!({}), None).await.unwrap(), CreateResult::Exists(_)));
        t.send(&p).await;
        let c = t.claim_one_types(&[&OTHER]).await;
        let create = ActorCreate {
            address: x.clone(),
            state: json!({}),
            child: false,
            pinned_to: None,
            labels: Default::default(),
        };
        t.commit_ok(CommitRequest { creates: vec![create], ..done(&c) }).await;
        if t.fixture.supports_reopen() {
            t.reopen().await;
        }
        let store = t.store();
        assert_eq!(snapshot(&*store, &x).await, (old.0, 1), "the same life, one version on");
        let older = store.replace_rows(NAME, 1, &x, old.0, old.1, vec![row("v0", 1, "open")]).await.unwrap();
        assert_eq!(older, ReplaceResult::Replaced, "an older snapshot of the life");
        assert_eq!(behind(&*store, 1).await, std::slice::from_ref(&x));
        assert_eq!(write(&*store, 1, &x, vec![row("v1", 1, "open")]).await, ReplaceResult::Replaced);
        assert!(behind(&*store, 1).await.is_empty());
    })
    .await
}

/// projections - an actor deleted and created again at the same address, at the same store time where the clock
/// allows it, has no old rows, and the lag holds the new actor; a stop removes the rows too
pub async fn projections_a_deleted_and_recreated_actor_starts_without_rows<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let x = t.new_actor_named(&TYPE, "x", json!({})).await;
        assert_eq!(write(&*store, 1, &x, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        assert_eq!(write(&*store, 2, &x, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        store.delete(&x, &MessageId::new("delete-x").unwrap()).await.unwrap();
        let again = t.new_actor_named(&TYPE, "x", json!({})).await;
        assert!(keys_of(&*store, 1, &again).await.is_empty() && keys_of(&*store, 2, &again).await.is_empty());
        assert_eq!(behind(&*store, 1).await, std::slice::from_ref(&again));
        assert_eq!(behind(&*store, 2).await, std::slice::from_ref(&again));

        assert_eq!(write(&*store, 1, &again, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        t.send(&again).await;
        let c = t.claim_one().await;
        t.commit_ok(CommitRequest { state: StateChange::Stop, ..done(&c) }).await;
        assert!(keys_of(&*store, 1, &again).await.is_empty(), "a stop removes its rows");
        assert_eq!(
            store.projection_versions(NAME).await.unwrap(),
            versions(&[(1, false), (2, false)]),
            "the versions stay"
        );
    })
    .await
}

/// projections - a write racing the delete of its actor answers gone or has its rows removed by the delete: no row of
/// the actor remains
pub async fn projections_a_write_against_a_delete_leaves_no_row<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        for round in 0..5 {
            let a = t.new_actor_named(&TYPE, &format!("race-{round}"), json!({})).await;
            let (life, version) = snapshot(&*t.store(), &a).await;
            let target = a.clone();
            let results = t
                .concurrently(2, move |i, peer| {
                    let a = target.clone();
                    async move {
                        if i == 0 {
                            peer.delete(&a, &MessageId::new(format!("delete-{a}")).unwrap()).await.unwrap();
                            None
                        } else {
                            let rows = (0..20).map(|i| row(&format!("k{i}"), i, "open")).collect();
                            Some(peer.replace_rows(NAME, 1, &a, life, version, rows).await.unwrap())
                        }
                    }
                })
                .await;
            let written = results.into_iter().flatten().next().expect("the write answered");
            assert!(matches!(written, ReplaceResult::Replaced | ReplaceResult::Gone), "{written:?}");
            assert!(keys_of(&*t.store(), 1, &a).await.is_empty(), "round {round}: {written:?}");
            assert_eq!(behind(&*t.store(), 1).await, Vec::<ActorAddress>::new());
        }
    })
    .await
}

/// projections - a write of a lower version racing a completion answers superseded or has its rows removed by the
/// completion: no row of the lower version remains
pub async fn projections_a_write_against_a_completion_leaves_no_lower_row<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let a = t.new_actor(&TYPE, json!({})).await;
        let (life, version) = snapshot(&*t.store(), &a).await;
        for round in 1..=5u32 {
            let target = a.clone();
            let results = t
                .concurrently(2, move |i, peer| {
                    let a = target.clone();
                    async move {
                        if i == 0 {
                            assert_eq!(
                                peer.complete_projection(NAME, round + 1).await.unwrap(),
                                CompleteResult::Completed
                            );
                            None
                        } else {
                            let rows = (0..20).map(|i| row(&format!("k{i}"), i, "open")).collect();
                            Some(peer.replace_rows(NAME, round, &a, life, version, rows).await.unwrap())
                        }
                    }
                })
                .await;
            let written = results.into_iter().flatten().next().expect("the write answered");
            assert!(matches!(written, ReplaceResult::Replaced | ReplaceResult::Superseded), "{written:?}");
            assert_eq!(all_rows(&*t.store(), round).await, None, "round {round}: {written:?}");
            assert_eq!(t.store().projection_versions(NAME).await.unwrap(), versions(&[(round + 1, true)]));
        }
    })
    .await
}

/// projections - completing a version removes the rows, handled snapshots and record of every lower version
pub async fn projections_completing_a_rebuild_removes_the_older_version<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        assert_eq!(write(&*store, 1, &a, vec![row("old", 1, "open")]).await, ReplaceResult::Replaced);
        assert_eq!(store.complete_projection(NAME, 1).await.unwrap(), CompleteResult::Completed);
        assert_eq!(write(&*store, 2, &a, vec![row("new", 1, "open")]).await, ReplaceResult::Replaced);
        assert_eq!(store.projection_versions(NAME).await.unwrap(), versions(&[(1, true), (2, false)]));
        assert_eq!(store.complete_projection(NAME, 2).await.unwrap(), CompleteResult::Completed);
        assert_eq!(store.projection_versions(NAME).await.unwrap(), versions(&[(2, true)]));
        assert_eq!(all_rows(&*store, 1).await, None, "version 1 is gone");
        assert_eq!(keys_of(&*store, 2, &a).await, ["new"]);
        assert_eq!(behind(&*store, 1).await, [a], "with its handled snapshots");
        assert_eq!(store.complete_projection(NAME, 2).await.unwrap(), CompleteResult::Completed, "again");
    })
    .await
}

/// projections - completing a version below a complete one is superseded and changes nothing, and a version over no
/// actors completes
pub async fn projections_a_lower_completion_is_superseded_and_an_empty_one_completes<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        assert_eq!(store.complete_projection(NAME, 2).await.unwrap(), CompleteResult::Completed);
        assert_eq!(store.projection_versions(NAME).await.unwrap(), versions(&[(2, true)]), "over no actors");
        let a = t.new_actor(&TYPE, json!({})).await;
        assert_eq!(write(&*store, 2, &a, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        assert_eq!(store.complete_projection(NAME, 1).await.unwrap(), CompleteResult::Superseded);
        assert_eq!(store.projection_versions(NAME).await.unwrap(), versions(&[(2, true)]));
        assert_eq!(keys_of(&*store, 2, &a).await, ["k"]);
        assert!(store.projection_versions("conformance.other").await.unwrap().is_empty(), "names apart");
    })
    .await
}

/// projections - rows are read by their filters in `(ord, source, key)` order, ascending or descending, in pages that
/// continue from a cursor
pub async fn projections_rows_are_read_by_filters_in_order_and_pages<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let b = t.new_actor_named(&TYPE, "b", json!({})).await;
        let a_rows = vec![row("a1", 5, "open"), row("a2", 1, "done"), row("a3", 3, "open")];
        assert_eq!(write(&*store, 1, &a, a_rows).await, ReplaceResult::Replaced);
        assert_eq!(
            write(&*store, 1, &b, vec![row("b1", 3, "open"), row("b2", 4, "done")]).await,
            ReplaceResult::Replaced
        );
        let open = fields(&[("state", &["open"])]);
        let keys = |page: &Page<StoredRow>| page.items.iter().map(|r| r.key.clone()).collect::<Vec<_>>();

        let first = page(store.read_rows(NAME, 1, &open, false, None, 2).await.unwrap());
        assert_eq!(keys(&first), ["a3", "b1"], "ord 3 of a before ord 3 of b");
        assert_eq!(first.items[0].row, json!({"key": "a3", "state": "open"}));
        assert_eq!((first.items[0].source.clone(), first.items[0].ord), (a.clone(), 3));
        let second = page(store.read_rows(NAME, 1, &open, false, first.next.as_ref(), 2).await.unwrap());
        assert_eq!(keys(&second), ["a1"]);
        assert_eq!(second.next, None);

        let down = page(store.read_rows(NAME, 1, &open, true, None, 2).await.unwrap());
        assert_eq!(keys(&down), ["a1", "b1"]);
        let rest = page(store.read_rows(NAME, 1, &open, true, down.next.as_ref(), 2).await.unwrap());
        assert_eq!((keys(&rest), rest.next), (vec!["a3".to_owned()], None));

        let all = page(store.read_rows(NAME, 1, &RowsFilter::default(), false, None, 10).await.unwrap());
        assert_eq!(keys(&all), ["a2", "a3", "b1", "b2", "a1"]);
        let both = fields(&[("state", &["open"]), ("repo", &["x"])]);
        assert!(page(store.read_rows(NAME, 1, &both, false, None, 10).await.unwrap()).items.is_empty(), "every field");
        assert_eq!(
            store.read_rows(NAME, 7, &open, false, None, 10).await.unwrap(),
            ReadRows::Superseded,
            "not recorded"
        );
    })
    .await
}

/// The rows of [`shop`], as a test knows them: source, key, order and filter fields.
type Known = (ActorAddress, String, i64, BTreeMap<String, String>);

/// Actors of two types with labels and parents, each with one to three rows in version 1 of [`NAME`]: the rows, and
/// the parent of some.
async fn shop<F: StoreFixture>(t: &Env<F>) -> (Vec<Known>, ActorAddress) {
    let store = t.store();
    t.register_type(&TYPE).await;
    t.register_type(&OTHER).await;
    let labels = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
        pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
    };
    let mut actors = Vec::new();
    for i in 0..12 {
        let address = ActorAddress::of(if i % 3 == 0 { &OTHER } else { &TYPE }, &format!("run-{i:02}")).unwrap();
        let labels = match i % 4 {
            0 => labels(&[("team", "core"), ("env", "prod")]),
            1 => labels(&[("team", "core")]),
            2 => labels(&[("team", "web"), ("env", "prod")]),
            _ => labels(&[]),
        };
        store.create_with(&address, json!({}), None, &labels).await.unwrap();
        actors.push(address);
    }
    // Two parents with two children each, which have the labels of theirs.
    for (parent, of) in [(0, ["a", "b"]), (3, ["c", "d"])] {
        t.send(&actors[parent]).await;
        let c = single(t.claim_with(&[actors[parent].type_name()], &NODE_A, LONG_LEASE, 10).await);
        let children = of.map(|key| ActorAddress::of(&TYPE, &format!("child-{key}")).unwrap());
        let creates = children.iter().map(|address| ActorCreate {
            address: address.clone(),
            state: json!({}),
            child: true,
            pinned_to: None,
            labels: Default::default(),
        });
        t.commit_ok(CommitRequest { creates: creates.collect(), ..done(&c) }).await;
        actors.extend(children);
    }
    let mut known = Vec::new();
    for (i, actor) in actors.iter().enumerate() {
        let mut rows = Vec::new();
        for n in 0..=(i % 3) {
            let state = ["open", "done", "failed"][(i + n) % 3];
            let mut row = row(&format!("k{n}"), ((i * 7 + n) % 10) as i64, state);
            if i % 5 != 0 {
                row.filters.insert("kind".into(), json!(if n == 0 { "main" } else { "part" }));
            }
            let filters = row.filters.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned())).collect();
            known.push((actor.clone(), row.key.clone(), row.ord, filters));
            rows.push(row);
        }
        assert_eq!(write(&*store, 1, actor, rows).await, ReplaceResult::Replaced);
    }
    // Another projection and another version of this one, whose rows no read below may find.
    let (life, version) = snapshot(&*store, &actors[0]).await;
    store.replace_rows("conformance.other", 1, &actors[0], life, version, vec![row("o", 1, "open")]).await.unwrap();
    assert_eq!(write(&*store, 2, &actors[0], vec![row("v2", 1, "open")]).await, ReplaceResult::Replaced);
    (known, actors[0].clone())
}

/// projections - rows are read and counted by each condition alone and by all together, in pages of either order: one
/// or more values of a field, a prefix of the address, labels, the parent and a range of the order
pub async fn projections_rows_are_read_and_counted_by_each_condition<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let (known, parent) = shop(t).await;
        let actors: BTreeMap<ActorAddress, _> = {
            let page = store.list_records(&Default::default(), None, 100).await.unwrap();
            page.items.into_iter().map(|record| (record.address, (record.labels, record.parent))).collect()
        };
        let all = RowsFilter::default;
        let labels = |pairs: &[(&str, &str)]| RowsFilter {
            labels: pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect(),
            ..all()
        };
        let ord = |min_ord, max_ord| RowsFilter { min_ord, max_ord, ..all() };
        let prefix = |prefix: &str| RowsFilter { prefix: prefix.to_owned(), ..all() };
        let together = RowsFilter {
            prefix: format!("{}/", *TYPE),
            labels: labels(&[("team", "core")]).labels,
            parent: Some(parent.clone()),
            min_ord: Some(1),
            max_ord: Some(9),
            ..fields(&[("state", &["open", "done"]), ("kind", &["main", "part"])])
        };
        let cases = [
            ("one value", fields(&[("state", &["open"])])),
            ("two values", fields(&[("state", &["open", "failed"])])),
            ("two fields", fields(&[("state", &["open", "done"]), ("kind", &["main"])])),
            ("a type", prefix(&format!("{}/", *OTHER))),
            ("a part of a key", prefix(&format!("{}/child-", *TYPE))),
            ("a label", labels(&[("team", "core")])),
            ("two labels", labels(&[("team", "core"), ("env", "prod")])),
            ("the parent", RowsFilter { parent: Some(parent.clone()), ..all() }),
            ("from an order", ord(Some(4), None)),
            ("to an order", ord(None, Some(4))),
            ("a range of the order", ord(Some(3), Some(6))),
            ("all together", together),
        ];
        let by = ["state", "kind"];
        for (what, filter) in cases {
            let mut expected: Vec<&Known> = known
                .iter()
                .filter(|(source, _, ord, fields)| {
                    let (labels, parent) = &actors[source];
                    filter.fields.iter().all(|(f, any)| fields.get(f).is_some_and(|value| any.contains(value)))
                        && source.as_str().starts_with(&filter.prefix)
                        && filter.labels.iter().all(|(name, value)| labels.get(name) == Some(value))
                        && (filter.parent.is_none() || filter.parent == *parent)
                        && filter.min_ord.is_none_or(|min| *ord >= min)
                        && filter.max_ord.is_none_or(|max| *ord <= max)
                })
                .collect();
            assert!(!expected.is_empty() && expected.len() < known.len(), "{what}: the case tells rows apart");
            expected.sort_by_key(|(source, key, ord, _)| (*ord, source.to_string(), key.clone()));
            for descending in [false, true] {
                let mut read = Vec::new();
                let mut cursor = None;
                loop {
                    let next = store.read_rows(NAME, 1, &filter, descending, cursor.as_ref(), 2).await.unwrap();
                    let next = page(next);
                    assert!(next.items.len() <= 2);
                    read.extend(next.items.into_iter().map(|r| (r.source, r.key, r.ord)));
                    cursor = next.next;
                    if cursor.is_none() {
                        break;
                    }
                }
                let wanted: Vec<_> = expected.iter().map(|(s, k, o, _)| (s.clone(), k.clone(), *o)).collect();
                assert_eq!(read, wanted, "{what}, descending {descending}");
                expected.reverse();
            }
            let mut counts: BTreeMap<Vec<Option<String>>, u64> = BTreeMap::new();
            for (_, _, _, fields) in &expected {
                *counts.entry(by.iter().map(|f| fields.get(*f).cloned()).collect()).or_default() += 1;
            }
            let counts: Vec<Group> = counts.into_iter().map(|(values, count)| Group { values, count }).collect();
            let counted = store.count_rows(NAME, 1, &filter, &by).await.unwrap();
            assert_eq!(counted, CountRows::Groups(counts), "{what}");
            let total = Group { values: vec![], count: expected.len() as u64 };
            let counted = store.count_rows(NAME, 1, &filter, &[]).await.unwrap();
            assert_eq!(counted, CountRows::Groups(vec![total]), "{what}, together");
        }
    })
    .await
}

/// projections - conditions that no row passes give an empty page and no group, a version that is not recorded is
/// superseded, and a count of more than 1,000 groups is invalid
pub async fn projections_a_count_has_no_empty_group_and_at_most_1000<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let none = fields(&[("state", &["open"])]);
        assert_eq!(store.count_rows(NAME, 1, &none, &[]).await.unwrap(), CountRows::Superseded, "not recorded");
        assert_eq!(write(&*store, 1, &a, vec![]).await, ReplaceResult::Replaced);
        let empty_range = RowsFilter { min_ord: Some(2), max_ord: Some(1), ..Default::default() };
        for filter in [none, empty_range, RowsFilter { prefix: "nothing/".into(), ..Default::default() }] {
            assert!(page(store.read_rows(NAME, 1, &filter, false, None, 10).await.unwrap()).items.is_empty());
            for by in [&[][..], &["state"]] {
                assert_eq!(store.count_rows(NAME, 1, &filter, by).await.unwrap(), CountRows::Groups(vec![]));
            }
        }
        let rows = |n: i64| (0..n).map(|i| row(&format!("k{i:04}"), i, &format!("s{i:04}"))).collect::<Vec<_>>();
        write(&*store, 1, &a, rows(1000)).await;
        let CountRows::Groups(groups) = store.count_rows(NAME, 1, &RowsFilter::default(), &["state"]).await.unwrap()
        else {
            panic!("version 1 is recorded");
        };
        assert_eq!((groups.len(), groups.is_sorted()), (1000, true));
        write(&*store, 1, &a, rows(1001)).await;
        let result = store.count_rows(NAME, 1, &RowsFilter::default(), &["state"]).await;
        assert!(matches!(&result, Err(StoreError::Invalid(text)) if text.contains("1000 groups")), "{result:?}");
    })
    .await
}

/// projections - a reader holding a cursor of a version that a completion removed gets superseded
pub async fn projections_a_removed_version_reads_as_superseded<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor(&TYPE, json!({})).await;
        let rows = (0..4).map(|i| row(&format!("k{i}"), i, "open")).collect();
        assert_eq!(write(&*store, 1, &a, rows).await, ReplaceResult::Replaced);
        let first = page(store.read_rows(NAME, 1, &RowsFilter::default(), false, None, 2).await.unwrap());
        assert!(first.next.is_some());
        assert_eq!(store.complete_projection(NAME, 2).await.unwrap(), CompleteResult::Completed);
        let next = store.read_rows(NAME, 1, &RowsFilter::default(), false, first.next.as_ref(), 2).await.unwrap();
        assert_eq!(next, ReadRows::Superseded);
    })
    .await
}

/// projections - the store refuses as invalid, before any backend and writing nothing, a filter field that is not a
/// string, more than 10,000 rows or 16 MiB of one actor, and two rows of one call with one key
pub async fn projections_rows_beyond_the_bounds_are_invalid<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = Store::from_backend(t.store());
        let a = t.new_actor(&TYPE, json!({})).await;
        let (life, version) = snapshot(&store, &a).await;
        let mut not_string = row("k", 1, "open");
        not_string.filters.insert("count".into(), json!(1));
        let big = json!("x".repeat(60 * 1024));
        let cases: Vec<(&str, Vec<ProjectionRow>)> = vec![
            ("not a string", vec![not_string]),
            ("At most 10000 rows", (0..10_001).map(|i| row(&i.to_string(), i, "open")).collect()),
            (
                "more than 16777216 bytes",
                (0..300).map(|i| ProjectionRow { row: big.clone(), ..row(&i.to_string(), i, "open") }).collect(),
            ),
            ("the key 'k'", vec![row("k", 1, "open"), row("k", 2, "done")]),
        ];
        for (reason, rows) in cases {
            let result = store.replace_rows(NAME, 1, &a, life, version, rows).await;
            assert!(matches!(&result, Err(StoreError::Invalid(text)) if text.contains(reason)), "{reason}: {result:?}");
        }
        assert!(store.projection_versions(NAME).await.unwrap().is_empty(), "nothing written");
        for name in ["Not A Name", "..", "-x", "9a"] {
            let result = store.replace_rows(name, 1, &a, life, version, vec![]).await;
            assert!(matches!(result, Err(StoreError::Invalid(_))), "{name}: {result:?}");
        }
        let result = store.complete_projection(NAME, 0).await;
        assert!(matches!(result, Err(StoreError::Invalid(_))), "{result:?}");
        let bad_filter = fields(&[("_state", &["open"])]);
        let result = store.read_rows(NAME, 1, &bad_filter, false, None, 10).await;
        assert!(matches!(result, Err(StoreError::Invalid(_))), "{result:?}");
        let ok: Arc<dyn Backend> = Arc::new(store.clone());
        let mut camel = row("k", 1, "open");
        camel.filters.insert("endedAt".into(), json!("2026-12-12"));
        assert_eq!(
            write(&*ok, 1, &a, vec![camel, row("j", 2, "open")]).await,
            ReplaceResult::Replaced,
            "within the bounds"
        );
        let ended = fields(&[("endedAt", &["2026-12-12"])]);
        let read = page(store.read_rows(NAME, 1, &ended, false, None, 10).await.unwrap());
        assert_eq!(read.items.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(), ["k"], "a camelCase filter field");
    })
    .await
}

/// projections - a removal takes every version of the name, with its rows and handled snapshots, and leaves other
/// names alone; a second one finds nothing
pub async fn projections_a_removal_takes_every_version<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let b = t.new_actor_named(&TYPE, "b", json!({})).await;
        for actor in [&a, &b] {
            assert_eq!(write(&*store, 1, actor, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        }
        assert_eq!(store.complete_projection(NAME, 1).await.unwrap(), CompleteResult::Completed);
        assert_eq!(write(&*store, 2, &a, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        let (life, version) = snapshot(&*store, &a).await;
        let other = "conformance.other";
        let kept = store.replace_rows(other, 1, &a, life, version, vec![row("k", 1, "open")]).await.unwrap();
        assert_eq!(kept, ReplaceResult::Replaced);

        assert_eq!(store.remove_projection(NAME).await.unwrap(), RemoveResult::Removed { versions: 2 });
        assert!(store.projection_versions(NAME).await.unwrap().is_empty());
        assert_eq!((all_rows(&*store, 1).await, all_rows(&*store, 2).await), (None, None));
        assert_eq!(behind(&*store, 1).await, [a.clone(), b.clone()], "the handled snapshots are gone");
        assert_eq!(behind(&*store, 2).await, [a.clone(), b], "of every version");
        assert_eq!(store.projection_versions(other).await.unwrap(), versions(&[(1, false)]), "another name stays");
        assert_eq!(store.remove_projection(NAME).await.unwrap(), RemoveResult::Absent, "nothing left");
        assert_eq!(store.remove_projection("conformance.never").await.unwrap(), RemoveResult::Absent);

        let checked = Store::from_backend(store.clone());
        for name in ["Not A Name", "..", ""] {
            let result = checked.remove_projection(name).await;
            assert!(matches!(result, Err(StoreError::Invalid(_))), "{name}: {result:?}");
        }
    })
    .await
}

/// projections - a scan that runs across a removal completes the version without the rows it wrote before it: the
/// version is complete with rows missing, and its actors behind, until the next writes
pub async fn projections_a_scan_across_the_removal_completes_with_rows_missing<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let b = t.new_actor_named(&TYPE, "b", json!({})).await;
        for actor in [&a, &b] {
            assert_eq!(write(&*store, 1, actor, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        }
        assert_eq!(store.remove_projection(NAME).await.unwrap(), RemoveResult::Removed { versions: 1 });
        assert_eq!(store.complete_projection(NAME, 1).await.unwrap(), CompleteResult::Completed);
        assert_eq!(store.projection_versions(NAME).await.unwrap(), versions(&[(1, true)]));
        assert_eq!(all_rows(&*store, 1).await, Some(Vec::new()), "complete, with rows missing");
        assert_eq!(behind(&*store, 1).await, [a.clone(), b], "until the next scan writes them");
        assert_eq!(write(&*store, 1, &a, vec![row("k", 1, "open")]).await, ReplaceResult::Replaced);
        assert_eq!(keys_of(&*store, 1, &a).await, ["k"]);
    })
    .await
}

/// projections - a removal and a completion of one name at once: one waits for the other, and no row of the removed
/// version remains
pub async fn projections_a_removal_against_a_completion_leaves_no_removed_row<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let a = t.new_actor(&TYPE, json!({})).await;
        for round in 0..5 {
            let rows = (0..20).map(|i| row(&format!("k{i}"), i, "open")).collect();
            assert_eq!(write(&*t.store(), 1, &a, rows).await, ReplaceResult::Replaced, "round {round}");
            let results = t
                .concurrently(2, move |i, peer| async move {
                    if i == 0 {
                        assert_eq!(peer.complete_projection(NAME, 1).await.unwrap(), CompleteResult::Completed);
                        None
                    } else {
                        Some(peer.remove_projection(NAME).await.unwrap())
                    }
                })
                .await;
            let removed = results.into_iter().flatten().next().expect("the removal answered");
            assert_eq!(removed, RemoveResult::Removed { versions: 1 }, "round {round}");
            let left = all_rows(&*t.store(), 1).await.unwrap_or_default();
            assert!(left.is_empty(), "round {round}: {left:?}");
            assert_eq!(behind(&*t.store(), 1).await, std::slice::from_ref(&a), "round {round}");
            t.store().remove_projection(NAME).await.unwrap();
        }
    })
    .await
}

/// projections - a write racing a removal of its name is removed with it, or runs after it and records the version
/// again, incomplete, with only that actor's rows
pub async fn projections_a_write_against_a_removal_records_only_its_rows<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let a = t.new_actor_named(&TYPE, "a", json!({})).await;
        let b = t.new_actor_named(&TYPE, "b", json!({})).await;
        let (life, version) = snapshot(&*t.store(), &a).await;
        for round in 0..5 {
            assert_eq!(write(&*t.store(), 1, &b, vec![row("b", 1, "open")]).await, ReplaceResult::Replaced);
            let target = a.clone();
            let results = t
                .concurrently(2, move |i, peer| {
                    let a = target.clone();
                    async move {
                        if i == 0 {
                            Err(peer.remove_projection(NAME).await.unwrap())
                        } else {
                            let rows = (0..20).map(|i| row(&format!("k{i}"), i, "open")).collect();
                            Ok(peer.replace_rows(NAME, 1, &a, life, version, rows).await.unwrap())
                        }
                    }
                })
                .await;
            for result in results {
                match result {
                    Err(removed) => assert_eq!(removed, RemoveResult::Removed { versions: 1 }, "round {round}"),
                    Ok(written) => assert_eq!(written, ReplaceResult::Replaced, "round {round}"),
                }
            }
            let store = t.store();
            match store.projection_versions(NAME).await.unwrap().as_slice() {
                [] => assert!(keys_of(&*store, 1, &a).await.is_empty(), "round {round}"),
                [only] => {
                    assert_eq!(*only, ProjectionVersion { version: 1, complete: false }, "round {round}");
                    assert_eq!(keys_of(&*store, 1, &a).await.len(), 20, "round {round}");
                    assert!(keys_of(&*store, 1, &b).await.is_empty(), "round {round}: only the writer's rows");
                }
                more => panic!("round {round}: {more:?}"),
            }
            store.remove_projection(NAME).await.unwrap();
        }
    })
    .await
}

/// Projections - every stored projection is listed by name with its versions, since when each is stored and whether it
/// was built, until it is removed.
pub async fn projections_the_stored_ones_are_listed_with_their_versions<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let store = t.store();
        assert!(store.stored_projections().await.unwrap().is_empty());
        let a = t.new_actor(&TYPE, json!({})).await;
        let start = store.now().await.unwrap();
        store.complete_projection("conformance.other", 1).await.unwrap();
        write(&*store, 2, &a, vec![row("k", 1, "open")]).await;
        t.advance_ticks(1).await;
        write(&*store, 10, &a, vec![row("k", 1, "open")]).await;
        let listed = async || -> Vec<(String, Vec<(u32, bool)>)> {
            let versions = |p: &StoredProjection| p.versions.iter().map(|v| (v.version, v.complete)).collect();
            store.stored_projections().await.unwrap().iter().map(|p| (p.name.clone(), versions(p))).collect()
        };
        let other = ("conformance.other".to_owned(), vec![(1, true)]);
        assert_eq!(listed().await, [(NAME.to_owned(), vec![(2, false), (10, false)]), other.clone()]);

        let before = store.stored_projections().await.unwrap().remove(0).versions;
        assert!(start <= before[0].created_at && before[0].created_at < before[1].created_at, "{before:?}");
        t.advance_ticks(1).await;
        store.complete_projection(NAME, 10).await.unwrap();
        assert_eq!(listed().await, [(NAME.to_owned(), vec![(10, true)]), other.clone()]);
        let completed = store.stored_projections().await.unwrap().remove(0).versions;
        assert_eq!(completed[0].created_at, before[1].created_at, "the time of its first record stays");
        store.remove_projection(NAME).await.unwrap();
        assert_eq!(listed().await, [other]);
    })
    .await
}
