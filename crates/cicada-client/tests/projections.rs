//! The reads of projections through the client (`projection-api`, ADR 0102), their removal (`projection-remove`) and
//! their hints (`projection-changes`).

mod common;

use axum::Json;
use axum::Router;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use cicada::api::problem_types as pt;
use cicada::prelude::*;
use cicada::projection::{Projection, RemoveProjectionResult, Rows, SourceActor};
use cicada_axum::actor_api;
use cicada_client::{ActorClient, ProjectionChange, RowsQuery};
use common::*;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Serialize, Deserialize, JsonSchema)]
struct BalanceRow {
    tenant: String,
    balance: i64,
}

/// One row per account, at its balance.
struct Balances;

impl Projection for Balances {
    const NAME: &'static str = "balances";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &["tenant"];
    type Row = BalanceRow;

    fn sources(&self) -> &[&str] {
        &["account"]
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<BalanceRow>, HandlerError> {
        let state: AccountState = serde_json::from_value(actor.state.clone())?;
        let tenant = actor.address.key().rsplit_once(':').map_or("", |(tenant, _)| tenant).to_owned();
        Ok(Rows::new().row("balance", state.balance, BalanceRow { tenant, balance: state.balance }))
    }
}

/// Reads the projection's list, rows and schema, follows a page, and filters.
#[tokio::test]
async fn the_client_reads_the_list_the_rows_and_the_schema() {
    let system = node_with(|b| b.host(AccountActor).project(Balances)).await;
    for (tenant, id, balance) in [("acme", 1, 5), ("acme", 2, 7), ("globex", 1, 3)] {
        let state = AccountState { balance, owner: String::new() };
        system.create(&account(tenant, id), &state).await.unwrap();
    }
    let actors = ActorClient::new(serve(actor_api(system.clone())).await);
    eventually(async || actors.projections().await.unwrap()[0].state == "complete").await;

    let listed = actors.projections().await.unwrap();
    assert_eq!((listed[0].name.as_str(), listed[0].version, listed[0].served_version), ("balances", 1, Some(1)));
    let schema = actors.projection_schema("balances").await.unwrap().expect("declared");
    assert_eq!((schema.version, &schema.schema["title"]), (1, &json!("BalanceRow")));

    let query = RowsQuery::new().filter("tenant", "acme").limit(1);
    let first = actors.rows("balances", &query).await.unwrap().expect("declared");
    assert_eq!((first.version, first.complete, first.items[0].row["balance"].as_i64()), (1, true, Some(5)));
    let second = actors.rows("balances", &query.clone().after(first.next.unwrap())).await.unwrap().unwrap();
    assert_eq!((second.items[0].ord, second.next), (7, None));
    let descending = actors.rows("balances", &RowsQuery::new().descending()).await.unwrap().unwrap();
    assert_eq!(descending.items.iter().map(|r| r.ord).collect::<Vec<_>>(), [7, 5, 3]);

    let refused = actors.rows("balances", &RowsQuery::new().filter("owner", "x")).await.unwrap_err();
    assert_eq!((refused.status(), refused.problem().unwrap().problem_type.as_str()), (Some(400), pt::BAD_REQUEST));
    system.stop().await;
}

/// Scenario: The client and a missing projection.
#[tokio::test]
async fn a_missing_projection_is_none_and_a_server_without_the_routes_an_error() {
    let system = node().await;
    let actors = ActorClient::new(serve(actor_api(system.clone())).await);
    assert!(actors.rows("nosuch", &RowsQuery::new()).await.unwrap().is_none());
    assert!(actors.projection_schema("nosuch").await.unwrap().is_none());
    assert!(actors.projection_changes("nosuch").await.unwrap().is_none());

    let not_found = || async {
        let problem = json!({"type": pt::NOT_FOUND, "title": "Not found", "status": 404, "detail": "No route"});
        (StatusCode::NOT_FOUND, Json(problem)).into_response()
    };
    let older = ActorClient::new(serve(Router::new().fallback(not_found)).await);
    let Err(changes) = older.projection_changes("balances").await else { panic!("a plain 404 is an error") };
    for error in [
        older.rows("balances", &RowsQuery::new()).await.unwrap_err(),
        older.projection_schema("balances").await.unwrap_err(),
        changes,
    ] {
        assert_eq!((error.status(), error.problem().unwrap().problem_type.as_str()), (Some(404), pt::NOT_FOUND));
    }
    system.stop().await;
}

/// Follows a projection's hints over HTTP: a first resync, the changed source after its rows were written, and the end
/// of the stream when the node stops.
#[tokio::test]
async fn the_client_follows_a_projections_hints_until_the_node_stops() {
    let system = node_with(|b| b.host(AccountActor).project(Balances)).await;
    system.create(&account("acme", 1), &AccountState { balance: 5, owner: String::new() }).await.unwrap();
    let actors = ActorClient::new(serve(actor_api(system.clone())).await);
    eventually(async || actors.projections().await.unwrap()[0].state == "complete").await;

    let mut changes = actors.projection_changes("balances").await.unwrap().expect("declared");
    assert_eq!(changes.next().await.unwrap().unwrap(), ProjectionChange::Resync);
    system.send(&account("acme", 1), AccountMsg::Deposit { amount: 2 }).await.unwrap();
    let change = loop {
        match changes.next().await.unwrap().unwrap() {
            ProjectionChange::Resync => {}
            change => break change,
        }
    };
    let ProjectionChange::Changed { source, .. } = change else { panic!("{change:?}") };
    assert_eq!(source, account("acme", 1).address().unwrap());
    let page = actors.rows("balances", &RowsQuery::new()).await.unwrap().unwrap();
    assert_eq!(page.items[0].row["balance"].as_i64(), Some(7), "a read after the hint holds the new rows");
    system.stop().await;
    while let Some(change) = changes.next().await {
        assert!(change.is_ok(), "the stop ends the body cleanly: {change:?}");
    }
}

/// Removes a projection through a server that does not declare it, and tells the 404 and the 409 of the route apart
/// from a server without it.
#[tokio::test]
async fn the_client_removes_a_projection_and_tells_its_refusals_apart() {
    let store = cicada::Store::memory();
    let config =
        cicada::runtime::NodeConfig { poll_interval: std::time::Duration::from_millis(50), ..Default::default() };
    let declaring = ActorSystem::builder(store.clone()).config(config).host(AccountActor).project(Balances).build();
    declaring.start().await.expect("the node starts");
    declaring.create(&account("acme", 1), &AccountState { balance: 5, owner: String::new() }).await.unwrap();
    let here = ActorClient::new(serve(actor_api(declaring.clone())).await);
    eventually(async || here.projections().await.unwrap()[0].state == "complete").await;
    assert_eq!(here.remove_projection("balances").await.unwrap(), RemoveProjectionResult::Declared);

    let elsewhere = ActorClient::new(serve(actor_api(ActorSystem::builder(store).build())).await);
    assert!(here.undeclared_projections().await.unwrap().is_empty());
    let undeclared = elsewhere.undeclared_projections().await.unwrap();
    let [balances] = undeclared.as_slice() else { panic!("one projection: {undeclared:?}") };
    assert_eq!((balances.name.as_str(), balances.versions.len()), ("balances", 1));
    assert_eq!((balances.versions[0].version, balances.versions[0].complete), (1, true));
    let list = elsewhere.projection_list().await.unwrap();
    assert_eq!((list.items, list.undeclared), (vec![], undeclared));
    let removed = elsewhere.remove_projection("balances").await.unwrap();
    assert_eq!(removed, RemoveProjectionResult::Removed { versions: 1 });
    assert_eq!(elsewhere.remove_projection("nosuch").await.unwrap(), RemoveProjectionResult::Absent);

    let not_found = || async {
        let problem = json!({"type": pt::NOT_FOUND, "title": "Not found", "status": 404, "detail": "No route"});
        (StatusCode::NOT_FOUND, Json(problem)).into_response()
    };
    let older = ActorClient::new(serve(Router::new().fallback(not_found)).await);
    let error = older.remove_projection("balances").await.unwrap_err();
    assert_eq!((error.status(), error.problem().unwrap().problem_type.as_str()), (Some(404), pt::NOT_FOUND));
    declaring.stop().await;
}
