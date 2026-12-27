//! Every endpoint and status code of the HTTP contract on one hosting node, on virtual time.

mod common;

use std::collections::BTreeSet;
use std::time::Duration;

use axum::Router;
use axum::http::{StatusCode, header};
use cicada::api::problem_types as pt;
use cicada::prelude::*;
use cicada::runtime::RegisterContractResult;
use cicada::time::{Timestamp, parse_instant};
use cicada::{Store, TypeName};
use cicada_axum::actor_api;
use common::*;
use serde_json::{Value, json};

async fn app() -> Router {
    actor_api(node(memory_store()).await)
}

fn instant(v: &Value) -> Timestamp {
    parse_instant(v.as_str().expect("an instant")).unwrap()
}

// ---- PUT /actors/{path} ----

#[tokio::test(start_paused = true)]
async fn create_answers_201_then_200_and_leaves_the_existing_state_untouched() {
    let app = app().await;
    let first = put(&app, "/actors/counter/a", r#"{"state": {"total": 5}}"#).await;
    assert_eq!(first.status, StatusCode::CREATED);
    assert_eq!(first.content_type(), "application/json");
    assert_eq!(first.text, r#"{"address":"counter/a","created":true}"#);

    let again = put(&app, "/actors/counter/a", r#"{"state": {"total": 99}}"#).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(again.text, r#"{"address":"counter/a","created":false}"#);
    assert_eq!(get_json(&app, "/actors/counter/a").await["state"]["total"], 5);
}

// ---- a state is required and never null ----

const CLEANUP: &str = "/actors/maintenance.cleanup/_";

/// A node hosting `counter` and `maintenance.cleanup`, whose state is `NoState`.
async fn cleanup_node() -> ActorSystem {
    node_with(memory_store(), |b| b.host(CounterActor).host(CleanupActor)).await
}

/// Asserts that a refused create left no instance at `path`.
async fn absent(app: &Router, path: &str) {
    assert_problem(&get(app, path).await, 404, pt::NO_SUCH_INSTANCE);
}

#[tokio::test(start_paused = true)]
async fn a_create_over_http_with_a_state() {
    let app = actor_api(cleanup_node().await);
    assert_eq!(put(&app, CLEANUP, r#"{"state": {}}"#).await.status, StatusCode::CREATED);
    assert_eq!(get_json(&app, CLEANUP).await["state"], json!({}));
    assert_eq!(put(&app, "/actors/counter/empty", r#"{"state": {}}"#).await.status, StatusCode::CREATED);
}

#[tokio::test(start_paused = true)]
async fn a_create_over_http_without_a_body_is_a_bad_request() {
    let app = actor_api(cleanup_node().await);
    let reply = put(&app, CLEANUP, "").await;
    assert_problem(&reply, 400, pt::BAD_REQUEST);
    assert!(reply.text.contains("state"), "{}", reply.text);
    absent(&app, CLEANUP).await;
}

#[tokio::test(start_paused = true)]
async fn a_create_over_http_without_the_state_field_is_a_bad_request() {
    let app = actor_api(cleanup_node().await);
    let reply = put(&app, CLEANUP, "{}").await;
    assert_problem(&reply, 400, pt::BAD_REQUEST);
    assert!(reply.text.contains("missing field `state`"), "{}", reply.text);
    absent(&app, CLEANUP).await;
    assert_problem(&put(&app, "/actors/counter/a", "{}").await, 400, pt::BAD_REQUEST);
}

#[tokio::test(start_paused = true)]
async fn a_null_state_over_http_is_an_invalid_state() {
    let app = actor_api(cleanup_node().await);
    for path in ["/actors/counter/a", CLEANUP] {
        assert_problem(&put(&app, path, r#"{"state": null}"#).await, 422, pt::INVALID_STATE);
        absent(&app, path).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_state_with_a_field_for_a_type_that_keeps_no_data_is_an_invalid_state() {
    let app = actor_api(cleanup_node().await);
    assert_problem(&put(&app, CLEANUP, r#"{"state": {"oops": 1}}"#).await, 422, pt::INVALID_STATE);
    absent(&app, CLEANUP).await;
}

#[tokio::test(start_paused = true)]
async fn an_actor_of_a_type_that_keeps_no_data_has_an_empty_state() {
    let system = cleanup_node().await;
    system.create(&Cleanup, &NoState {}).await.unwrap();
    let app = actor_api(system);
    let body = get_json(&app, CLEANUP).await;
    assert_eq!(body["state"], json!({}));
    assert_eq!(body["version"], 0);
}

#[tokio::test(start_paused = true)]
async fn a_type_that_keeps_no_data_has_the_schema_of_an_object_without_properties() {
    let app = actor_api(cleanup_node().await);
    let state = get_json(&app, "/types/maintenance.cleanup").await["state"].clone();
    assert_eq!(state["type"], "object", "{state}");
    assert!(state.get("properties").is_none_or(|p| p == &json!({})), "{state}");
    assert_eq!(state["additionalProperties"], false, "{state}");
}

/// A hosting node decodes the address as its ref: a singleton accepts only `_`, and a ref with a reader of its own
/// refuses a name it does not accept.
#[tokio::test(start_paused = true)]
async fn a_create_under_an_address_the_ref_does_not_accept_is_an_invalid_address() {
    let app = actor_api(node_with(memory_store(), |b| b.host(CleanupActor).host(TicketActor)).await);
    let other = "/actors/maintenance.cleanup/other";
    let reply = put(&app, other, r#"{"state": {}}"#).await;
    assert_problem(&reply, 422, pt::INVALID_ADDRESS);
    assert!(reply.text.contains("singleton"), "{}", reply.text);
    absent(&app, other).await;
    let reply = put(&app, "/actors/tickets/seven", r#"{"state": {}}"#).await;
    assert_problem(&reply, 422, pt::INVALID_ADDRESS);
    assert!(reply.text.contains("'seven' is not a number"), "{}", reply.text);
    absent(&app, "/actors/tickets/seven").await;
    assert_eq!(put(&app, CLEANUP, r#"{"state": {}}"#).await.status, StatusCode::CREATED);
    assert_eq!(put(&app, "/actors/tickets/7", r#"{"state": {}}"#).await.status, StatusCode::CREATED);
}

#[tokio::test(start_paused = true)]
async fn create_errors() {
    let app = app().await;
    assert_problem(&put(&app, "/actors/nope/a", r#"{"state": {}}"#).await, 404, pt::NO_SUCH_TYPE);
    assert_problem(&put(&app, "/actors/counter/a", r#"{"state": {"total": "many"}}"#).await, 422, pt::INVALID_STATE);
    assert_problem(&put(&app, "/actors/ping/p", r#"{"state": {"x": 1}}"#).await, 422, pt::INVALID_STATE);
    assert_problem(&put(&app, "/actors/counter/a", r#"{"state": "#).await, 400, pt::BAD_REQUEST);
    assert_problem(&put(&app, "/actors/counter/a", "[1]").await, 400, pt::BAD_REQUEST);
}

// ---- GET / DELETE /actors/{path} ----

/// Scenario: The view of an actor.
#[tokio::test(start_paused = true)]
async fn get_returns_address_type_state_and_version_and_no_params() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {"total": 1}}"#).await;
    let body = get_json(&app, "/actors/counter/a").await;
    assert_eq!(body["address"], "counter/a");
    assert_eq!(body["type"], "counter");
    assert_eq!(body["state"]["total"], 1);
    assert_eq!(body["version"], 0);
    instant(&body["createdAt"]);
    let keys: Vec<&str> = body.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["address", "type", "state", "version", "createdAt", "paused", "parent", "pinnedTo", "labels", "lastTurnAt"]
    );
    assert_eq!(body["parent"], Value::Null, "an actor created over HTTP is independent");
    assert_eq!(body["pinnedTo"], Value::Null, "and unpinned unless it asks");
    put(&app, "/actors/counter/pinned", r#"{"state": {}, "pinnedTo": "host-a"}"#).await;
    assert_eq!(get_json(&app, "/actors/counter/pinned").await["pinnedTo"], "host-a");

    put(&app, "/actors/ping/p", r#"{"state": {}}"#).await;
    assert_eq!(get_json(&app, "/actors/ping/p").await["state"], json!({}));

    assert_problem(&get(&app, "/actors/counter/missing").await, 404, pt::NO_SUCH_INSTANCE);
}

#[tokio::test(start_paused = true)]
async fn delete_answers_204_purges_the_mailbox_then_404() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let id = unique();
    post(
        &app,
        "/actors/counter/a/messages",
        &format!(r#"{{"id": "{id}", "type": "Add", "payload": {{"n": 1}}, "delay": "PT1H"}}"#),
    )
    .await;

    assert_eq!(delete(&app, "/actors/counter/a").await.status, StatusCode::NO_CONTENT);
    assert_problem(&get(&app, "/actors/counter/a").await, 404, pt::NO_SUCH_INSTANCE);
    assert_eq!(get_json(&app, &format!("/messages/{id}")).await["status"], "purged");
    assert_problem(&delete(&app, "/actors/counter/a").await, 404, pt::NO_SUCH_INSTANCE);
}

// ---- children ----

/// `counter/a` with the children `counter/b2` and `counter/b1`, and `counter/b1` with the child `counter/c`.
async fn tree(app: &Router) {
    put(app, "/actors/counter/a", r#"{"state": {}}"#).await;
    send_id(app, "/actors/counter/a/messages", r#"{"type": "Spawn", "payload": {"ids": ["b2", "b1"]}}"#).await;
    eventually(async || get(app, "/actors/counter/b1").await.status == StatusCode::OK).await;
    send_id(app, "/actors/counter/b1/messages", r#"{"type": "Spawn", "payload": {"ids": ["c"]}}"#).await;
    eventually(async || get(app, "/actors/counter/c").await.status == StatusCode::OK).await;
}

/// Scenarios: A child; An independent actor.
#[tokio::test(start_paused = true)]
async fn the_view_of_a_child_names_its_parent_and_that_of_an_independent_actor_has_null() {
    let app = app().await;
    tree(&app).await;
    assert_eq!(get_json(&app, "/actors/counter/b1").await["parent"], "counter/a");
    assert_eq!(get_json(&app, "/actors/counter/c").await["parent"], "counter/b1");
    assert_eq!(get_json(&app, "/actors/counter/a").await["parent"], Value::Null);
}

/// Scenarios: Direct children only; Paging.
#[tokio::test(start_paused = true)]
async fn children_are_listed_in_address_order_paged_and_only_the_direct_ones() {
    let app = app().await;
    tree(&app).await;
    put(&app, "/actors/counter/a0", r#"{"state": {}}"#).await;
    let all = get_json(&app, "/actors/counter/a/children").await;
    assert_eq!(items(&all), &vec![json!("counter/b1"), json!("counter/b2")]);
    assert_eq!(all["next"], Value::Null);
    assert_eq!(items(&get_json(&app, "/actors/counter/b1/children").await), &vec![json!("counter/c")]);
    assert!(items(&get_json(&app, "/actors/counter/c/children").await).is_empty());

    let first = get_json(&app, "/actors/counter/a/children?limit=1").await;
    assert_eq!(items(&first), &vec![json!("counter/b1")]);
    let cursor = enc(first["next"].as_str().expect("a next cursor"));
    let second = get_json(&app, &format!("/actors/counter/a/children?limit=1&cursor={cursor}")).await;
    assert_eq!(items(&second), &vec![json!("counter/b2")]);
    assert_eq!(second["next"], Value::Null);
    assert_problem(&get(&app, "/actors/counter/a/children?limit=0").await, 400, pt::BAD_REQUEST);

    // A delete removes the whole tree.
    assert_eq!(delete(&app, "/actors/counter/a").await.status, StatusCode::NO_CONTENT);
    for gone in ["a", "b1", "b2", "c"] {
        assert_problem(&get(&app, &format!("/actors/counter/{gone}")).await, 404, pt::NO_SUCH_INSTANCE);
    }
    assert_eq!(get(&app, "/actors/counter/a0").await.status, StatusCode::OK);
}

/// Scenario: An unknown actor.
#[tokio::test(start_paused = true)]
async fn the_children_of_an_unknown_actor_are_a_404() {
    let app = app().await;
    assert_problem(&get(&app, "/actors/counter/missing/children").await, 404, pt::NO_SUCH_INSTANCE);
}

// ---- GET /actors?prefix= ----

#[tokio::test(start_paused = true)]
async fn list_is_paged_and_filtered_by_prefix() {
    let app = app().await;
    for n in ["a", "b", "c"] {
        put(&app, &format!("/actors/counter/{n}"), r#"{"state": {}}"#).await;
    }
    put(&app, "/actors/ping/p", r#"{"state": {}}"#).await;

    let first = get_json(&app, "/actors?prefix=counter/&limit=2").await;
    assert_eq!(items(&first), &vec![json!("counter/a"), json!("counter/b")]);
    let cursor = enc(first["next"].as_str().unwrap());
    let second = get_json(&app, &format!("/actors?prefix=counter/&limit=2&cursor={cursor}")).await;
    assert_eq!(items(&second), &vec![json!("counter/c")]);
    assert_eq!(second["next"], Value::Null);

    assert_eq!(items(&get_json(&app, "/actors?prefix=counter/").await).len(), 3);
    assert_eq!(items(&get_json(&app, "/actors").await).len(), 4);
    assert_problem(&get(&app, "/actors?limit=0").await, 400, pt::BAD_REQUEST);
    assert_problem(&get(&app, "/actors?limit=1001").await, 400, pt::BAD_REQUEST);
    assert_problem(&get(&app, "/actors?limit=x").await, 400, pt::BAD_REQUEST);
}

// ---- GET /actors/states?prefix= ----

/// type `states`: a type whose name is the last segment of `GET /actors/states`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct States {
    name: String,
}

impl ActorRef for States {
    const TYPE: &'static str = "states";
    type Message = PingMsg;
}

struct StatesActor;

impl Actor for StatesActor {
    type Ref = States;
    type State = NoState;

    async fn handle(&self, _turn: &mut Turn<Self>, _message: PingMsg) -> HandlerResult {
        Ok(())
    }
}

/// Scenarios: A page holds complete stored snapshots; Pages have the same boundaries as address-only pages; No
/// matching rows; The address listing stays compatible.
#[tokio::test(start_paused = true)]
async fn states_are_listed_with_the_view_of_each_actor_in_the_pages_of_the_address_listing() {
    let app = app().await;
    tree(&app).await;
    put(&app, "/actors/counter/b3", r#"{"state": {"total": 4}}"#).await;
    put(&app, "/actors/ping/p", r#"{"state": {}}"#).await;
    assert_eq!(post(&app, "/actors/counter/b3/mailbox/pause", "").await.status, StatusCode::NO_CONTENT);

    let all = get_json(&app, "/actors/states?prefix=counter/").await;
    assert_eq!(all["next"], Value::Null);
    let rows = items(&all);
    let addresses: Vec<&str> = rows.iter().map(|r| r["address"].as_str().unwrap()).collect();
    assert_eq!(addresses, ["counter/a", "counter/b1", "counter/b2", "counter/b3", "counter/c"]);
    for row in rows {
        let keys: Vec<&str> = row.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "address",
                "type",
                "state",
                "version",
                "createdAt",
                "paused",
                "parent",
                "pinnedTo",
                "labels",
                "lastTurnAt"
            ]
        );
        assert_eq!(row, &get_json(&app, &format!("/actors/{}", row["address"].as_str().unwrap())).await);
    }
    assert_eq!((&rows[0]["type"], &rows[0]["parent"]), (&json!("counter"), &Value::Null));
    assert_eq!(rows[1]["parent"], "counter/a");
    assert_eq!((&rows[3]["state"]["total"], &rows[3]["paused"]), (&json!(4), &json!(true)));

    // The pages and cursors of GET /actors, which is unchanged.
    let first = get_json(&app, "/actors/states?prefix=counter/&limit=2").await;
    let addresses_first = get_json(&app, "/actors?prefix=counter/&limit=2").await;
    assert_eq!(items(&addresses_first), &vec![json!("counter/a"), json!("counter/b1")]);
    assert_eq!(first["next"], addresses_first["next"]);
    let cursor = enc(first["next"].as_str().unwrap());
    let second = get_json(&app, &format!("/actors/states?prefix=counter/&limit=2&cursor={cursor}")).await;
    assert_eq!(items(&second).iter().map(|r| r["address"].clone()).collect::<Vec<_>>(), ["counter/b2", "counter/b3"]);
    let cursor = enc(second["next"].as_str().unwrap());
    let last = get_json(&app, &format!("/actors/states?prefix=counter/&limit=2&cursor={cursor}")).await;
    assert_eq!(items(&last).len(), 1);
    assert_eq!(last["next"], Value::Null);

    // No match, and a cursor past every match: an empty page with no next.
    assert_eq!(get(&app, "/actors/states?prefix=nothing/").await.text, r#"{"items":[],"next":null}"#);
    assert_eq!(
        get(&app, "/actors/states?prefix=counter/&cursor=counter%2Fz").await.text,
        r#"{"items":[],"next":null}"#
    );
    // An empty prefix is every actor; an empty cursor is none.
    assert_eq!(items(&get_json(&app, "/actors/states").await).len(), 6);
    assert_eq!(items(&get_json(&app, "/actors/states?prefix=&cursor=").await).len(), 6);
}

/// Scenarios: Limits and duplicate query values follow existing listings; Prefixes are literal address prefixes.
#[tokio::test(start_paused = true)]
async fn the_state_listing_has_the_limits_and_the_query_rules_of_the_address_listing() {
    let app = app().await;
    for i in 0..101 {
        put(&app, &format!("/actors/counter/n{i:03}"), r#"{"state": {}}"#).await;
    }
    for key in ["50%25_x", "5000", "b_c", "bxc"] {
        put(&app, &format!("/actors/ping/{key}"), r#"{"state": {}}"#).await;
    }
    let page = get_json(&app, "/actors/states").await;
    assert_eq!(items(&page).len(), 100, "100 by default");
    assert!(page["next"].is_string());
    assert_eq!(items(&get_json(&app, "/actors/states?limit=1").await).len(), 1);
    assert_eq!(items(&get_json(&app, "/actors/states?limit=1000").await).len(), 105);
    assert_eq!(items(&get_json(&app, "/actors/states?limit=1&limit=2").await).len(), 1, "the first value counts");
    assert_eq!(items(&get_json(&app, "/actors/states?limit=1&unknown=x").await).len(), 1, "an unknown key is ignored");
    for limit in ["0", "1001", "-1", "x", ""] {
        assert_problem(&get(&app, &format!("/actors/states?limit={limit}")).await, 400, pt::BAD_REQUEST);
    }
    let listed = async |prefix: &str| -> Vec<Value> {
        let states = get_json(&app, &format!("/actors/states?prefix={}", enc(prefix))).await;
        let addresses = get_json(&app, &format!("/actors?prefix={}", enc(prefix))).await;
        let rows: Vec<Value> = items(&states).iter().map(|r| r["address"].clone()).collect();
        assert_eq!(&rows, items(&addresses), "{prefix}");
        rows
    };
    assert_eq!(listed("ping/50%").await, [json!("ping/50%25_x")]);
    assert_eq!(listed("ping/b_").await, [json!("ping/b_c")]);
    assert!(listed("ping/_").await.is_empty());
    assert!(listed("ping/%").await.is_empty());
    assert_eq!(listed("p").await.len(), 4);
}

/// Scenario: The fixed route does not hide the states actor type.
#[tokio::test(start_paused = true)]
async fn the_state_listing_and_an_actor_of_the_type_states_have_their_own_routes() {
    let app = actor_api(node_with(memory_store(), |b| b.host(CounterActor).host(StatesActor)).await);
    assert_eq!(put(&app, "/actors/states/one", r#"{"state": {}}"#).await.status, StatusCode::CREATED);
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let listed = get_json(&app, "/actors/states").await;
    assert_eq!(items(&listed).iter().map(|r| r["address"].clone()).collect::<Vec<_>>(), ["counter/a", "states/one"]);
    let one = get_json(&app, "/actors/states/one").await;
    assert_eq!((&one["address"], &one["type"]), (&json!("states/one"), &json!("states")));
}

/// Scenario: A bad row or unavailable store fails the page. A closed store is a 503, with no page.
#[tokio::test(start_paused = true)]
async fn the_state_listing_of_a_closed_store_is_a_503() {
    let store = memory_store();
    let app = actor_api(node(store.clone()).await);
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    store.close().await;
    let reply = get(&app, "/actors/states").await;
    assert_problem(&reply, 503, pt::STORE_UNAVAILABLE);
    assert_eq!(reply.content_type(), cicada_axum::PROBLEM_JSON);
}

// ---- lastTurnAt (ADR 0094) ----

/// The `finishedAt` of the outcome of the message `id`.
async fn finished_at(app: &Router, id: &str) -> Value {
    let status = get_json(app, &format!("/messages/{id}")).await;
    assert_eq!(status["status"], "done", "{status}");
    status["finishedAt"].clone()
}

/// Scenario: Before and after the first turn. The view and the state row write `lastTurnAt`: `null` before the first
/// turn, then the time of its commit, the `finishedAt` of its outcome.
#[tokio::test(start_paused = true)]
async fn the_view_and_the_state_row_write_the_time_of_the_last_turn_null_before_the_first() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    assert_eq!(get_json(&app, "/actors/counter/a").await["lastTurnAt"], Value::Null);
    assert_eq!(items(&get_json(&app, "/actors/states?prefix=counter/a").await)[0]["lastTurnAt"], Value::Null);
    tokio::time::sleep(Duration::from_secs(5)).await;
    let sent = post(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await.json();
    let id = sent["id"].as_str().unwrap().to_owned();
    eventually(async || get_json(&app, &format!("/messages/{id}")).await["status"] == "done").await;
    let finished = finished_at(&app, &id).await;
    let view = get_json(&app, "/actors/counter/a").await;
    assert_eq!(view["lastTurnAt"], finished, "{view}");
    assert!(instant(&view["lastTurnAt"]) > instant(&view["createdAt"]));
    assert_eq!(items(&get_json(&app, "/actors/states?prefix=counter/a").await)[0]["lastTurnAt"], finished);
}

/// Scenario: A turn of a worker over HTTP. A turn given back through `POST /leases/release` leaves `lastTurnAt`; one
/// completed through `POST /leases/complete` sets it to the time of its commit.
#[tokio::test(start_paused = true)]
async fn a_turn_completed_over_http_sets_the_last_turn_and_one_released_leaves_it() {
    let system = ActorSystem::builder(memory_store()).build();
    let registered = system.register_contract(&cicada::actor::contract_of::<CounterActor>().unwrap()).await.unwrap();
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
    let app = actor_api(system.clone());
    put(&app, "/actors/counter/w", r#"{"state": {}}"#).await;
    let sent = post(&app, "/actors/counter/w/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await.json();
    let hash = cicada::actor::contract_of::<CounterActor>().unwrap().hash().to_owned();
    let lease_body = json!({"owner": "worker-1", "types": {"counter": hash}, "limit": 1}).to_string();
    let lease = async || {
        let reply = post(&app, "/leases", &lease_body).await.json();
        assert_eq!(reply["leases"].as_array().map(Vec::len), Some(1), "{reply}");
        reply["leases"][0].clone()
    };
    let given_back = lease().await;
    let identity = json!({"actor": given_back["actor"], "epoch": given_back["epoch"]}).to_string();
    assert_eq!(post(&app, "/leases/release", &identity).await.status, StatusCode::NO_CONTENT);
    assert_eq!(get_json(&app, "/actors/counter/w").await["lastTurnAt"], Value::Null, "a release is no turn");
    tokio::time::sleep(Duration::from_secs(5)).await;
    let leased = lease().await;
    let complete = json!({"actor": leased["actor"], "epoch": leased["epoch"], "messageId": leased["message"]["id"],
        "report": {"kind": "returned", "state": {"kind": "unchanged"}, "effects": {}}});
    let reply = post(&app, "/leases/complete", &complete.to_string()).await;
    assert_eq!(reply.json()["result"], "completed", "{}", reply.text);
    let finished = finished_at(&app, sent["id"].as_str().unwrap()).await;
    assert_eq!(get_json(&app, "/actors/counter/w").await["lastTurnAt"], finished);
    assert_eq!(items(&get_json(&app, "/actors/states?prefix=counter/w").await)[0]["lastTurnAt"], finished);
}

/// The replace of a state (ADR 0143): the answer is the view of the actor as it is then.
#[tokio::test(start_paused = true)]
async fn a_replaced_state_is_answered_with_the_actor_and_the_next_turn_starts_from_it() {
    let app = app().await;
    let path = "/actors/counter/a";
    put(&app, path, r#"{"state": {"total": 1}, "labels": {"team": "red"}}"#).await;
    post(&app, &format!("{path}/mailbox/pause"), "").await;
    let sent = send_id(&app, &format!("{path}/messages"), r#"{"type": "Add", "payload": {"n": 2}}"#).await;
    let read = get_json(&app, path).await;

    let reply = put(&app, &format!("{path}/state"), r#"{"state": {"total": 40}, "expectedVersion": 0}"#).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let now = reply.json();
    assert_eq!((&now["state"], &now["version"]), (&json!({"total": 40}), &json!(1)));
    for same in ["address", "type", "createdAt", "paused", "parent", "pinnedTo", "labels", "lastTurnAt"] {
        assert_eq!(now[same], read[same], "{same}");
    }
    assert_eq!(get_json(&app, path).await, now);
    assert_eq!(items(&get_json(&app, &format!("{path}/mailbox")).await)[0]["id"], sent.as_str());

    post(&app, &format!("{path}/mailbox/resume"), "").await;
    eventually(async || get_json(&app, path).await["state"]["total"] == 42).await;
}

#[tokio::test(start_paused = true)]
async fn a_replace_is_refused_for_what_it_cannot_repair_and_writes_nothing() {
    let app = app().await;
    let path = "/actors/counter/a/state";
    let body = |state: Value, version: i64| json!({"state": state, "expectedVersion": version}).to_string();
    let good = json!({"total": 5});
    assert_problem(&put(&app, "/actors/nope/a/state", &body(good.clone(), 0)).await, 404, pt::NO_SUCH_TYPE);
    assert_problem(&put(&app, path, &body(good.clone(), 0)).await, 404, pt::NO_SUCH_INSTANCE);

    put(&app, "/actors/counter/a", r#"{"state": {"total": 1}}"#).await;
    for state in [json!({"total": "many"}), json!(null)] {
        assert_problem(&put(&app, path, &body(state, 0)).await, 422, pt::INVALID_STATE);
    }
    let unknown_key = r#"{"state": {}, "expectedVersion": 0, "force": true}"#;
    for bad in ["", "{}", r#"{"state": {"total": 5}}"#, r#"{"expectedVersion": 0}"#, unknown_key] {
        assert_problem(&put(&app, path, bad).await, 400, pt::BAD_REQUEST);
    }
    let other = put(&app, path, &body(good.clone(), 3)).await;
    assert_problem(&other, 409, pt::STATE_VERSION_CHANGED);
    assert_eq!(other.json()["detail"], "counter/a has version 0, not 3; read it again");

    let gate = unique();
    let block = json!({"type": "Block", "payload": {"gate": gate}}).to_string();
    let blocked = send_id(&app, "/actors/counter/a/messages", &block).await;
    eventually(async || get(&app, "/actors/counter/a/turn").await.status == StatusCode::OK).await;
    assert_problem(&put(&app, path, &body(good, 0)).await, 409, pt::TURN_RUNNING);
    gates::open(&gate);
    eventually(async || get_json(&app, &format!("/messages/{blocked}")).await["status"] == "done").await;
    assert_eq!(get_json(&app, "/actors/counter/a").await["state"]["total"], 1);
}

/// Labels (ADR 0098): `PUT` takes them and `GET` shows them, `{}` for none; labels beyond their bounds are a `400` and
/// create nothing; a create of an actor that exists keeps its labels; a child a worker's report creates through
/// `POST /leases/complete` inherits the leased actor's labels.
#[tokio::test(start_paused = true)]
async fn put_takes_labels_get_shows_them_and_a_child_created_over_http_inherits() {
    let system = ActorSystem::builder(memory_store()).build();
    let registered = system.register_contract(&cicada::actor::contract_of::<CounterActor>().unwrap()).await.unwrap();
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
    let app = actor_api(system.clone());
    let created =
        put(&app, "/actors/counter/w", r#"{"state": {}, "labels": {"repo": "monorepo", "kind": "run"}}"#).await;
    assert_eq!(created.status, StatusCode::CREATED);
    assert_eq!(get_json(&app, "/actors/counter/w").await["labels"], json!({"kind": "run", "repo": "monorepo"}));
    let again = put(&app, "/actors/counter/w", r#"{"state": {}, "labels": {"repo": "other"}}"#).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(get_json(&app, "/actors/counter/w").await["labels"]["repo"], "monorepo", "an existing actor keeps them");
    put(&app, "/actors/counter/plain", r#"{"state": {}, "labels": null}"#).await;
    assert_eq!(get_json(&app, "/actors/counter/plain").await["labels"], json!({}), "none");
    for bad in [r#"{"Repo": "x"}"#, r#"{"repo": ""}"#, r#"{"repo": "a\u0007"}"#] {
        let body = format!(r#"{{"state": {{}}, "labels": {bad}}}"#);
        assert_problem(&put(&app, "/actors/counter/bad", &body).await, 400, pt::BAD_REQUEST);
    }
    let many: serde_json::Map<String, Value> = (0..17).map(|i| (format!("l{i}"), json!("v"))).collect();
    let body = json!({"state": {}, "labels": many}).to_string();
    assert_problem(&put(&app, "/actors/counter/bad", &body).await, 400, pt::BAD_REQUEST);
    assert_problem(&get(&app, "/actors/counter/bad").await, 404, pt::NO_SUCH_INSTANCE);

    post(&app, "/actors/counter/w/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await;
    let hash = cicada::actor::contract_of::<CounterActor>().unwrap().hash().to_owned();
    let lease_body = json!({"owner": "worker-1", "types": {"counter": hash}, "limit": 1}).to_string();
    let leased = post(&app, "/leases", &lease_body).await.json()["leases"][0].clone();
    let creates = json!([{"address": "counter/w-child", "state": {}, "child": true, "labels": {"kind": "fetch"}}]);
    let complete = json!({"actor": leased["actor"], "epoch": leased["epoch"], "messageId": leased["message"]["id"],
        "report": {"kind": "returned", "state": {"kind": "unchanged"}, "effects": {"creates": creates}}});
    let reply = post(&app, "/leases/complete", &complete.to_string()).await;
    assert_eq!(reply.json()["result"], "completed", "{}", reply.text);
    let child = get_json(&app, "/actors/counter/w-child").await;
    assert_eq!(
        (&child["parent"], &child["labels"]),
        (&json!("counter/w"), &json!({"kind": "fetch", "repo": "monorepo"}))
    );
}

/// The header a listing writes when it applied a label filter.
fn label_filter(reply: &common::Reply) -> Option<&str> {
    reply.headers.get(cicada::api::LABEL_FILTER_HEADER).map(|v| v.to_str().unwrap())
}

/// Scenarios: Filter across types; Every label must match; Pages with a filter; Refuse a malformed filter; A value may
/// hold an equals sign; An older server ignores the filter (the header). Both listings, with and without a prefix.
#[tokio::test(start_paused = true)]
async fn both_listings_filter_by_labels_refuse_a_malformed_filter_and_say_they_applied_it() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}, "labels": {"finding": "f1", "repo": "monorepo"}}"#).await;
    put(&app, "/actors/ping/a", r#"{"state": {}, "labels": {"finding": "f1"}}"#).await;
    put(&app, "/actors/counter/b", r#"{"state": {}, "labels": {"finding": "f2"}}"#).await;
    put(&app, "/actors/counter/e", r#"{"state": {}, "labels": {"expr": "a=b"}}"#).await;
    put(&app, "/actors/counter/plain", r#"{"state": {}}"#).await;

    for listing in ["/actors", "/actors/states"] {
        let addresses = |page: &Value| -> Vec<String> {
            items(page).iter().map(|i| i.as_str().or(i["address"].as_str()).unwrap().to_owned()).collect::<Vec<_>>()
        };
        let across = get(&app, &format!("{listing}?label=finding=f1")).await;
        assert_eq!(across.status, StatusCode::OK, "{}", across.text);
        assert_eq!(addresses(&across.json()), ["counter/a", "ping/a"], "{listing}: across types, in address order");
        assert_eq!(label_filter(&across), Some("applied"));
        let narrowed = get_json(&app, &format!("{listing}?prefix=counter/&label=finding=f1")).await;
        assert_eq!(addresses(&narrowed), ["counter/a"]);
        let both = get_json(&app, &format!("{listing}?label=finding=f1&label=repo=monorepo")).await;
        assert_eq!(addresses(&both), ["counter/a"], "every label must match");
        let first = get_json(&app, &format!("{listing}?label=finding=f1&limit=1")).await;
        assert_eq!((addresses(&first), &first["next"]), (vec!["counter/a".to_owned()], &json!("counter/a")));
        let next = get_json(&app, &format!("{listing}?label=finding=f1&limit=1&cursor=counter%2Fa")).await;
        assert_eq!((addresses(&next), &next["next"]), (vec!["ping/a".to_owned()], &Value::Null));
        assert_eq!(addresses(&get_json(&app, &format!("{listing}?label=expr=a%3Db")).await), ["counter/e"]);
        assert_eq!(addresses(&get_json(&app, &format!("{listing}?label=expr=a=b")).await), ["counter/e"]);

        let plain = get(&app, &format!("{listing}?prefix=counter/")).await;
        assert_eq!(addresses(&plain.json()).len(), 4, "no label lists as before");
        assert_eq!(label_filter(&plain), None, "no header without a label");

        let many: String = (0..17).map(|i| format!("&label=l{i}=v")).collect();
        for bad in ["label=repo", "label=Repo=x", "label=repo=", "label=repo=a&label=repo=b", "label=", &many[1..]] {
            let reply = get(&app, &format!("{listing}?{bad}")).await;
            assert_problem(&reply, 400, pt::BAD_REQUEST);
            assert_eq!(label_filter(&reply), None, "{bad}");
        }
    }
}

/// Both listings give the paused actors, or the others, also with labels, and say that they applied the filter.
#[tokio::test(start_paused = true)]
async fn both_listings_filter_by_paused_and_say_they_applied_it() {
    let app = app().await;
    for actor in ["counter/a", "counter/b", "ping/a"] {
        put(&app, &format!("/actors/{actor}"), r#"{"state": {}, "labels": {"repo": "monorepo"}}"#).await;
    }
    put(&app, "/actors/ping/b", r#"{"state": {}}"#).await;
    for actor in ["counter/b", "ping/a", "ping/b"] {
        assert_eq!(post(&app, &format!("/actors/{actor}/mailbox/pause"), "").await.status, StatusCode::NO_CONTENT);
    }
    let paused_filter = |reply: &common::Reply| {
        reply.headers.get(cicada::api::PAUSED_FILTER_HEADER).map(|v| v.to_str().unwrap() == "applied")
    };
    for listing in ["/actors", "/actors/states"] {
        let listed = async |query: &str| {
            let reply = get(&app, &format!("{listing}?{query}")).await;
            assert_eq!(paused_filter(&reply), Some(true), "{listing}?{query}: {}", reply.text);
            let page = reply.json();
            items(&page).iter().map(|i| i.as_str().or(i["address"].as_str()).unwrap().to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(listed("paused=true").await, ["counter/b", "ping/a", "ping/b"]);
        assert_eq!(listed("paused=false").await, ["counter/a"]);
        assert_eq!(listed("paused=true&prefix=ping/").await, ["ping/a", "ping/b"]);
        assert_eq!(listed("paused=true&label=repo=monorepo").await, ["counter/b", "ping/a"]);
        assert_eq!(listed("paused=true&limit=1&cursor=counter%2Fb").await, ["ping/a"]);

        let plain = get(&app, listing).await;
        assert_eq!((paused_filter(&plain), items(&plain.json()).len()), (None, 4), "without the filter");
        for bad in ["paused=yes", "paused="] {
            let reply = get(&app, &format!("{listing}?{bad}")).await;
            assert_problem(&reply, 400, pt::BAD_REQUEST);
            assert_eq!(paused_filter(&reply), None, "{bad}");
        }
    }
}

// ---- POST /actors/{path}/messages ----

#[tokio::test(start_paused = true)]
async fn send_answers_202_with_id_and_deliver_at_and_the_dispatch_loop_handles_it() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let response = post(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 4}}"#).await;
    assert_eq!(response.status, StatusCode::ACCEPTED);
    let body = response.json();
    let id = body["id"].as_str().unwrap().to_owned();
    assert_eq!((id.len(), id.matches('-').count()), (36, 4), "a UUID: {id}");
    instant(&body["deliverAt"]);

    eventually(async || get_json(&app, &format!("/messages/{id}")).await["status"] == "done").await;
    assert_eq!(get_json(&app, "/actors/counter/a").await["state"]["total"], 4);
}

#[tokio::test(start_paused = true)]
async fn send_is_idempotent_on_id() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let body = format!(r#"{{"id": "{}", "type": "Add", "payload": {{"n": 1}}, "delay": "PT1H"}}"#, unique());
    let first = post(&app, "/actors/counter/a/messages", &body).await;
    assert_eq!(first.status, StatusCode::ACCEPTED);
    let again = post(&app, "/actors/counter/a/messages", &body).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(first.json(), again.json());
    assert_eq!(items(&get_json(&app, "/actors/counter/a/mailbox").await).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn send_with_delay_deliver_at_correlation_id_and_headers() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let path = "/actors/counter/a/messages";
    let before = instant(
        &post(&app, path, r#"{"type": "Add", "payload": {"n": 1}, "delay": "PT1H"}"#).await.json()["deliverAt"],
    );
    let later = instant(
        &post(&app, path, r#"{"type": "Add", "payload": {"n": 1}, "delay": "PT2H"}"#).await.json()["deliverAt"],
    );
    let gap = (later - before).num_minutes();
    assert!((59..=61).contains(&gap), "{gap}");
    for form in [r#""2h""#, "7200000"] {
        let body = format!(r#"{{"type": "Add", "payload": {{"n": 1}}, "delay": {form}}}"#);
        let same = instant(&post(&app, path, &body).await.json()["deliverAt"]);
        assert_eq!((same - later).num_minutes(), 0, "{form}");
    }
    let at = "2999-01-01T00:00:00Z";
    let at_response = post(
        &app,
        path,
        &format!(r#"{{"type": "Add", "payload": {{"n": 1}}, "deliverAt": "{at}", "correlationId": "c-1", "headers": {{"k": "v"}}}}"#),
    )
    .await
    .json();
    assert_eq!(instant(&at_response["deliverAt"]), parse_instant(at).unwrap());

    let page = get_json(&app, "/actors/counter/a/mailbox").await;
    let last = items(&page).last().unwrap();
    assert_eq!(last["correlationId"], "c-1");
    assert_eq!(last["headers"]["k"], "v");
    assert_eq!(last["from"], Value::Null);
    assert!((instant(&last["deliverAt"]) - before).num_hours() > 100);
}

#[tokio::test(start_paused = true)]
async fn send_errors() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let path = "/actors/counter/a/messages";
    let add = r#"{"type": "Add", "payload": {"n": 1}}"#;
    assert_problem(&post(&app, "/actors/counter/missing/messages", add).await, 404, pt::NO_SUCH_INSTANCE);
    assert_problem(&post(&app, "/actors/nope/x/messages", add).await, 404, pt::NO_SUCH_TYPE);
    assert_problem(&post(&app, path, r#"{"type": "Nope", "payload": {}}"#).await, 422, pt::UNKNOWN_MESSAGE_TYPE);
    assert_problem(&post(&app, path, r#"{"type": "Add", "payload": {"n": "x"}}"#).await, 422, pt::INVALID_PAYLOAD);
    for bad in [
        r#"{"type": "Add", "payload": {"n": 1}, "delay": "PT1S", "deliverAt": "2030-01-01T00:00:00Z"}"#,
        r#"{"type": "Add", "payload": {"n": 1}, "delay": "soon"}"#,
        r#"{"type": "Add", "payload": {"n": 1}, "delay": "-PT1S"}"#,
        r#"{"type": "Add", "payload": {"n": 1}, "deliverAt": "tomorrow"}"#,
        r#"{"type": "Add", "payload": {"n": 1}, "id": ""}"#,
        r#"{"payload": {"n": 1}}"#,
        r#"{"type": "Add", "#,
        "",
    ] {
        assert_problem(&post(&app, path, bad).await, 400, pt::BAD_REQUEST);
    }
    let not_allowed = post(&app, "/actors/counter/a", "{}").await;
    assert_problem(&not_allowed, 405, pt::METHOD_NOT_ALLOWED);
    assert_eq!(not_allowed.headers[header::ALLOW], "GET, PUT, DELETE");
}

/// undecodable-messages, Scenario: A send with a payload that does not fit. The schema refuses it on the hosting node,
/// which says so once and runs no decoder.
#[tokio::test(start_paused = true)]
async fn a_payload_that_does_not_fit_is_refused_with_its_reason_said_once() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let refused = post(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": "x"}}"#).await;
    assert_problem(&refused, 422, pt::INVALID_PAYLOAD);
    let detail = refused.json()["detail"].as_str().unwrap().to_owned();
    let schema = "Payload of 'Add' does not match the registered schema; GET /types/counter has it";
    assert_eq!(detail, schema);
    assert_eq!((detail.matches("does not match").count(), detail.matches("'Add'").count()), (1, 1), "{detail}");
    let not_object = post(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": [1]}"#).await;
    assert_problem(&not_object, 422, pt::INVALID_PAYLOAD);
    assert_eq!(not_object.json()["detail"], schema);
}

// ---- GET /actors/{path}/messages ----

#[tokio::test(start_paused = true)]
async fn pending_lists_the_mailbox_in_delivery_order_paged() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    for (n, delay) in [(1, "PT3H"), (2, "PT1H"), (3, "PT2H")] {
        post(
            &app,
            "/actors/counter/a/messages",
            &format!(r#"{{"type": "Add", "payload": {{"n": {n}}}, "delay": "{delay}"}}"#),
        )
        .await;
    }
    let page = get_json(&app, "/actors/counter/a/mailbox?limit=2").await;
    let ns: Vec<&Value> = items(&page).iter().map(|m| &m["payload"]["n"]).collect();
    assert_eq!(ns, [&json!(2), &json!(3)]);
    let item = &items(&page)[0];
    assert_eq!(item["to"], "counter/a");
    assert_eq!(item["type"], "Add");
    assert_eq!(item["attempt"], 0);
    let rest =
        get_json(&app, &format!("/actors/counter/a/mailbox?cursor={}", enc(page["next"].as_str().unwrap()))).await;
    assert_eq!(items(&rest).len(), 1);

    assert_problem(&get(&app, "/actors/counter/missing/mailbox").await, 404, pt::NO_SUCH_INSTANCE);
}

// ---- GET /messages ----

#[tokio::test(start_paused = true)]
async fn pending_of_all_instances_by_uri_each_mailbox_in_delivery_order_paged_and_by_prefix() {
    let app = app().await;
    for n in ["b", "a"] {
        put(&app, &format!("/actors/counter/{n}"), r#"{"state": {}}"#).await;
    }
    put(&app, "/actors/ping/p", r#"{"state": {}}"#).await;
    for (path, n, delay) in [("b", 1, "PT1H"), ("a", 2, "PT2H"), ("a", 3, "PT1H")] {
        post(
            &app,
            &format!("/actors/counter/{path}/messages"),
            &format!(r#"{{"type": "Add", "payload": {{"n": {n}}}, "delay": "{delay}"}}"#),
        )
        .await;
    }
    post(&app, "/actors/ping/p/messages", r#"{"type": "Hello", "delay": "PT1H"}"#).await;

    let ns = |page: &Value| items(page).iter().map(|m| m["payload"]["n"].clone()).collect::<Vec<_>>();
    let first = get_json(&app, "/messages?prefix=counter/&limit=2").await;
    assert_eq!(ns(&first), [json!(3), json!(2)]); // counter/a, earliest first
    let cursor = enc(first["next"].as_str().unwrap());
    let second = get_json(&app, &format!("/messages?prefix=counter/&limit=2&cursor={cursor}")).await;
    assert_eq!(ns(&second), [json!(1)]);
    assert_eq!(second["next"], Value::Null);

    let all = get_json(&app, "/messages").await;
    let to: Vec<&Value> = items(&all).iter().map(|m| &m["to"]).collect();
    assert_eq!(to, [&json!("counter/a"), &json!("counter/a"), &json!("counter/b"), &json!("ping/p")]);
    assert_eq!(items(&get_json(&app, "/messages?prefix=nothing/").await).len(), 0);
    assert_problem(&get(&app, "/messages?cursor=nonsense").await, 400, pt::BAD_REQUEST);
    assert_problem(&get(&app, "/messages?limit=0").await, 400, pt::BAD_REQUEST);
}

// ---- GET / DELETE /messages/{id} ----

#[tokio::test(start_paused = true)]
async fn message_status_goes_pending_running_done_and_cancel_answers_409_for_running_and_finished() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let gate = unique();
    let blocked = send_id(
        &app,
        "/actors/counter/a/messages",
        &format!(r#"{{"type": "Block", "payload": {{"gate": "{gate}"}}}}"#),
    )
    .await;
    let queued = send_id(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await;

    eventually(async || get_json(&app, &format!("/messages/{blocked}")).await["status"] == "running").await;
    let running = get_json(&app, &format!("/messages/{blocked}")).await;
    assert!(running["node"].is_string());
    instant(&running["leaseUntil"]);
    assert_eq!(running["message"]["attempt"], 1);
    assert_eq!(get_json(&app, &format!("/messages/{queued}")).await["status"], "pending");
    assert_problem(&post(&app, &format!("/messages/{blocked}/cancel"), "").await, 409, pt::MESSAGE_RUNNING);

    gates::open(&gate);
    eventually(async || get_json(&app, &format!("/messages/{queued}")).await["status"] == "done").await;
    let done = get_json(&app, &format!("/messages/{blocked}")).await;
    assert_eq!(done["status"], "done");
    instant(&done["finishedAt"]);
    assert_problem(&post(&app, &format!("/messages/{blocked}/cancel"), "").await, 409, pt::MESSAGE_FINISHED);
}

#[tokio::test(start_paused = true)]
async fn a_message_sent_by_a_turn_names_its_sender_and_its_cause() {
    let app = app().await;
    for c in ["a", "b"] {
        put(&app, &format!("/actors/counter/{c}"), r#"{"state": {}}"#).await;
    }
    // b is busy, so what a sends to it stays in its mailbox.
    let gate = unique();
    let blocked = send_id(
        &app,
        "/actors/counter/b/messages",
        &format!(r#"{{"type": "Block", "payload": {{"gate": "{gate}"}}}}"#),
    )
    .await;
    eventually(async || get_json(&app, &format!("/messages/{blocked}")).await["status"] == "running").await;
    let root =
        send_id(&app, "/actors/counter/a/messages", r#"{"type": "Forward", "payload": {"to": ["b"], "n": 2}}"#).await;
    eventually(async || get_json(&app, &format!("/messages/{root}")).await["status"] == "done").await;

    let top = get_json(&app, &format!("/messages/{root}")).await;
    assert_eq!(top["message"]["causedBy"], Value::Null);
    assert_eq!(top["message"]["from"], Value::Null);
    let mailbox = get_json(&app, "/actors/counter/b/mailbox").await;
    let sent: Vec<&Value> = items(&mailbox).iter().filter(|m| m["type"] == "Add").collect();
    let [child] = sent.as_slice() else { panic!("one message from a: {mailbox}") };
    assert_eq!(child["causedBy"], root.as_str());
    assert_eq!(child["from"], "counter/a");
    let child_id = child["id"].as_str().unwrap();
    assert_eq!(get_json(&app, &format!("/messages/{child_id}")).await["message"]["causedBy"], root.as_str());

    gates::open(&gate);
    eventually(async || get_json(&app, "/actors/counter/b").await["state"]["total"] == 2).await;
    assert_eq!(get_json(&app, &format!("/messages/{child_id}")).await["message"]["causedBy"], root.as_str());
}

#[tokio::test(start_paused = true)]
async fn cancel_a_pending_message_answers_204_and_unknown_ids_404() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let id =
        send_id(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}, "delay": "PT1H"}"#).await;
    assert_eq!(post(&app, &format!("/messages/{id}/cancel"), "").await.status, StatusCode::NO_CONTENT);
    assert_eq!(get_json(&app, &format!("/messages/{id}")).await["status"], "cancelled");
    assert_problem(&post(&app, &format!("/messages/{id}/cancel"), "").await, 409, pt::MESSAGE_FINISHED);

    assert_problem(&get(&app, &format!("/messages/{}", unique())).await, 404, pt::NO_SUCH_MESSAGE);
    assert_problem(&post(&app, &format!("/messages/{}/cancel", unique()), "").await, 404, pt::NO_SUCH_MESSAGE);
}

// ---- GET /messages/{id}/caused ----

#[tokio::test(start_paused = true)]
async fn caused_lists_the_messages_a_turn_sent_one_level_down_with_paging() {
    let app = app().await;
    for key in ["a", "b", "c"] {
        put(&app, &format!("/actors/counter/{key}"), r#"{"state": {}}"#).await;
    }
    let forward =
        send_id(&app, "/actors/counter/a/messages", r#"{"type": "Forward", "payload": {"to": ["b", "c"], "n": 1}}"#)
            .await;
    eventually(async || get_json(&app, "/actors/counter/c").await["state"]["total"] == 1).await;

    let page = get_json(&app, &format!("/messages/{forward}/caused")).await;
    let mut children: Vec<&str> = items(&page).iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(children.len(), 2, "{page}");
    assert!(children.is_sorted(), "in message-id order");
    for child in items(&page) {
        assert_eq!(child["message"]["causedBy"], forward.as_str());
        assert_eq!(child["status"], "done");
        assert!(["counter/b", "counter/c"].contains(&child["message"]["to"].as_str().unwrap()));
    }
    // Paging by cursor.
    let first = get_json(&app, &format!("/messages/{forward}/caused?limit=1")).await;
    assert_eq!(items(&first).len(), 1);
    let cursor = first["next"].as_str().expect("a next page").to_owned();
    let second = get_json(&app, &format!("/messages/{forward}/caused?limit=1&cursor={}", enc(&cursor))).await;
    assert_eq!(second["next"], serde_json::Value::Null);
    children = vec![items(&first)[0]["id"].as_str().unwrap(), items(&second)[0]["id"].as_str().unwrap()];
    assert!(children[0] < children[1]);
    // A message that caused nothing has an empty list; an unknown one is a 404.
    let leaf = children[0];
    assert!(items(&get_json(&app, &format!("/messages/{leaf}/caused")).await).is_empty());
    assert_problem(&get(&app, &format!("/messages/{}/caused", unique())).await, 404, pt::NO_SUCH_MESSAGE);
    assert_problem(&get(&app, &format!("/messages/{forward}/caused?limit=0")).await, 400, pt::BAD_REQUEST);
}

// ---- GET /outcomes ----

#[tokio::test(start_paused = true)]
async fn outcomes_list_finished_messages_with_envelope_and_error() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    put(&app, "/actors/counter/b", r#"{"state": {}}"#).await;
    let failed =
        send_id(&app, "/actors/counter/a/messages", r#"{"type": "Fail", "payload": {"reason": "kaput"}}"#).await;
    post(&app, "/actors/counter/b/messages", r#"{"type": "Fail", "payload": {"reason": "other"}}"#).await;
    eventually(async || items(&get_json(&app, "/outcomes?status=failed").await).len() == 2).await;

    let status = get_json(&app, &format!("/messages/{failed}")).await;
    assert_eq!(status["status"], "failed");
    assert!(status["error"].as_str().unwrap().contains("kaput"));

    let page = get_json(&app, "/outcomes?status=failed&prefix=counter/a").await;
    let [only] = items(&page).as_slice() else { panic!("one failure: {page}") };
    assert_eq!(only["id"], failed.as_str());
    assert_eq!(only["actor"], "counter/a");
    assert_eq!(only["status"], "failed");
    assert!(only["error"].as_str().unwrap().contains("kaput"));
    assert_eq!(only["message"]["type"], "Fail");

    assert_eq!(items(&get_json(&app, "/outcomes?status=failed&limit=1").await).len(), 1);
    assert_eq!(items(&get_json(&app, "/outcomes?status=failed&since=2999-01-01T00:00:00Z").await).len(), 0);
    assert_problem(&get(&app, "/outcomes?status=failed&since=yesterday").await, 400, pt::BAD_REQUEST);

    // Other statuses: a done message is not a failure, and shows without a status or with `status=done`.
    let done = send_id(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await;
    eventually(async || items(&get_json(&app, "/outcomes?status=done").await).len() == 1).await;
    let page = get_json(&app, "/outcomes?status=done").await;
    let [only] = items(&page).as_slice() else { panic!("one done: {page}") };
    assert_eq!((only["id"].as_str(), only["status"].as_str()), (Some(done.as_str()), Some("done")));
    assert_eq!(items(&get_json(&app, "/outcomes").await).len(), 3);
    assert_eq!(items(&get_json(&app, "/outcomes?status=failed").await).len(), 2);
    assert_eq!(items(&get_json(&app, "/outcomes?status=cancelled").await).len(), 0);
    assert_problem(&get(&app, "/outcomes?status=pending").await, 400, pt::BAD_REQUEST);
    assert_problem(&get(&app, "/outcomes?status=").await, 400, pt::BAD_REQUEST);
}

/// The filters of `GET /outcomes` and what an outcome tells of its turn and its retry. The conformance suite of the core
/// has each filter on every store.
#[tokio::test(start_paused = true)]
async fn outcomes_are_listed_by_their_filters() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let mut sent = Vec::new();
    for body in [
        r#"{"type": "Fail", "payload": {"reason": "kaput"}, "correlationId": "req 1"}"#,
        r#"{"type": "Add", "payload": {"n": 1}, "correlationId": "req 1"}"#,
        r#"{"type": "Fail", "payload": {"reason": "other"}}"#,
    ] {
        let id = send_id(&app, "/actors/counter/a/messages", body).await;
        eventually(async || get_json(&app, &format!("/messages/{id}")).await["finishedAt"].is_string()).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        sent.push(id);
    }
    let ids = |page: &Value| items(page).iter().map(|o| o["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let last = get_json(&app, &format!("/messages/{}", sent[2])).await;
    let node = last["node"].as_str().unwrap().to_owned();
    let until = last["finishedAt"].as_str().unwrap().to_owned();
    assert!(last["startedAt"].as_str().unwrap() <= until.as_str(), "{last}");

    let cases = [
        ("messageType=Fail".to_owned(), vec![0, 2]),
        ("correlationId=req%201".to_owned(), vec![0, 1]),
        ("errorContains=kaput".to_owned(), vec![0]),
        (format!("node={node}"), vec![0, 1, 2]),
        ("node=nobody".to_owned(), vec![]),
        (format!("until={}", enc(&until)), vec![0, 1]),
        ("status=failed&handled=false".to_owned(), vec![0, 2]),
        ("handled=true".to_owned(), vec![]),
    ];
    for (query, expected) in cases {
        let expected: Vec<String> = expected.into_iter().map(|n: usize| sent[n].clone()).collect();
        assert_eq!(ids(&get_json(&app, &format!("/outcomes?{query}")).await), expected, "{query}");
    }

    // A retry marks the failure as handled, in every view of it.
    let copy = post(&app, &format!("/messages/{}/retry", sent[0]), "").await.json()["id"].clone();
    let handled = get_json(&app, "/outcomes?handled=true").await;
    assert_eq!((ids(&handled), &items(&handled)[0]["retriedBy"]), (vec![sent[0].clone()], &copy));
    assert_eq!(items(&handled)[0]["dismissedAt"], Value::Null);
    assert_eq!(get_json(&app, &format!("/messages/{}", sent[0])).await["retriedBy"], copy);

    let long = "x".repeat(201);
    for bad in [
        "handled=yes",
        "handled=",
        "until=tomorrow",
        "messageType=",
        "errorContains=",
        "correlationId=",
        "node=",
        &format!("messageType={long}"),
        &format!("errorContains={long}"),
    ] {
        assert_problem(&get(&app, &format!("/outcomes?{bad}")).await, 400, pt::BAD_REQUEST);
    }
}

/// The filters of `GET /messages`, and the two orders with a cursor each.
#[tokio::test(start_paused = true)]
async fn pending_messages_are_listed_by_their_filters() {
    let app = app().await;
    let mut sent = Vec::new();
    for actor in ["b", "a"] {
        put(&app, &format!("/actors/counter/{actor}"), r#"{"state": {}}"#).await;
        post(&app, &format!("/actors/counter/{actor}/mailbox/pause"), "").await;
        let path = format!("/actors/counter/{actor}/messages");
        sent.push(send_id(&app, &path, r#"{"type": "Add", "payload": {"n": 1}, "correlationId": "c"}"#).await);
        sent.push(send_id(&app, &path, r#"{"type": "Fail", "payload": {"reason": "x"}}"#).await);
    }
    let ids = |page: &Value| items(page).iter().map(|m| m["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let of = |numbers: &[usize]| numbers.iter().map(|n| sent[*n].clone()).collect::<Vec<_>>();
    assert_eq!(ids(&get_json(&app, "/messages?messageType=Add").await), of(&[2, 0]));
    assert_eq!(ids(&get_json(&app, "/messages?correlationId=c&prefix=counter/a").await), of(&[2]));
    assert_eq!(ids(&get_json(&app, "/messages?overdue=false").await).len(), 4);
    assert!(ids(&get_json(&app, "/messages?overdue=true").await).is_empty(), "a paused actor waits for no capacity");
    let next = get_json(&app, "/messages?limit=1").await["next"].as_str().unwrap().to_owned();
    for bad in ["overdue=1", "messageType=", "correlationId=", &format!("overdue=true&cursor={}", enc(&next))] {
        assert_problem(&get(&app, &format!("/messages?{bad}")).await, 400, pt::BAD_REQUEST);
    }
}

/// `order=desc` lists the newest first, and its cursor goes on in that order.
#[tokio::test(start_paused = true)]
async fn outcomes_are_listed_newest_first_with_order_desc() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let mut sent = Vec::new();
    for _ in 0..3 {
        let id = send_id(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await;
        eventually(async || get_json(&app, &format!("/messages/{id}")).await["status"] == "done").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        sent.push(id);
    }
    let ids = |page: &Value| items(page).iter().map(|o| o["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();

    for oldest_first in ["/outcomes", "/outcomes?order=asc"] {
        assert_eq!(ids(&get_json(&app, oldest_first).await), sent, "{oldest_first}");
    }
    let first = get_json(&app, "/outcomes?order=desc&prefix=counter/a&limit=2").await;
    assert_eq!(ids(&first), [sent[2].clone(), sent[1].clone()]);
    let next = first["next"].as_str().unwrap();
    let second = get_json(&app, &format!("/outcomes?order=desc&prefix=counter/a&limit=2&cursor={next}")).await;
    assert_eq!((ids(&second), &second["next"]), (vec![sent[0].clone()], &Value::Null));

    for bad in ["newest", "DESC", ""] {
        assert_problem(&get(&app, &format!("/outcomes?order={bad}")).await, 400, pt::BAD_REQUEST);
    }
}

/// `address` lists one actor, without those whose longer address a prefix also matches.
#[tokio::test(start_paused = true)]
async fn outcomes_of_one_actor_are_listed_by_its_address() {
    let app = app().await;
    let mut sent = Vec::new();
    for actor in ["a", "ab", "a"] {
        put(&app, &format!("/actors/counter/{actor}"), r#"{"state": {}}"#).await;
        let path = format!("/actors/counter/{actor}/messages");
        let id = send_id(&app, &path, r#"{"type": "Add", "payload": {"n": 1}}"#).await;
        eventually(async || get_json(&app, &format!("/messages/{id}")).await["status"] == "done").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        sent.push(id);
    }
    let ids = |page: &Value| items(page).iter().map(|o| o["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();

    assert_eq!(ids(&get_json(&app, "/outcomes?prefix=counter/a").await), sent);
    assert_eq!(ids(&get_json(&app, "/outcomes?address=counter/a").await), [sent[0].clone(), sent[2].clone()]);
    let first = get_json(&app, "/outcomes?address=counter/a&status=done&order=desc&limit=1").await;
    assert_eq!(ids(&first), [sent[2].clone()]);
    let next = first["next"].as_str().unwrap();
    let second = get_json(&app, &format!("/outcomes?address=counter/a&order=desc&limit=1&cursor={next}")).await;
    assert_eq!((ids(&second), &second["next"]), (vec![sent[0].clone()], &Value::Null));
    assert!(items(&get_json(&app, "/outcomes?address=counter/none").await).is_empty());

    let both = get(&app, "/outcomes?address=counter/a&prefix=counter/").await;
    assert_problem(&both, 400, pt::BAD_REQUEST);
    let detail = both.json()["detail"].as_str().unwrap().to_owned();
    assert!(detail.contains("address and prefix exclude each other"), "{detail}");
    for bad in ["", "counter", "counter/", "Counter/a"] {
        assert_problem(&get(&app, &format!("/outcomes?address={bad}")).await, 400, pt::BAD_REQUEST);
    }
}

/// Scenario: The failed outcomes, and Scenario: The old route. Failed messages are the outcomes of status `failed`;
/// there is no route of their own.
#[tokio::test(start_paused = true)]
async fn failed_messages_are_listed_as_outcomes_and_there_is_no_route_for_failures() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let failed =
        send_id(&app, "/actors/counter/a/messages", r#"{"type": "Fail", "payload": {"reason": "kaput"}}"#).await;
    eventually(async || !items(&get_json(&app, "/outcomes?status=failed").await).is_empty()).await;
    let page = get_json(&app, "/outcomes?status=failed").await;
    assert!(items(&page).iter().any(|o| o["id"] == failed.as_str()), "{page}");
    assert_eq!(get(&app, "/failures").await.status, StatusCode::NOT_FOUND);
}

// ---- lost claims ----

/// A store with the counter type registered (by a node that never starts), and a node that hosts nothing, so that
/// nothing claims a message unless the test does.
async fn send_only() -> (Store, Router) {
    let store = memory_store();
    ActorSystem::builder(store.clone()).host(CounterActor).build().initialize().await.unwrap();
    let app = actor_api(node_with(store.clone(), |b| b).await);
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    (store, app)
}

/// Plays `n` nodes that each claim the due messages of counters and die, each lease running out.
async fn die(store: &Store, n: u32) {
    let lease = Duration::from_secs(30);
    for _ in 0..n {
        let types = BTreeSet::from([TypeName::parse("counter").unwrap()]);
        cicada_test::claim_and_abandon(store, &types, lease, 10).await.unwrap();
        tokio::time::sleep(lease + Duration::from_secs(1)).await;
    }
}

/// claim-limit, Scenario: The view of a message (over HTTP).
#[tokio::test(start_paused = true)]
async fn the_view_of_a_message_has_its_lost_claims() {
    let (store, app) = send_only().await;
    let id = send_id(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await;
    assert_eq!(get_json(&app, &format!("/messages/{id}")).await["message"]["lostClaims"], 0);
    die(&store, 3).await; // the third claim replaced the second; the second replaced the first
    let status = get_json(&app, &format!("/messages/{id}")).await;
    assert_eq!((status["message"]["attempt"].as_u64(), status["message"]["lostClaims"].as_u64()), (Some(3), Some(2)));
    let mailbox = get_json(&app, "/actors/counter/a/mailbox").await;
    assert_eq!(items(&mailbox)[0]["lostClaims"], 2);
}

/// claim-limit, Scenario: The outcome keeps the count (over HTTP).
#[tokio::test(start_paused = true)]
async fn the_outcome_of_a_message_keeps_its_lost_claims() {
    let (store, app) = send_only().await;
    let id = send_id(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await;
    die(&store, 1).await;
    let _hosting = node(store.clone()).await; // claims the message, finds one lost claim, and handles it
    eventually(async || get_json(&app, &format!("/messages/{id}")).await["status"] == "done").await;
    assert_eq!(get_json(&app, &format!("/messages/{id}")).await["message"]["lostClaims"], 1);
    let page = get_json(&app, "/outcomes?status=done").await;
    assert_eq!(items(&page)[0]["message"]["lostClaims"], 1);
}

// ---- GET /stats ----

#[tokio::test(start_paused = true)]
async fn stats_count_actors_and_pending_messages_and_name_the_oldest_due_one() {
    let app = app().await;
    let empty = get_json(&app, "/stats").await;
    let none = json!({
        "actors": 0, "paused": 0, "running": 0, "pending": 0, "due": 0, "oldestDue": null, "failed": 0, "openFailed": 0,
        "types": [],
    });
    assert_eq!(empty, none);
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    put(&app, "/actors/counter/b", r#"{"state": {}}"#).await;
    post(&app, "/actors/counter/b/messages", r#"{"type": "Fail", "payload": {"reason": "boom"}}"#).await;
    eventually(async || items(&get_json(&app, "/outcomes?status=failed").await).len() == 1).await;
    send_id(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}, "delay": "PT1H"}"#).await;
    send_id(&app, "/actors/counter/b/messages", r#"{"type": "Add", "payload": {"n": 1}, "delay": "PT2H"}"#).await;

    let all = get_json(&app, "/stats").await;
    assert_eq!((all["actors"].as_u64(), all["pending"].as_u64()), (Some(2), Some(2)));
    assert_eq!(all["oldestDue"], serde_json::Value::Null, "nothing is due yet");
    assert_eq!(all["failed"], 1);
    let one = get_json(&app, "/stats?prefix=counter/a").await;
    assert_eq!((one["actors"].as_u64(), one["pending"].as_u64()), (Some(1), Some(1)));
    assert_eq!(one["failed"], 0);
    assert_eq!(get_json(&app, "/stats?prefix=other/").await["actors"], 0);
}

#[tokio::test(start_paused = true)]
async fn stats_count_per_type_also_one_that_is_no_longer_registered() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    put(&app, "/actors/ping/a", r#"{"state": {}}"#).await;
    let failed =
        send_id(&app, "/actors/counter/a/messages", r#"{"type": "Fail", "payload": {"reason": "boom"}}"#).await;
    eventually(async || get_json(&app, &format!("/messages/{failed}")).await["status"] == "failed").await;
    assert_eq!(post(&app, "/actors/ping/a/mailbox/pause", "").await.status, StatusCode::NO_CONTENT);
    assert_eq!(delete(&app, "/actors/counter/a").await.status, StatusCode::NO_CONTENT);
    assert_eq!(delete(&app, "/types/counter").await.status, StatusCode::NO_CONTENT);

    let expected = json!([
        {"type": "counter", "actors": 0, "paused": 0, "running": 0, "pending": 0, "due": 0, "oldestDue": null,
         "failed": 1, "openFailed": 1},
        {"type": "ping", "actors": 1, "paused": 1, "running": 0, "pending": 0, "due": 0, "oldestDue": null,
         "failed": 0, "openFailed": 0},
    ]);
    let all = get_json(&app, "/stats").await;
    assert_eq!(all["types"], expected);
    assert_eq!((&all["actors"], &all["paused"], &all["openFailed"]), (&json!(1), &json!(1), &json!(1)));
}

// ---- /types ----

#[tokio::test(start_paused = true)]
async fn delete_a_type_answers_204_404_and_409_while_actors_of_it_exist() {
    let app = app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let in_use = delete(&app, "/types/counter").await;
    assert_problem(&in_use, 409, pt::TYPE_IN_USE);
    assert_eq!(in_use.json()["instance"], "/types/counter");
    assert_eq!(get(&app, "/types/counter").await.status, StatusCode::OK, "an in-use type stays");

    assert_problem(&delete(&app, "/types/nope").await, 404, pt::NO_SUCH_TYPE);
    assert_problem(&delete(&app, "/types/Not%20A%20Name").await, 404, pt::NO_SUCH_TYPE);
    assert_eq!(delete(&app, "/actors/counter/a").await.status, StatusCode::NO_CONTENT);
    assert_eq!(delete(&app, "/types/counter").await.status, StatusCode::NO_CONTENT);
    assert_problem(&get(&app, "/types/counter").await, 404, pt::NO_SUCH_TYPE);
    assert!(items(&get_json(&app, "/types").await).iter().all(|t| t["name"] != "counter"));
    assert_problem(&delete(&app, "/types/counter").await, 404, pt::NO_SUCH_TYPE);
    // The type is gone for creates, too.
    assert_problem(&put(&app, "/actors/counter/b", r#"{"state": {}}"#).await, 404, pt::NO_SUCH_TYPE);
}

/// Scenario: The view of a type, in the list.
#[tokio::test(start_paused = true)]
async fn types_return_the_generated_schemas() {
    let app = app().await;
    let list = get_json(&app, "/types").await;
    let types = items(&list);
    let names: Vec<&Value> = types.iter().map(|t| &t["name"]).collect();
    assert_eq!(names, [&json!("counter"), &json!("ping")]);
    let counter = &types[0];
    let keys: Vec<&str> = counter.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["name", "hash", "state", "messages", "version", "baseVersion", "paused"]);
    assert_eq!((counter["version"].clone(), counter["baseVersion"].clone()), (json!(1), json!(0)), "always written");
    assert!(counter["hash"].as_str().unwrap().starts_with("sha256:"));
    let messages: Vec<&str> = counter["messages"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(messages, ["Add", "Block", "Fail", "Forward", "Spawn"]);
    assert_eq!(counter["messages"]["Add"]["properties"]["n"]["type"], "integer");
    assert_eq!(counter["state"]["type"], "object");
    assert_eq!(types[1]["state"]["type"], "object");

    // The list takes no query parameters; one that is sent is ignored.
    assert_eq!(get_json(&app, "/types?uri=nope/x").await, list);
}

// ---- GET /health and store failures ----

#[tokio::test(start_paused = true)]
async fn health_is_200_and_503_after_the_store_is_closed_as_are_sends() {
    let store = memory_store();
    let system = node(store.clone()).await;
    let node_id = system.node_id().to_string();
    let app = actor_api(system);
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let health = get_json(&app, "/health").await;
    assert_eq!(health, json!({"status": "up", "node": node_id, "state": "STARTED"}));

    store.close().await;
    assert_problem(&get(&app, "/health").await, 503, pt::UNHEALTHY);
    let send = post(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await;
    assert_problem(&send, 503, pt::STORE_UNAVAILABLE);
}

// ---- paths ----

#[tokio::test(start_paused = true)]
async fn percent_encoded_segments_map_to_canonical_actor_addresses() {
    let app = app().await;
    assert_eq!(put(&app, "/actors/counter/a%20b%2Fc%C3%A9", r#"{"state": {}}"#).await.status, StatusCode::CREATED);
    let body = get_json(&app, "/actors/counter/a%20b%2Fc%C3%A9").await;
    assert_eq!(body["address"], "counter/a%20b%2Fc%C3%A9");
    // A colon is part of the name and written as it is; an encoded one reads as the same name.
    assert_eq!(put(&app, "/actors/counter/acme:7", r#"{"state": {}}"#).await.status, StatusCode::CREATED);
    assert_eq!(get_json(&app, "/actors/counter/acme%3A7").await["address"], "counter/acme:7");
    // Non-canonical but equivalent escapes address the same instance.
    assert_eq!(get(&app, "/actors/counter/a%20b%2fc%c3%a9").await.status, StatusCode::OK);
    assert_eq!(get(&app, "/actors/counter/a%20b%2Fc%C3%A9/mailbox").await.status, StatusCode::OK);
    assert_eq!(get_json(&app, "/actors").await["items"], json!(["counter/a%20b%2Fc%C3%A9", "counter/acme:7"]));
    assert_problem(&get(&app, "/actors/counter/a%zz").await, 400, pt::BAD_REQUEST);
}

#[tokio::test(start_paused = true)]
async fn a_key_called_messages_is_the_actor_and_the_next_segment_is_its_mailbox() {
    let app = app().await;
    assert_eq!(put(&app, "/actors/counter/messages", r#"{"state": {}}"#).await.status, StatusCode::CREATED);
    assert_eq!(get_json(&app, "/actors/counter/messages").await["address"], "counter/messages");
    let sent =
        post(&app, "/actors/counter/messages/messages", r#"{"type": "Add", "payload": {"n": 1}, "delay": "PT1H"}"#)
            .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED);
    assert_eq!(items(&get_json(&app, "/actors/counter/messages/mailbox").await).len(), 1);
    assert_eq!(delete(&app, "/actors/counter/messages").await.status, StatusCode::NO_CONTENT);
}

#[tokio::test(start_paused = true)]
async fn the_keys_dot_and_dot_dot_are_refused_and_a_third_path_level_is_not_a_route() {
    let app = app().await;
    for key in ["%2E", "%2E%2E"] {
        let path = format!("/actors/counter/{key}");
        assert_problem(&put(&app, &path, r#"{"state": {}}"#).await, 400, pt::BAD_REQUEST);
    }
    assert_eq!(get(&app, "/actors/a/b/c").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test(start_paused = true)]
async fn errors_carry_the_request_path_as_instance() {
    let app = app().await;
    let response = get(&app, "/actors/counter/zz?x=1").await;
    assert_eq!(response.json()["instance"], "/actors/counter/zz?x=1");
    assert!(response.headers.get(header::WWW_AUTHENTICATE).is_none());
}

#[tokio::test(start_paused = true)]
async fn the_store_outlives_the_router() {
    // The router holds the node; the store stays usable by the host after the router is dropped.
    let store = memory_store();
    let app = actor_api(node(store.clone()).await);
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    drop(app);
    let system = ActorSystem::builder(store).build();
    assert_eq!(system.list_actors("", None, 10).await.unwrap().items.len(), 1);
}

// ---- PUT /types/{name} ----

const COUNTER_SCHEMAS: &str = r#"{"state": {"type": "object", "properties": {"total": {"type": "integer"}}},
    "messages": {"Add": {"type": "object", "properties": {"n": {"type": "integer"}}, "required": ["n"]}}}"#;

/// A started node that hosts nothing, on `store`, behind the full router.
async fn bare(store: Store) -> Router {
    actor_api(node_with(store, |b| b).await)
}

fn no_types(page: &Value) {
    assert!(items(page).is_empty(), "nothing is registered: {page}");
}

/// The hash the server computes for `body` under `name`.
fn hash_of(name: &str, body: &str) -> String {
    let body: Value = serde_json::from_str(body).unwrap();
    let messages = body["messages"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    cicada::contract::Contract::new(TypeName::parse(name).unwrap(), body["state"].clone(), messages).hash().to_owned()
}

/// Scenarios: A registration request, and The registered schemas are used before a handler exists.
#[tokio::test(start_paused = true)]
async fn a_type_registered_over_http_answers_its_view_and_gates_creates_and_sends_without_a_handler() {
    let app = bare(memory_store()).await;
    let reply = put(&app, "/types/counter", COUNTER_SCHEMAS).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.content_type(), "application/json");
    let view = reply.json();
    let keys: Vec<&str> = view.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["name", "hash", "state", "messages", "version", "baseVersion", "paused"]);
    assert_eq!((view["version"].clone(), view["baseVersion"].clone()), (json!(1), json!(0)), "always written");
    assert_eq!(view["name"], "counter");
    assert_eq!(view["hash"], hash_of("counter", COUNTER_SCHEMAS));
    assert_eq!(view["messages"]["Add"]["required"], json!(["n"]));
    assert_eq!(get_json(&app, "/types/counter").await, view);

    let retry = put(&app, "/types/counter", COUNTER_SCHEMAS).await;
    assert_eq!((retry.status, retry.json()), (StatusCode::OK, view));

    assert_problem(&put(&app, "/actors/counter/a", r#"{"state": {"total": "x"}}"#).await, 422, pt::INVALID_STATE);
    assert_eq!(put(&app, "/actors/counter/a", r#"{"state": {"total": 0}}"#).await.status, StatusCode::CREATED);
    let refused = post(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": "x"}}"#).await;
    assert_problem(&refused, 422, pt::INVALID_PAYLOAD);
    let id = send_id(&app, "/actors/counter/a/messages", r#"{"type": "Add", "payload": {"n": 1}}"#).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(get_json(&app, &format!("/messages/{id}")).await["status"], "pending", "it waits for a host");
}

/// ADR 0118: a worker registers the first state with its schemas, and a send to an absent actor is then accepted.
#[tokio::test(start_paused = true)]
async fn a_send_creates_the_absent_actor_of_a_type_registered_with_a_first_state() {
    let app = bare(memory_store()).await;
    let with = |state: &str| format!("{}, \"createOnSend\": {state}}}", COUNTER_SCHEMAS.strip_suffix('}').unwrap());
    let mismatch = put(&app, "/types/counter", &with(r#"{"total": "x"}"#)).await;
    assert_problem(&mismatch, 422, pt::INVALID_CONTRACT);
    let deep = format!("{}1{}", "[".repeat(65), "]".repeat(65));
    assert_problem(
        &put(&app, "/types/counter", &with(&format!(r#"{{"x": {deep}}}"#))).await,
        422,
        pt::INVALID_CONTRACT,
    );
    let view = put(&app, "/types/counter", &with(r#"{"total": 3}"#)).await.json();
    assert_eq!(view["createOnSend"], json!({"total": 3}));
    assert_ne!(view["hash"], hash_of("counter", COUNTER_SCHEMAS), "the first state counts in the hash");
    assert_eq!(get_json(&app, "/types/counter").await, view);

    let add = |n: &str| format!(r#"{{"type": "Add", "payload": {{"n": {n}}}}}"#);
    let refused = post(&app, "/actors/counter/a/messages", &add("\"x\"")).await;
    assert_problem(&refused, 422, pt::INVALID_PAYLOAD);
    let unknown = post(&app, "/actors/counter/a/messages", r#"{"type": "Nope", "payload": {}}"#).await;
    assert_problem(&unknown, 422, pt::UNKNOWN_MESSAGE_TYPE);
    absent(&app, "/actors/counter/a").await;
    assert_eq!(post(&app, "/actors/counter/a/messages", &add("1")).await.status, StatusCode::ACCEPTED);
    assert_eq!(get_json(&app, "/actors/counter/a").await["state"], json!({"total": 3}));

    // `null` is none: the type is as one registered without the field.
    let plain = put(&app, "/types/plain", &with("null")).await.json();
    assert!(plain.get("createOnSend").is_none(), "{plain}");
    assert_eq!(plain["hash"], hash_of("plain", COUNTER_SCHEMAS));
    assert_problem(&post(&app, "/actors/plain/a/messages", &add("1")).await, 404, pt::NO_SUCH_INSTANCE);
}

/// Scenario: A malformed request.
#[tokio::test(start_paused = true)]
async fn a_malformed_registration_is_a_bad_request() {
    let app = bare(memory_store()).await;
    for bad in [
        "",
        "{",
        "[]",
        "5",
        "{}",
        r#"{"state": {}}"#,
        r#"{"messages": {}}"#,
        r#"{"state": {}, "messages": []}"#,
        r#"{"state": {}, "messages": 5}"#,
    ] {
        assert_problem(&put(&app, "/types/counter", bad).await, 400, pt::BAD_REQUEST);
    }
    no_types(&get_json(&app, "/types").await);
}

/// Scenario: Client-supplied identity fields.
#[tokio::test(start_paused = true)]
async fn identity_fields_in_a_registration_are_refused_and_schema_keywords_kept() {
    let app = bare(memory_store()).await;
    for field in ["name", "type", "hash", "contract"] {
        let body = format!(r#"{{"state": {{}}, "messages": {{}}, "{field}": "counter"}}"#);
        let reply = put(&app, "/types/counter", &body).await;
        assert_problem(&reply, 400, pt::BAD_REQUEST);
        assert!(reply.text.contains("unknown field"), "{}", reply.text);
    }
    no_types(&get_json(&app, "/types").await);
    let kept = r#"{"state": {"x-custom": {"keep": true}}, "messages": {"Go": {"unknownKeyword": 1}}}"#;
    let view = put(&app, "/types/counter", kept).await.json();
    assert_eq!(view["state"]["x-custom"], json!({"keep": true}));
    assert_eq!(view["messages"]["Go"]["unknownKeyword"], 1);
}

/// Scenario: An invalid path or contract.
#[tokio::test(start_paused = true)]
async fn an_invalid_name_is_a_bad_request_and_an_invalid_contract_a_422() {
    let app = bare(memory_store()).await;
    assert_problem(&put(&app, "/types/Not%20A%20Name", COUNTER_SCHEMAS).await, 400, pt::BAD_REQUEST);
    let deep = (1..121).fold(json!({}), |inner, _| json!({"not": inner}));
    let long = "m".repeat(201);
    for bad in [
        r#"{"state": null, "messages": {}}"#.to_owned(),
        r#"{"state": {}, "messages": {"Add": 5}}"#.to_owned(),
        r#"{"state": {"title": "a\u0000"}, "messages": {}}"#.to_owned(),
        format!(r#"{{"state": {{}}, "messages": {{"{long}": {{}}}}}}"#),
        json!({"state": deep, "messages": {}}).to_string(),
    ] {
        assert_problem(&put(&app, "/types/counter", &bad).await, 422, pt::INVALID_CONTRACT);
    }
    no_types(&get_json(&app, "/types").await);
}

/// Scenario: A wire conflict.
#[tokio::test(start_paused = true)]
async fn a_different_contract_for_a_registered_name_is_a_409_naming_both_hashes() {
    let app = bare(memory_store()).await;
    let view = put(&app, "/types/counter", COUNTER_SCHEMAS).await.json();
    let other = r#"{"state": {}, "messages": {"Reset": {}}}"#;
    let reply = put(&app, "/types/counter", other).await;
    assert_problem(&reply, 409, pt::CONTRACT_CONFLICT);
    let detail = reply.json()["detail"].as_str().unwrap().to_owned();
    for part in ["counter", view["hash"].as_str().unwrap(), &hash_of("counter", other), "raise VERSION"] {
        assert!(detail.contains(part), "{part}: {detail}");
    }
    assert_eq!(get_json(&app, "/types/counter").await, view);
}

/// The body of `COUNTER_SCHEMAS`-like `schemas` with `fields` added to the envelope.
fn with_fields(schemas: &str, fields: Value) -> String {
    let mut body: Value = serde_json::from_str(schemas).unwrap();
    body.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    body.to_string()
}

/// Requirement: Versions on the HTTP API. Scenario: Register a newer version over HTTP; versions out of bounds are
/// bad requests.
#[tokio::test(start_paused = true)]
async fn a_newer_version_registered_over_http_replaces_the_type_and_an_older_one_is_a_409() {
    let app = bare(memory_store()).await;
    let v1 = put(&app, "/types/counter", COUNTER_SCHEMAS).await.json();
    let other = r#"{"state": {}, "messages": {"Reset": {}}}"#;
    let reply = put(&app, "/types/counter", &with_fields(other, json!({"version": 2}))).await;
    assert_eq!(reply.status, StatusCode::OK, "a replace answers 200: {}", reply.text);
    let v2 = reply.json();
    assert_eq!((v2["version"].clone(), v2["baseVersion"].clone()), (json!(2), json!(0)));
    assert_ne!(v2["hash"], v1["hash"]);
    assert_eq!(v2["messages"], json!({"Reset": {}}));
    assert_eq!(get_json(&app, "/types/counter").await, v2, "GET shows version 2");

    let refused = put(&app, "/types/counter", COUNTER_SCHEMAS).await;
    assert_problem(&refused, 409, pt::CONTRACT_CONFLICT);
    let detail = refused.json()["detail"].as_str().unwrap().to_owned();
    assert!(detail.contains("version 2 is registered"), "{detail}");
    assert_eq!(get_json(&app, "/types/counter").await, v2);

    assert_eq!(post(&app, "/types/counter/pause", "").await.status, StatusCode::NO_CONTENT);
    let based = put(&app, "/types/counter", &with_fields(other, json!({"version": 2, "baseVersion": 1}))).await;
    assert_eq!(based.status, StatusCode::OK, "{}", based.text);
    assert_eq!(based.json()["baseVersion"], 1);
    assert_eq!((&v1["paused"], &based.json()["paused"]), (&json!(false), &json!(true)), "a new contract keeps it");

    for bad in [
        json!({"version": 0}),
        json!({"version": 2147483648_u64}),
        json!({"baseVersion": 2147483648_u64}),
        json!({"version": -1}),
        json!({"version": "2"}),
    ] {
        assert_problem(&put(&app, "/types/counter", &with_fields(other, bad.clone())).await, 400, pt::BAD_REQUEST);
    }
    assert_eq!(get_json(&app, "/types/counter").await["baseVersion"], 1, "nothing changed");
}

/// ADR 0114: a node that replaces contracts says so in the listing and takes any contract of a type it does not host.
#[tokio::test(start_paused = true)]
async fn a_node_that_replaces_contracts_says_so_and_takes_any_contract() {
    let plain = bare(memory_store()).await;
    assert_eq!(get_json(&plain, "/types").await, json!({"items": []}), "another node leaves the field out");

    let app = cicada_axum::actor_api(node_with(memory_store(), |b| b.host(CounterActor).replace_contracts()).await);
    assert_eq!(get_json(&app, "/types").await["replacesContracts"], true);
    let first = r#"{"state": {}, "messages": {"Go": {}}, "version": 2}"#;
    put(&app, "/types/elsewhere", first).await.json();
    let changed = r#"{"state": {}, "messages": {"Stay": {}}}"#;
    let reply = put(&app, "/types/elsewhere", changed).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(get_json(&app, "/types/elsewhere").await["hash"], hash_of("elsewhere", changed));

    let own = put(&app, "/types/counter", changed).await;
    assert_problem(&own, 409, pt::CONTRACT_CONFLICT);
    let detail = own.json()["detail"].as_str().unwrap().to_owned();
    assert!(detail.starts_with("This node hosts type counter with another contract"), "{detail}");
}

/// Scenario: Existing body and store errors.
#[tokio::test(start_paused = true)]
async fn a_registration_above_the_body_limit_is_a_413_and_one_after_the_close_a_503() {
    let store = memory_store();
    let small = cicada_axum::actor_api_with(
        node_with(store.clone(), |b| b).await,
        cicada_axum::ApiConfig { max_request_body_bytes: 100, ..Default::default() },
    );
    let big = format!(r#"{{"state": {{"title": "{}"}}, "messages": {{}}}}"#, "x".repeat(200));
    assert_problem(&put(&small, "/types/counter", &big).await, 413, pt::REQUEST_TOO_LARGE);
    no_types(&get_json(&small, "/types").await);

    let app = bare(store.clone()).await;
    store.close().await;
    assert_problem(&put(&app, "/types/counter", COUNTER_SCHEMAS).await, 503, pt::STORE_UNAVAILABLE);
}

/// Scenario: Read-only mounting.
#[tokio::test(start_paused = true)]
async fn the_read_router_answers_405_to_a_registration() {
    let system = node_with(memory_store(), |b| b).await;
    let read = cicada_axum::actor_api_read(system.clone());
    let reply = put(&read, "/types/counter", COUNTER_SCHEMAS).await;
    assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED, "the router's ordinary 405");
    assert_eq!(reply.headers[header::ALLOW], "GET,HEAD");
    assert!(system.types().await.unwrap().is_empty());
}

/// Scenario: A peer replaces descriptions after deletion, over HTTP: both routers answer the new descriptions.
#[tokio::test(start_paused = true)]
async fn after_a_peer_registers_again_every_router_serves_the_new_descriptions() {
    let store = memory_store();
    let (a, b) = (bare(store.clone()).await, bare(store.clone()).await);
    let described = |text: &str| format!(r#"{{"state": {{"description": "{text}"}}, "messages": {{}}}}"#);
    put(&a, "/types/counter", &described("A")).await;
    assert_eq!(get_json(&a, "/types/counter").await["state"]["description"], "A");
    assert_eq!(get_json(&b, "/types").await["items"][0]["state"]["description"], "A");

    assert_eq!(delete(&b, "/types/counter").await.status, StatusCode::NO_CONTENT);
    assert_eq!(put(&b, "/types/counter", &described("B")).await.json()["state"]["description"], "B");

    for app in [&a, &b] {
        assert_eq!(get_json(app, "/types/counter").await["state"]["description"], "B");
        assert_eq!(get_json(app, "/types").await["items"][0]["state"]["description"], "B");
        assert_eq!(put(app, "/types/counter", &described("A")).await.json()["state"]["description"], "B");
    }
}

/// Scenario: The accepted schema depth boundary, in the responses: the views of 120-level schemas parse.
#[tokio::test(start_paused = true)]
async fn the_views_of_schemas_at_the_depth_bound_parse() {
    let app = bare(memory_store()).await;
    let deep = (1..120).fold(json!({}), |inner, _| json!({"not": inner}));
    let body = json!({"state": deep, "messages": {"Go": deep}}).to_string();
    let reply = put(&app, "/types/deep", &body).await;
    assert_eq!(reply.status, StatusCode::OK);
    for text in [reply.text, get(&app, "/types/deep").await.text, get(&app, "/types").await.text] {
        let parsed: Value = serde_json::from_str(&text).expect("within the parser's 128 levels");
        assert!(parsed.is_object());
    }
}
