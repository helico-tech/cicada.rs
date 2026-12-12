//! The routes of `/projections` (`projection-api`, ADR 0102): the rows of a declared projection, filtered and paged,
//! the row's schema, the list with its status, and their refusals.

mod common;

use axum::Router;
use cicada::api::problem_types as pt;
use cicada::prelude::*;
use cicada::projection::{Projection, ProjectionState, Rows, SourceActor};
use cicada_axum::{actor_api, actor_api_read};
use cicada_test::TestActors;
use common::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Serialize, Deserialize, JsonSchema)]
struct FindingRow {
    repo: String,
    state: String,
    #[serde(default)]
    owner: Option<String>,
    total: i32,
}

/// One row per counter, at its total: repo `monorepo` for a key that starts with `m`, else `other`.
fn finding(actor: &SourceActor) -> Result<Rows<FindingRow>, HandlerError> {
    let state: CounterState = serde_json::from_value(actor.state.clone())?;
    let repo = if actor.address.key().starts_with('m') { "monorepo" } else { "other" };
    let row = FindingRow { repo: repo.into(), state: "proposed".into(), owner: None, total: state.total };
    Ok(Rows::new().row("finding", i64::from(state.total), row))
}

struct Findings;

impl Projection for Findings {
    const NAME: &'static str = "code-findings";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &["repo", "state"];
    type Row = FindingRow;

    fn sources(&self) -> &[&str] {
        &["counter"]
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<FindingRow>, HandlerError> {
        finding(actor)
    }
}

/// Version 2 adds the filter `owner`.
struct FindingsV2;

impl Projection for FindingsV2 {
    const NAME: &'static str = "code-findings";
    const VERSION: u32 = 2;
    const FILTERS: &'static [&'static str] = &["repo", "state", "owner"];
    type Row = FindingRow;

    fn sources(&self) -> &[&str] {
        &["counter"]
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<FindingRow>, HandlerError> {
        finding(actor)
    }
}

/// A test node that declares version 1 of `code-findings`, with the counters `m1` to `m5` (totals 1 to 5) and `o1`
/// (total 6), its rows complete.
async fn v1() -> TestActors {
    let test = TestActors::builder().with(|node| node.host(CounterActor).project(Findings)).build().await.unwrap();
    for (id, total) in [("m1", 1), ("m2", 2), ("m3", 3), ("m4", 4), ("m5", 5), ("o1", 6)] {
        test.create(&Counter { id: id.into() }, &CounterState { total }).await;
    }
    test.run_until_idle().await;
    test
}

/// A node on the store of `test` that declares version 2, not started.
fn v2(test: &TestActors) -> ActorSystem {
    ActorSystem::builder(test.store().clone()).project(FindingsV2).build()
}

fn totals(page: &Value) -> Vec<i64> {
    items(page).iter().map(|item| item["row"]["total"].as_i64().unwrap()).collect()
}

async fn rows(app: &Router, query: &str) -> Reply {
    get(app, &format!("/projections/code-findings{query}")).await
}

/// Scenario: Filtered rows.
#[tokio::test(start_paused = true)]
async fn filtered_rows_come_in_pages_in_their_order() {
    let test = v1().await;
    let app = actor_api(test.system().clone());
    let page = get_json(&app, "/projections/code-findings?filter=repo=monorepo&limit=2").await;
    assert_eq!((page["version"].as_u64(), page["complete"].as_bool()), (Some(1), Some(true)), "{page}");
    let row = json!({"repo": "monorepo", "state": "proposed", "owner": null, "total": 1});
    assert_eq!(items(&page)[0], json!({"source": "counter/m1", "key": "finding", "ord": 1, "row": row}));
    assert_eq!(totals(&page), [1, 2]);

    let mut all = totals(&page);
    let mut next = page["next"].as_str().expect("a next cursor").to_owned();
    loop {
        let query = format!("?filter=repo=monorepo&limit=2&cursor={}", enc(&next));
        let page = rows(&app, &query).await.json();
        all.extend(totals(&page));
        match page["next"].as_str() {
            Some(cursor) => next = cursor.to_owned(),
            None => break,
        }
    }
    assert_eq!(all, [1, 2, 3, 4, 5], "o1 is filtered out");

    let both = rows(&app, "?filter=repo=monorepo&filter=state=proposed&order=desc&limit=3").await.json();
    assert_eq!(totals(&both), [5, 4, 3]);
    assert_eq!(totals(&rows(&app, "?filter=state=proposed&order=asc").await.json()), [1, 2, 3, 4, 5, 6]);
    assert!(items(&rows(&app, "?filter=repo=a%3Db").await.json()).is_empty(), "a value may hold =");
}

/// Scenario: A field that is no filter.
#[tokio::test(start_paused = true)]
async fn a_field_that_is_no_filter_is_400_naming_the_declared_ones() {
    let test = v1().await;
    let app = actor_api(test.system().clone());
    let reply = rows(&app, "?filter=colour=red").await;
    assert_problem(&reply, 400, pt::BAD_REQUEST);
    let detail = reply.json()["detail"].as_str().unwrap().to_owned();
    assert!(detail.contains("'colour'") && detail.contains("repo, state"), "{detail}");
    assert_problem(&rows(&app, "?filter=repo=a&filter=repo=b").await, 400, pt::BAD_REQUEST);
}

/// Scenarios: A bad order or cursor; A filter without a value.
#[tokio::test(start_paused = true)]
async fn a_bad_order_cursor_limit_or_filter_is_400() {
    let test = v1().await;
    let app = actor_api(test.system().clone());
    for query in ["?order=sideways", "?cursor=nonsense", "?limit=0", "?limit=1001", "?filter=repo"] {
        assert_problem(&rows(&app, query).await, 400, pt::BAD_REQUEST);
    }
}

/// Scenario: A cursor of a replaced version.
#[tokio::test(start_paused = true)]
async fn a_cursor_of_a_replaced_version_is_409() {
    let test = v1().await;
    let app = actor_api(test.system().clone());
    let page = rows(&app, "?limit=2").await.json();
    let cursor = page["next"].as_str().expect("a next cursor").to_owned();

    let newer = v2(&test);
    newer.start().await.unwrap();
    eventually(async || newer.projections().await.unwrap()[0].state == ProjectionState::Complete).await;
    let reply = rows(&app, &format!("?limit=2&cursor={}", enc(&cursor))).await;
    assert_problem(&reply, 409, pt::PROJECTION_VERSION_CHANGED);
    assert_eq!(rows(&app, "?limit=2").await.json()["version"], 2, "the first page reads the new version");
    newer.stop().await;
}

/// Scenarios: The served version in the list; A filter the served version lacks.
#[tokio::test(start_paused = true)]
async fn a_newer_node_lists_its_own_version_and_serves_the_complete_one() {
    let test = v1().await;
    let newer = v2(&test);
    let app = actor_api(newer.clone());
    let list = get_json(&app, "/projections").await;
    let item = &items(&list)[0];
    assert_eq!((item["version"].as_u64(), item["servedVersion"].as_u64()), (Some(2), Some(1)), "{item}");
    assert_eq!(item["state"], "building");
    assert_eq!(item["filters"], json!(["repo", "state", "owner"]));

    let page = rows(&app, "?filter=owner=x").await.json();
    assert_eq!((page["version"].as_u64(), page["complete"].as_bool()), (Some(1), Some(true)), "{page}");
    assert!(items(&page).is_empty(), "version 1 has no owner");
    assert_eq!(get_json(&app, "/projections/code-findings/schema").await["version"], 2);
}

/// Scenario: A name the node does not declare.
#[tokio::test(start_paused = true)]
async fn a_name_the_node_does_not_declare_is_404_no_such_projection() {
    let test = v1().await;
    let app = actor_api(test.system().clone());
    for path in ["/projections/nosuch", "/projections/nosuch/schema"] {
        assert_problem(&get(&app, path).await, 404, pt::NO_SUCH_PROJECTION);
    }
}

/// Scenario: The row's schema.
#[tokio::test(start_paused = true)]
async fn the_schema_is_the_row_s_with_its_version() {
    let test = v1().await;
    let app = actor_api(test.system().clone());
    let body = get_json(&app, "/projections/code-findings/schema").await;
    assert_eq!(body["version"], 1);
    let schema = &body["schema"];
    assert_eq!(schema["title"], "FindingRow", "{schema}");
    assert_eq!(schema["$schema"], "https://json-schema.org/draft/2020-12/schema");
    assert_eq!(schema["properties"]["repo"]["type"], "string", "{schema}");
}

/// Scenario: The list; both routers serve the routes.
#[tokio::test(start_paused = true)]
async fn the_list_has_each_declared_projection_with_its_status_on_both_routers() {
    let test = v1().await;
    for app in [actor_api(test.system().clone()), actor_api_read(test.system().clone())] {
        let list = get_json(&app, "/projections").await;
        let mut item = items(&list)[0].clone();
        assert!(item["lastScanAt"].is_string(), "{item}");
        item["lastScanAt"] = Value::Null;
        let expected = json!({
            "name": "code-findings", "version": 1, "servedVersion": 1, "filters": ["repo", "state"],
            "sources": ["counter"], "state": "complete", "behind": 0, "failing": {"count": 0, "actors": []},
            "lastScanAt": null,
        });
        assert_eq!(item, expected);
        assert_eq!(rows(&app, "?limit=1").await.status, 200);
        assert_eq!(get(&app, "/projections/code-findings/schema").await.status, 200);
    }
}

/// Scenario: A projection no longer declared. A node that does not declare it removes every version, with its rows;
/// only the full router has the route.
#[tokio::test(start_paused = true)]
async fn a_projection_the_node_does_not_declare_is_removed_with_the_count_of_versions() {
    let test = v1().await;
    let other = ActorSystem::builder(test.store().clone()).build();
    let read = actor_api_read(other.clone());
    assert_eq!(delete(&read, "/projections/code-findings").await.status, 405, "the read-only router has no delete");

    let reply = delete(&actor_api(other), "/projections/code-findings").await;
    assert_eq!((reply.status.as_u16(), reply.json()), (200, json!({"versions": 1})));
    let page = rows(&actor_api(test.system().clone()), "").await.json();
    assert_eq!((page["complete"].as_bool(), items(&page).len()), (Some(false), 0), "{page}");
}

/// Scenario: A projection the node declares. The answer is 409 `projection-declared`, and nothing is removed.
#[tokio::test(start_paused = true)]
async fn a_projection_the_node_declares_is_409_and_kept() {
    let test = v1().await;
    let app = actor_api(test.system().clone());
    assert_problem(&delete(&app, "/projections/code-findings").await, 409, pt::PROJECTION_DECLARED);
    assert_eq!(totals(&rows(&app, "").await.json()), [1, 2, 3, 4, 5, 6]);
}

/// Scenario: An unknown or malformed name. Both are 404 `no-such-projection`; a closed store is 503.
#[tokio::test(start_paused = true)]
async fn an_unknown_or_malformed_name_is_404_no_such_projection() {
    let test = v1().await;
    let app = actor_api(ActorSystem::builder(test.store().clone()).build());
    for path in ["/projections/nosuch", "/projections/Not%20A%20Name", "/projections/a%2Fb", "/projections/-x"] {
        assert_problem(&delete(&app, path).await, 404, pt::NO_SUCH_PROJECTION);
    }
    test.store().close().await;
    assert_problem(&delete(&app, "/projections/code-findings").await, 503, pt::STORE_UNAVAILABLE);
}
