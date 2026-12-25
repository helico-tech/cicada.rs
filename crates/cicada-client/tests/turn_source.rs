//! `ActorClient` as a `TurnSource` (spec `remote-turn-http`, ADR 0040): the classification of every status class by
//! the actual HTTP status, strict execution responses with a tolerant envelope, one request per call whatever
//! `send_attempts` says, the turn timeout through the body and a shorter timeout of the HTTP client, registration
//! conflicts and type listings. A scripted server answers over a real socket; timeouts are asserted on a paused clock
//! once the server holds the request.

mod common;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use cicada::actor::contract_of;
use cicada::address::TypeName;
use cicada::contract::Contract;
use cicada::runtime::{
    CompleteTurnResult, LeaseTurnsResult, RegisterContractResult, RenewTurnResult, SourceError, TurnFailure,
    TurnReport, TurnSource,
};
use cicada::store::{MessageId, NodeId, TypeDef};
use cicada::{ActorAddress, FailureCause};
use cicada_axum::actor_api;
use cicada_client::ActorClient;
use common::*;
use serde_json::{Value, json};
use tokio::sync::Notify;

/// How the scripted server answers one request.
#[derive(Clone)]
enum Script {
    /// This status and body (a problem when it starts with `{"type"`).
    Reply(u16, String),
    /// Holds the request without answering.
    Hang,
    /// Sends `200` and part of a body, then nothing more.
    PartialBody,
}

#[derive(Default)]
struct Scripted {
    script: Mutex<VecDeque<Script>>,
    requests: Mutex<Vec<(String, String)>>,
    received: Notify,
}

impl Scripted {
    fn then(&self, script: Script) {
        self.script.lock().unwrap().push_back(script);
    }

    fn requests(&self) -> Vec<(String, String)> {
        self.requests.lock().unwrap().clone()
    }
}

async fn answer(State(scripted): State<Arc<Scripted>>, req: Request) -> Response {
    let path = format!("{} {}", req.method(), req.uri().path());
    let body = axum::body::to_bytes(req.into_body(), usize::MAX).await.unwrap();
    scripted.requests.lock().unwrap().push((path, String::from_utf8(body.to_vec()).unwrap()));
    scripted.received.notify_one();
    let next = scripted.script.lock().unwrap().pop_front().unwrap_or(Script::Reply(500, String::new()));
    match next {
        Script::Reply(status, body) => {
            let content_type =
                if body.starts_with(r#"{"type""#) { cicada_axum::PROBLEM_JSON } else { "application/json" };
            (StatusCode::from_u16(status).unwrap(), [(header::CONTENT_TYPE, content_type)], body).into_response()
        }
        Script::Hang => std::future::pending().await,
        Script::PartialBody => {
            let first = futures::stream::once(async { Ok::<_, std::io::Error>(b"{\"result\":".to_vec()) });
            let body = Body::from_stream(futures::StreamExt::chain(first, futures::stream::pending()));
            (StatusCode::OK, [(header::CONTENT_TYPE, "application/json")], body).into_response()
        }
    }
}

/// A scripted server and a client of it that would retry a send five times.
async fn scripted() -> (Arc<Scripted>, ActorClient) {
    scripted_with(reqwest::Client::new()).await
}

async fn scripted_with(http: reqwest::Client) -> (Arc<Scripted>, ActorClient) {
    let state = Arc::new(Scripted::default());
    let app = Router::new().fallback(answer).with_state(state.clone());
    let base = serve(app).await;
    (state, ActorClient::with_client(base, http).send_attempts(5).retry_delay(Duration::from_millis(1)))
}

fn problem(_status: u16, problem_type: &str, claimed_status: u16) -> String {
    json!({"type": problem_type, "title": "T", "status": claimed_status, "detail": "d", "instance": "/x"}).to_string()
}

fn actor() -> ActorAddress {
    ActorAddress::parse("account/a%20b%2Fc").unwrap()
}

fn owner() -> NodeId {
    NodeId::new("w1").unwrap()
}

fn types() -> BTreeMap<TypeName, String> {
    BTreeMap::from([(TypeName::parse("account").unwrap(), "sha256:h".to_owned())])
}

fn kind(e: &SourceError) -> &'static str {
    match e {
        SourceError::Invalid(_) => "invalid",
        SourceError::Unavailable(_) => "unavailable",
        SourceError::Fatal(_) => "fatal",
    }
}

fn lease_json() -> Value {
    json!({"actor": "account/a%20b%2Fc", "epoch": i64::MIN, "state": {}, "version": i64::MAX,
        "claimedAt": "2026-01-01T00:00:00Z", "leaseUntil": "2026-01-01T00:00:30Z", "ttl": "PT0.000000002S",
        "message": {"id": "m1", "to": "account/a%20b%2Fc", "from": null, "type": "Deposit", "payload": {"amount": 1},
            "deliverAt": "2026-01-01T00:00:00Z", "correlationId": null, "headers": {}, "seq": i64::MAX, "attempt": 1,
            "failures": 0, "lostClaims": 0, "lastError": null, "retry": null, "causedBy": null, "retention": null,
            "notification": false}})
}

/// Scenario: Status classification (every class, by the actual status, with one request whatever send_attempts says).
#[tokio::test]
async fn every_status_class_maps_by_the_actual_http_status_after_one_request() {
    let (server, client) = scripted().await;
    let cases = [
        (400, "invalid"),
        (413, "invalid"),
        (422, "invalid"),
        (408, "unavailable"),
        (429, "unavailable"),
        (502, "unavailable"),
        (503, "unavailable"),
        (504, "unavailable"),
        (301, "fatal"),
        (307, "fatal"),
        (401, "fatal"),
        (403, "fatal"),
        (404, "fatal"),
        (405, "fatal"),
        (409, "fatal"),
        (500, "fatal"),
        (201, "fatal"),
    ];
    let mut calls = 0;
    for (status, expected) in cases {
        // The problem claims another status: only the HTTP status counts.
        let claimed = if status == 503 { 400 } else { 503 };
        let body = problem(status, "urn:cicada:problem:not-found", claimed);
        for op in 0..4 {
            server.then(Script::Reply(status, body.clone()));
            let error = match op {
                0 => client.lease_turns(&owner(), &types(), 1).await.map(|_| ()),
                1 => client.renew_turn(&actor(), 1).await.map(|_| ()),
                2 => client.release_turn(&actor(), 1).await,
                _ => client
                    .complete_turn(&actor(), 1, &MessageId::new("m").unwrap(), TurnReport::Cancelled)
                    .await
                    .map(|_| ()),
            }
            .expect_err("not a success");
            calls += 1;
            assert_eq!(kind(&error), expected, "HTTP {status}, operation {op}: {error}");
            assert_eq!(server.requests().len(), calls, "one request per call");
        }
    }
}

/// A fixture file of `fixtures/` (ADR 0047).
fn fixture(name: &str) -> Value {
    let path = format!("{}/../../fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(value["format"], 1, "{path}");
    value
}

/// One call of the operation that `fixtures/status.json` names `operation`.
async fn call(client: &ActorClient, operation: &str) -> Result<(), SourceError> {
    let contract = contract_of::<AccountActor>().unwrap();
    let message = MessageId::new("m").unwrap();
    match operation {
        "register" => client.register_contract(&contract).await.map(|_| ()),
        "list-types" => client.list_types().await.map(|_| ()),
        "lease" => client.lease_turns(&owner(), &types(), 1).await.map(|_| ()),
        "renew" => client.renew_turn(&actor(), 1).await.map(|_| ()),
        "release" => client.release_turn(&actor(), 1).await,
        "complete" => client.complete_turn(&actor(), 1, &message, TurnReport::Cancelled).await.map(|_| ()),
        other => panic!("no operation {other}"),
    }
}

/// The served view of the account type, as `GET` and `PUT /types/account` answer it.
fn account_view() -> String {
    let contract = contract_of::<AccountActor>().unwrap();
    json!({"name": "account", "hash": contract.hash(), "state": contract.state_schema(),
        "messages": contract.message_schemas()})
    .to_string()
}

/// conformance-fixtures, Scenario: Status classification (each operation succeeds at its status of
/// `fixtures/status.json` only, with every valid response body of `fixtures/leases.json`; a malformed body at that
/// status is fatal).
#[tokio::test]
async fn each_operation_succeeds_only_at_its_fixture_status_and_a_malformed_success_is_fatal() {
    let (status, leases) = (fixture("status.json"), fixture("leases.json"));
    let success = status["success"].as_object().unwrap();
    let malformed = status["malformedSuccess"].as_str().unwrap();
    let (server, client) = scripted().await;
    let code = |operation: &str| success[operation]["status"].as_u64().unwrap() as u16;
    for case in leases["valid"].as_array().unwrap().iter().filter(|c| c["direction"] == "response") {
        let operation = case["operation"].as_str().unwrap();
        assert_eq!(case["status"], code(operation), "{}", case["name"]);
        server.then(Script::Reply(code(operation), case["body"].as_str().unwrap_or_default().to_owned()));
        call(&client, operation).await.unwrap_or_else(|e| panic!("{}: {e}", case["name"]));
    }
    server.then(Script::Reply(code("register"), account_view()));
    call(&client, "register").await.unwrap();
    server.then(Script::Reply(code("list-types"), json!({"items": []}).to_string()));
    call(&client, "list-types").await.unwrap();
    for (operation, row) in success {
        // The success status of every other operation is no success of this one.
        let others: BTreeSet<u16> = success.values().map(|r| r["status"].as_u64().unwrap() as u16).collect();
        for other in others.into_iter().filter(|s| *s != code(operation)) {
            server.then(Script::Reply(other, String::new()));
            let error = call(&client, operation).await.expect_err("not its success status");
            assert_eq!(kind(&error), status["unexpected"]["default"], "{operation} answered {other}: {error}");
        }
        if row["status"] != 204 {
            for body in ["{}", "not json", ""] {
                server.then(Script::Reply(code(operation), body.to_owned()));
                let error = call(&client, operation).await.expect_err("a malformed success");
                assert_eq!(kind(&error), malformed, "{operation} answered {body:?}: {error}");
            }
        }
    }
}

/// Scenarios: Strict execution response and tolerant envelope; Exact numbers and addresses.
#[tokio::test]
async fn results_decode_strictly_with_extra_envelope_fields_ignored() {
    let (server, client) = scripted().await;
    let mut leased = json!({"result": "leased", "leases": [lease_json()], "extra": 1});
    leased["leases"][0]["extra"] = json!(true);
    server.then(Script::Reply(200, leased.to_string()));
    let LeaseTurnsResult::Leased(leases) = client.lease_turns(&owner(), &types(), 3).await.unwrap() else { panic!() };
    assert_eq!((leases[0].epoch, leases[0].version, leases[0].message.seq), (i64::MIN, i64::MAX, i64::MAX));
    assert_eq!(leases[0].ttl, Duration::from_nanos(2));
    assert_eq!(leases[0].actor, actor());
    let (path, body) = server.requests().pop().unwrap();
    assert_eq!(path, "POST /leases");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({"owner": "w1", "types": {"account": "sha256:h"}, "limit": 3})
    );

    let mismatch = json!({"result": "contractMismatch", "type": "account", "registered": null, "requested": "x"});
    server.then(Script::Reply(200, mismatch.to_string()));
    assert!(matches!(
        client.lease_turns(&owner(), &types(), 1).await.unwrap(),
        LeaseTurnsResult::ContractMismatch { registered: None, .. }
    ));
    server.then(Script::Reply(200, json!({"result": "leaseLost"}).to_string()));
    assert_eq!(client.renew_turn(&actor(), i64::MAX).await.unwrap(), RenewTurnResult::LeaseLost);
    let (_, body) = server.requests().pop().unwrap();
    assert_eq!(
        body, r#"{"actor":"account/a%20b%2Fc","epoch":9223372036854775807}"#,
        "the address is not encoded again"
    );
    let rejected = json!({"result": "rejected", "failure": {"cause": "commit", "retryable": false, "reason": "r"}});
    server.then(Script::Reply(200, rejected.to_string()));
    let report = TurnReport::Failed(TurnFailure {
        cause: FailureCause::Handler,
        retryable: true,
        reason: "x".into(),
        default_retry: None,
    });
    let result = client.complete_turn(&actor(), 7, &MessageId::new("m").unwrap(), report).await.unwrap();
    assert_eq!(
        result,
        CompleteTurnResult::Rejected(TurnFailure {
            cause: FailureCause::Commit,
            retryable: false,
            reason: "r".into(),
            default_retry: None
        })
    );
    let (path, body) = server.requests().pop().unwrap();
    assert_eq!(path, "POST /leases/complete");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({"actor": "account/a%20b%2Fc", "epoch": 7, "messageId": "m",
            "report": {"kind": "failed", "cause": "handler", "retryable": true, "reason": "x"}})
    );
}

/// Scenario: Strict execution response and tolerant envelope (what is Fatal).
#[tokio::test]
async fn a_malformed_or_unknown_success_is_fatal_never_a_default() {
    let (server, client) = scripted().await;
    let with_message = |field: &str, value: Option<Value>| {
        let mut lease = lease_json();
        match value {
            Some(v) => lease["message"][field] = v,
            None => {
                lease["message"].as_object_mut().unwrap().remove(field);
            }
        }
        json!({"result": "leased", "leases": [lease]}).to_string()
    };
    let bodies = [
        "not json".to_owned(),
        String::new(),
        json!({"result": "leased"}).to_string(),
        json!({"result": "queued", "leases": []}).to_string(),
        with_message("retry", None),
        with_message("lostClaims", None),
        with_message("retry", Some(json!({"maxAttempts": 2, "backoff": {"kind": "fibonacci"}}))),
        with_message("retention", Some(json!({"done": {"kind": "forever"}}))),
        with_message("seq", Some(json!(1.0))),
    ];
    for body in bodies {
        server.then(Script::Reply(200, body.clone()));
        let error = client.lease_turns(&owner(), &types(), 1).await.unwrap_err();
        assert_eq!(kind(&error), "fatal", "{body}: {error}");
    }
    let completed = |outcome: Value, cause: Value| {
        json!({"result": "completed", "outcome": outcome, "cause": cause, "version": 1, "sent": [], "cancelled": []})
            .to_string()
    };
    for body in [
        completed(json!({"kind": "skipped"}), Value::Null),
        completed(json!({"kind": "failed", "error": "e"}), json!("gremlins")),
        completed(json!({"kind": "failed", "error": "e"}), Value::Null),
        completed(
            json!({"kind": "rescheduled", "error": "e", "delay": "PT1S", "deliverAt": "2026-01-01T00:00:00Z"}),
            Value::Null,
        ),
        json!({"result": "completed", "outcome": {"kind": "done"}, "version": 1, "sent": [], "cancelled": []})
            .to_string(),
    ] {
        server.then(Script::Reply(200, body.clone()));
        let error = client.complete_turn(&actor(), 1, &MessageId::new("m").unwrap(), TurnReport::Cancelled).await;
        assert_eq!(kind(&error.unwrap_err()), "fatal", "{body}");
    }
}

#[tokio::test]
async fn a_url_that_cannot_be_built_is_invalid_and_an_unreachable_server_unavailable() {
    let client = ActorClient::new("not a url");
    assert_eq!(kind(&client.renew_turn(&actor(), 1).await.unwrap_err()), "invalid");
    assert_eq!(kind(&client.list_types().await.unwrap_err()), "invalid");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let client = ActorClient::new(base).send_attempts(5);
    assert_eq!(kind(&client.lease_turns(&owner(), &types(), 1).await.unwrap_err()), "unavailable");
}

#[test]
#[should_panic(expected = "turn_timeout must be positive")]
fn a_zero_turn_timeout_is_refused() {
    let _ = ActorClient::new("http://localhost").turn_timeout(Duration::ZERO);
}

/// Scenario: Timeout and request count (a request held by the server, and a body that never ends).
#[tokio::test]
async fn the_turn_timeout_bounds_the_request_and_its_body_with_one_request() {
    for script in [Script::Hang, Script::PartialBody] {
        let (server, client) = scripted().await;
        let client = client.turn_timeout(Duration::from_secs(10));
        server.then(script);
        let call = tokio::spawn(async move { client.renew_turn(&actor(), 1).await });
        server.received.notified().await;
        tokio::time::pause();
        let paused = tokio::time::Instant::now();
        let error = call.await.unwrap().unwrap_err();
        let waited = paused.elapsed();
        tokio::time::resume();
        assert_eq!(kind(&error), "unavailable", "{error}");
        // The rest of the 10 s after the server got the request, up to the timer's millisecond rounding.
        assert!(waited > Duration::from_secs(9) && waited < Duration::from_millis(10_005), "{waited:?}");
        assert_eq!(server.requests().len(), 1, "no second request");
    }
}

/// Scenario: Supplied HTTP client policy (a shorter timeout of the HTTP client applies).
#[tokio::test]
async fn a_shorter_timeout_of_the_http_client_still_applies() {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(1)).build().unwrap();
    let (server, client) = scripted_with(http).await;
    server.then(Script::Hang);
    let call = tokio::spawn(async move { client.lease_turns(&owner(), &types(), 1).await });
    server.received.notified().await;
    tokio::time::pause();
    let paused = tokio::time::Instant::now();
    let error = call.await.unwrap().unwrap_err();
    let waited = paused.elapsed();
    tokio::time::resume();
    assert_eq!(kind(&error), "unavailable", "{error}");
    assert!(waited < Duration::from_millis(1_005), "the client's own 1 s, not the 10 s turn timeout: {waited:?}");
    assert_eq!(server.requests().len(), 1);
}

/// Scenario: Registration and type lookup (a conflict whose registration vanished; recognised alternatives only), and
/// conformance-fixtures, Scenario: Status classification (the registration rows of `fixtures/status.json`).
#[tokio::test]
async fn registration_follows_the_exception_rows_of_the_fixture_and_nothing_else() {
    let status = fixture("status.json");
    let (server, client) = scripted().await;
    let contract = contract_of::<AccountActor>().unwrap();
    let rows = status["registration"].as_array().unwrap();
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["invalid-contract", "contract-conflict", "contract-conflict-registration-vanished"]);
    for row in rows {
        let name = &row["name"];
        let code = row["status"].as_u64().unwrap() as u16;
        server.then(Script::Reply(code, problem(code, row["problemType"].as_str().unwrap(), code)));
        let mut expected_paths = vec!["PUT /types/account"];
        let follow_up = &row["followUp"];
        if !follow_up.is_null() {
            assert_eq!((&follow_up["method"], &follow_up["path"]), (&json!("GET"), &json!("/types/{name}")));
            let code = follow_up["status"].as_u64().unwrap() as u16;
            let body = match follow_up["problemType"].as_str() {
                Some(problem_type) => problem(code, problem_type, code),
                None => account_view(),
            };
            server.then(Script::Reply(code, body));
            expected_paths.push("GET /types/account");
        }
        let before = server.requests().len();
        let result = client.register_contract(&contract).await;
        let found = match &result {
            Ok(RegisterContractResult::InvalidContract(detail)) => {
                assert_eq!(detail, "d", "{name}: the problem's detail");
                "invalidContract"
            }
            Ok(RegisterContractResult::Conflict { existing, requested_hash, .. }) => {
                assert_eq!(existing.definition.contract_hash, contract.hash(), "{name}");
                assert_eq!(requested_hash, contract.hash(), "{name}");
                "conflict"
            }
            Ok(RegisterContractResult::Registered(_)) => "registered",
            Ok(RegisterContractResult::Replaced { .. }) => "replaced",
            Err(e) => kind(e),
        };
        assert_eq!(found, row["result"], "{name}: {result:?}");
        let paths: Vec<String> = server.requests()[before..].iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(paths, expected_paths, "{name}: one follow-up at most, no second PUT");
    }
    // Another problem type at a row's status, and an unlisted answer to the follow-up, take the general class.
    let class = |code: u16| {
        let listed = |c: &str| status["unexpected"][c].as_array().unwrap().contains(&json!(code));
        if listed("invalid") {
            "invalid"
        } else if listed("unavailable") {
            "unavailable"
        } else {
            status["unexpected"]["default"].as_str().unwrap()
        }
    };
    for (code, problem_type) in [
        (409, cicada::api::problem_types::TYPE_IN_USE),
        (422, cicada::api::problem_types::INVALID_STATE),
        (503, cicada::api::problem_types::STORE_UNAVAILABLE),
    ] {
        server.then(Script::Reply(code, problem(code, problem_type, code)));
        assert_eq!(kind(&client.register_contract(&contract).await.unwrap_err()), class(code), "{code}");
    }
    for (code, problem_type) in [(404, cicada::api::problem_types::NOT_FOUND), (503, "about:blank")] {
        server.then(Script::Reply(409, problem(409, cicada::api::problem_types::CONTRACT_CONFLICT, 409)));
        server.then(Script::Reply(code, problem(code, problem_type, code)));
        let error = client.register_contract(&contract).await.unwrap_err();
        assert_eq!(kind(&error), class(code), "follow-up {code}: {error}");
    }
    assert_eq!(server.requests().len(), 2 + 1 + 2 + 3 + 4, "never retried");
}

/// Scenario: Registration and type lookup (against a real server: a stale cached hash, served definitions).
#[tokio::test]
async fn registration_recomputes_the_requested_hash_and_listing_keeps_served_definitions() {
    let system = node_with(|b| b).await;
    let client = ActorClient::new(serve(actor_api(system.clone())).await);
    let contract = contract_of::<AccountActor>().unwrap();
    let RegisterContractResult::Registered(stored) = client.register_contract(&contract).await.unwrap() else {
        panic!("registered")
    };
    assert_eq!(stored.definition.contract_hash, contract.hash());
    assert_eq!(stored.contract.hash(), contract.hash());

    // A contract read from a registry entry keeps that entry's hash, whatever its schemas say.
    let other = Contract::new(
        contract.type_name().clone(),
        json!({"type": "object", "description": "changed"}),
        BTreeMap::new(),
    );
    let stale = Contract::of(&TypeDef { contract_hash: contract.hash().to_owned(), ..other.to_type_def() }).unwrap();
    assert_eq!(stale.hash(), contract.hash());
    let RegisterContractResult::Conflict { existing, requested_hash, .. } =
        client.register_contract(&stale).await.unwrap()
    else {
        panic!("a conflict")
    };
    assert_eq!(requested_hash, other.hash(), "computed from the schemas, not the cached hash");
    assert_ne!(requested_hash, contract.hash());
    assert_eq!(existing.definition.contract_hash, contract.hash());

    let described = Contract::new(
        TypeName::parse("described").unwrap(),
        json!({"type": "object", "description": "The state."}),
        BTreeMap::from([("Go".to_owned(), json!({"type": "object", "description": "Go."}))]),
    );
    let registered = client.register_contract(&described).await.unwrap();
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
    let listed = client.list_types().await.unwrap();
    assert!(!listed.replaces_contracts, "not sent by a node that keeps the version rule");
    let served = listed.types.iter().find(|d| d.name.as_str() == "described").unwrap();
    assert_eq!(served.contract_hash, described.hash());
    assert_eq!(served.contract, described.to_json(), "descriptions kept");
    let from_system: Vec<TypeDef> = system.types().await.unwrap().into_iter().map(|t| t.definition).collect();
    assert_eq!(listed.types, from_system);
}

/// The management API keeps its own behaviour: a send is still retried on 503.
#[tokio::test]
async fn management_sends_keep_their_retries() {
    let (server, client) = scripted().await;
    for _ in 0..2 {
        server.then(Script::Reply(503, problem(503, cicada::api::problem_types::STORE_UNAVAILABLE, 503)));
    }
    server.then(Script::Reply(202, json!({"id": "m", "deliverAt": "2026-01-01T00:00:00Z"}).to_string()));
    client.send_message(&actor(), "Deposit", json!({"amount": 1}), Default::default()).await.unwrap();
    assert_eq!(server.requests().len(), 3);
}
