//! What the reads of a projection's rows, of the outcomes and of the pending messages cost on PostgreSQL: the plans, over
//! some thousand rows.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, json};
use sqlx::postgres::PgArguments;
use sqlx::{Arguments, AssertSqlSafe, Execute, Postgres, QueryBuilder};

use super::{Access, NEXT_TURNS, Tx, TxError, TxResult, actors_page, commit, count_rows_query, read_rows_query};
use crate::address::{ActorAddress, TypeName};
use crate::store::postgres::listing::{OutcomePage, PendingPage};
use crate::store::postgres::{PostgresOptions, PostgresStore};
use crate::store::projection::{ProjectionRow, ReadRows, RowsFilter};
use crate::store::support::{PendingAfter, next_turns_asked};
use crate::store::{
    ActorFilter, ActorSelection, Backend, MessageFilter, MessageId, NextTurnOf, NodeId, OutcomeStatus, OutcomesQuery,
    PageCursor, StoreResult,
};
use crate::tests::postgres::common::test_db;

/// The rows of the projection `runs`, one of each actor.
const ROWS: usize = 10_000;

/// The steps of the plan that the statement of `query` has after many executions on one connection, run as `store` runs
/// a listing. `EXPLAIN` plans with the values, so this first checks that the statement never got one plan for all of
/// them.
async fn explain(store: &PostgresStore, query: impl Fn() -> QueryBuilder<Postgres>) -> StoreResult<String> {
    explain_in(store, Access::Listing, query).await
}

/// [`explain`] in a transaction of `access`.
async fn explain_in(
    store: &PostgresStore,
    access: Access,
    query: impl Fn() -> QueryBuilder<Postgres>,
) -> StoreResult<String> {
    let steps = transaction!(store, access, |tx| -> Vec<String> {
        for _ in 0..8 {
            query().build().fetch_all(&mut *tx.c).await?;
        }
        let mut query = query();
        let mut built = query.build();
        let arguments = built.take_arguments().unwrap().unwrap();
        let sql = built.sql().as_str().to_owned();
        let generic: i64 = sqlx::query_scalar("SELECT generic_plans FROM pg_prepared_statements WHERE statement = $1")
            .bind(&sql)
            .fetch_one(&mut *tx.c)
            .await?;
        assert_eq!(generic, 0, "planned without its values: {sql}");
        let sql = AssertSqlSafe(format!("EXPLAIN (ANALYZE, BUFFERS OFF) {sql}"));
        commit(sqlx::query_scalar_with(sql, arguments).fetch_all(&mut *tx.c).await?)
    })?;
    Ok(steps.join("\n"))
}

/// A page without a condition, or with one that many rows pass, comes from the index in order, also a later page, which
/// starts at its place; a rare value, or a few, comes from the index of the filter fields, and the few children of a
/// parent from the index of the sources. With `--nocapture` it prints each plan with its times.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_reads_its_rows_in_order_and_a_rare_value_through_its_index() {
    let db = test_db!("row_plans");
    let store = db.open().await;
    let mut c = db.connect().await;
    sqlx::raw_sql(AssertSqlSafe(format!(
        "SET search_path TO \"{}\";
         INSERT INTO actors (address, type, state, version, created_at, labels, parent)
             SELECT a, split_part(a, '/', 1), '{{}}', 0, now(), jsonb_build_object('team', 't' || n % 10),
                 CASE WHEN n % 20 = 1 THEN 'ci.build/00000' WHEN n % 3 = 0 THEN 'ci.build/' || lpad((n / 9)::text, 5, '0') END
             FROM (SELECT n, (CASE WHEN n % 100 = 7 THEN 'ci.scan' ELSE 'ci.build' END) || '/' || lpad(n::text, 5, '0') AS a
                 FROM generate_series(0, {ROWS} - 1) AS n) AS s;
         INSERT INTO projections VALUES ('runs', 1, true, now());
         INSERT INTO projection_rows (name, version, source, key, ord, filters, row)
             SELECT 'runs', 1, address, 'run', (n::bigint * 7919) % 100003, f, f || jsonb_build_object('text', repeat('x', 300))
             FROM (SELECT address, n, jsonb_build_object('type', type, 'status',
                     CASE WHEN n % 100 = 1 THEN 'failed' WHEN n % 25 = 2 THEN 'running' ELSE 'done' END) AS f
                 FROM (SELECT address, type, split_part(address, '/', 2)::int AS n FROM actors) AS s) AS s;
         ANALYZE actors, projection_rows, projections;",
        db.schema
    )))
    .execute(&mut c)
    .await
    .unwrap();

    let all = RowsFilter::default;
    let of = |field: &str, values: &[&str]| RowsFilter {
        fields: BTreeMap::from([(field.to_owned(), values.iter().map(|v| (*v).to_owned()).collect())]),
        ..all()
    };
    let parent = ActorAddress::parse("ci.build/00000").unwrap();
    let few = ActorAddress::parse("ci.build/00050").unwrap();
    let filters = [
        ("no condition", all()),
        ("status=failed", of("status", &["failed"])),
        ("status=failed|running", of("status", &["failed", "running"])),
        ("status=done", of("status", &["done"])),
        ("prefix ci.scan/", RowsFilter { prefix: "ci.scan/".into(), ..all() }),
        ("prefix ci.build/", RowsFilter { prefix: "ci.build/".into(), ..all() }),
        ("a label", RowsFilter { labels: BTreeMap::from([("team".to_owned(), "t3".to_owned())]), ..all() }),
        ("the parent", RowsFilter { parent: Some(parent), ..all() }),
        ("a parent of three", RowsFilter { parent: Some(few), ..all() }),
        ("a range", RowsFilter { min_ord: Some(50_000), max_ord: Some(60_000), ..all() }),
    ];
    let mut steps = BTreeMap::new();
    for (what, filter) in &filters {
        let ReadRows::Rows(page) = store.read_rows("runs", 1, filter, true, None, 100).await.unwrap() else {
            panic!("version 1 is recorded");
        };
        assert_eq!(page.items.len(), if *what == "a parent of three" { 3 } else { 100 }, "{what}");
        let last = page.items.last().unwrap();
        let after = Some((last.ord, last.source.to_string(), last.key.clone()));
        let page = |after: Option<_>| read_rows_query("runs", 1, filter, true, after, 100);
        steps.insert(format!("{what}, a page"), explain(&store, || page(None)).await.unwrap());
        steps.insert(format!("{what}, a later page"), explain(&store, || page(after.clone())).await.unwrap());
        let count = || count_rows_query("runs", 1, filter, &["type", "status"]);
        steps.insert(format!("{what}, a count"), explain(&store, count).await.unwrap());
    }
    for (what, plan) in &steps {
        println!("{what}\n{plan}");
    }
    drop(c);
    for what in ["no condition", "status=done", "prefix ci.build/", "a label", "a range"] {
        for page in ["a page", "a later page"] {
            let plan = &steps[&format!("{what}, {page}")];
            assert!(plan.contains("using projection_rows_order") && !plan.contains("Sort"), "{what}, {page}: {plan}");
        }
    }
    for what in ["no condition", "a range"] {
        let plan = &steps[&format!("{what}, a later page")];
        assert!(!plan.contains("Rows Removed"), "a later page starts at its place: {plan}");
    }
    for what in ["status=failed, a page", "status=failed, a count", "status=failed|running, a count"] {
        assert!(steps[what].contains("on projection_rows_filters"), "{what}: {}", steps[what]);
    }
    // The runs that one run started: only its children are read, however many rows there are.
    for page in ["a page", "a later page", "a count"] {
        let plan = &steps[&format!("a parent of three, {page}")];
        let by_children = plan.contains("using actors_parent") && plan.contains("using projection_rows_source");
        assert!(by_children && !plan.contains("Seq Scan on projection_rows"), "{page}: {plan}");
    }
    db.cleanup().await;
}

/// The paused actors come from their own index in the order of the listing, also a later page and one with labels, so a
/// page reads no actor that runs.
#[tokio::test(flavor = "multi_thread")]
async fn the_paused_actors_use_their_index() {
    let db = test_db!("paused_plans");
    let store = db.open().await;
    // One actor in 200 is paused, and every tenth has the label.
    db.sql(&format!(
        "SET search_path TO \"{}\";
         INSERT INTO actors (address, type, state, version, created_at, paused, labels)
             SELECT 'x/' || lpad(n::text, 5, '0'), 'x', '{{}}', 0, now(), n % 200 = 0, jsonb_build_object('team', 't' || n % 10)
             FROM generate_series(0, {ROWS} - 1) AS n;
         ANALYZE actors;",
        db.schema
    ))
    .await;
    let after = PageCursor("x/05000".into());
    let paused = ActorFilter::prefix("x/").paused(true);
    for filter in [ActorFilter::new().paused(true), paused.clone(), paused.label("team", "t0")] {
        for cursor in [None, Some(&after)] {
            for columns in ["address", "address, state"] {
                let plan = explain(&store, || actors_page(columns, &filter, cursor, 100)).await.unwrap();
                assert!(plan.contains("actors_paused") && !plan.contains("Seq Scan"), "{filter:?}: {plan}");
            }
        }
    }
    db.cleanup().await;
}

/// The open failures come from their own index in order, also a later page and a page with a filter that no index has; an
/// outcome or a message is found by its correlation id through the index of that, however many others there are; the
/// overdue messages come from the due actors and their mailboxes, and the next turns from the actors asked for.
#[tokio::test(flavor = "multi_thread")]
async fn the_open_failures_a_correlation_id_and_the_overdue_messages_use_their_index() {
    let db = test_db!("open_plans");
    let store = db.open().await;
    let mut c = db.connect().await;
    // One failure in ten is open, and one row in a hundred has the correlation id of a request.
    sqlx::raw_sql(AssertSqlSafe(format!(
        "SET search_path TO \"{}\";
         INSERT INTO actors (address, type, state, version, created_at, next_due_at)
             SELECT 'x/' || lpad(n::text, 5, '0'), 'x', '{{}}', 0, now(), now() - n * interval '1 second'
             FROM generate_series(0, {ROWS} - 1) AS n;
         INSERT INTO messages (id, actor_address, seq, type, payload, headers, correlation_id, deliver_at)
             SELECT 'p' || n, 'x/' || lpad(n::text, 5, '0'), n, 'M', '{{}}', '{{}}', 'c' || n / 100, now() - n * interval '1 second'
             FROM generate_series(0, {ROWS} - 1) AS n;
         INSERT INTO outcomes (message_id, actor_address, status, error, finished_at, envelope, retried_by)
             SELECT 'm' || n, 'x/' || lpad((n % 50)::text, 5, '0'), CASE WHEN n % 3 = 0 THEN 'failed' ELSE 'done' END, 'boom',
                 now() - n * interval '1 second', jsonb_build_object('type', 'M', 'correlationId', 'c' || n / 100),
                 CASE WHEN n % 30 = 0 THEN NULL ELSE 'copy' END
             FROM generate_series(0, {ROWS} - 1) AS n;
         ANALYZE actors, messages, outcomes;",
        db.schema
    )))
    .execute(&mut c)
    .await
    .unwrap();
    let now = store.now().await.unwrap();
    let cutoff = now - chrono::TimeDelta::days(7);
    let middle = Some((crate::time::to_micros(now) - 5_000_000_000, String::new()));

    let open = OutcomesQuery::new().status(OutcomeStatus::Failed).handled(false);
    let one = OutcomesQuery::new().correlation_id("c7");
    for (query, index) in [
        (open.clone(), "Index Scan using outcomes_open"),
        (open.clone().newest_first(), "Index Scan Backward using outcomes_open"),
        (open.clone().error_contains("boom"), "Index Scan using outcomes_open"),
        (one.clone(), "outcomes_correlation_id"),
        (one.clone().newest_first(), "outcomes_correlation_id"),
        (one.clone().status(OutcomeStatus::Failed).handled(false), "outcomes_correlation_id"),
        (one.message_type("M").prefix("x/"), "outcomes_correlation_id"),
    ] {
        for after in [None, middle.clone()] {
            let page = OutcomePage { query: &query, cutoff, now, after };
            for plan in
                [explain(&store, || page.page(100)).await.unwrap(), explain(&store, || page.edge(10)).await.unwrap()]
            {
                assert!(plan.contains(index) && !plan.contains("Seq Scan"), "{query:?}: {plan}");
                let sorted = plan.contains("Sort");
                assert_eq!(sorted, query.correlation_id.is_some(), "only one id's rows are sorted, {query:?}: {plan}");
                assert!(!plan.contains("Rows Removed") || sorted, "{query:?}: {plan}");
            }
        }
    }

    let by_id = MessageFilter::new().correlation_id("c7");
    let overdue = MessageFilter::new().overdue();
    let later = Some(PendingAfter::Overdue(crate::time::to_micros(now) - 5_000_000_000, "x/05000".into()));
    for (filter, after, index) in [
        (&by_id, None, "messages_correlation_id"),
        (&overdue, None, "using actors_due"),
        (&overdue, later, "using actors_due"),
    ] {
        let page = PendingPage { filter, now, after };
        let plan = explain(&store, || page.page(100)).await.unwrap();
        assert!(plan.contains(index) && !plan.contains("Seq Scan"), "{filter:?}: {plan}");
        assert!(!filter.overdue || plan.contains("using messages_mailbox"), "{plan}");
    }

    // Whether 100 actors have a turn before them is read by the address of each, from its mailbox and its outcomes.
    let at = |n: usize| ActorAddress::parse(&format!("x/{n:05}")).unwrap();
    let next_turns = || {
        let mut arguments = PgArguments::default();
        let of = |n| NextTurnOf { actor: at(n), wakes: &["Stop"], ends: &["M"] };
        arguments.add(next_turns_asked(&(0..100).map(of).collect::<Vec<_>>())).unwrap();
        arguments.add(now).unwrap();
        arguments.add(cutoff).unwrap();
        arguments.add((0..100).map(|n| at(n).to_string()).collect::<Vec<_>>()).unwrap();
        QueryBuilder::with_arguments(NEXT_TURNS, arguments)
    };
    let plan = explain_in(&store, Access::Indexed, next_turns).await.unwrap();
    assert!(plan.contains("actors_pkey") && plan.contains("using messages_mailbox"), "{plan}");
    assert!(!plan.contains("Seq Scan") && !plan.contains("Bitmap"), "{plan}");
    // The newest outcome comes from the end of the index, and only those of its moment are read again and sorted.
    let outcomes: Vec<_> = plan.lines().filter(|step| step.contains(" on outcomes")).collect();
    let walks = outcomes.iter().filter(|step| step.contains("Index Scan Backward using outcomes_by_actor")).count();
    assert_eq!((outcomes.len(), walks), (2, 1), "{plan}");
    for step in outcomes {
        let rows = step.split("actual").nth(1).and_then(|actual| actual.split("rows=").nth(1)).unwrap();
        let rows: f64 = rows.split(' ').next().unwrap().parse().unwrap();
        assert!(step.contains("using outcomes_by_actor") && rows <= 1.0, "{plan}");
    }
    drop(c);
    db.cleanup().await;
}

/// A listing is planned with its values also after many executions on one connection. A statement that stays prepared
/// gets one plan for all values then, which reads and sorts the whole table for a page (ADR 0130). The plans above are
/// those of one execution, so they do not show it.
#[tokio::test(flavor = "multi_thread")]
async fn a_listing_keeps_its_plan_after_many_executions_on_one_connection() {
    let db = test_db!("kept_plans");
    let store = db.open_with(PostgresOptions { max_pool_size: 1, ..db.config() }).await;
    db.sql(&format!(
        "SET search_path TO \"{}\";
         INSERT INTO messages (id, actor_address, seq, type, payload, headers, correlation_id, deliver_at)
             SELECT 'p' || n, 'x/' || n % 1000, n, 'M', '{{}}', '{{}}', 'c' || n / 100, now() - n * interval '1 second'
             FROM generate_series(1, {ROWS}) AS n;
         INSERT INTO outcomes (message_id, actor_address, status, error, finished_at, envelope, node)
             SELECT 'm' || n, 'x/' || n % 1000, 'failed', 'boom', now() - n * interval '1 second',
                 message || jsonb_build_object('type', 'M', 'correlationId', 'c' || n / 100), 'here'
             FROM generate_series(1, {ROWS}) AS n, (SELECT '{{\"id\": \"m\", \"to\": \"x/a\", \"payload\": {{}},
                 \"deliverAt\": \"2026-01-01T00:00:00Z\", \"seq\": 1}}'::jsonb AS message) AS m;
         ANALYZE messages, outcomes;",
        db.schema
    ))
    .await;
    let all = OutcomesQuery::new().limit(100);
    let outcomes = [
        all.clone(),
        all.clone().node(&NodeId::new("gone").unwrap()),
        all.clone().message_type("M"),
        all.clone().status(OutcomeStatus::Failed).handled(false),
        all.clone().prefix("x/7"),
        all.correlation_id("c7"),
    ];
    let of = MessageFilter::new;
    let pending = [of(), of().message_type("gone"), of().correlation_id("c7"), of().overdue()];
    for _ in 0..12 {
        for query in &outcomes {
            store.outcome_page(query).await.unwrap();
        }
        for filter in &pending {
            store.list_pending(filter, None, 100).await.unwrap();
        }
    }
    let generic: Vec<String> =
        sqlx::query_scalar("SELECT statement FROM pg_prepared_statements WHERE generic_plans > 0")
            .fetch_all(&store.pool)
            .await
            .unwrap();
    let listings: Vec<_> = generic.iter().filter(|sql| sql.contains("LIMIT") || sql.contains("OFFSET")).collect();
    assert!(listings.is_empty(), "planned without their values: {listings:#?}");
    db.cleanup().await;
}

/// Every listing and every count is planned with its values, whatever PostgreSQL would choose: on connections that ask for
/// one plan for all values, none of their statements gets it. A new listing gets its line here.
#[tokio::test(flavor = "multi_thread")]
async fn every_listing_and_count_is_planned_with_its_values() {
    let mut db = test_db!("planned");
    let sign = if db.url.contains('?') { '&' } else { '?' };
    db.url = format!("{}{sign}options[plan_cache_mode]=force_generic_plan", db.url);
    let store = db.open_with(PostgresOptions { max_pool_size: 1, ..db.config() }).await;
    let generic = async || -> Vec<String> {
        sqlx::query_scalar(
            "SELECT statement FROM pg_prepared_statements WHERE generic_plans > 0 AND parameter_types <> '{}'",
        )
        .fetch_all(store.pool())
        .await
        .unwrap()
    };
    let actor = ActorAddress::parse("x/a").unwrap();
    let cause = MessageId::random();
    let types = BTreeSet::from([TypeName::parse("x").unwrap()]);
    let labels = ActorFilter::new().label("team", "a");
    let of_parent = RowsFilter { parent: Some(actor.clone()), ..RowsFilter::default() };
    let next_turn = NextTurnOf { actor: actor.clone(), wakes: &["Continue"], ends: &["Continue"] };
    let after = PageCursor("x/a".into());
    // Without the statements of the migration, or of a listing that failed.
    let new_connection = async || store.pool().acquire().await.unwrap().close().await.unwrap();
    new_connection().await;
    let mut wrong = Vec::new();
    macro_rules! planned {
        ($($what:literal: $call:expr;)*) => {$(
            $call.await.unwrap();
            if !generic().await.is_empty() {
                wrong.push($what);
                new_connection().await;
            }
        )*};
    }
    planned! {
        "the actors": store.list(&ActorFilter::new(), Some(&after), 100);
        "the records of the actors": store.list_records(&ActorFilter::new(), None, 100);
        "the actors with a label": store.list_records(&labels, None, 100);
        "the paused actors": store.list(&ActorFilter::prefix("x/").paused(true), None, 100);
        "the actors that are paused": store.set_paused_many(&ActorSelection::Matching(labels.clone()), true, 100);
        "the actors that are resumed": store.set_paused_many(&ActorSelection::Matching("x/".into()), false, 100);
        "the actors paused by address": store.set_paused_many(&ActorSelection::Addresses(vec![actor.clone()]), true, 100);
        "the children": store.children(&actor, None, 100);
        "the watches": store.watches(Some(&actor), None, None, 100);
        "a mailbox": store.pending(&actor, None, 100);
        "the pending messages": store.list_pending(&MessageFilter::new(), None, 100);
        "the overdue messages": store.list_pending(&MessageFilter::new().overdue(), None, 100);
        "the outcomes": store.outcomes(&OutcomesQuery::new());
        "the open failures": store.outcomes(&OutcomesQuery::new().prefix("x/").status(OutcomeStatus::Failed).handled(false));
        "the messages of a cause": store.caused_by(&cause, None, 100);
        "the running turns": store.running_turns(None, "x/", None, 100);
        "the stats": store.stats("x/");
        "the rows of a projection": store.read_rows("runs", 1, &of_parent, true, None, 100);
        "a count of rows": store.count_rows("runs", 1, &of_parent, &["status"]);
        "the actors a projection has to read": store.projection_lag("runs", 1, &types, None, 100);
        "the next turns": store.next_turns(std::slice::from_ref(&next_turn));
        "the types of a projection": store.projection_types("runs", &types);
    }
    assert!(wrong.is_empty(), "planned without their values: {wrong:?}");
    // The connection did ask for it: a read by key gets one plan for all values.
    store.get(&actor).await.unwrap();
    assert_eq!(generic().await.len(), 1);
    db.cleanup().await;
}

/// Rows equal to those an actor has are not written: the stored ones keep the transaction that wrote them.
#[tokio::test(flavor = "multi_thread")]
async fn rows_that_stay_the_same_are_not_written_again() {
    let db = test_db!("row_writes");
    let store = db.open().await;
    let actor = ActorAddress::parse("x/a").unwrap();
    store.register(crate::tests::conformance::type_def(actor.type_name(), "h")).await.unwrap();
    store.create(&actor, json!({}), None).await.unwrap();
    let (_, life) = store.projection_source(&actor).await.unwrap().unwrap();
    let mut c = db.connect().await;
    let written = format!("SELECT string_agg(xmin::text, ' ') FROM \"{}\".projection_rows", db.schema);
    let mut before = None;
    for (n, same) in [(1, false), (1, true), (2, false)] {
        let row = |key: &str| ProjectionRow { key: key.into(), ord: n, filters: Map::new(), row: json!({"n": 1e2}) };
        store.replace_rows("runs", 1, &actor, life, 0, vec![row("a"), row("b")]).await.unwrap();
        let now: String = sqlx::query_scalar(AssertSqlSafe(written.clone())).fetch_one(&mut c).await.unwrap();
        assert_eq!(before.as_ref() == Some(&now), same, "{n}: {before:?}, then {now}");
        before = Some(now);
    }
    drop(c);
    db.cleanup().await;
}
