//! A sweep of more outcomes than one transaction takes, in real time.

use std::sync::Arc;
use std::time::Duration;

use super::common::TempDb;
use crate::ActorAddress;
use crate::runtime::{ActorSystem, NodeConfig};
use crate::store::sqlite::SqliteStore;
use crate::store::support::SWEEP_PART;
use crate::store::{
    Backend, CommitRequest, CommitResult, CreateResult, NodeId, OutgoingMessage, Store, SystemClock, TurnOutcome,
};
use serde_json::json;
use sqlx::Row;

/// Long enough for a sweep on a busy machine; a test that reaches it hangs.
const LIMIT: Duration = Duration::from_secs(60);

async fn open(db: &TempDb) -> Arc<SqliteStore> {
    Arc::new(db.open(Arc::new(SystemClock)).await)
}

/// Writes `count` outcomes `<name>-<n>` that ended `days` ago, a microsecond apart, visible until `visible_until`.
async fn seed(db: &TempDb, name: &str, count: usize, days: u32, visible_until: &str) {
    db.exec(&format!(
        "WITH RECURSIVE g(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM g WHERE n < {count})
         INSERT INTO outcomes (message_id, actor_address, status, error, finished_at, envelope, visible_until)
         SELECT '{name}-' || n, 'x/old', 'done', 'an error', (unixepoch() - {days} * 86400) * 1000000 + n,
                '{{\"payload\": 1}}', {visible_until} FROM g"
    ))
    .await;
}

async fn count(db: &TempDb, filter: &str) -> usize {
    db.text(&format!("SELECT count(*) FROM outcomes WHERE {filter}")).await.unwrap().parse().unwrap()
}

/// Waits until the running sweep has removed something, and returns how many of the `total` outcomes are left.
async fn first_part_gone(db: &TempDb, total: usize) -> usize {
    tokio::time::timeout(LIMIT, async {
        loop {
            let left = count(db, "true").await;
            if left < total {
                return left;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("the sweep removes its first part")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sweep_of_a_long_backlog_works_in_parts_oldest_first() {
    let db = TempDb::new();
    let store = open(&db).await;
    let (expired, hidden) = (2 * SWEEP_PART + 10, SWEEP_PART + 10);
    seed(&db, "expired", expired, 30, "NULL").await;
    seed(&db, "hidden", hidden, 1, "n").await;
    seed(&db, "kept", 10, 30, "unixepoch() * 2000000").await;
    seed(&db, "fresh", 10, 1, "NULL").await;
    // Every write transaction moves the stored clock, so its value names the transaction.
    db.exec(
        "CREATE TABLE log (tx INTEGER, kind TEXT, at INTEGER);
         CREATE TRIGGER removed AFTER DELETE ON outcomes BEGIN
             INSERT INTO log SELECT value, 'removed', OLD.finished_at FROM sequences WHERE name = 'clock'; END;
         CREATE TRIGGER stripped AFTER UPDATE ON outcomes BEGIN
             INSERT INTO log SELECT value, 'stripped', OLD.visible_until FROM sequences WHERE name = 'clock'; END;",
    )
    .await;

    assert_eq!(store.sweep_expired().await.unwrap(), expired as u64, "the number of all removed outcomes");
    assert_eq!(count(&db, "message_id LIKE 'expired-%'").await, 0);
    assert_eq!(count(&db, "stripped AND error IS NULL AND message_id LIKE 'hidden-%'").await, hidden);
    assert_eq!(count(&db, "NOT stripped AND error IS NOT NULL").await, 20, "the visible ones stay as they were");
    let mut c = db.raw().await;
    let parts = sqlx::query("SELECT kind, count(*), min(at), max(at) FROM log GROUP BY tx, kind ORDER BY tx, kind")
        .fetch_all(&mut c)
        .await
        .unwrap();
    let parts: Vec<(String, i64, i64, i64)> = parts.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))).collect();
    let part = SWEEP_PART as i64;
    let sizes: Vec<_> = parts.iter().map(|(kind, size, ..)| (kind.as_str(), *size)).collect();
    assert_eq!(sizes, [("removed", part), ("removed", part), ("removed", 10), ("stripped", part), ("stripped", 10)]);
    for (before, after) in [(0, 1), (1, 2), (3, 4)] {
        assert!(parts[before].3 < parts[after].2, "oldest first: {parts:?}");
    }
    assert_eq!(store.sweep_expired().await.unwrap(), 0, "nothing is left");
    store.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sweep_that_fails_half_way_keeps_its_parts_and_the_next_one_goes_on() {
    let db = TempDb::new();
    let store = open(&db).await;
    let total = 2 * SWEEP_PART + 10;
    seed(&db, "expired", total, 30, "NULL").await;
    let bad = SWEEP_PART + 5;
    db.exec(&format!(
        "CREATE TRIGGER bad BEFORE DELETE ON outcomes WHEN OLD.message_id = 'expired-{bad}'
         BEGIN SELECT RAISE(ABORT, 'a fault of a test'); END"
    ))
    .await;
    assert!(store.sweep_expired().await.is_err());
    assert_eq!(count(&db, "true").await, total - SWEEP_PART, "the first part is done, the second undone");
    db.exec("DROP TRIGGER bad").await;
    assert_eq!(store.sweep_expired().await.unwrap(), (total - SWEEP_PART) as u64);
    assert_eq!(count(&db, "true").await, 0);
    store.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_and_a_write_of_another_process_get_through_while_a_long_sweep_runs() {
    let db = TempDb::new();
    let (store, other) = (open(&db).await, open(&db).await);
    let a = ActorAddress::parse("x/1").unwrap();
    store.register(crate::tests::conformance::type_def(a.type_name(), "test")).await.unwrap();
    assert_eq!(store.create(&a, json!({}), None).await.unwrap(), CreateResult::Created);
    store.enqueue(OutgoingMessage::new(a.clone(), "M", json!(1))).await.unwrap();
    let types = crate::tests::hashed([a.type_name().clone()], "test");
    let claim = store.claim_due(&types, &NodeId::new("n").unwrap(), LIMIT, 1).await.unwrap().remove(0);
    let total = 20 * SWEEP_PART;
    seed(&db, "expired", total, 30, "NULL").await;

    let sweeping = tokio::spawn({
        let store = store.clone();
        async move { store.sweep_expired().await }
    });
    first_part_gone(&db, total).await;
    let commit = CommitRequest::new(a.clone(), claim.epoch, claim.message.id, TurnOutcome::Done);
    assert!(matches!(store.commit(commit).await.unwrap(), CommitResult::Committed { .. }));
    other.enqueue(OutgoingMessage::new(a, "M", json!(2))).await.unwrap();
    assert!(count(&db, "message_id LIKE 'expired-%'").await > 0, "neither waited for the whole sweep");
    assert_eq!(sweeping.await.unwrap().unwrap(), total as u64);
    store.close().await;
    other.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_stops_during_a_long_sweep_does_not_wait_for_it() {
    let db = TempDb::new();
    let store = open(&db).await;
    let total = 20 * SWEEP_PART;
    seed(&db, "expired", total, 30, "NULL").await;
    let node = ActorSystem::builder(Store::from_backend(store.clone())).config(NodeConfig::default()).build();
    node.start().await.unwrap();
    let left = first_part_gone(&db, total).await;
    node.stop().await;
    store.close().await;
    let after = count(&db, "true").await;
    assert!(after > 0 && after <= left, "stopped with {after} of {total} outcomes left");

    // The next node goes on.
    let store = open(&db).await;
    assert_eq!(store.sweep_expired().await.unwrap(), after as u64);
    store.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_stores_on_one_file_share_a_long_sweep() {
    let db = TempDb::new();
    let (first, second) = (open(&db).await, open(&db).await);
    let total = 5 * SWEEP_PART;
    seed(&db, "expired", total, 30, "NULL").await;
    let (a, b) = tokio::join!(first.sweep_expired(), second.sweep_expired());
    assert_eq!(a.unwrap() + b.unwrap(), total as u64, "each outcome is counted once");
    assert_eq!(count(&db, "true").await, 0);
    first.close().await;
    second.close().await;
}
