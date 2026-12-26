//! What the reads of a projection's rows cost on PostgreSQL: the plans, over some thousand rows.

use std::collections::BTreeMap;

use serde_json::{Map, json};
use sqlx::{AssertSqlSafe, Execute, PgConnection, Postgres, QueryBuilder};

use super::{count_rows_query, read_rows_query};
use crate::address::ActorAddress;
use crate::store::Backend;
use crate::store::projection::{ProjectionRow, ReadRows, RowsFilter};
use crate::tests::postgres::common::test_db;

/// The rows of the projection `runs`, one of each actor.
const ROWS: usize = 10_000;

/// The steps of the plan of `query`, which ran.
async fn explain(c: &mut PgConnection, mut query: QueryBuilder<Postgres>) -> Vec<String> {
    let mut built = query.build();
    let arguments = built.take_arguments().unwrap().unwrap();
    let sql = format!("EXPLAIN (ANALYZE, BUFFERS OFF) {}", built.sql().as_str());
    sqlx::query_scalar_with(AssertSqlSafe(sql), arguments).fetch_all(c).await.unwrap()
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
    let mut plans = BTreeMap::new();
    for (what, filter) in &filters {
        let ReadRows::Rows(page) = store.read_rows("runs", 1, filter, true, None, 100).await.unwrap() else {
            panic!("version 1 is recorded");
        };
        assert_eq!(page.items.len(), if *what == "a parent of three" { 3 } else { 100 }, "{what}");
        let last = page.items.last().unwrap();
        let after = Some((last.ord, last.source.to_string(), last.key.clone()));
        plans.insert(format!("{what}, a page"), read_rows_query("runs", 1, filter, true, None, 100));
        plans.insert(format!("{what}, a later page"), read_rows_query("runs", 1, filter, true, after, 100));
        plans.insert(format!("{what}, a count"), count_rows_query("runs", 1, filter, &["type", "status"]));
    }
    let mut steps = BTreeMap::new();
    for (what, query) in plans {
        let plan = explain(&mut c, query).await.join("\n");
        println!("{what}\n{plan}");
        steps.insert(what, plan);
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
