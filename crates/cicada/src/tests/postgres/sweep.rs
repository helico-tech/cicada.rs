//! A sweep of more outcomes than one transaction takes.

use std::time::Duration;

use super::common::{TestDb, eventually, test_db};
use crate::runtime::ActorSystem;
use crate::store::support::SWEEP_PART;
use crate::store::{Backend, Store};
use crate::time::Timestamp;
use sqlx::AssertSqlSafe;

/// Writes `count` outcomes `<name>-<n>` that ended `days` ago, a microsecond apart, visible until `visible_until`.
async fn seed(db: &TestDb, name: &str, count: usize, days: u32, visible_until: &str) {
    db.sql(&format!(
        "INSERT INTO \"{}\".outcomes (message_id, actor_address, status, error, finished_at, envelope, visible_until)
         SELECT '{name}-' || n, 'x/old', 'done', 'an error', now() - interval '{days} days' + n * interval '1 us',
                '{{\"payload\": 1}}', {visible_until} FROM generate_series(1, {count}) AS n",
        db.schema
    ))
    .await;
}

async fn count(db: &TestDb, filter: &str) -> usize {
    let sql = format!("SELECT count(*) FROM \"{}\".outcomes WHERE {filter}", db.schema);
    let count: i64 = sqlx::query_scalar(AssertSqlSafe(sql)).fetch_one(&mut db.connect().await).await.unwrap();
    count as usize
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sweep_of_a_long_backlog_works_in_parts_oldest_first() {
    let db = test_db!("s");
    let store = db.open().await;
    let (expired, hidden) = (2 * SWEEP_PART + 10, SWEEP_PART + 10);
    seed(&db, "expired", expired, 30, "NULL").await;
    seed(&db, "hidden", hidden, 1, "now() - interval '1 hour' + n * interval '1 us'").await;
    seed(&db, "kept", 10, 30, "now() + interval '1 day'").await;
    seed(&db, "fresh", 10, 1, "NULL").await;
    let s = &db.schema;
    db.sql(&format!(
        "CREATE TABLE \"{s}\".log (tx bigint, kind text, at timestamptz);
         CREATE FUNCTION \"{s}\".note() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
             INSERT INTO \"{s}\".log VALUES (txid_current(), TG_OP,
                 CASE TG_OP WHEN 'DELETE' THEN OLD.finished_at ELSE OLD.visible_until END);
             RETURN NULL; END $$;
         CREATE TRIGGER note AFTER DELETE OR UPDATE ON \"{s}\".outcomes
             FOR EACH ROW EXECUTE FUNCTION \"{s}\".note()"
    ))
    .await;

    assert_eq!(store.sweep_expired().await.unwrap(), expired as u64, "the number of all removed outcomes");
    assert_eq!(count(&db, "message_id LIKE 'expired-%'").await, 0);
    assert_eq!(count(&db, "stripped AND error IS NULL AND message_id LIKE 'hidden-%'").await, hidden);
    assert_eq!(count(&db, "NOT stripped AND error IS NOT NULL").await, 20, "the visible ones stay as they were");
    let parts: Vec<(String, i64, Timestamp, Timestamp)> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT kind, count(*), min(at), max(at) FROM \"{s}\".log GROUP BY tx, kind ORDER BY tx, kind"
    )))
    .fetch_all(&mut db.connect().await)
    .await
    .unwrap();
    let part = SWEEP_PART as i64;
    let sizes: Vec<_> = parts.iter().map(|(kind, size, ..)| (kind.as_str(), *size)).collect();
    assert_eq!(sizes, [("DELETE", part), ("DELETE", part), ("DELETE", 10), ("UPDATE", part), ("UPDATE", 10)]);
    for (before, after) in [(0, 1), (1, 2), (3, 4)] {
        assert!(parts[before].3 < parts[after].2, "oldest first: {parts:?}");
    }
    assert_eq!(store.sweep_expired().await.unwrap(), 0, "nothing is left");
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sweep_that_fails_half_way_keeps_its_parts_and_the_next_one_goes_on() {
    let db = test_db!("s");
    let store = db.open().await;
    let total = 2 * SWEEP_PART + 10;
    seed(&db, "expired", total, 30, "NULL").await;
    let (s, bad) = (&db.schema, SWEEP_PART + 5);
    db.sql(&format!(
        "CREATE FUNCTION \"{s}\".bad() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
             RAISE EXCEPTION 'a fault of a test'; END $$;
         CREATE TRIGGER bad BEFORE DELETE ON \"{s}\".outcomes
             FOR EACH ROW WHEN (OLD.message_id = 'expired-{bad}') EXECUTE FUNCTION \"{s}\".bad()"
    ))
    .await;
    assert!(store.sweep_expired().await.is_err());
    assert_eq!(count(&db, "true").await, total - SWEEP_PART, "the first part is done, the second undone");
    db.sql(&format!("DROP TRIGGER bad ON \"{s}\".outcomes")).await;
    assert_eq!(store.sweep_expired().await.unwrap(), (total - SWEEP_PART) as u64);
    assert_eq!(count(&db, "true").await, 0);
    db.cleanup().await;
}

/// A sweep skips the outcomes that another transaction holds, so it waits for none; two at once share the work.
#[tokio::test(flavor = "multi_thread")]
async fn sweeps_at_once_share_a_long_backlog_and_wait_for_no_lock() {
    let db = test_db!("s");
    let (first, second) = (db.open().await, db.open().await);
    let total = 5 * SWEEP_PART;
    seed(&db, "expired", total, 30, "NULL").await;
    let mut other = db.connect().await;
    let hold = format!("BEGIN; SELECT 1 FROM \"{}\".outcomes ORDER BY finished_at LIMIT 10 FOR UPDATE", db.schema);
    sqlx::raw_sql(AssertSqlSafe(hold)).execute(&mut other).await.unwrap();
    let (a, b) = tokio::join!(first.sweep_expired(), second.sweep_expired());
    assert_eq!(a.unwrap() + b.unwrap(), total as u64 - 10, "each outcome is counted once");
    sqlx::raw_sql("ROLLBACK").execute(&mut other).await.unwrap();
    assert_eq!(first.sweep_expired().await.unwrap(), 10, "the next sweep takes the ones that were held");
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_stops_during_a_long_sweep_does_not_wait_for_it() {
    let db = test_db!("s");
    let store = db.open().await;
    let total = 40 * SWEEP_PART;
    seed(&db, "expired", total, 30, "NULL").await;
    let node = ActorSystem::builder(Store::from_backend(store.clone())).build();
    node.start().await.unwrap();
    eventually(Duration::from_secs(60), "the first part is gone", || async { count(&db, "true").await < total }).await;
    node.stop().await;
    store.close().await;
    let left = count(&db, "true").await;
    assert!(left > 0, "the stop did not wait for the whole sweep");
    db.cleanup().await;
}
