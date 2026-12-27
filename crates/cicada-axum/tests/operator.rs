//! The operator routes of the HTTP contract: nodes, running turns, the mailbox, and message and bulk actions.

mod common;

use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;
use cicada::api::problem_types as pt;
use cicada::runtime::NodeConfig;
use cicada_axum::{ApiConfig, ApiRoutes, actor_api, actor_api_documenting, actor_api_read, actor_api_with};
use common::*;
use serde_json::json;

async fn system_and_app() -> (cicada::ActorSystem, Router) {
    let system = node(memory_store()).await;
    (system.clone(), actor_api(system))
}

async fn add(app: &Router, actor: &str, delay: &str) -> String {
    send_id(
        app,
        &format!("/actors/counter/{actor}/messages"),
        &format!(r#"{{"type": "Add", "payload": {{"n": 1}}, "delay": "{delay}"}}"#),
    )
    .await
}

async fn block(app: &Router, actor: &str, gate: &str) -> String {
    let id = send_id(
        app,
        &format!("/actors/counter/{actor}/messages"),
        &format!(r#"{{"type": "Block", "payload": {{"gate": "{gate}"}}}}"#),
    )
    .await;
    eventually(async || get_json(app, &format!("/messages/{id}")).await["status"] == "running").await;
    id
}

// ---- nodes ----

#[tokio::test(start_paused = true)]
async fn nodes_lists_this_node_alive_and_a_detail_lists_its_running_turns() {
    let (system, app) = system_and_app().await;
    let node_id = system.node_id().to_string();
    let listed = eventually_json(&app, "/nodes", |v| !v["items"].as_array().unwrap().is_empty()).await;
    assert_eq!(listed["items"][0]["id"], node_id.as_str());
    assert_eq!(listed["items"][0]["status"], "alive");
    assert_eq!(listed["items"][0]["hosted"], json!(["counter", "ping"]));
    assert_eq!(listed["items"][0]["runningTurns"], 0);
    assert!(listed["items"][0]["lastSeen"].is_string() && listed["items"][0]["startedAt"].is_string());

    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let gate = unique();
    let running = block(&app, "a", &gate).await;

    let detail = get_json(&app, &format!("/nodes/{node_id}")).await;
    assert_eq!(detail["id"], node_id.as_str());
    assert_eq!(detail["status"], "alive");
    assert_eq!(detail["runningTurns"], 1);
    assert_eq!(detail["turns"][0]["actor"], "counter/a");
    assert_eq!(detail["turns"][0]["messageId"], running.as_str());
    assert_eq!(detail["turns"][0]["cancelRequested"], false);

    assert_problem(&get(&app, "/nodes/nope").await, 404, pt::NO_SUCH_NODE);
    gates::open(&gate);
}

/// Scenario: New and old HTTP shapes.
#[tokio::test(start_paused = true)]
async fn both_node_routes_carry_the_details_and_leave_out_absent_ones() {
    let config = NodeConfig { label: Some(" billing 🦀 ".into()), ..polling(Duration::from_millis(50)) };
    let system = node_with(memory_store(), |b| b.config(config).host(CounterActor)).await;
    let app = actor_api(system.clone());
    let node_id = system.node_id().to_string();
    let listed = eventually_json(&app, "/nodes", |v| !v["items"].as_array().unwrap().is_empty()).await;
    let detail = get_json(&app, &format!("/nodes/{node_id}")).await;
    for view in [&listed["items"][0], &detail] {
        assert_eq!(view["label"], " billing 🦀 ");
        assert_eq!(view["cicadaVersion"], cicada_version());
        assert_eq!(view["settings"], get_json(&app, "/node").await["settings"], "what the node says of itself");
        // The OS's host name, or none when its lookup gives none.
        assert!(view["hostname"].is_string() || view.get("hostname").is_none(), "{view}");
    }
    assert_eq!(detail["turns"], json!([]), "the flattened detail keeps its turns");

    // A node without a label: the field is left out, not null.
    let (_, unlabelled) = system_and_app().await;
    let listed = eventually_json(&unlabelled, "/nodes", |v| !v["items"].as_array().unwrap().is_empty()).await;
    assert!(listed["items"][0].get("label").is_none(), "{listed}");
}

/// `GET /node` reads no store: it answers while the store is away, when `GET /health` and `GET /nodes` do not.
#[tokio::test(start_paused = true)]
async fn the_serving_node_answers_also_while_the_store_is_away() {
    let store = memory_store();
    let config = NodeConfig { label: Some("web".into()), concurrency: 3, max_lost_claims: None, ..Default::default() };
    let system = node_with(store.clone(), |b| b.config(config).host(CounterActor).replace_contracts()).await;
    let app = actor_api_with(system.clone(), ApiConfig { app_version: Some("shop 1.4".into()), ..Default::default() });
    let before = get_json(&app, "/node").await;
    store.close().await;
    assert_eq!(get(&app, "/health").await.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_problem(&get(&app, "/nodes").await, 503, pt::STORE_UNAVAILABLE);
    let mut view = get_json(&app, "/node").await;
    assert_eq!(view, before);
    let operations = view.as_object_mut().unwrap().shift_remove("operations").unwrap();
    assert_eq!(
        view,
        json!({
            "id": system.node_id().as_str(),
            "state": "STARTED",
            "cicadaVersion": cicada_version(),
            "appVersion": "shop 1.4",
            "label": "web",
            "dev": true,
            "projections": [],
            "maxRequestBodyBytes": 1 << 20,
            "settings": {
                "store": "memory",
                "concurrency": 3,
                "leaseTtl": "PT30S",
                "heartbeatInterval": "PT10S",
                "defaultMaxTurn": "PT15M",
                "maxLostClaims": null,
                "outcomeRetention": "PT168H",
                "shutdownGracePeriod": "PT30S",
            },
            "caller": {"auth": "host", "scopes": [], "name": null},
        })
    );
    let operations: Vec<&str> = operations.as_array().unwrap().iter().map(|id| id.as_str().unwrap()).collect();
    assert!(operations.is_sorted(), "{operations:?}");
    assert!(operations.contains(&"getServingNode") && operations.contains(&"sendMessage"), "{operations:?}");
    assert!(!operations.contains(&"startFlowRun"), "this host merges no routes of flow runs");
}

/// The node lists the operations of its own document: a router that only reads has none that write, and the routes that
/// a host merges are there with their ids.
#[tokio::test(start_paused = true)]
async fn the_serving_node_lists_the_operations_of_its_document() {
    let system = node(memory_store()).await;
    let read = get_json(&actor_api_read(system.clone()), "/node").await;
    let read: Vec<&str> = read["operations"].as_array().unwrap().iter().map(|id| id.as_str().unwrap()).collect();
    assert!(read.contains(&"getServingNode") && !read.contains(&"sendMessage"), "{read:?}");

    let document = json!({"paths": {"/reports": {"get": {"operationId": "aReport"}, "put": {}}}});
    let others = [ApiRoutes::new(Router::new(), document)];
    let app = Router::from(actor_api_documenting(system, ApiConfig::default(), &others).unwrap());
    let (view, served) = (get_json(&app, "/node").await, get_json(&app, "/openapi.json").await);
    let items = served["paths"].as_object().unwrap().values().flat_map(|item| item.as_object().unwrap().values());
    let mut ids: Vec<&str> = items.filter_map(|operation| operation["operationId"].as_str()).collect();
    ids.sort_unstable();
    assert_eq!(view["operations"], json!(ids));
    assert!(ids.contains(&"aReport"));
}

/// The version of the `cicada` crate, which the node reports.
fn cicada_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

async fn eventually_json(app: &Router, uri: &str, ok: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    for _ in 0..500 {
        let value = get_json(app, uri).await;
        if ok(&value) {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{uri} never matched");
}

// ---- turns ----

#[tokio::test(start_paused = true)]
async fn turns_lists_running_turns_filtered_and_one_actors_turn_can_be_read_and_cancelled() {
    let (_system, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    put(&app, "/actors/counter/b", r#"{"state": {}}"#).await;
    let gate = unique();
    let running = block(&app, "a", &gate).await;
    let other = block(&app, "b", &gate).await;

    let all = get_json(&app, "/turns").await;
    assert_eq!(items(&all).len(), 2);
    assert_eq!(items(&get_json(&app, "/turns?prefix=counter/a").await).len(), 1);
    assert_eq!(items(&get_json(&app, "/turns?limit=1").await).len(), 1);
    let turn = get_json(&app, "/actors/counter/a/turn").await;
    assert_eq!(turn["actor"], "counter/a");
    assert_eq!(turn["messageId"], running.as_str());
    let node = turn["node"].as_str().unwrap().to_owned();
    assert_eq!(items(&get_json(&app, &format!("/turns?node={node}")).await).len(), 2);
    assert_eq!(items(&get_json(&app, "/turns?node=nope").await).len(), 0);

    assert_problem(&get(&app, "/actors/counter/nope/turn").await, 404, pt::NO_RUNNING_TURN);
    assert_problem(&post(&app, "/actors/counter/nope/turn/cancel", "").await, 404, pt::NO_RUNNING_TURN);

    let cancel = post(&app, "/actors/counter/a/turn/cancel", "").await;
    assert_eq!(cancel.status, StatusCode::ACCEPTED);
    assert!(cancel.text.is_empty());
    assert_eq!(get_json(&app, "/actors/counter/a/turn").await["cancelRequested"], true);
    eventually(async || get_json(&app, &format!("/messages/{running}")).await["status"] == "cancelled").await;
    assert_problem(&get(&app, "/actors/counter/a/turn").await, 404, pt::NO_RUNNING_TURN);
    assert_eq!(get_json(&app, &format!("/messages/{other}")).await["status"], "running");
    gates::open(&gate);
}

// ---- mailbox ----

#[tokio::test(start_paused = true)]
async fn the_mailbox_marks_running_and_can_be_paused_resumed_and_purged() {
    let (_system, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    assert_eq!(get_json(&app, "/actors/counter/a").await["paused"], false);

    assert_problem(&post(&app, "/actors/counter/nope/mailbox/pause", "").await, 404, pt::NO_SUCH_INSTANCE);
    assert_problem(&post(&app, "/actors/counter/nope/mailbox/resume", "").await, 404, pt::NO_SUCH_INSTANCE);
    assert_problem(&post(&app, "/actors/counter/nope/mailbox/purge", "").await, 404, pt::NO_SUCH_INSTANCE);

    let gate = unique();
    let running = block(&app, "a", &gate).await;
    let waiting = add(&app, "a", "PT0S").await;
    let page = get_json(&app, "/actors/counter/a/mailbox").await;
    assert_eq!(items(&page)[0]["id"], running.as_str());
    assert_eq!(items(&page)[0]["state"], "running");
    assert_eq!(items(&page)[1]["id"], waiting.as_str());
    assert_eq!(items(&page)[1]["state"], "pending");

    assert_eq!(post(&app, "/actors/counter/a/mailbox/pause", "").await.status, StatusCode::NO_CONTENT);
    assert_eq!(get_json(&app, "/actors/counter/a").await["paused"], true);
    gates::open(&gate);
    eventually(async || get_json(&app, &format!("/messages/{running}")).await["status"] == "done").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(get_json(&app, &format!("/messages/{waiting}")).await["status"], "pending", "paused: no new turn");

    let purged = post(&app, "/actors/counter/a/mailbox/purge", "").await;
    assert_eq!(purged.status, StatusCode::OK);
    assert_eq!(purged.json(), json!({"purged": 1}));
    assert_eq!(get_json(&app, &format!("/messages/{waiting}")).await["status"], "purged");
    assert!(items(&get_json(&app, "/actors/counter/a/mailbox").await).is_empty());
    assert_eq!(get_json(&app, "/actors/counter/a").await["version"], 0, "the actor stays");

    assert_eq!(post(&app, "/actors/counter/a/mailbox/resume", "").await.status, StatusCode::NO_CONTENT);
    assert_eq!(get_json(&app, "/actors/counter/a").await["paused"], false);
    let next = add(&app, "a", "PT0S").await;
    eventually(async || get_json(&app, &format!("/messages/{next}")).await["status"] == "done").await;
}

#[tokio::test(start_paused = true)]
async fn the_old_mailbox_listing_is_gone() {
    let (_, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    assert_eq!(get(&app, "/actors/counter/a/messages").await.status, StatusCode::METHOD_NOT_ALLOWED);
}

// ---- message actions ----

#[tokio::test(start_paused = true)]
async fn retry_answers_202_with_a_new_message_and_the_refusals() {
    let (_, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let body = r#"{"type": "Fail", "payload": {"reason": "no"}, "correlationId": "corr"}"#;
    let failed = send_id(&app, "/actors/counter/a/messages", body).await;
    eventually(async || get_json(&app, &format!("/messages/{failed}")).await["status"] == "failed").await;

    let retried = post(&app, &format!("/messages/{failed}/retry"), "").await;
    assert_eq!(retried.status, StatusCode::ACCEPTED, "{}", retried.text);
    let new_id = retried.json()["id"].as_str().unwrap().to_owned();
    assert_ne!(new_id, failed);
    let status = get_json(&app, &format!("/messages/{new_id}")).await;
    assert_eq!(status["message"]["causedBy"], failed.as_str());
    assert_eq!(status["message"]["correlationId"], "corr");

    let pending = add(&app, "a", "PT1H").await;
    assert_problem(&post(&app, &format!("/messages/{pending}/retry"), "").await, 409, pt::MESSAGE_NOT_RETRYABLE);
    let done = add(&app, "a", "PT0S").await;
    eventually(async || get_json(&app, &format!("/messages/{done}")).await["status"] == "done").await;
    assert_problem(&post(&app, &format!("/messages/{done}/retry"), "").await, 409, pt::MESSAGE_NOT_RETRYABLE);
    assert_problem(&post(&app, &format!("/messages/{}/retry", unique()), "").await, 404, pt::NO_SUCH_MESSAGE);

    assert_eq!(delete(&app, "/actors/counter/a").await.status, StatusCode::NO_CONTENT);
    assert_problem(&post(&app, &format!("/messages/{failed}/retry"), "").await, 404, pt::NO_SUCH_INSTANCE);
}

/// The sender of a message is the actor whose turn sent it. A message over HTTP has none, and no field for one, and a
/// retry keeps it so, whatever its body says.
#[tokio::test(start_paused = true)]
async fn a_message_over_http_cannot_name_a_sender_also_not_through_a_retry() {
    let (_, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let forged = r#"{"type": "Fail", "payload": {"reason": "no"}, "from": "counter/b"}"#;
    assert_problem(&post(&app, "/actors/counter/a/messages", forged).await, 400, pt::BAD_REQUEST);
    let failed = send_id(&app, "/actors/counter/a/messages", r#"{"type": "Fail", "payload": {"reason": "no"}}"#).await;
    eventually(async || get_json(&app, &format!("/messages/{failed}")).await["status"] == "failed").await;

    let copy = post(&app, &format!("/messages/{failed}/retry"), r#"{"from": "counter/b"}"#).await;
    let view = get_json(&app, &format!("/messages/{}", copy.json()["id"].as_str().unwrap())).await;
    assert_eq!((&view["message"]["causedBy"], &view["message"]["from"]), (&json!(failed), &json!(null)));
    let bulk = json!({"ids": [failed], "from": "counter/b"}).to_string();
    assert_problem(&post(&app, "/messages/bulk-retry", &bulk).await, 400, pt::BAD_REQUEST);
}

#[tokio::test(start_paused = true)]
async fn deliver_now_answers_200_with_the_message_and_409_for_running_or_finished() {
    let (_, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let later = add(&app, "a", "PT1H").await;
    let reply = post(&app, &format!("/messages/{later}/deliver-now"), "").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json()["id"], later.as_str());
    eventually(async || get_json(&app, &format!("/messages/{later}")).await["status"] == "done").await;
    assert_problem(&post(&app, &format!("/messages/{later}/deliver-now"), "").await, 409, pt::MESSAGE_FINISHED);
    assert_problem(&post(&app, &format!("/messages/{}/deliver-now", unique()), "").await, 404, pt::NO_SUCH_MESSAGE);
    let gate = unique();
    let running = block(&app, "a", &gate).await;
    assert_problem(&post(&app, &format!("/messages/{running}/deliver-now"), "").await, 409, pt::MESSAGE_RUNNING);
    gates::open(&gate);
}

#[tokio::test(start_paused = true)]
async fn delete_of_a_message_is_gone_and_cancel_is_a_post() {
    let (_, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let later = add(&app, "a", "PT1H").await;
    assert_eq!(delete(&app, &format!("/messages/{later}")).await.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(post(&app, &format!("/messages/{later}/cancel"), "").await.status, StatusCode::NO_CONTENT);
}

// ---- bulk actions ----

#[tokio::test(start_paused = true)]
async fn bulk_cancel_by_filter_or_ids_answers_affected_and_more() {
    let (_, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let ids = [add(&app, "a", "PT1H").await, add(&app, "a", "PT1H").await];

    let by_ids = post(&app, "/messages/bulk-cancel", &json!({"ids": [ids[0].clone()]}).to_string()).await;
    assert_eq!(by_ids.status, StatusCode::OK, "{}", by_ids.text);
    assert_eq!(by_ids.json(), json!({"affected": 1, "more": false}));

    let by_filter = post(&app, "/messages/bulk-cancel", r#"{"prefix": "counter/", "messageType": "Add"}"#).await;
    assert_eq!(by_filter.json(), json!({"affected": 1, "more": false}));
    assert!(items(&get_json(&app, "/actors/counter/a/mailbox").await).is_empty());
}

/// By prefix, labels and address, and the way to remove a type that still has actors.
#[tokio::test(start_paused = true)]
async fn many_actors_are_paused_resumed_and_deleted_and_then_their_type_is_removed() {
    let (system, app) = system_and_app().await;
    for (key, team) in [("a", "red"), ("b", "blue"), ("c", "red")] {
        put(&app, &format!("/actors/counter/{key}"), &json!({"state": {}, "labels": {"team": team}}).to_string()).await;
    }
    let act = async |action: &str, body: serde_json::Value| {
        let reply = post(&app, &format!("/actors/bulk-{action}"), &body.to_string()).await;
        assert_eq!(reply.status, StatusCode::OK, "{action} {body}: {}", reply.text);
        let answer = reply.json();
        assert_eq!(answer["more"], false);
        answer["affected"].as_u64().unwrap()
    };
    assert_eq!(act("pause", json!({"prefix": "counter/", "labels": {"team": "red"}})).await, 2);
    assert_eq!(act("pause", json!({"prefix": "counter/"})).await, 1, "the others were paused");
    assert_eq!(act("resume", json!({"labels": {"team": "red"}})).await, 2);
    assert_eq!(act("resume", json!({"addresses": ["counter/b", "counter/a", "counter/none"]})).await, 1);
    assert_eq!(act("delete", json!({"addresses": ["counter/a", "counter/none"]})).await, 1);
    assert_problem(&delete(&app, "/types/counter").await, 409, pt::TYPE_IN_USE);
    assert_eq!(act("delete", json!({"prefix": "counter/"})).await, 2);
    assert_eq!(delete(&app, "/types/counter").await.status, StatusCode::NO_CONTENT);
    assert!(system.list_actors("", None, 10).await.unwrap().items.is_empty());
}

/// Every form of an empty or missing selection: a script that lost a value must not pause or delete everything.
#[tokio::test(start_paused = true)]
async fn a_bulk_action_on_actors_refuses_an_empty_or_missing_selection() {
    let (system, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let too_many: Vec<String> = (0..1001).map(|i| format!("counter/{i}")).collect();
    let too_many = json!({"addresses": too_many}).to_string();
    for action in ["pause", "resume", "delete"] {
        for bad in [
            "",
            "null",
            "{}",
            r#"{"prefix": ""}"#,
            r#"{"prefix": null}"#,
            r#"{"labels": {}}"#,
            r#"{"labels": null}"#,
            r#"{"addresses": []}"#,
            r#"{"addresses": null}"#,
            r#"{"prefix": "counter/", "labels": null}"#,
            r#"{"prefix": null, "labels": {"team": "red"}}"#,
            r#"{"addresses": ["counter/a"], "labels": null}"#,
            r#"{"prefix": "", "labels": {"team": "red"}}"#,
            r#"{"prefix": "counter/", "labels": {}}"#,
            r#"{"prefix": "counter/", "labels": {"team": ""}}"#,
            r#"{"addresses": ["counter/a"], "prefix": "counter/"}"#,
            r#"{"addresses": ["counter/"]}"#,
            r#"{"addresses": [""]}"#,
            r#"{"ids": ["counter/a"]}"#,
            r#"{"prefix": "counter/", "paused": true}"#,
            too_many.as_str(),
        ] {
            let reply = post(&app, &format!("/actors/bulk-{action}"), bad).await;
            assert_problem(&reply, 400, pt::BAD_REQUEST);
        }
    }
    let kept = system.get_actor(&"counter/a".parse().unwrap()).await.unwrap().expect("not deleted");
    assert!(!kept.paused);
}

#[tokio::test(start_paused = true)]
async fn bulk_bodies_need_exactly_ids_or_a_filter() {
    let (_, app) = system_and_app().await;
    for bad in
        ["", "{}", r#"{"ids": ["x"], "prefix": "p"}"#, r#"{"ids": ["x"], "messageType": "T"}"#, r#"{"unknown": 1}"#]
    {
        assert_problem(&post(&app, "/messages/bulk-cancel", bad).await, 400, pt::BAD_REQUEST);
        assert_problem(&post(&app, "/messages/bulk-retry", bad).await, 400, pt::BAD_REQUEST);
        assert_problem(&post(&app, "/messages/bulk-dismiss", bad).await, 400, pt::BAD_REQUEST);
    }
    // What `GET /outcomes` refuses, these refuse: no filter is left out.
    for bad in [
        r#"{"address": "counter/a", "prefix": "counter/"}"#,
        r#"{"address": "no-address"}"#,
        r#"{"messageType": ""}"#,
        r#"{"errorContains": ""}"#,
        r#"{"since": "yesterday"}"#,
        r#"{"ids": ["x"], "address": "counter/a"}"#,
        r#"{"ids": ["x"], "errorContains": "e"}"#,
        r#"{"ids": ["x"], "since": "2026-01-01T00:00:00Z"}"#,
        r#"{"ids": ["x"], "until": "2026-01-01T00:00:00Z"}"#,
    ] {
        assert_problem(&post(&app, "/messages/bulk-retry", bad).await, 400, pt::BAD_REQUEST);
        assert_problem(&post(&app, "/messages/bulk-dismiss", bad).await, 400, pt::BAD_REQUEST);
    }
    let ids: Vec<String> = (0..1001).map(|i| format!("m{i}")).collect();
    for path in ["/messages/bulk-cancel", "/messages/bulk-retry", "/messages/bulk-dismiss"] {
        assert_problem(&post(&app, path, &json!({"ids": ids}).to_string()).await, 400, pt::BAD_REQUEST);
    }
}

#[tokio::test(start_paused = true)]
async fn bulk_retry_skips_ineligible_messages_without_counting_them() {
    let (_, app) = system_and_app().await;
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    let failed = send_id(&app, "/actors/counter/a/messages", r#"{"type": "Fail", "payload": {"reason": "no"}}"#).await;
    eventually(async || get_json(&app, &format!("/messages/{failed}")).await["status"] == "failed").await;
    let pending = add(&app, "a", "PT1H").await;

    let reply = post(&app, "/messages/bulk-retry", &json!({"ids": [failed, pending]}).to_string()).await;
    assert_eq!(reply.json(), json!({"affected": 1, "more": false}));
    let by_filter = post(&app, "/messages/bulk-retry", r#"{"prefix": "counter/"}"#).await;
    assert_eq!(by_filter.json(), json!({"affected": 0, "more": false}), "already retried");
}

/// The filters of `GET /outcomes` in the body, one by one: the list with them is the dry run. A dismissal takes the
/// failure from the open ones, and only its id sends it again.
#[tokio::test(start_paused = true)]
async fn bulk_retry_and_dismiss_take_the_filters_of_the_list_and_what_it_shows() {
    let (_, app) = system_and_app().await;
    let mut ids = Vec::new();
    for (actor, reason) in [("a", "card refused"), ("ab", "card refused"), ("ab", "timeout"), ("b", "timeout")] {
        put(&app, &format!("/actors/counter/{actor}"), r#"{"state": {}}"#).await;
        let fail = json!({"type": "Fail", "payload": {"reason": reason}}).to_string();
        let id = send_id(&app, &format!("/actors/counter/{actor}/messages"), &fail).await;
        eventually(async || get_json(&app, &format!("/messages/{id}")).await["status"] == "failed").await;
        ids.push(id);
        tokio::time::advance(Duration::from_secs(1)).await;
    }
    let listed = async |filter: &str| -> Vec<String> {
        let page = get_json(&app, &format!("/outcomes?status=failed&handled=false{filter}")).await;
        items(&page).iter().map(|o| o["id"].as_str().unwrap().to_owned()).collect()
    };
    let bulk = async |action: &str, body: serde_json::Value| {
        let reply = post(&app, &format!("/messages/bulk-{action}"), &body.to_string()).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        reply.json()["affected"].as_u64().unwrap()
    };
    assert_eq!(listed("&errorContains=timeout&prefix=counter/a").await, [ids[2].as_str()]);
    assert_eq!(bulk("dismiss", json!({"errorContains": "timeout", "prefix": "counter/a"})).await, 1);
    let dismissed = get_json(&app, &format!("/messages/{}", ids[2])).await;
    assert!(dismissed["dismissedAt"].is_string(), "{dismissed}");
    assert_eq!(listed("").await, [ids[0].as_str(), &ids[1], &ids[3]]);

    let last = get_json(&app, &format!("/messages/{}", ids[3])).await["finishedAt"].as_str().unwrap().to_owned();
    assert_eq!(listed(&format!("&address=counter/ab&until={last}")).await, [ids[1].as_str()]);
    assert_eq!(bulk("dismiss", json!({"address": "counter/ab", "until": last, "messageType": "Fail"})).await, 1);
    assert_eq!(bulk("retry", json!({"address": "counter/ab"})).await, 0, "a filter skips what was dismissed");
    assert_eq!(bulk("retry", json!({"since": last})).await, 1);
    assert!(get_json(&app, &format!("/messages/{}", ids[3])).await["retriedBy"].is_string());
    assert_eq!(bulk("retry", json!({"ids": [ids[1], ids[2]]})).await, 2, "their ids send them again");
    assert_eq!(bulk("dismiss", json!({"ids": [ids[2], ids[0], "nobody"]})).await, 1, "each once, and none unknown");
}

/// A value `levels` deep: a chain of arrays around a number, built without recursion.
fn nested(levels: usize) -> serde_json::Value {
    (0..levels).fold(json!(1), |inner, _| serde_json::Value::Array(vec![inner]))
}

/// Scenario: A retried notification at the limit (value-depth). A message with a payload of 64 levels fails; the store
/// writes its `Failed` one level deeper, 65, and the watcher fails that too. A retry of the notification would write a
/// message beyond the limit: `409`, and nothing is written.
#[tokio::test(start_paused = true)]
async fn a_retry_of_a_notification_beyond_the_depth_limit_is_not_retryable() {
    let system = node_with(memory_store(), |b| b.host(CounterActor).host(WatcherActor)).await;
    let app = actor_api(system);
    put(&app, "/actors/counter/a", r#"{"state": {}}"#).await;
    put(&app, "/actors/watcher/w", r#"{"state": {"refuse": true}}"#).await;
    assert_eq!(put(&app, "/watches", r#"{"target": "counter/a", "watcher": "watcher/w"}"#).await.status, 201);
    // `extra` is no field of `Fail`, which neither the schema nor the decoder refuses: a payload 64 levels deep.
    let body = json!({"type": "Fail", "payload": {"reason": "no", "extra": nested(63)}}).to_string();
    let failed = send_id(&app, "/actors/counter/a/messages", &body).await;
    let page = eventually_json(&app, "/outcomes?status=failed&prefix=watcher/", |v| !items(v).is_empty()).await;
    let notification = items(&page)[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(items(&page)[0]["message"]["payload"]["messageId"], failed.as_str());

    let reply = post(&app, &format!("/messages/{notification}/retry"), "").await;
    assert_problem(&reply, 409, pt::MESSAGE_NOT_RETRYABLE);
    let detail = format!("Message {notification} cannot be retried: The payload is nested deeper than 64 levels");
    assert_eq!(reply.json()["detail"], detail.as_str());
    let caused = get_json(&app, &format!("/messages/{notification}/caused")).await;
    assert!(items(&caused).is_empty(), "nothing is written");
    let retried = post(&app, &format!("/messages/{failed}/retry"), "").await;
    assert_eq!(retried.status, StatusCode::ACCEPTED, "the failed message itself is within the limit");
}

#[tokio::test(start_paused = true)]
async fn the_read_router_serves_the_read_routes() {
    let system = node(memory_store()).await;
    let app = actor_api_read(system);
    eventually_json(&app, "/nodes", |v| !v["items"].as_array().unwrap().is_empty()).await;
    assert!(items(&get_json(&app, "/turns").await).is_empty());
}
