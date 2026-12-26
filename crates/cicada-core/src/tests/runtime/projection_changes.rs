//! The hints of a projection (`projection-changes`, specs/projections-http) on virtual time: what a node's own runner
//! sends after the rows that reads serve changed, and when the stream ends.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;

use super::common::*;
use crate::ActorSystem;
use crate::address::{ActorAddress, TypeName};
use crate::projection::{ProjectionChange, ProjectionChanges, ProjectionState, RemoveProjectionResult};
use crate::store::projection::Behind;
use crate::store::{Backend, Page, PageCursor, StoreError, StoreResult};
use crate::testing::TestActors;
use crate::tests::projection_fixture::{Control, Totals, totals};

const WAIT: Duration = Duration::from_secs(30);
/// Longer than the 60 seconds between scans.
const NEXT_SCAN: Duration = Duration::from_secs(65);

/// Fails the next `n` pages of a scan.
#[derive(Clone, Default)]
struct FailLag(Arc<AtomicUsize>);

#[async_trait]
impl Faults for FailLag {
    async fn projection_lag(
        &self,
        inner: &dyn Backend,
        name: &str,
        version: u32,
        types: &std::collections::BTreeSet<TypeName>,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<Behind>> {
        if self.0.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() {
            return Err(StoreError::unavailable("the database is down"));
        }
        inner.projection_lag(name, version, types, cursor, limit).await
    }
}

fn counter(key: &str) -> Counter {
    Counter::new(key)
}

fn address(key: &str) -> ActorAddress {
    counter(key).address()
}

fn changed(key: &str) -> ProjectionChange {
    ProjectionChange::changed(address(key))
}

async fn create(system: &ActorSystem, key: &str, total: i32) {
    system.create(&counter(key), &CounterState::total(total)).await.unwrap();
}

async fn add(system: &ActorSystem, key: &str, n: i32) {
    accepted(system.send(&counter(key), CounterMsg::Add { n }).await.unwrap());
}

async fn state(system: &ActorSystem) -> ProjectionState {
    system.projections().await.unwrap().remove(0).state
}

async fn wait_complete(system: &ActorSystem) {
    let system = system.clone();
    eventually(WAIT, || {
        let system = system.clone();
        async move { state(&system).await == ProjectionState::Complete }
    })
    .await;
}

fn follow(system: &ActorSystem) -> ProjectionChanges {
    system.projection("totals").expect("totals is declared").changes()
}

/// The hints `changes` gives within `wait`.
async fn hints(changes: &mut ProjectionChanges, wait: Duration) -> Vec<ProjectionChange> {
    let mut hints = Vec::new();
    let _ = tokio::time::timeout(wait, async {
        while let Some(change) = changes.next().await {
            hints.push(change);
        }
    })
    .await;
    hints
}

/// Every hint `changes` gives until it ends, within `wait`.
async fn until_end(changes: &mut ProjectionChanges, wait: Duration) -> Vec<ProjectionChange> {
    tokio::time::timeout(wait, changes.collect::<Vec<_>>()).await.expect("the stream ends")
}

/// A started node on `store` that hosts the counters and declares `Totals<1>` under `control`, complete, with `keys`
/// created at 0; and its hints, with those of the start read.
async fn started(store: impl IntoStore, control: &Control, keys: &[&str]) -> (ActorSystem, ProjectionChanges) {
    let system = node(store, "a").host(CounterActor).project(Totals::<1>(control.clone())).build();
    for key in keys {
        create(&system, key, 0).await;
    }
    system.start().await.unwrap();
    let mut changes = follow(&system);
    wait_complete(&system).await;
    hints(&mut changes, Duration::from_secs(5)).await;
    (system, changes)
}

/// Scenario: A change after the write.
#[tokio::test(start_paused = true)]
async fn a_change_sends_changed_after_its_rows_are_written() {
    let (system, mut changes) = started(virtual_store(), &Control::default(), &["c1"]).await;
    add(&system, "c1", 3).await;
    assert_eq!(changes.next().await, Some(changed("c1")));
    assert_eq!(totals(&system).await.get("c1"), Some(&(3, 1)), "a read after the hint holds the new rows");
    assert_eq!(hints(&mut changes, Duration::from_secs(5)).await, [], "one hint for one write");
    system.stop().await;
}

/// A commit that leaves the rows as they are sends nothing, but the version of the actor is handled.
#[tokio::test(start_paused = true)]
async fn an_actor_whose_rows_stay_the_same_sends_no_hint() {
    let (system, mut changes) = started(virtual_store(), &Control::default(), &["c1"]).await;
    for version in 1..=3 {
        add(&system, "c1", 0).await;
        assert_eq!(hints(&mut changes, Duration::from_secs(5)).await, [], "version {version}");
        assert_eq!(system.get_actor(&address("c1")).await.unwrap().unwrap().version, version, "it did commit");
    }
    add(&system, "c1", 1).await;
    assert_eq!(hints(&mut changes, Duration::from_secs(5)).await, [changed("c1")]);
    // No scan finds it behind, so its version is written with each.
    assert_eq!(hints(&mut changes, NEXT_SCAN).await, []);
    assert_eq!(system.projections().await.unwrap()[0].behind, 0);
    system.stop().await;
}

/// A node finds rows that are already the ones it makes when another node wrote them: its own readers still hear of it.
#[tokio::test(start_paused = true)]
async fn a_change_that_another_node_wrote_first_sends_changed_on_this_node_too() {
    let store = virtual_store();
    let control = Control::default();
    let (a, mut changes) = started(store.clone(), &control, &["c1"]).await;
    let b = node(store, "b").project(Totals::<1>(Control::default())).build();
    b.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    control.with(|b| b.delay.insert("c1".into(), Duration::from_secs(5)));
    add(&a, "c1", 1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(totals(&a).await.get("c1"), Some(&(1, 1)), "b wrote the rows");
    assert_eq!(hints(&mut changes, Duration::from_secs(20)).await, [changed("c1")]);
    add(&a, "c1", 0).await;
    assert_eq!(hints(&mut changes, Duration::from_secs(20)).await, [], "the same rows from both nodes");
    a.stop().await;
    b.stop().await;
}

/// Between two results of this node another one wrote other rows, and then the old ones again: a reader may have seen
/// the ones in between.
#[tokio::test(start_paused = true)]
async fn rows_that_were_others_in_between_send_changed() {
    let store = virtual_store();
    let control = Control::default();
    let (a, mut changes) = started(store.clone(), &control, &["c1", "c2"]).await;
    let b = node(store, "b").project(Totals::<1>(Control::default())).build();
    b.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    control.with(|b| b.delay.insert("c2".into(), Duration::from_secs(5)));
    // While `a` is at c2, `b` writes the total 1 and then 0 again for c1.
    add(&a, "c2", 1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    add(&a, "c1", 1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(totals(&a).await.get("c1"), Some(&(1, 1)));
    add(&a, "c1", -1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(totals(&a).await.get("c1"), Some(&(0, 1)));
    let seen = hints(&mut changes, Duration::from_secs(20)).await;
    assert_eq!(seen, [changed("c2"), changed("c1")]);
    a.stop().await;
    b.stop().await;
}

/// Scenario: A deleted source, while this node's version is the one reads serve.
#[tokio::test(start_paused = true)]
async fn a_deleted_source_sends_changed_and_has_no_rows() {
    let (system, mut changes) = started(virtual_store(), &Control::default(), &["c1", "c2"]).await;
    system.delete_actor(&address("c1")).await.unwrap();
    assert_eq!(changes.next().await, Some(changed("c1")));
    assert_eq!(totals(&system).await, BTreeMap::from([("c2".to_owned(), (0, 1))]));
    system.stop().await;
}

/// Scenarios: A deleted source, while this node builds beside the version reads serve; A version that builds beside
/// the served one.
#[tokio::test(start_paused = true)]
async fn a_version_built_beside_the_served_one_sends_no_changed_but_a_deleted_source_and_its_completion() {
    let store = virtual_store();
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    for key in ["c1", "c2", "c3"] {
        create(&turns, key, 0).await;
    }
    turns.start().await.unwrap();
    let v1 = node(store.clone(), "v1").project(Totals::<1>(Control::default())).build();
    v1.start().await.unwrap();
    wait_complete(&v1).await;
    v1.stop().await;

    let slow = Control::default();
    slow.with(|b| b.default_delay = Duration::from_secs(5));
    let v2 = node(store, "v2").project(Totals::<2>(slow)).build();
    v2.start().await.unwrap();
    let mut changes = follow(&v2);
    tokio::time::sleep(Duration::from_secs(1)).await;
    add(&turns, "c2", 1).await;
    turns.delete_actor(&address("c3")).await.unwrap();
    let mut seen = Vec::new();
    while state(&v2).await != ProjectionState::Complete {
        seen.extend(hints(&mut changes, Duration::from_millis(100)).await);
    }
    seen.extend(hints(&mut changes, Duration::from_secs(1)).await);
    // Its hint and the scan that listed it before its delete may each find it gone.
    let mut changed_hints: Vec<_> = seen.iter().filter(|h| **h != ProjectionChange::Resync).collect();
    changed_hints.dedup();
    assert_eq!(changed_hints, [&changed("c3")], "only the deleted source: {seen:?}");
    assert_eq!(seen.last(), Some(&ProjectionChange::Resync), "its completion: {seen:?}");
    assert_eq!(totals(&v2).await.keys().collect::<Vec<_>>(), ["c1", "c2"]);
    v2.stop().await;
    turns.stop().await;
}

/// Scenario: A stale result: node `b` writes version 2 of `c1` while `a` makes rows from version 1.
#[tokio::test(start_paused = true)]
async fn a_stale_result_sends_nothing_and_the_newer_states_write_sends_changed() {
    let store = virtual_store();
    let control = Control::default();
    let (a, mut changes) = started(store.clone(), &control, &["c1"]).await;
    let b = node(store, "b").project(Totals::<1>(Control::default())).build();
    b.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    control.with(|b| {
        b.calls.clear();
        b.delay.insert("c1".into(), Duration::from_secs(5));
    });
    add(&a, "c1", 1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    add(&a, "c1", 1).await;
    assert_eq!(hints(&mut changes, Duration::from_secs(20)).await, [changed("c1")]);
    assert_eq!(control.calls_of("c1"), [1, 2], "a made rows from version 1, which b's version 2 made stale");
    assert_eq!(totals(&a).await.get("c1"), Some(&(2, 1)));
    a.stop().await;
    b.stop().await;
}

/// Scenario: A first build.
#[tokio::test(start_paused = true)]
async fn a_first_build_sends_changed_for_each_write() {
    let store = virtual_store();
    let slow = Control::default();
    slow.with(|b| b.default_delay = Duration::from_secs(5));
    let system = node(store, "a").host(CounterActor).project(Totals::<1>(slow)).build();
    create(&system, "c1", 0).await;
    create(&system, "c2", 0).await;
    system.start().await.unwrap();
    let mut changes = follow(&system);
    let seen = hints(&mut changes, Duration::from_secs(8)).await;
    assert_eq!(state(&system).await, ProjectionState::Building);
    assert!(seen.contains(&changed("c1")), "{seen:?}");
    let seen = hints(&mut changes, Duration::from_secs(5)).await;
    assert!(seen.contains(&changed("c2")), "{seen:?}");
    system.stop().await;
}

/// A node `a` that declares `Totals<V>` with `c1` failing, and the counters `c1` and `c2` on a node `turns`.
async fn failing_c1<const V: u32>(store: &crate::Store) -> (ActorSystem, ActorSystem) {
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    create(&turns, "c1", 1).await;
    create(&turns, "c2", 2).await;
    turns.start().await.unwrap();
    let control = Control::default();
    control.with(|b| b.fail.insert("c1".into()));
    let a = node(store.clone(), "a").project(Totals::<V>(control)).build();
    a.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(state(&a).await, ProjectionState::Building);
    (turns, a)
}

/// Scenarios: Another node completes the version; Another node writes a failing actor.
#[tokio::test(start_paused = true)]
async fn another_nodes_completion_sends_resync_and_its_write_of_a_failing_actor_changed() {
    let store = virtual_store();
    let (turns, a) = failing_c1::<1>(&store).await;
    let mut changes = follow(&a);
    hints(&mut changes, Duration::from_secs(1)).await;

    let b = node(store, "b").project(Totals::<1>(Control::default())).build();
    b.start().await.unwrap();
    wait_complete(&b).await;
    b.stop().await;
    let seen = hints(&mut changes, NEXT_SCAN).await;
    assert_eq!(seen, [ProjectionChange::Resync, changed("c1")], "at the start of a's next scan, and at its end");
    assert_eq!(a.projections().await.unwrap()[0].failing, 0);
    a.stop().await;
    turns.stop().await;
}

/// Scenario: Another version becomes the served one.
#[tokio::test(start_paused = true)]
async fn a_lower_version_completed_during_a_first_build_sends_resync_and_ends_the_changed_hints() {
    let store = virtual_store();
    let (turns, a) = failing_c1::<2>(&store).await;
    let mut changes = follow(&a);
    hints(&mut changes, Duration::from_secs(1)).await;
    add(&turns, "c2", 1).await;
    assert_eq!(hints(&mut changes, Duration::from_secs(1)).await, [changed("c2")], "a's own version is read");

    let b = node(store, "b").project(Totals::<1>(Control::default())).build();
    b.start().await.unwrap();
    wait_complete(&b).await;
    b.stop().await;
    assert_eq!(hints(&mut changes, NEXT_SCAN).await, [ProjectionChange::Resync]);
    add(&turns, "c2", 1).await;
    assert_eq!(hints(&mut changes, Duration::from_secs(5)).await, [], "version 1 is read now");
    assert_eq!(a.projections().await.unwrap()[0].served_version, Some(1));
    a.stop().await;
    turns.stop().await;
}

/// Scenario: An operator removes the projection.
#[tokio::test(start_paused = true)]
async fn an_operators_removal_sends_resync_at_the_start_of_the_next_scan() {
    let store = virtual_store();
    let (system, mut changes) = started(store.clone(), &Control::default(), &["c1"]).await;
    let operator = node(store, "operator").build();
    assert_eq!(operator.remove_projection("totals").await.unwrap(), RemoveProjectionResult::Removed { versions: 1 });
    let seen = hints(&mut changes, NEXT_SCAN).await;
    assert_eq!(seen.first(), Some(&ProjectionChange::Resync), "{seen:?}");
    system.stop().await;
}

/// Scenario: A store error.
#[tokio::test(start_paused = true)]
async fn the_scan_after_a_store_error_sends_resync() {
    let fail = FailLag::default();
    let (system, mut changes) = started(Faulty::new(virtual_store(), fail.clone()), &Control::default(), &["c1"]).await;
    assert_eq!(hints(&mut changes, NEXT_SCAN).await, [], "a scan that finds nothing sends nothing");
    fail.0.store(1, Ordering::SeqCst);
    assert_eq!(hints(&mut changes, NEXT_SCAN).await, [ProjectionChange::Resync]);
    system.stop().await;
}

/// Scenario: A newer version takes over.
#[tokio::test(start_paused = true)]
async fn a_runner_stopped_by_a_newer_version_sends_resync_and_ends_its_streams() {
    let store = virtual_store();
    let (v1, mut changes) = started(store.clone(), &Control::default(), &["c1"]).await;
    let v2 = node(store, "v2").project(Totals::<2>(Control::default())).build();
    v2.start().await.unwrap();
    wait_complete(&v2).await;
    assert_eq!(until_end(&mut changes, NEXT_SCAN).await, [ProjectionChange::Resync]);
    assert_eq!(state(&v1).await, ProjectionState::Stopped);
    assert_eq!(until_end(&mut follow(&v1), WAIT).await, []);
    v1.stop().await;
    v2.stop().await;
}

/// Scenarios: No runner; The node stops.
#[tokio::test(start_paused = true)]
async fn a_node_without_a_runner_gives_empty_streams_and_its_stop_ends_them() {
    let system = node(virtual_store(), "a").project(Totals::<1>(Control::default())).build();
    assert_eq!(until_end(&mut follow(&system), WAIT).await, [], "not started");
    system.start().await.unwrap();
    let mut open = follow(&system);
    assert_eq!(open.next().await, Some(ProjectionChange::Resync));
    system.stop().await;
    assert_eq!(until_end(&mut open, WAIT).await, [], "the stop ends it");
    assert_eq!(until_end(&mut follow(&system), WAIT).await, [], "stopped");
}

/// Scenario: Hints in a test.
#[tokio::test(start_paused = true)]
async fn run_until_idle_sends_the_hints_of_its_scans_until_the_node_stops() {
    let actors = TestActors::builder()
        .with(|n| n.host(CounterActor).project(Totals::<1>(Control::default())))
        .build()
        .await
        .unwrap();
    let mut changes = follow(actors.system());
    assert_eq!(changes.next().await, Some(ProjectionChange::Resync));
    actors.create(&counter("c1"), &CounterState::total(0)).await;
    actors.send(&counter("c1"), CounterMsg::Add { n: 2 }).await;
    actors.run_until_idle().await;
    let seen = hints(&mut changes, Duration::from_millis(10)).await;
    assert!(seen.contains(&changed("c1")), "{seen:?}");
    actors.send(&counter("c1"), CounterMsg::Add { n: 1 }).await;
    actors.run_until_idle().await;
    assert_eq!(hints(&mut changes, Duration::from_millis(10)).await, [changed("c1")]);
    actors.system().stop().await;
    assert_eq!(until_end(&mut changes, WAIT).await, []);
}
