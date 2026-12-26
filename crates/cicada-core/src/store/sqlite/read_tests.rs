//! What the reads and the trim of a SQLite store cost: rows, indexes and open snapshots.

use std::collections::BTreeMap;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::task::Poll;
use std::time::Duration;

use serde_json::json;
use sqlx::sqlite::SqliteArguments;
use sqlx::{Arguments, Connection, Execute, QueryBuilder, Row, Sqlite};

use super::{HANDLED_TYPE, NEXT_TURNS, SqliteStore, actors_page, count_rows_query, read_rows_query};
use crate::address::{ActorAddress, TypeName};
use crate::retention::{Keep, Retention};
use crate::store::projection::{CountRows, ReadRows, RowsFilter};
use crate::store::sqlite::listing::{OutcomePage, PendingPage, SORTED_OUTCOMES, lists_by_actor};
use crate::store::support::{PendingAfter, next_turns_asked};
use crate::store::{
    ActorFilter, Backend, CommitRequest, CommitResult, CreateResult, EnqueueResult, MessageFilter, NextTurnOf, NodeId,
    OutcomeStatus, OutcomesQuery, OutgoingMessage, PageCursor, SqliteOptions, TurnOutcome,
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
    let query = match one_actor {
        true => OutcomesQuery::new().address(&ActorAddress::parse(prefix).unwrap()),
        false => OutcomesQuery::new().prefix(prefix),
    };
    let query = OutcomesQuery { status, ..query };
    let (by_actor, plans) = plans_of(store, query).await;
    let sorts = usize::from(by_actor && !one_actor);
    assert!(plans.iter().all(|plan| plan.sorts == sorts), "only the longer addresses are sorted: {plans:?}");
    let [oldest, newest] = plans.map(|plan| plan.reads);
    // Newest first reads the same index, and starts a later page at its place in it.
    let bounded: Vec<String> =
        oldest.iter().map(|step| step.replace("finished_at>?", "finished_at>? AND finished_at<?")).collect();
    assert_eq!(newest, bounded);
    oldest
}

/// What the plan of a page does: the steps that read a table, and how often it sorts.
#[derive(Debug)]
struct Plan {
    reads: Vec<String>,
    sorts: usize,
}

impl Plan {
    fn of(steps: Vec<String>) -> Self {
        Self {
            sorts: steps.iter().filter(|step| step.contains("TEMP B-TREE")).count(),
            reads: steps.into_iter().filter(|s| s.starts_with("SEARCH") || s.starts_with("SCAN")).collect(),
        }
    }
}

/// Whether a page of `query` goes by actor, and its plans: from old to new, and the newest first.
async fn plans_of(store: &SqliteStore, query: OutcomesQuery) -> (bool, [Plan; 2]) {
    let mut tx = store.read().await.unwrap();
    let by_actor = lists_by_actor(tx.conn(), &query).await.unwrap();
    tx.end(Ok(())).await.unwrap();
    let mut plans = Vec::new();
    for newest_first in [false, true] {
        let query = OutcomesQuery { newest_first, ..query.clone() };
        let page = OutcomePage { query: &query, by_actor, cutoff: 0, now: 0, after: None };
        plans.push(Plan::of(plan_of_rows(store, page.page(10)).await));
    }
    (by_actor, plans.try_into().unwrap())
}

const BY_ACTOR: [&str; 2] = [
    "SEARCH outcomes USING INDEX outcomes_by_actor (actor_address=? AND finished_at>?)",
    "SEARCH outcomes USING INDEX outcomes_by_actor (actor_address>? AND actor_address<?)",
];
const BY_TIME: [&str; 1] = ["SEARCH outcomes USING INDEX outcomes_finished (finished_at>?)"];
const BY_STATUS: [&str; 1] = ["SEARCH outcomes USING INDEX outcomes_failures (status=? AND finished_at>?)"];

/// The open failures come from their own index in order, also a later page and the page of one actor; an outcome or a
/// message is found by its correlation id through the index of that; the messages under a prefix are read from the
/// mailboxes under it alone; the overdue messages come from the index of the due actors.
#[tokio::test]
async fn the_open_failures_a_correlation_id_and_the_overdue_messages_use_their_index() {
    const OPEN: &str = "SEARCH outcomes USING INDEX outcomes_open (finished_at>?)";
    const CORRELATION_ID: &str = "SEARCH outcomes USING INDEX outcomes_correlation_id (<expr>=?)";
    let db = TempDb::new();
    let (store, actor) = open(&db).await;
    let open = OutcomesQuery::new().status(OutcomeStatus::Failed).handled(false);
    let one = OutcomesQuery::new().correlation_id("c");
    let queries = [
        (open.clone(), OPEN, 0),
        (open.clone().prefix("x/a"), OPEN, 0),
        (open.clone().address(&actor), OPEN, 0),
        (open.error_contains("boom"), OPEN, 0),
        (one.clone(), CORRELATION_ID, 1),
        (one.clone().address(&actor), CORRELATION_ID, 1),
        (one.clone().status(OutcomeStatus::Failed).handled(false), CORRELATION_ID, 1),
        (one.message_type("M").prefix("x/"), CORRELATION_ID, 1),
    ];
    for (query, read, sorts) in queries {
        let (_, plans) = plans_of(&store, query.clone()).await;
        for plan in plans {
            let steps: Vec<_> = plan.reads.iter().filter(|step| step.contains(" outcomes ")).collect();
            let expected = read.replace("finished_at>?", "finished_at>? AND finished_at<?");
            assert!(steps == [read] || steps == [&expected], "{query:?}: {plan:?}");
            assert_eq!(plan.sorts, sorts, "{query:?}: {plan:?}");
        }
    }

    let pending = async |filter: &MessageFilter, after| {
        Plan::of(plan_of_rows(&store, PendingPage { filter, now: 0, after }.page(10)).await)
    };
    let plan = pending(&MessageFilter::new().correlation_id("c"), None).await;
    assert_eq!(plan.reads, ["SEARCH messages USING INDEX messages_correlation_id (correlation_id=?)"]);
    // Only the mailboxes under the prefix are read, and not those after them.
    for after in [None, Some(PendingAfter::Mailbox("x/a".into(), 5, 1))] {
        for filter in [MessageFilter::prefix("x/"), MessageFilter::prefix("x/").message_type("M")] {
            let plan = pending(&filter, after.clone()).await;
            let read = "SEARCH messages USING INDEX messages_mailbox (actor_address>? AND actor_address<?)";
            assert_eq!((plan.reads[0].as_str(), plan.sorts), (read, 0), "{filter:?}: {plan:?}");
        }
    }
    for after in [None, Some(PendingAfter::Overdue(5, "x/a".into()))] {
        let plan = pending(&MessageFilter::new().overdue(), after).await;
        // All of the partial index, which holds only the actors with a pending message.
        assert_eq!(plan.reads[0], "SCAN actors USING INDEX actors_due", "{plan:?}");
        let mailbox = plan.reads.iter().filter(|step| step.contains("messages_"));
        assert!(mailbox.clone().count() == 2 && mailbox.clone().all(|s| s.starts_with("SEARCH")), "{plan:?}");
    }
    store.close().await;
}

/// The paused actors come from their own index in the order of the listing, also a later page and one with labels, so a
/// page reads no actor that runs.
#[tokio::test]
async fn the_paused_actors_use_their_index() {
    let db = TempDb::new();
    let (store, _) = open(&db).await;
    let after = PageCursor("x/a".into());
    let paused = ActorFilter::prefix("x/").paused(true);
    for filter in [ActorFilter::new().paused(true), paused.clone(), paused.label("team", "a")] {
        for cursor in [None, Some(&after)] {
            for (columns, covering) in [("address", "COVERING "), ("address, state", "")] {
                let covering = if filter.labels.is_empty() { covering } else { "" };
                let plan = plan_of_rows(&store, actors_page(columns, &filter, cursor, 100)).await;
                let read = format!("SEARCH actors USING {covering}INDEX actors_paused (address>?)");
                assert_eq!(plan, [read], "{filter:?}");
            }
        }
    }
    store.close().await;
}

/// Whether runs have a turn before them is read by the address of each, from its mailbox and from its outcomes,
/// whatever else is stored.
#[tokio::test]
async fn the_next_turns_are_read_from_the_mailbox_and_the_outcomes_of_each_actor() {
    let db = TempDb::new();
    let (store, actor) = open(&db).await;
    let mut arguments = SqliteArguments::default();
    let asked = [NextTurnOf { actor, wakes: &["Continue"], ends: &["Continue"] }];
    arguments.add(next_turns_asked(&asked).to_string()).unwrap();
    arguments.add(0).unwrap();
    arguments.add(0).unwrap();
    let plan = Plan::of(plan_of_rows(&store, QueryBuilder::with_arguments(NEXT_TURNS, arguments)).await);
    let reads: Vec<_> = plan.reads.iter().filter(|read| !read.contains("VIRTUAL TABLE")).collect();
    let expected = [
        "SEARCH a USING INDEX sqlite_autoindex_actors_1 (address=?)",
        "SEARCH w USING INDEX sqlite_autoindex_messages_1 (id=?) LEFT-JOIN",
        "SEARCH m USING INDEX messages_mailbox (actor_address=?)",
        "SEARCH e USING INDEX sqlite_autoindex_outcomes_1 (message_id=?) LEFT-JOIN",
        "SEARCH outcomes USING INDEX outcomes_by_actor (actor_address=? AND finished_at>?)",
    ];
    assert_eq!(reads, expected, "{plan:?}");
    store.close().await;
}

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
            let query = OutcomesQuery {
                status: status.then_some(OutcomeStatus::Done),
                newest_first,
                ..OutcomesQuery::new().address(&ActorAddress::parse("x/busy").unwrap())
            };
            let after = Some((middle, format!("busy-{}", ROWS / 2)));
            let page = OutcomePage { query: &query, by_actor, cutoff: 0, now: middle + ROWS, after };
            let rows = page.page(10).build().fetch_all(tx.conn()).await.unwrap();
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

/// The steps of the plan of `query`.
async fn plan_of_rows(store: &SqliteStore, mut query: QueryBuilder<Sqlite>) -> Vec<String> {
    let mut built = query.build();
    let arguments = built.take_arguments().unwrap().unwrap();
    let explain = sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {}", built.sql().as_str()));
    let mut tx = store.read().await.unwrap();
    let rows = sqlx::query_with(explain, arguments).fetch_all(tx.conn()).await.unwrap();
    tx.end(Ok(())).await.unwrap();
    rows.iter().map(|row| row.get("detail")).collect()
}

/// A page of a projection's rows walks the index in order whatever the conditions, and a later page starts at its
/// place; a count reads the rows once, only those of the range or under the prefix. With `--nocapture` it prints the
/// times.
#[tokio::test]
async fn a_page_of_rows_is_read_in_order_and_a_count_reads_its_range() {
    const ROWS: usize = 10_000;
    let db = TempDb::new();
    let (store, _) = open(&db).await;
    db.exec(&format!(
        "WITH RECURSIVE s (n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM s WHERE n < {ROWS} - 1)
         INSERT INTO actors (address, type, state, version, created_at, labels, parent)
             SELECT printf('%s/%05d', CASE WHEN n % 100 = 7 THEN 'ci.scan' ELSE 'ci.build' END, n),
                 CASE WHEN n % 100 = 7 THEN 'ci.scan' ELSE 'ci.build' END, '{{}}', 0, 1,
                 json_object('team', 't' || (n % 10)), CASE WHEN n % 20 = 1 THEN 'ci.build/00000' END
             FROM s"
    ))
    .await;
    db.exec("INSERT INTO projections VALUES ('runs', 1, 1, 1)").await;
    db.exec(
        "INSERT INTO projection_rows (name, version, source, key, ord, filters, row)
             SELECT 'runs', 1, address, 'run', (n * 7919) % 100003, json_object('type', type, 'status', status),
                 json_object('type', type, 'status', status, 'text', hex(zeroblob(150)))
             FROM (SELECT address, type, n,
                     CASE WHEN n % 100 = 1 THEN 'failed' WHEN n % 25 = 2 THEN 'running' ELSE 'done' END AS status
                 FROM (SELECT address, type, CAST(substr(address, -5) AS INTEGER) AS n FROM actors WHERE type <> 'x'))",
    )
    .await;
    let all = RowsFilter::default;
    let status = |values: &[&str]| RowsFilter {
        fields: BTreeMap::from([("status".to_owned(), values.iter().map(|v| (*v).to_owned()).collect())]),
        ..all()
    };
    let parent = ActorAddress::parse("ci.build/00000").unwrap();
    let labels = BTreeMap::from([("team".to_owned(), "t3".to_owned())]);
    let filters = [
        ("no condition", all(), 10_000),
        ("status=failed", status(&["failed"]), 100),
        ("status=failed|running", status(&["failed", "running"]), 500),
        ("status=done", status(&["done"]), 9_500),
        ("prefix ci.scan/", RowsFilter { prefix: "ci.scan/".into(), ..all() }, 100),
        ("prefix ci.build/", RowsFilter { prefix: "ci.build/".into(), ..all() }, 9_900),
        ("a label", RowsFilter { labels, ..all() }, 1_000),
        ("the parent", RowsFilter { parent: Some(parent), ..all() }, 500),
        ("a range", RowsFilter { min_ord: Some(50_000), max_ord: Some(60_000), ..all() }, 1_001),
    ];
    // The actor of one row, by its address.
    let actor = |step: &String| step.starts_with("SEARCH a ") && step.contains("address=?");
    for (what, filter, count) in &filters {
        let began = std::time::Instant::now();
        let ReadRows::Rows(page) = store.read_rows("runs", 1, filter, true, None, 100).await.unwrap() else {
            panic!("version 1 is recorded");
        };
        let paged = began.elapsed();
        assert_eq!(page.items.len(), 100, "{what}");
        let began = std::time::Instant::now();
        let counted = store.count_rows("runs", 1, filter, &["type", "status"]).await.unwrap();
        let counted_in = began.elapsed();
        let CountRows::Groups(groups) = counted else { panic!("version 1 is recorded") };
        assert_eq!(groups.iter().map(|group| group.count).sum::<u64>(), *count, "{what}");
        println!("{what}: a page {paged:?}, a count {counted_in:?}");

        let last = page.items.last().unwrap();
        let after = Some((last.ord, last.source.to_string(), last.key.clone()));
        for after in [None, after] {
            // Of the two upper bounds of the order, the range's and the cursor's, the search has the cursor's.
            let bounds = match (after.is_some(), *what) {
                (false, "a range") => " AND ord>? AND ord<?",
                (true, "a range") => " AND ord>? AND (ord,source,key)<(?,?,?)",
                (true, _) => " AND (ord,source,key)<(?,?,?)",
                (false, _) => "",
            };
            let order =
                format!("SEARCH projection_rows USING INDEX projection_rows_order (name=? AND version=?{bounds})");
            let plan = plan_of_rows(&store, read_rows_query("runs", 1, filter, true, after, 100)).await;
            println!("  {plan:?}");
            assert_eq!(plan[0], order, "{what}: {plan:?}");
            assert!(!plan.iter().any(|step| step.contains("TEMP B-TREE")), "{what}: {plan:?}");
            assert_eq!(plan[1..].iter().any(actor), filter.reads_actors(), "{what}: {plan:?}");
        }
        let plan = plan_of_rows(&store, count_rows_query("runs", 1, filter, &["type", "status"])).await;
        println!("  {plan:?}");
        let range = match *what {
            "a range" => "projection_rows_order (name=? AND version=? AND ord>? AND ord<?)",
            _ if filter.prefix.is_empty() => "projection_rows_order (name=? AND version=?)",
            _ => "sqlite_autoindex_projection_rows_1 (name=? AND version=? AND source>? AND source<?)",
        };
        assert_eq!(plan[0], format!("SEARCH projection_rows USING INDEX {range}"), "{what}: {plan:?}");
    }
    // Ascending, the lower bound of a range gives way to the cursor.
    let (_, range, _) = filters.last().unwrap();
    let after = Some((55_000, "ci.build/00000".to_owned(), "run".to_owned()));
    let plan = plan_of_rows(&store, read_rows_query("runs", 1, range, false, after, 100)).await;
    assert!(plan[0].ends_with("(name=? AND version=? AND (ord,source,key)>(?,?,?) AND ord<?)"), "{plan:?}");
    store.close().await;
}

/// Every scan of a projection asks this for each type that is no source of it: it reads no more than the type's own
/// handled actors, however many the projection has.
#[tokio::test]
async fn a_type_with_a_handled_actor_is_found_through_the_primary_key() {
    let db = TempDb::new();
    let (store, _) = open(&db).await;
    let mut tx = store.read().await.unwrap();
    let explain = sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {HANDLED_TYPE}"));
    let rows = sqlx::query(explain).fetch_all(tx.conn()).await.unwrap();
    tx.end(Ok(())).await.unwrap();
    let plan: Vec<String> = rows.iter().map(|row| row.get("detail")).collect();
    let step = "SEARCH projection_sources USING COVERING INDEX sqlite_autoindex_projection_sources_1 \
                (name=? AND version=? AND source>? AND source<?)";
    assert_eq!(plan[0], step, "{plan:?}");
    store.close().await;
}
