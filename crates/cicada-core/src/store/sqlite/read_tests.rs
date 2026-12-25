//! What the reads and the trim of a SQLite store cost: rows, indexes and open snapshots.

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::task::Poll;
use std::time::Duration;

use serde_json::json;
use sqlx::{Connection, Row};

use super::{SORTED_OUTCOMES, SqliteStore, lists_by_actor, outcome_page_sql};
use crate::address::{ActorAddress, TypeName};
use crate::retention::{Keep, Retention};
use crate::store::{
    Backend, CommitRequest, CommitResult, CreateResult, EnqueueResult, NodeId, OutcomeStatus, OutcomesQuery,
    OutgoingMessage, SqliteOptions, TurnOutcome,
};
use crate::tests::conformance::type_def;
use crate::tests::sqlite::common::TempDb;

fn kind() -> TypeName {
    TypeName::parse("x").unwrap()
}

/// A store with the one actor `x/a`.
async fn open(db: &TempDb) -> (Arc<SqliteStore>, ActorAddress) {
    let store = Arc::new(SqliteStore::open(&db.file, SqliteOptions::default()).await.unwrap());
    store.register(type_def(&kind(), "h")).await.unwrap();
    let actor = ActorAddress::of(&kind(), "a").unwrap();
    assert_eq!(store.create(&actor, json!({}), None).await.unwrap(), CreateResult::Created);
    (store, actor)
}

/// Sends a message to `actor` and ends its turn done.
async fn finish_one(store: &SqliteStore, actor: &ActorAddress, retention: Option<Retention>) {
    let message = OutgoingMessage { retention, ..OutgoingMessage::new(actor.clone(), "M", json!({})) };
    let EnqueueResult::Enqueued(m) = store.enqueue(message).await.unwrap() else { panic!("enqueued") };
    let types = crate::tests::hashed([kind()], "h");
    let node = NodeId::new("n").unwrap();
    let claim = store.claim_due(&types, &node, Duration::from_secs(30), 1).await.unwrap().remove(0);
    assert_eq!(claim.message.id, m.id);
    let request = CommitRequest::new(actor.clone(), claim.epoch, m.id, TurnOutcome::Done);
    assert!(matches!(store.commit(request).await.unwrap(), CommitResult::Committed { .. }));
}

/// A hidden record leaves `outcomes_keep_last`, the index each trim reads, so a trim reads `count` rows and not every
/// record of the retention.
#[tokio::test]
async fn a_record_hidden_by_keep_last_leaves_the_index_of_the_trim() {
    const COUNT: u32 = 3;
    let db = TempDb::new();
    let (store, actor) = open(&db).await;
    let last = Retention { done: Some(Keep::Last { count: COUNT }), failed: None };
    for _ in 0..COUNT + 50 {
        finish_one(&store, &actor, Some(last.clone())).await;
    }
    let count = async |filter: &str| {
        let sql = format!("SELECT count(*) FROM outcomes WHERE actor_address = 'x/a'{filter}");
        db.text(&sql).await.unwrap().parse::<u32>().unwrap()
    };
    assert_eq!(count(" AND keep_last = 1").await, COUNT);
    assert_eq!(count("").await, COUNT + 50, "the hidden records stay for the dedup window");
    let listed = store.outcomes(&OutcomesQuery::new().prefix("x/a").limit(100)).await.unwrap().items;
    assert_eq!(listed.len(), COUNT as usize);
    store.close().await;
}

/// Adds `count` done outcomes of the actor `x/{key}`, or of one actor each for a key with `%d`, by hand.
async fn add_outcomes(db: &TempDb, key: &str, count: i64) {
    let now = crate::time::to_micros(chrono::Utc::now());
    db.exec(&format!(
        "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count})
         INSERT INTO outcomes (message_id, actor_address, status, finished_at, envelope)
         SELECT '{key}-' || i, printf('x/{key}', i), 'done', {now} + i, '{{}}' FROM n"
    ))
    .await;
}

/// The steps of the plan that read `outcomes`, for a page of the outcomes of `prefix`. Newest first has the same plan.
async fn plan(store: &SqliteStore, prefix: &str, status: Option<OutcomeStatus>) -> Vec<String> {
    plan_of(store, false, prefix, status).await
}

/// [`plan`], or with `one_actor` that for a page of the outcomes of the actor at the address `prefix`.
async fn plan_of(store: &SqliteStore, one_actor: bool, prefix: &str, status: Option<OutcomeStatus>) -> Vec<String> {
    let mut tx = store.read().await.unwrap();
    let by_actor = lists_by_actor(tx.conn(), one_actor, prefix, status).await.unwrap();
    let unretried = status == Some(OutcomeStatus::Failed);
    let mut plans = Vec::new();
    for newest_first in [false, true] {
        let sql = outcome_page_sql(one_actor, by_actor, status.is_some(), unretried, newest_first);
        let explain = sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}"));
        let rows = sqlx::query(explain).fetch_all(tx.conn()).await.unwrap();
        let steps: Vec<String> = rows.iter().map(|row| row.get("detail")).collect();
        let sorts = steps.iter().filter(|step| step.contains("TEMP B-TREE")).count();
        assert_eq!(sorts, usize::from(by_actor && !one_actor), "only the longer addresses are sorted: {steps:?}");
        plans.push(steps.into_iter().filter(|s| s.starts_with("SEARCH") || s.starts_with("SCAN")).collect::<Vec<_>>());
    }
    tx.end(Ok(())).await.unwrap();
    let [oldest, newest] = plans.try_into().unwrap();
    // Newest first reads the same index, and starts a later page at its place in it.
    let bounded: Vec<String> =
        oldest.iter().map(|step| step.replace("finished_at>?", "finished_at>? AND finished_at<?")).collect();
    assert_eq!(newest, bounded);
    oldest
}

const BY_ACTOR: [&str; 2] = [
    "SEARCH outcomes USING INDEX outcomes_by_actor (actor_address=? AND finished_at>?)",
    "SEARCH outcomes USING INDEX outcomes_by_actor (actor_address>? AND actor_address<?)",
];
const BY_TIME: [&str; 1] = ["SEARCH outcomes USING INDEX outcomes_finished (finished_at>?)"];
const BY_STATUS: [&str; 1] = ["SEARCH outcomes USING INDEX outcomes_failures (status=? AND finished_at>?)"];

/// The listing for one actor reads that actor's rows; no listing sorts more than `SORTED_OUTCOMES` rows, and failures
/// always come from their own index.
#[tokio::test]
async fn the_outcomes_of_one_actor_are_listed_from_its_index_and_no_page_sorts_many() {
    let db = TempDb::new();
    let (store, _) = open(&db).await;
    add_outcomes(&db, "quiet", 1).await;
    add_outcomes(&db, "busy", SORTED_OUTCOMES + 1).await;
    add_outcomes(&db, "few-%d", SORTED_OUTCOMES).await;
    add_outcomes(&db, "many-%d", SORTED_OUTCOMES + 1).await;
    let done = Some(OutcomeStatus::Done);
    assert_eq!(plan(&store, "x/quiet", None).await, BY_ACTOR);
    assert_eq!(plan(&store, "x/quiet", done).await, BY_ACTOR);
    assert_eq!(plan(&store, "x/busy", None).await, BY_ACTOR, "in order, so nothing is sorted");
    assert_eq!(plan(&store, "x/busy", done).await, BY_STATUS, "it may have few of the status");
    assert_eq!(plan(&store, "x/few", None).await, BY_ACTOR);
    assert_eq!(plan(&store, "x/many", None).await, BY_TIME);
    assert_eq!(plan(&store, "x/many", done).await, BY_STATUS);
    assert_eq!(plan(&store, "x/", None).await, BY_TIME);
    assert_eq!(plan(&store, "", None).await, BY_TIME);
    for prefix in ["", "x/", "x/quiet", "x/busy", "x/many"] {
        assert_eq!(plan(&store, prefix, Some(OutcomeStatus::Failed)).await, BY_STATUS, "{prefix}");
    }
    store.close().await;
}

/// The listing of one actor reads its rows in order, whatever the longer addresses hold, and sorts nothing (`plan_of`
/// checks that, in both orders). With a status it goes by status when the actor has many rows.
#[tokio::test]
async fn the_outcomes_of_one_actor_alone_are_read_in_order_without_a_sort() {
    const ONE_ACTOR: [&str; 1] = [BY_ACTOR[0]];
    let db = TempDb::new();
    let (store, _) = open(&db).await;
    add_outcomes(&db, "a", 1).await;
    add_outcomes(&db, "a%d", SORTED_OUTCOMES + 1).await;
    add_outcomes(&db, "busy", SORTED_OUTCOMES + 1).await;
    let done = Some(OutcomeStatus::Done);
    assert_eq!(plan_of(&store, true, "x/a", None).await, ONE_ACTOR);
    assert_eq!(plan_of(&store, true, "x/a", done).await, ONE_ACTOR);
    assert_eq!(plan_of(&store, true, "x/busy", None).await, ONE_ACTOR);
    assert_eq!(plan_of(&store, true, "x/busy", done).await, BY_STATUS, "it may have few of the status");
    assert_eq!(plan_of(&store, true, "x/a", Some(OutcomeStatus::Failed)).await, BY_STATUS);
    assert_eq!(plan(&store, "x/a", None).await, BY_TIME, "by prefix the longer addresses count");
    store.close().await;
}

/// A later page starts at its place in the index, in both orders, by actor, by time and by status: it does not walk the
/// rows of the pages before it. A plan does not tell which lower bound it starts at, so this counts SQLite's steps.
/// SQLite 3.54.1 starts at the cursor by itself, also without the bound that the statement names: a walk would show
/// here with a version that does not.
#[tokio::test]
async fn a_page_in_the_middle_of_the_outcomes_reads_a_page_of_the_index() {
    const ROWS: i64 = 20_000;
    let db = TempDb::new();
    let (store, _) = open(&db).await;
    add_outcomes(&db, "busy", ROWS).await;
    let middle: i64 = db
        .text(&format!("SELECT finished_at FROM outcomes WHERE message_id = 'busy-{}'", ROWS / 2))
        .await
        .unwrap()
        .parse()
        .unwrap();
    let mut tx = store.read().await.unwrap();
    for newest_first in [false, true] {
        for (by_actor, status) in [(true, false), (false, false), (false, true)] {
            let steps = Arc::new(AtomicU32::new(0));
            let counted = steps.clone();
            let mut handle = tx.conn().lock_handle().await.unwrap();
            handle.set_progress_handler(100, move || {
                counted.fetch_add(100, Ordering::SeqCst);
                true
            });
            drop(handle);
            let sql = outcome_page_sql(true, by_actor, status, false, newest_first);
            let mut page = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(0_i64)
                .bind(0_i64)
                .bind(middle + ROWS)
                .bind(middle)
                .bind(format!("busy-{}", ROWS / 2))
                .bind(6_i64)
                .bind("x/busy")
                .bind(11_i64);
            if status {
                page = page.bind("done");
            }
            let rows = page.fetch_all(tx.conn()).await.unwrap();
            tx.conn().lock_handle().await.unwrap().remove_progress_handler();
            let next = if newest_first { ROWS / 2 - 1 } else { ROWS / 2 + 1 };
            assert_eq!(rows.len(), 11);
            assert_eq!(rows[0].get::<String, _>("message_id"), format!("busy-{next}"));
            let steps = steps.load(Ordering::SeqCst);
            assert!(steps < 5_000, "{steps} steps: newest first {newest_first}, by actor {by_actor}, status {status}");
        }
    }
    tx.end(Ok(())).await.unwrap();
    store.close().await;
}

/// Whether a checkpoint found a snapshot in its way, after waiting for it at most `patience`.
async fn checkpoint_is_blocked(db: &TempDb, patience: Duration) -> bool {
    let mut c = db.raw().await;
    let wait = format!("PRAGMA busy_timeout = {}", patience.as_millis());
    sqlx::raw_sql(sqlx::AssertSqlSafe(wait)).execute(&mut c).await.unwrap();
    let row = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").fetch_one(&mut c).await.unwrap();
    c.close().await.unwrap();
    row.get::<i64, _>(0) != 0
}

/// Enough for a rollback under way to get through on a slow machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// A read whose caller goes away inside its transaction, between two statements or during one, ends that transaction
/// without another use of the store.
#[tokio::test]
async fn a_read_dropped_inside_its_transaction_leaves_no_snapshot_open() {
    let db = TempDb::new();
    let (store, actor) = open(&db).await;
    for during_a_statement in [false, true] {
        finish_one(&store, &actor, None).await; // the write-ahead log is not empty when the read begins
        let mut tx = store.read().await.unwrap();
        finish_one(&store, &actor, None).await;
        assert!(checkpoint_is_blocked(&db, Duration::ZERO).await, "the read holds its snapshot");
        if during_a_statement {
            let count = "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000000)
                SELECT count(*) FROM n";
            let mut statement = pin!(sqlx::query(count).fetch_one(tx.conn()));
            assert!(futures::poll!(statement.as_mut()).is_pending(), "the statement runs");
        }
        drop(tx);
        assert!(!checkpoint_is_blocked(&db, PATIENCE).await, "during a statement: {during_a_statement}");
    }
    store.close().await;
}

/// Polls `future` at most `polls` times and drops it then; true when it had finished.
async fn dropped_after<F: Future>(future: F, polls: usize) -> bool {
    let mut future = pin!(future);
    let mut polled = 0;
    poll_fn(|cx| {
        if polled == polls {
            return Poll::Ready(false);
        }
        polled += 1;
        future.as_mut().poll(cx).map(|_| true)
    })
    .await
}

/// The same for a listing dropped wherever it waits, its `BEGIN` included.
#[tokio::test]
async fn a_listing_dropped_at_any_poll_leaves_no_snapshot_open() {
    let db = TempDb::new();
    let (store, actor) = open(&db).await;
    for polls in 1.. {
        finish_one(&store, &actor, None).await;
        let finished = dropped_after(store.outcomes(&OutcomesQuery::new().prefix("x/a").limit(10)), polls).await;
        finish_one(&store, &actor, None).await;
        assert!(!checkpoint_is_blocked(&db, PATIENCE).await, "dropped after {polls} polls");
        if finished {
            break;
        }
    }
    store.close().await;
}
