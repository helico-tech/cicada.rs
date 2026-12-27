//! Projections on a started node (`app-projections`, specs/projections), on virtual time: the scan, the hints, the
//! failing actors, the stop, the status and the read's retries.

#![allow(clippy::too_many_arguments)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::time::{Instant, timeout};

use super::common::*;
use crate::ActorSystem;
use crate::address::{ActorAddress, TypeName};
use crate::projection::{ProjectionState, ProjectionStatus, RowsError};
use crate::runtime::{NodeState, ReplaceActorStateResult};
use crate::store::projection::{Behind, Life, ProjectionRow, ProjectionVersion, ReadRows, ReplaceResult, RowsFilter};
use crate::store::{
    Backend, MessageId, MessageStatus, OutcomeStatus, Page, PageCursor, Store, StoreError, StoreResult,
};
use crate::tests::projection_fixture::{Control, Totals, totals};

/// Store faults for projections: failed writes and scans, corrupt actors, superseded reads; and the scans seen.
#[derive(Default)]
struct Switches {
    fail_replace: AtomicUsize,
    fail_lag: AtomicUsize,
    superseded_reads: AtomicUsize,
    corrupt: Mutex<Vec<ActorAddress>>,
    /// When each page of a scan was asked for, and whether it was given.
    lag_calls: Mutex<Vec<(Instant, bool)>>,
}

#[derive(Clone, Default)]
struct Switch(Arc<Switches>);

/// Takes one from `count` when it is above 0.
fn take_one(count: &AtomicUsize) -> bool {
    count.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok()
}

impl Switch {
    fn lag_calls(&self) -> Vec<(Instant, bool)> {
        self.0.lag_calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl Faults for Switch {
    async fn projection_source(
        &self,
        inner: &dyn Backend,
        address: &ActorAddress,
    ) -> StoreResult<Option<(crate::store::ActorRecord, Life)>> {
        if self.0.corrupt.lock().unwrap().contains(address) {
            return Err(StoreError::Corrupt(format!("the state of {address} is not JSON")));
        }
        inner.projection_source(address).await
    }

    async fn replace_rows(
        &self,
        inner: &dyn Backend,
        name: &str,
        version: u32,
        source: &ActorAddress,
        life: Life,
        version_of_source: i64,
        rows: Vec<ProjectionRow>,
    ) -> StoreResult<ReplaceResult> {
        if take_one(&self.0.fail_replace) {
            return Err(StoreError::unavailable("the connection was lost"));
        }
        inner.replace_rows(name, version, source, life, version_of_source, rows).await
    }

    async fn projection_lag(
        &self,
        inner: &dyn Backend,
        name: &str,
        version: u32,
        types: &std::collections::BTreeSet<TypeName>,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<Behind>> {
        let fail = take_one(&self.0.fail_lag);
        self.0.lag_calls.lock().unwrap().push((Instant::now(), !fail));
        if fail {
            return Err(StoreError::unavailable("the database is down"));
        }
        inner.projection_lag(name, version, types, cursor, limit).await
    }

    async fn read_rows(
        &self,
        inner: &dyn Backend,
        name: &str,
        version: u32,
        filter: &RowsFilter,
        descending: bool,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<ReadRows> {
        if take_one(&self.0.superseded_reads) {
            return Ok(ReadRows::Superseded);
        }
        inner.read_rows(name, version, filter, descending, cursor, limit).await
    }
}

const WAIT: Duration = Duration::from_secs(30);

fn counter(key: &str) -> Counter {
    Counter::new(key)
}

async fn create(system: &ActorSystem, key: &str, total: i32) {
    system.create(&counter(key), &CounterState::total(total)).await.unwrap();
}

async fn add(system: &ActorSystem, key: &str, n: i32) {
    accepted(system.send(&counter(key), CounterMsg::Add { n }).await.unwrap());
}

async fn status(system: &ActorSystem) -> ProjectionStatus {
    system.projections().await.unwrap().remove(0)
}

async fn total(system: &ActorSystem, key: &str) -> Option<i64> {
    totals(system).await.get(key).map(|(total, _)| *total)
}

async fn wait_complete(system: &ActorSystem) {
    let system = system.clone();
    eventually(WAIT, || {
        let system = system.clone();
        async move { status(&system).await.state == ProjectionState::Complete }
    })
    .await;
}

async fn wait_total(system: &ActorSystem, key: &str, expected: i64) {
    let system = system.clone();
    eventually(WAIT, || {
        let system = system.clone();
        async move { total(&system, key).await == Some(expected) }
    })
    .await;
}

/// A started node on `store` that hosts the counters and declares `Totals<1>` under `control`, with `keys` created
/// at 0 and their rows written.
async fn started(store: impl IntoStore, control: &Control, keys: &[&str]) -> ActorSystem {
    let system = node(store, "a").host(CounterActor).project(Totals::<1>(control.clone())).build();
    for key in keys {
        create(&system, key, 0).await;
    }
    system.start().await.unwrap();
    wait_complete(&system).await;
    system
}

/// Scenario: A change reaches the rows.
#[tokio::test(start_paused = true)]
async fn a_change_reaches_the_rows_from_its_hint_without_a_scan() {
    let switch = Switch::default();
    let control = Control::default();
    let system = started(Faulty::new(virtual_store(), switch.clone()), &control, &["c1"]).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let scans = switch.lag_calls().len();
    add(&system, "c1", 3).await;
    wait_total(&system, "c1", 3).await;
    assert_eq!(switch.lag_calls().len(), scans, "no scan wrote it");
    system.stop().await;
}

/// A state that an operator replaced (ADR 0143) reaches the rows as a turn's does, from its hint.
#[tokio::test(start_paused = true)]
async fn a_replaced_state_reaches_the_rows_without_a_turn() {
    let switch = Switch::default();
    let system = started(Faulty::new(virtual_store(), switch.clone()), &Control::default(), &["c1"]).await;
    let scans = switch.lag_calls().len();
    let state = serde_json::json!({"total": 42, "log": []});
    let replaced = system.replace_state(&counter("c1").address(), state, 0).await.unwrap();
    assert!(matches!(replaced, ReplaceActorStateResult::Replaced(_)), "{replaced:?}");
    wait_total(&system, "c1", 42).await;
    assert_eq!(switch.lag_calls().len(), scans, "no scan wrote it");
    system.stop().await;
}

/// Scenario: A missed change is found by the scan. Also a node that hosts none of the source types runs it.
#[tokio::test(start_paused = true)]
async fn a_change_made_while_no_node_ran_the_projection_is_found_by_the_next_nodes_first_scan() {
    let store = virtual_store();
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    create(&turns, "c1", 0).await;
    create(&turns, "c2", 0).await;
    let first = node(store.clone(), "first").project(Totals::<1>(Control::default())).build();
    first.start().await.unwrap();
    wait_total(&first, "c1", 0).await;
    first.stop().await;

    add(&turns, "c1", 2).await;
    assert_eq!(turns.run_due_turns(10).await.unwrap(), 1);
    let next = node(store, "next").project(Totals::<1>(Control::default())).build();
    next.start().await.unwrap();
    wait_total(&next, "c1", 2).await;
    assert_eq!(totals(&next).await.get("c2"), Some(&(0, 1)));
    next.stop().await;
}

/// Scenario: A new version is built beside the old.
#[tokio::test(start_paused = true)]
async fn a_new_version_is_served_once_its_scan_completes_and_the_old_version_is_removed() {
    let store = virtual_store();
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    create(&turns, "c1", 1).await;
    create(&turns, "c2", 2).await;
    let v1 = node(store.clone(), "v1").project(Totals::<1>(Control::default())).build();
    v1.start().await.unwrap();
    wait_complete(&v1).await;
    v1.stop().await;

    let slow = Control::default();
    slow.with(|b| b.default_delay = Duration::from_secs(10));
    let v2 = node(store.clone(), "v2").project(Totals::<2>(slow)).build();
    v2.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(15)).await;
    let page = v2.rows::<Totals<2>>().page().await.unwrap();
    assert_eq!((page.version, page.complete), (1, true), "version 1 is served while 2 is built");
    assert!(page.items.iter().all(|item| item.row.version == 1));
    let status = status(&v2).await;
    assert_eq!((status.version, status.served_version, status.state), (2, Some(1), ProjectionState::Building));

    wait_complete(&v2).await;
    let page = v2.rows::<Totals<2>>().page().await.unwrap();
    assert_eq!((page.version, page.complete, page.items.len()), (2, true, 2));
    let versions = store.projection_versions("totals").await.unwrap();
    assert_eq!(versions, vec![ProjectionVersion { version: 2, complete: true }]);
    v2.stop().await;
}

/// Scenario: Steady commits do not hold a rebuild back.
#[tokio::test(start_paused = true)]
async fn a_rebuild_completes_while_a_source_actor_keeps_committing() {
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

    let busy = tokio::spawn({
        let turns = turns.clone();
        async move {
            loop {
                add(&turns, "c1", 1).await;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
    });
    let slow = Control::default();
    slow.with(|b| b.default_delay = Duration::from_secs(1));
    let v2 = node(store, "v2").project(Totals::<2>(slow)).build();
    v2.start().await.unwrap();
    wait_complete(&v2).await;
    busy.abort();
    v2.stop().await;
    turns.stop().await;
}

/// Scenario: An older node stops.
#[tokio::test(start_paused = true)]
async fn a_node_whose_version_is_below_a_complete_one_stops_and_writes_nothing() {
    let store = virtual_store();
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    create(&turns, "c1", 1).await;
    let v2 = node(store.clone(), "v2").project(Totals::<2>(Control::default())).build();
    v2.start().await.unwrap();
    wait_complete(&v2).await;
    v2.stop().await;

    let control = Control::default();
    let v1 = node(store.clone(), "v1").project(Totals::<1>(control.clone())).build();
    v1.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let status = status(&v1).await;
    assert_eq!((status.version, status.served_version, status.state), (1, Some(2), ProjectionState::Stopped));
    assert!(control.with(|b| b.calls.is_empty()), "no rows made");
    let versions = store.projection_versions("totals").await.unwrap();
    assert_eq!(versions, vec![ProjectionVersion { version: 2, complete: true }]);
    v1.stop().await;
}

/// Scenario: A busy actor.
#[tokio::test(start_paused = true)]
async fn a_busy_actor_gets_rows_after_each_call_and_the_version_completes() {
    let control = Control::default();
    let store = virtual_store();
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    create(&turns, "c1", 0).await;
    turns.start().await.unwrap();
    control.with(|b| b.default_delay = Duration::from_secs(3));
    let system = node(store, "a").project(Totals::<1>(control.clone())).build();
    system.start().await.unwrap();
    let busy = tokio::spawn({
        let turns = turns.clone();
        async move {
            for _ in 0..12 {
                add(&turns, "c1", 1).await;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    });
    let mut seen = Vec::new();
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Some(total) = total(&system, "c1").await
            && seen.last() != Some(&total)
        {
            seen.push(total);
        }
    }
    busy.await.unwrap();
    assert!(seen.len() >= 3, "rows replaced while it commits: {seen:?}");
    assert!(seen.windows(2).all(|w| w[0] < w[1]), "each from a newer snapshot: {seen:?}");
    let calls = control.calls_of("c1");
    assert!(calls.windows(2).all(|w| w[0] <= w[1]), "{calls:?}");
    wait_total(&system, "c1", 12).await;
    wait_complete(&system).await;
    system.stop().await;
    turns.stop().await;
}

/// Scenario: An actor gone during the call.
#[tokio::test(start_paused = true)]
async fn an_actor_deleted_during_its_call_has_no_rows_and_is_not_failing() {
    let store = virtual_store();
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    create(&turns, "c1", 1).await;
    create(&turns, "c2", 2).await;
    let control = Control::default();
    control.with(|b| b.delay.insert("c1".into(), Duration::from_secs(5)));
    let system = node(store, "a").project(Totals::<1>(control.clone())).build();
    system.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(control.with(|b| b.running), 1, "c1's call runs");
    turns.delete_actor(&counter("c1").address()).await.unwrap();
    wait_complete(&system).await;
    assert_eq!(totals(&system).await, BTreeMap::from([("c2".to_owned(), (2, 1))]));
    assert_eq!(status(&system).await.failing, 0);
    system.stop().await;
}

/// Scenario: An actor deleted and created again during the call, while the store's clock stands still. Both lives have the
/// same creation time and version, and the rows of the first are not stored for the second.
#[tokio::test(start_paused = true)]
async fn an_actor_created_again_during_its_call_never_has_the_rows_of_its_earlier_life() {
    let clock = Arc::new(crate::testing::VirtualClock::default());
    let store = crate::store::Store::memory_with(clock, crate::time::DEFAULT_RETENTION);
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    create(&turns, "c1", 1).await;
    let c1 = counter("c1").address();
    let first = turns.get_actor(&c1).await.unwrap().unwrap();
    let control = Control::default();
    control.with(|b| b.default_delay = Duration::from_secs(5));
    let system = node(store, "a").project(Totals::<1>(control.clone())).build();
    system.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(control.with(|b| b.running), 1, "the call for the first life runs");
    turns.delete_actor(&c1).await.unwrap();
    create(&turns, "c1", 2).await;
    let second = turns.get_actor(&c1).await.unwrap().unwrap();
    assert_eq!((second.created_at, second.version), (first.created_at, first.version));
    // The first call ends after 5 s; the next one, for the second life, 5 s later.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(control.calls_of("c1"), [0, 0], "the second life's call runs");
    assert_eq!(total(&system, "c1").await, None, "nothing of the first life");
    wait_total(&system, "c1", 2).await;
    wait_complete(&system).await;
    system.stop().await;
}

/// Scenario: Stop.
#[tokio::test(start_paused = true)]
async fn stop_ends_the_runner_and_aborts_the_call_under_way() {
    let control = Control::default();
    control.with(|b| b.default_delay = Duration::from_secs(3600));
    let system = node(virtual_store(), "a").host(CounterActor).project(Totals::<1>(control.clone())).build();
    create(&system, "c1", 0).await;
    system.start().await.unwrap();
    let running = control.clone();
    eventually(WAIT, || {
        let running = running.clone();
        async move { running.with(|b| b.running) == 1 }
    })
    .await;
    system.stop().await;
    assert_eq!(control.with(|b| (b.running, b.dropped)), (0, 1));
}

/// Leave the node draining a live turn, with the first stop future dropped during its grace period.
async fn interrupted_stop(system: &ActorSystem, grace: Duration) -> MessageId {
    let message = accepted(system.send(&counter("c1"), CounterMsg::Sleep { millis: 3_000 }).await.unwrap());
    eventually(WAIT, || async { system.running_turns() == 1 }).await;
    assert!(timeout(Duration::from_secs(1), system.stop_with_grace(grace)).await.is_err());
    assert_eq!(system.state(), NodeState::Stopping);
    message.id
}

#[tokio::test(start_paused = true)]
async fn shutdown_without_waiters_stops_the_runner_and_the_node_heartbeat() {
    let store = virtual_store();
    let control = Control::default();
    let system = started(store.clone(), &control, &["c1"]).await;
    assert_eq!(system.nodes().await.unwrap().len(), 1);
    assert!(!control.calls_of("c1").is_empty());
    let id = interrupted_stop(&system, Duration::from_secs(2)).await;
    eventually(WAIT, || async { system.state() == NodeState::Stopped }).await;
    assert!(matches!(system.status(&id).await.unwrap(), Some(MessageStatus::Pending(_))));
    assert!(system.nodes().await.unwrap().is_empty());

    let calls = control.calls_of("c1");
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    assert_eq!(turns.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(outcome_of(&store, &id).await.unwrap().status, OutcomeStatus::Done);
    tokio::time::sleep(Duration::from_secs(65)).await; // Past both a heartbeat and a scan.
    assert!(system.nodes().await.unwrap().is_empty());
    assert_eq!(control.calls_of("c1"), calls);
}

#[tokio::test(start_paused = true)]
async fn a_second_stop_waits_for_the_original_grace_after_the_first_waiter_left() {
    let store = virtual_store();
    let system = started(store.clone(), &Control::default(), &["c1"]).await;
    let id = interrupted_stop(&system, Duration::from_secs(5)).await;
    timeout(WAIT, system.stop_with_grace(Duration::ZERO)).await.unwrap();
    assert_eq!(system.state(), NodeState::Stopped);
    assert_eq!(outcome_of(&store, &id).await.unwrap().status, OutcomeStatus::Done);
}

/// Scenario: A panic in rows.
#[tokio::test(start_paused = true)]
async fn a_panic_in_rows_is_that_actors_error_and_the_runner_goes_on() {
    let control = Control::default();
    let system = started(virtual_store(), &control, &["c1", "c2", "c3"]).await;
    control.with(|b| b.panic.insert("c1".into()));
    for key in ["c1", "c2", "c3"] {
        add(&system, key, 1).await;
    }
    wait_total(&system, "c2", 1).await;
    wait_total(&system, "c3", 1).await;
    let status = status(&system).await;
    assert_eq!(status.failing, 1);
    assert_eq!(status.failing_actors[0].address, counter("c1").address());
    assert!(status.failing_actors[0].error.contains("rows panicked: boom in c1"), "{:?}", status.failing_actors);
    assert_eq!(total(&system, "c1").await, Some(0), "its old rows stay");
    system.stop().await;
}

/// Scenario: A busy actor does not hold up another.
#[tokio::test(start_paused = true)]
async fn a_busy_actor_does_not_hold_up_another_actors_hint() {
    let control = Control::default();
    let system = started(virtual_store(), &control, &["a", "b"]).await;
    control.with(|b| b.delay.insert("a".into(), Duration::from_secs(3)));
    let busy = tokio::spawn({
        let system = system.clone();
        async move {
            for _ in 0..20 {
                add(&system, "a", 1).await;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    });
    tokio::time::sleep(Duration::from_millis(5500)).await;
    let sent = Instant::now();
    add(&system, "b", 1).await;
    wait_total(&system, "b", 1).await;
    let waited = sent.elapsed();
    assert!(waited <= Duration::from_secs(7), "b waited {waited:?}: at most the call under way and one more of a's");
    busy.abort();
    system.stop().await;
}

/// Scenario: Hints faster than a scan.
#[tokio::test(start_paused = true)]
async fn a_scan_of_300_actors_completes_while_one_commits_every_100_ms() {
    let control = Control::default();
    control.with(|b| b.default_delay = Duration::from_millis(50));
    let system = node(virtual_store(), "a").host(CounterActor).project(Totals::<1>(control.clone())).build();
    for i in 0..300 {
        create(&system, &format!("c{i:03}"), 0).await;
    }
    system.start().await.unwrap();
    let busy = tokio::spawn({
        let system = system.clone();
        async move {
            loop {
                add(&system, "c000", 1).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    });
    eventually(Duration::from_secs(120), || {
        let system = system.clone();
        async move { status(&system).await.state == ProjectionState::Complete }
    })
    .await;
    busy.abort();
    assert_eq!(totals(&system).await.len(), 300);
    system.stop().await;
}

/// Scenario: One actor fails.
#[tokio::test(start_paused = true)]
async fn a_failing_actor_keeps_its_old_rows_and_the_others_get_theirs() {
    let control = Control::default();
    let system = started(virtual_store(), &control, &["c1", "c2", "c3"]).await;
    control.with(|b| b.fail.insert("c2".into()));
    for key in ["c1", "c2", "c3"] {
        add(&system, key, 5).await;
    }
    wait_total(&system, "c1", 5).await;
    wait_total(&system, "c3", 5).await;
    let status = status(&system).await;
    assert_eq!(status.failing, 1);
    assert_eq!(status.failing_actors[0].error, "no rows for c2");
    assert_eq!(total(&system, "c2").await, Some(0));
    // It is tried again after its back-off; once fixed, its rows are written.
    let tries = control.calls_of("c2").len();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(control.calls_of("c2").len() > tries, "tried again");
    control.with(|b| b.fail.clear());
    wait_total(&system, "c2", 5).await;
    assert_eq!(status_of(&system).await.failing, 0);
    system.stop().await;
}

async fn status_of(system: &ActorSystem) -> ProjectionStatus {
    status(system).await
}

/// Code review 1, note 2: a retry that fixes the last failing actor asks for a scan, which completes the version.
#[tokio::test(start_paused = true)]
async fn a_retry_that_fixes_the_last_failing_actor_completes_the_version_before_the_periodic_scan() {
    let control = Control::default();
    control.with(|b| b.fail.insert("c2".into()));
    let system = node(virtual_store(), "a").host(CounterActor).project(Totals::<1>(control.clone())).build();
    for key in ["c1", "c2"] {
        create(&system, key, 1).await;
    }
    system.start().await.unwrap();
    wait_total(&system, "c1", 1).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(status(&system).await.state, ProjectionState::Building);
    let fixed = Instant::now();
    control.with(|b| b.fail.clear());
    wait_complete(&system).await;
    let waited = fixed.elapsed();
    assert!(waited < Duration::from_secs(30), "completed {waited:?} after the fix, not at the periodic scan");
    system.stop().await;
}

/// Scenario: A store error while a hint is handled.
#[tokio::test(start_paused = true)]
async fn a_store_error_while_a_hint_is_handled_ends_in_a_scan_after_the_back_off() {
    let switch = Switch::default();
    let control = Control::default();
    let system = started(Faulty::new(virtual_store(), switch.clone()), &control, &["c1"]).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let scans = switch.lag_calls().len();
    switch.0.fail_replace.store(1, Ordering::SeqCst);
    add(&system, "c1", 2).await;
    wait_total(&system, "c1", 2).await;
    let calls = switch.lag_calls();
    assert!(calls.len() > scans, "a scan wrote it");
    assert!(calls[scans].0.elapsed() < Duration::from_secs(10), "after the back-off, not the periodic scan");
    system.stop().await;
}

/// Scenario: A corrupt actor.
#[tokio::test(start_paused = true)]
async fn an_actor_the_store_reads_as_corrupt_is_failing_and_keeps_its_old_rows() {
    let switch = Switch::default();
    let control = Control::default();
    let system = started(Faulty::new(virtual_store(), switch.clone()), &control, &["c1", "c2", "c3"]).await;
    switch.0.corrupt.lock().unwrap().push(counter("c2").address());
    for key in ["c1", "c2", "c3"] {
        add(&system, key, 1).await;
    }
    wait_total(&system, "c1", 1).await;
    wait_total(&system, "c3", 1).await;
    let status = status(&system).await;
    assert_eq!(status.failing, 1);
    assert!(status.failing_actors[0].error.contains("corrupt store data"), "{:?}", status.failing_actors);
    assert_eq!(total(&system, "c2").await, Some(0));
    system.stop().await;
}

/// Scenario: A key given twice.
#[tokio::test(start_paused = true)]
async fn rows_with_a_key_given_twice_fail_their_actor_and_the_scan_goes_on() {
    let control = Control::default();
    control.with(|b| b.duplicate.insert("c1".into()));
    let system = node(virtual_store(), "a").host(CounterActor).project(Totals::<1>(control.clone())).build();
    for key in ["c1", "c2", "c3"] {
        create(&system, key, 1).await;
    }
    system.start().await.unwrap();
    wait_total(&system, "c3", 1).await;
    let status = status(&system).await;
    assert_eq!((status.failing, status.state), (1, ProjectionState::Building));
    assert!(status.failing_actors[0].error.contains("the key 'total'"), "{:?}", status.failing_actors);
    assert_eq!(totals(&system).await.len(), 2);
    system.stop().await;
}

/// Scenario: A time-out and an outage.
#[tokio::test(start_paused = true)]
async fn a_call_over_60_seconds_fails_its_actor_and_an_outage_ends_the_scan_until_the_back_off() {
    let switch = Switch::default();
    let control = Control::default();
    control.with(|b| b.delay.insert("c2".into(), Duration::from_secs(61)));
    let system = node(Faulty::new(virtual_store(), switch.clone()), "a")
        .host(CounterActor)
        .project(Totals::<1>(control.clone()))
        .build();
    for key in ["c1", "c2"] {
        create(&system, key, 1).await;
    }
    system.start().await.unwrap();
    let watched = system.clone();
    eventually(Duration::from_secs(90), || {
        let system = watched.clone();
        async move { status(&system).await.failing == 1 }
    })
    .await;
    let failing = status(&system).await.failing_actors.remove(0);
    assert_eq!(failing.address, counter("c2").address());
    assert_eq!(failing.error, "rows took more than 60s");
    assert_eq!(total(&system, "c1").await, Some(1));
    control.with(|b| b.delay.clear());
    // The try under way still runs out its 60 seconds.
    let watched = system.clone();
    eventually(Duration::from_secs(150), || {
        let system = watched.clone();
        async move { status(&system).await.state == ProjectionState::Complete }
    })
    .await;

    let before = switch.lag_calls().len();
    switch.0.fail_lag.store(1, Ordering::SeqCst);
    let watched = switch.clone();
    eventually(Duration::from_secs(90), || {
        let switch = watched.clone();
        async move { switch.lag_calls().len() >= before + 2 }
    })
    .await;
    let calls = switch.lag_calls();
    let (failed, retried) = (calls[before], calls[before + 1]);
    assert!(!failed.1 && retried.1, "{calls:?}");
    let gap = retried.0 - failed.0;
    assert!(gap >= Duration::from_secs(1) && gap < Duration::from_secs(3), "the scan starts again after {gap:?}");
    system.stop().await;
}

/// Scenarios: The status. A failing actor holds back completion.
#[tokio::test(start_paused = true)]
async fn a_failing_actor_holds_back_completion_and_the_status_says_so() {
    let store = virtual_store();
    let turns = node(store.clone(), "turns").host(CounterActor).build();
    for key in ["c1", "c2", "c3"] {
        create(&turns, key, 1).await;
    }
    let v1 = node(store.clone(), "v1").project(Totals::<1>(Control::default())).build();
    v1.start().await.unwrap();
    wait_complete(&v1).await;
    v1.stop().await;

    let control = Control::default();
    control.with(|b| b.fail.insert("c2".into()));
    let v2 = node(store.clone(), "v2").project(Totals::<2>(control)).build();
    v2.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    let now = store.now().await.unwrap();
    let status = status(&v2).await;
    assert_eq!(status.name, "totals");
    assert_eq!((status.version, status.served_version, status.state), (2, Some(1), ProjectionState::Building));
    assert_eq!((status.behind, status.failing), (3, 1));
    let failing = &status.failing_actors[0];
    assert_eq!((&failing.address, failing.error.as_str()), (&counter("c2").address(), "no rows for c2"));
    assert!(failing.next_try >= now, "{:?} after {now:?}", failing.next_try);
    assert!(status.last_scan_at.is_some_and(|at| at <= now));
    let page = v2.rows::<Totals<2>>().page().await.unwrap();
    assert_eq!((page.version, page.complete), (1, true), "the older version is still served");
    v2.stop().await;
}

/// Scenario: Read errors (`Superseded` three times in a row).
#[tokio::test(start_paused = true)]
async fn a_read_that_finds_its_version_removed_three_times_fails_as_unavailable() {
    let switch = Switch::default();
    let control = Control::default();
    let system = started(Faulty::new(virtual_store(), switch.clone()), &control, &["c1"]).await;
    switch.0.superseded_reads.store(2, Ordering::SeqCst);
    let page = system.rows::<Totals>().page().await.unwrap();
    assert_eq!(page.items.len(), 1, "picked again twice");
    switch.0.superseded_reads.store(3, Ordering::SeqCst);
    match system.rows::<Totals>().page().await {
        Err(RowsError::Store(e)) => assert!(e.is_unavailable(), "{e}"),
        other => panic!("expected an unavailable store, got {other:?}"),
    }
    system.stop().await;
}

/// Scenario: Start refusals (the core's).
#[tokio::test]
async fn a_node_refuses_to_start_with_a_projection_the_store_would_refuse() {
    struct Bad<const CASE: u8>;
    impl<const CASE: u8> crate::projection::Projection for Bad<CASE> {
        const NAME: &'static str = match CASE {
            0 => "zero",
            1 => "dashed",
            2 => "Upper",
            3 => "badsource",
            _ => "external",
        };
        const VERSION: u32 = if CASE == 0 { 0 } else { 1 };
        const FILTERS: &'static [&'static str] = if CASE == 1 { &["a-b"] } else { &[] };
        type Row = serde_json::Value;
        fn sources(&self) -> &[&str] {
            if CASE == 3 { &["no/type"] } else { &["counter"] }
        }
        fn external_sources(&self) -> &[&str] {
            if CASE == 4 { &["counter", "countr"] } else { &[] }
        }
        async fn rows(
            &self,
            _: &crate::projection::SourceActor,
        ) -> Result<crate::projection::Rows<serde_json::Value>, crate::HandlerError> {
            Ok(crate::projection::Rows::new())
        }
    }
    let problems = |system: ActorSystem| async move {
        let error = system.start().await.unwrap_err();
        error.problems.iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    let refused = problems(node(Store::memory(), "a").project(Bad::<0>).project(Bad::<1>).build()).await;
    assert_eq!(refused.len(), 2, "{refused:?}");
    assert_eq!(refused[0], "Projection zero: VERSION starts at 1");
    assert!(refused[1].starts_with("Projection dashed: A filter field name is"), "{refused:?}");
    let refused = problems(node(Store::memory(), "a").project(Bad::<2>).project(Bad::<3>).build()).await;
    assert!(refused[0].starts_with("Projection Upper: A projection name is"), "{refused:?}");
    assert!(refused[1].starts_with("Projection badsource: source 'no/type' is no type name"), "{refused:?}");
    let refused = problems(node(Store::memory(), "a").project(Bad::<4>).build()).await;
    assert_eq!(refused, ["Projection external: external source 'countr' is not one of its sources"]);
    let control = Control::default();
    let twice = node(Store::memory(), "a").project(Totals::<1>(control.clone())).project(Totals::<2>(control)).build();
    assert_eq!(problems(twice).await, vec!["Projection totals: declared twice"]);
}

/// A node that hosts types logs once which external sources the store does not know. A node without types logs nothing:
/// it starts beside the nodes and workers that register them, and may be the first.
#[tokio::test(start_paused = true)]
async fn only_a_node_that_hosts_types_logs_a_source_that_is_not_registered() {
    struct External;
    impl crate::projection::Projection for External {
        const NAME: &'static str = "external";
        const VERSION: u32 = 1;
        const FILTERS: &'static [&'static str] = &[];
        type Row = serde_json::Value;
        fn sources(&self) -> &[&str] {
            &["counter", "billing.invoice"]
        }
        fn external_sources(&self) -> &[&str] {
            self.sources()
        }
        async fn rows(
            &self,
            _: &crate::projection::SourceActor,
        ) -> Result<crate::projection::Rows<serde_json::Value>, crate::HandlerError> {
            Ok(crate::projection::Rows::new())
        }
    }
    let lines = Events::default();
    let _guard = MessageLog::install(&lines, "Projection external: ");
    let store = virtual_store();
    node(store.clone(), "plain").project(External).build().initialize().await.unwrap();
    assert!(lines.all().is_empty(), "{:?}", lines.all());
    node(store, "host").host(CounterActor).project(External).build().initialize().await.unwrap();
    let line = "Projection external: no type billing.invoice is registered yet; its rows come once a worker registers \
                it";
    assert_eq!(lines.all(), [line]);
}
