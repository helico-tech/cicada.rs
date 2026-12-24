//! `HttpActorApi` (ADR 0088): the actor API of start-up code over HTTP, through `&dyn ActorApi`, against
//! `cicada_axum::actor_api()` over a `TestActors` node on a socket, and against a fake router for the statuses a real
//! node does not give.

mod common;

use std::collections::BTreeSet;

use axum::Router;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use cicada::api::problem_types as pt;
use cicada::prelude::*;
use cicada::runtime::{Worker, WorkerConfig};
use cicada::store::NodeId;
use cicada::{ActorApi, ActorApiError, ActorCalls, WatchTarget};
use cicada_axum::actor_api;
use cicada_client::{ActorClient, HttpActorApi};
use cicada_test::TestActors;
use common::*;
use serde_json::{Value, json};

/// A client as `cicada-app` builds a worker's: no redirects.
fn client(base: &str) -> ActorClient {
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    ActorClient::with_client(base, http).retry_delay(std::time::Duration::from_millis(10))
}

/// The actor API of a worker `w-1` hosting the account and the watcher, through `client`.
fn api_of(client: ActorClient) -> HttpActorApi {
    let config = WorkerConfig { worker_id: NodeId::new("w-1").unwrap(), ..WorkerConfig::default() };
    let worker = Worker::builder(client.clone()).config(config).host(AccountActor).host(WatcherActor).build();
    HttpActorApi::new(client, &worker)
}

/// A node that hosts the account and the watcher, served on a socket, and its actor API over HTTP.
async fn served() -> (TestActors, HttpActorApi) {
    let test = TestActors::builder().with(|node| node.host(AccountActor).host(WatcherActor)).build().await.unwrap();
    let base = serve(actor_api(test.system().clone())).await;
    (test, api_of(client(&base)))
}

/// A port of the loopback address that nothing listens on.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn with_id(id: &str) -> SendOptions {
    SendOptions { id: Some(cicada::store::MessageId::new(id).unwrap()), ..SendOptions::default() }
}

fn kind(result: &Result<impl std::fmt::Debug, ActorApiError>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(ActorApiError::NoSuchType(_)) => "noSuchType",
        Err(ActorApiError::NoSuchInstance(_)) => "noSuchInstance",
        Err(ActorApiError::Invalid(_)) => "invalid",
        Err(ActorApiError::Unavailable(_)) => "unavailable",
        Err(ActorApiError::Fatal(_)) => "fatal",
        Err(other) => panic!("{other:?}"),
    }
}

/// remote-turn-http, Scenario: Create, send and watch over HTTP.
#[tokio::test]
async fn create_send_and_watch_answer_as_on_the_store() {
    let (test, http) = served().await;
    let api: &dyn ActorApi = &http;
    let acme = account("acme", 7);
    assert!(api.create(&acme, &AccountState::default()).await.unwrap(), "created");
    assert!(!api.create(&acme, &AccountState::default()).await.unwrap(), "existed");
    let labelled = account("acme", 8).address().unwrap();
    let options = CreateOptions::new().label("repo", "monorepo");
    assert!(api.create_actor_with(&labelled, json!({}), options).await.unwrap(), "created with labels");
    let snapshot = test.system().get_actor(&labelled).await.unwrap().unwrap();
    assert_eq!(snapshot.labels, [("repo".to_owned(), "monorepo".to_owned())].into(), "sent as labels");
    let first = api.send_with(&acme, AccountMsg::Deposit { amount: 5 }, with_id("m-1")).await.unwrap();
    assert_eq!(first.id.as_str(), "m-1");
    assert!(!first.duplicate && first.deliver_at.is_some());
    let again = api.send_with(&acme, AccountMsg::Deposit { amount: 5 }, with_id("m-1")).await.unwrap();
    assert!(again.duplicate, "{again:?}");
    assert_eq!(again.id, first.id);
    test.run_until_idle().await;
    assert_eq!(test.state::<_, AccountState>(&acme).await.balance, 5, "enqueued once");
    let state = api.read_state(&acme.address().unwrap()).await.unwrap();
    assert_eq!(state, Some(json!({"balance": 5, "owner": ""})));
    assert_eq!(api.read_state(&account("acme", 9).address().unwrap()).await.unwrap(), None, "no such actor");
    let watcher = Watcher { id: "w".into() };
    api.create(&watcher, &NoState {}).await.unwrap();
    let watcher = watcher.address().unwrap();
    assert!(api.watch(&WatchTarget::Every, &watcher).await.unwrap(), "new");
    assert!(!api.watch(&WatchTarget::Every, &watcher).await.unwrap(), "stored already");
}

/// A delete through the client and through the worker's actor API: `true` once, then `false`, as on the store.
#[tokio::test]
async fn a_delete_is_true_once_and_false_for_an_absent_actor() {
    let test = TestActors::builder().with(|node| node.host(AccountActor)).build().await.unwrap();
    let client = client(&serve(actor_api(test.system().clone())).await);
    let http = api_of(client.clone());
    for calls in [&client as &dyn ActorCalls, &http as &dyn ActorCalls] {
        let acme = account("acme", 7);
        calls.create(&acme, &AccountState::default()).await.unwrap();
        assert!(calls.delete(&acme).await.unwrap());
        assert!(!test.exists(&acme).await);
        assert!(!calls.delete(&acme).await.unwrap(), "it is gone");
        assert!(
            !calls.delete_actor(&ActorAddress::parse("nowhere/x").unwrap()).await.unwrap(),
            "nor of an unknown type"
        );
    }
}

/// remote-turn-http, Scenario: Identity without a request.
#[tokio::test]
async fn identity_is_the_worker_s_and_there_is_no_store_node() {
    let api: &dyn ActorApi = &api_of(client("http://127.0.0.1:1"));
    assert_eq!(api.node_id().as_str(), "w-1");
    let hosted: BTreeSet<String> = api.hosted_types().iter().map(|t| t.to_string()).collect();
    assert_eq!(hosted, BTreeSet::from(["account".to_owned(), "watcher".to_owned()]));
    assert!(api.store_node().is_none());
}

/// remote-turn-http, Scenario: Refusals of the server.
#[tokio::test]
async fn refusals_of_the_server_have_their_kinds() {
    let (_test, http) = served().await;
    let api: &dyn ActorApi = &http;
    let nowhere = ActorAddress::parse("nowhere/x").unwrap();
    assert_eq!(kind(&api.create_actor_with(&nowhere, json!({}), CreateOptions::default()).await), "noSuchType");
    let absent = account("absent", 1);
    assert_eq!(kind(&api.send(&absent, AccountMsg::Deposit { amount: 1 }).await), "noSuchInstance");
    let watcher = ActorAddress::parse("watcher/absent").unwrap();
    assert_eq!(kind(&api.watch(&WatchTarget::Every, &watcher).await), "noSuchInstance");
    let acme = account("acme", 7);
    api.create(&acme, &AccountState::default()).await.unwrap();
    let address = acme.address().unwrap();
    let bad = api.send_message(&address, "Deposit", json!({"amount": "five"}), SendOptions::default()).await;
    assert_eq!(kind(&bad), "invalid", "{bad:?}");
    let other = account("acme", 8);
    api.create(&other, &AccountState::default()).await.unwrap();
    api.send_with(&acme, AccountMsg::Deposit { amount: 1 }, with_id("m-2")).await.unwrap();
    let conflict = api.send_with(&other, AccountMsg::Deposit { amount: 1 }, with_id("m-2")).await;
    assert_eq!(kind(&conflict), "invalid", "a 409 id conflict: {conflict:?}");
}

/// A router that answers every request with `status` and `body` (a problem when it is JSON).
async fn fake(status: u16, body: Value) -> HttpActorApi {
    let status = StatusCode::from_u16(status).unwrap();
    let app = Router::new().fallback(move || {
        let body = body.to_string();
        async move { (status, [(header::CONTENT_TYPE, "application/problem+json")], body).into_response() }
    });
    api_of(client(&serve(app).await))
}

fn problem(problem_type: &str, status: u16) -> Value {
    json!({"type": problem_type, "title": "T", "status": status, "detail": "from the fake"})
}

/// remote-turn-http, Scenario: A refused token, Scenario: A server that does not answer, Scenario: A problem body that
/// claims another status.
#[tokio::test]
async fn statuses_of_a_fake_server_have_their_kinds() {
    let acme = account("acme", 7);
    let address = acme.address().unwrap();
    for (status, body, expected) in [
        (401, problem(pt::UNAUTHORIZED, 401), "fatal"),
        (403, problem(pt::FORBIDDEN, 403), "fatal"),
        (500, problem(pt::INTERNAL_ERROR, 500), "fatal"),
        (307, json!(null), "fatal"),
        (404, problem(pt::NOT_FOUND, 404), "fatal"),
        (429, problem("about:blank", 429), "unavailable"),
        (503, problem(pt::STORE_UNAVAILABLE, 503), "unavailable"),
        (400, problem(pt::BAD_REQUEST, 503), "invalid"),
    ] {
        let http = fake(status, body).await;
        let api: &dyn ActorApi = &http;
        let create = api.create_actor_with(&address, json!({}), CreateOptions::default()).await;
        assert_eq!(kind(&create), expected, "create, HTTP {status}: {create:?}");
        let send = api.send_message(&address, "Deposit", json!({"amount": 1}), SendOptions::default()).await;
        assert_eq!(kind(&send), expected, "send, HTTP {status}: {send:?}");
        let watch = api.watch(&WatchTarget::Every, &address).await;
        assert_eq!(kind(&watch), expected, "watch, HTTP {status}: {watch:?}");
        let read = api.read_state(&address).await;
        assert_eq!(kind(&read), expected, "read, HTTP {status}: {read:?}");
        let delete = api.delete_actor(&address).await;
        assert_eq!(kind(&delete), expected, "delete, HTTP {status}: {delete:?}");
        if let Err(e) = &create {
            assert!(e.to_string().contains("Creating account/acme:7"), "the detail names the call: {e}");
        }
    }
    let closed = api_of(client(&format!("http://127.0.0.1:{}", free_port())));
    let api: &dyn ActorApi = &closed;
    assert_eq!(kind(&api.create(&acme, &AccountState::default()).await), "unavailable", "a closed port");
    assert_eq!(kind(&api.send(&acme, AccountMsg::Deposit { amount: 1 }).await), "unavailable");
    assert_eq!(kind(&api.read_state(&address).await), "unavailable");
    assert_eq!(kind(&api.delete(&acme).await), "unavailable");
}

/// An unreadable success body is fatal.
#[tokio::test]
async fn a_success_with_a_body_that_cannot_be_read_is_fatal() {
    let acme = account("acme", 7);
    for status in [201, 200, 202] {
        let http = fake(status, json!({"unexpected": true})).await;
        let api: &dyn ActorApi = &http;
        let create = api.create(&acme, &AccountState::default()).await;
        let send = api.send(&acme, AccountMsg::Deposit { amount: 1 }).await;
        let watch = api.watch(&WatchTarget::Every, &acme.address().unwrap()).await;
        let read = api.read_state(&acme.address().unwrap()).await;
        assert_eq!(kind(&read), "fatal", "read {status}: {read:?}");
        if status != 202 {
            assert_eq!(kind(&create), "fatal", "create {status}: {create:?}");
            assert_eq!(kind(&watch), "fatal", "watch {status}: {watch:?}");
        }
        if status != 201 {
            assert_eq!(kind(&send), "fatal", "send {status}: {send:?}");
        }
    }
}

/// conformance-fixtures, Scenario: Status classification (the success statuses of `actorApi` match the client and the
/// OpenAPI document).
#[test]
fn the_success_statuses_of_the_actor_api_fixture_are_the_documented_ones() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/status.json");
    let data: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let success = data["actorApi"]["success"].as_object().unwrap();
    let document = cicada_axum::openapi_document();
    let expected = [("createActor", [201, 200]), ("sendMessage", [202, 200]), ("setWatch", [201, 200])];
    assert_eq!(success.len(), expected.len());
    for (name, statuses) in expected {
        let row = &success[name];
        assert_eq!(row["statuses"], json!(statuses), "{name}: the statuses the client reads");
        let (method, route) = (row["method"].as_str().unwrap().to_lowercase(), row["path"].as_str().unwrap());
        let operation = &document["paths"][route][&method];
        assert_eq!(operation["operationId"], row["operationId"], "{method} {route}");
        let responses = operation["responses"].as_object().unwrap().keys();
        // The token check's refusals are documented too; this compares the success statuses.
        let mut documented: Vec<String> =
            responses.filter(|k| !["401", "403"].contains(&k.as_str())).cloned().collect();
        documented.sort();
        let mut wanted: Vec<String> = statuses.iter().map(u16::to_string).chain(["default".to_owned()]).collect();
        wanted.sort();
        assert_eq!(documented, wanted, "{method} {route}");
    }
}
