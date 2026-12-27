//! The two routers and their OpenAPI document. `crates/cicada/tests/openapi.rs` checks the committed copy, which has the
//! routes of the other crates too.

mod common;

use axum::http::{Method, StatusCode};
use cicada_axum::{ApiConfig, ApiRoutes, actor_api, actor_api_documenting, actor_api_read, openapi_document};
use common::*;
use serde_json::{Value, json};

/// The routes a `worker` token reaches: what a worker needs, with create, send and watch.
const WORKER_ROUTES: [(&str, &str); 12] = [
    ("GET", "/openapi.json"),
    ("GET", "/node"),
    ("GET", "/types"),
    ("GET", "/types/{name}"),
    ("PUT", "/types/{name}"),
    ("POST", "/leases"),
    ("POST", "/leases/renew"),
    ("POST", "/leases/release"),
    ("POST", "/leases/complete"),
    ("PUT", "/actors/{type}/{key}"),
    ("POST", "/actors/{type}/{key}/messages"),
    ("PUT", "/watches"),
];

const WRITES: [&str; 4] = ["put", "post", "delete", "patch"];

fn operations(document: &Value) -> Vec<(String, String)> {
    let paths = document["paths"].as_object().unwrap();
    paths.iter().flat_map(|(p, item)| item.as_object().unwrap().keys().map(|m| (m.clone(), p.clone()))).collect()
}

#[test]
fn stats_documents_the_same_counts_in_total_and_per_type() {
    let document = openapi_document();
    let response = &document["paths"]["/stats"]["get"]["responses"]["200"];
    assert_eq!(response["content"]["application/json"]["schema"]["$ref"], "#/components/schemas/StatsView");
    let stats = &document["components"]["schemas"]["StatsView"];
    let per_type = &document["components"]["schemas"]["TypeStatsView"];
    assert_eq!(stats["properties"]["types"]["items"]["$ref"], "#/components/schemas/TypeStatsView");
    for count in ["actors", "paused", "running", "pending", "due", "failed", "openFailed"] {
        for schema in [stats, per_type] {
            assert_eq!(schema["properties"][count]["type"], "integer", "{count}");
            assert!(schema["required"].as_array().unwrap().iter().any(|field| field == count), "{count}");
        }
        assert_eq!(stats["properties"][count], per_type["properties"][count], "{count}");
    }
}

/// remote-turn-http, Scenarios: Documented limits match the checks; A limit changes without its documentation.
#[test]
fn the_lease_request_documents_the_limits_the_core_checks() {
    use cicada::runtime::{MAX_LEASE_BATCH, MAX_LEASE_TYPES, limits::MAX_ID_LENGTH};
    let document = openapi_document();
    let properties = &document["components"]["schemas"]["LeaseTurnsRequest"]["properties"];
    // Each phrase ends with the word or punctuation after its number, so an expected 100 cannot match 1000.
    for (property, phrase) in [
        ("owner", format!(" at most {MAX_ID_LENGTH} characters,")),
        ("types", format!(" 1 to {MAX_LEASE_TYPES} types (`MAX_LEASE_TYPES`).")),
        ("limit", format!(" 1 to {MAX_LEASE_BATCH} (`MAX_LEASE_BATCH`).")),
    ] {
        let description = properties[property]["description"].as_str().unwrap_or_default();
        assert!(
            description.contains(&phrase),
            "LeaseTurnsRequest.{property} should contain {phrase:?}, its description is {description:?}"
        );
    }
}

/// conformance-fixtures, Scenario: Status classification (the success rows of `fixtures/status.json`, and the follow-up
/// of a registration, are the documented success responses of their routes).
#[test]
fn the_success_statuses_of_the_fixtures_are_the_documented_ones() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/status.json");
    let status: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(status["format"], 1);
    let document = openapi_document();
    let follow_ups = status["registration"].as_array().unwrap().iter().map(|r| &r["followUp"]);
    let success = status["success"].as_object().unwrap().values();
    let mut checked = 0;
    for row in success.chain(follow_ups.filter(|f| f["status"] == 200)) {
        let (method, route) = (row["method"].as_str().unwrap().to_lowercase(), row["path"].as_str().unwrap());
        let operation = &document["paths"][route][&method];
        assert_eq!(operation["operationId"], row["operationId"], "{method} {route}");
        let responses = operation["responses"].as_object().unwrap().keys();
        // The token check's refusals are documented too; this compares the success statuses.
        let documented: Vec<&String> = responses.filter(|k| !["401", "403"].contains(&k.as_str())).collect();
        let code = row["status"].to_string();
        assert_eq!(documented, ["default", code.as_str()], "{method} {route} succeeds with {code} only");
        checked += 1;
    }
    assert_eq!(checked, 7, "six operations and the follow-up of a conflict");
}

#[test]
fn every_operation_has_an_id_and_answers_errors_as_problems() {
    let document = openapi_document();
    assert_eq!(document["openapi"], "3.1.0");
    for (method, path) in operations(&document) {
        let operation = &document["paths"][&path][&method];
        assert!(operation["operationId"].is_string(), "{method} {path}");
        assert!(operation["responses"]["default"]["content"][cicada_axum::PROBLEM_JSON].is_object(), "{method} {path}");
    }
}

/// remote-turn-http, Scenario: Published contract and library example (the four operations, their schemas and the
/// required fields of the execution message).
#[tokio::test(start_paused = true)]
async fn only_the_full_document_describes_the_remote_turn_operations() {
    let system = node_with(memory_store(), |b| b).await;
    let full = get_json(&actor_api(system.clone()), "/openapi.json").await;
    assert_eq!(full, openapi_document());
    let schemas = &full["components"]["schemas"];
    for (path, id, request, response) in [
        ("/leases", "leaseTurns", "LeaseTurnsRequest", Some("LeaseTurnsResponse")),
        ("/leases/renew", "renewTurn", "RenewTurnRequest", Some("RenewTurnResponse")),
        ("/leases/release", "releaseTurn", "ReleaseTurnRequest", None),
        ("/leases/complete", "completeTurn", "CompleteTurnRequest", Some("CompleteTurnResponse")),
    ] {
        let item = full["paths"][path].as_object().unwrap();
        assert_eq!(item.keys().collect::<Vec<_>>(), ["post"], "{path}");
        let op = &item["post"];
        assert_eq!(op["operationId"], id);
        let body = &op["requestBody"]["content"]["application/json"]["schema"]["$ref"];
        assert_eq!(body, &format!("#/components/schemas/{request}"));
        assert_eq!(schemas[request]["additionalProperties"], false, "{request} is strict");
        match response {
            Some(r) => {
                let ok = &op["responses"]["200"]["content"]["application/json"]["schema"]["$ref"];
                assert_eq!(ok, &format!("#/components/schemas/{r}"));
            }
            None => assert!(op["responses"]["204"].is_object()),
        }
        assert!(op["responses"]["default"]["content"][cicada_axum::PROBLEM_JSON].is_object());
    }
    let required = |name: &str| {
        let mut r: Vec<String> =
            schemas[name]["required"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
        r.sort();
        r
    };
    let mut message = [
        "id",
        "to",
        "from",
        "type",
        "payload",
        "deliverAt",
        "correlationId",
        "headers",
        "seq",
        "attempt",
        "failures",
        "lostClaims",
        "lastError",
        "retry",
        "causedBy",
        "retention",
        "notification",
    ];
    message.sort();
    assert_eq!(required("TurnMessageView"), message, "nullable fields are required too");
    assert_eq!(required("TurnSendView"), ["id", "payload", "to", "type"]);
    assert_eq!(required("CompleteTurnRequest"), ["actor", "epoch", "messageId", "report"]);
    assert!(schemas["TurnEffectsView"].get("required").is_none_or(|r| r.as_array().unwrap().is_empty()));

    let read = get_json(&actor_api_read(system), "/openapi.json").await;
    assert!(read["paths"].as_object().unwrap().keys().all(|p| !p.starts_with("/leases")));
}

/// Scenarios: The generated contract and client describe the new route; The address listing stays compatible.
#[tokio::test(start_paused = true)]
async fn both_routers_describe_the_state_listing_and_leave_the_address_listing_as_it_was() {
    let system = node_with(memory_store(), |b| b.host(CounterActor)).await;
    for app in [actor_api(system.clone()), actor_api_read(system.clone())] {
        let document = get_json(&app, "/openapi.json").await;
        let states = &document["paths"]["/actors/states"]["get"];
        assert_eq!(states["operationId"], "listActorStates");
        let parameters: Vec<&str> =
            states["parameters"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!(parameters, ["prefix", "label", "paused", "cursor", "limit"]);
        let ok = &states["responses"]["200"]["content"]["application/json"]["schema"]["$ref"];
        assert_eq!(ok, "#/components/schemas/ActorViewPage");
        let page = &document["components"]["schemas"]["ActorViewPage"]["properties"];
        assert_eq!(page["items"]["items"]["$ref"], "#/components/schemas/ActorView");
        assert!(states["responses"]["default"]["content"][cicada_axum::PROBLEM_JSON].is_object());
        let actors = &document["paths"]["/actors"]["get"];
        assert_eq!(actors["operationId"], "listActors");
        let ok = &actors["responses"]["200"]["content"]["application/json"]["schema"]["$ref"];
        assert_eq!(ok, "#/components/schemas/ActorAddressPage", "no union with the state listing");
    }
}

/// actor-labels, Requirement: A client knows that the server applied the filter. Both listings of either router's
/// document take `label`, repeated, and `paused`, and name the header of each filter on their `200`.
#[tokio::test(start_paused = true)]
async fn both_routers_describe_the_label_and_paused_filters_and_their_headers_on_both_listings() {
    let system = node_with(memory_store(), |b| b.host(CounterActor)).await;
    for app in [actor_api(system.clone()), actor_api_read(system.clone())] {
        let document = get_json(&app, "/openapi.json").await;
        for path in ["/actors", "/actors/states"] {
            let get = &document["paths"][path]["get"];
            let parameters = get["parameters"].as_array().unwrap();
            let label = parameters.iter().find(|p| p["name"] == "label").expect("a label parameter");
            assert_eq!(label["in"], "query");
            assert_eq!(
                (&label["schema"]["type"], &label["schema"]["items"]["type"]),
                (&json!("array"), &json!("string"))
            );
            assert_eq!(label["style"], "form", "repeated: form style explodes an array");
            let header = &get["responses"]["200"]["headers"]["Cicada-Label-Filter"];
            assert_eq!(header["schema"]["const"], "applied", "{path}: {header}");
            let paused = parameters.iter().find(|p| p["name"] == "paused").expect("a paused parameter");
            assert_eq!(paused["in"], "query");
            let header = &get["responses"]["200"]["headers"]["Cicada-Paused-Filter"];
            assert_eq!(header["schema"]["const"], "applied", "{path}: {header}");
        }
    }
}

/// management-api, Scenario: The OpenAPI document. The `ActorView` of either router's document has the optional,
/// nullable `lastTurnAt`, an instant.
#[tokio::test(start_paused = true)]
async fn both_routers_describe_the_last_turn_of_an_actor_view_as_optional_and_nullable() {
    let system = node_with(memory_store(), |b| b.host(CounterActor)).await;
    for app in [actor_api(system.clone()), actor_api_read(system.clone())] {
        let document = get_json(&app, "/openapi.json").await;
        let view = &document["components"]["schemas"]["ActorView"];
        let last = &view["properties"]["lastTurnAt"];
        assert_eq!(last["type"], json!(["string", "null"]), "{last}");
        assert_eq!(last["format"], "date-time");
        assert!(!view["required"].as_array().unwrap().iter().any(|field| field == "lastTurnAt"), "optional");
    }
}

/// Scenario: Generated documents.
#[tokio::test(start_paused = true)]
async fn both_routers_describe_the_change_stream_as_server_sent_events_with_only_a_prefix() {
    let system = node_with(memory_store(), |b| b.host(CounterActor)).await;
    for app in [actor_api(system.clone()), actor_api_read(system.clone())] {
        let document = get_json(&app, "/openapi.json").await;
        let changes = &document["paths"]["/changes"]["get"];
        assert_eq!(changes["operationId"], "streamActorChanges");
        let parameters: Vec<&str> =
            changes["parameters"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!(parameters, ["prefix"], "no limit or cursor");
        let ok = &changes["responses"]["200"];
        let media: Vec<&String> = ok["content"].as_object().unwrap().keys().collect();
        assert_eq!(media, ["text/event-stream"], "no JSON page");
        let stream = &ok["content"]["text/event-stream"];
        assert_eq!(stream["schema"]["type"], "string");
        let example = stream["example"].as_str().unwrap();
        assert!(example.contains("event: resync\ndata: {}\n\n"), "{example}");
        assert!(example.contains("event: changed\ndata: {\"address\":\"order/42\"}\n\n"), "{example}");
        let description = ok["description"].as_str().unwrap();
        for words in ["keep-alive", "Last-Event-ID", "no replay", "store is closed", "first event is `resync`"] {
            assert!(description.contains(words), "{words}: {description}");
        }
        assert!(changes["responses"]["default"]["content"][cicada_axum::PROBLEM_JSON].is_object());
    }
}

/// type-registry, Scenario: Generated API description.
#[tokio::test(start_paused = true)]
async fn only_the_full_document_describes_the_registration_of_a_type() {
    let system = node_with(memory_store(), |b| b).await;
    let full = get_json(&actor_api(system.clone()), "/openapi.json").await;
    let register = &full["paths"]["/types/{name}"]["put"];
    assert_eq!(register["operationId"], "registerType");
    let parameters: Vec<&str> =
        register["parameters"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(parameters, ["name"]);
    let body = &register["requestBody"]["content"]["application/json"]["schema"]["$ref"];
    assert_eq!(body, "#/components/schemas/RegisterTypeRequest");
    let request = &full["components"]["schemas"]["RegisterTypeRequest"];
    assert_eq!(request["required"], serde_json::json!(["state", "messages"]));
    assert_eq!(request["additionalProperties"], false);
    let ok = &register["responses"]["200"]["content"]["application/json"]["schema"]["$ref"];
    assert_eq!(ok, "#/components/schemas/TypeView");
    assert!(register["responses"]["default"]["content"][cicada_axum::PROBLEM_JSON].is_object());
    assert_eq!(full, openapi_document());

    let read = get_json(&actor_api_read(system), "/openapi.json").await;
    let methods: Vec<&String> = read["paths"]["/types/{name}"].as_object().unwrap().keys().collect();
    assert_eq!(methods, ["get"]);
}

#[tokio::test(start_paused = true)]
async fn the_full_router_serves_the_whole_document() {
    let system = node_with(memory_store(), |b| b.host(CounterActor)).await;
    let app = actor_api(system);
    assert_eq!(get_json(&app, "/openapi.json").await, openapi_document());
}

#[tokio::test(start_paused = true)]
async fn the_read_router_has_no_route_that_changes_anything() {
    let system = node_with(memory_store(), |b| b.host(CounterActor)).await;
    let id = unique();
    system.create(&Counter { id: id.clone() }, &CounterState::default()).await.unwrap();
    let app = actor_api_read(system.clone());

    let document = get_json(&app, "/openapi.json").await;
    let served = operations(&document);
    assert!(!served.is_empty());
    assert!(served.iter().all(|(method, _)| !WRITES.contains(&method.as_str())), "{served:?}");

    let actor = format!("/actors/counter/{id}");
    assert_eq!(get(&app, &actor).await.status, StatusCode::OK);
    assert_eq!(get(&app, &format!("{actor}/children")).await.status, StatusCode::OK, "a read route");
    assert!(served.contains(&("get".to_owned(), "/actors/{type}/{key}/children".to_owned())), "{served:?}");
    assert_eq!(get(&app, "/watches").await.status, StatusCode::OK, "a read route");
    assert!(served.contains(&("get".to_owned(), "/watches".to_owned())), "{served:?}");
    assert_eq!(items(&get_json(&app, "/actors/states").await)[0]["address"], format!("counter/{id}"), "a read route");
    assert!(served.contains(&("get".to_owned(), "/actors/states".to_owned())), "{served:?}");
    let refused = [
        call(&app, Method::PUT, &actor, "{}").await,
        call(&app, Method::DELETE, &actor, "").await,
        call(&app, Method::DELETE, "/messages/x", "").await,
        call(&app, Method::DELETE, "/types/counter", "").await,
        call(&app, Method::PUT, "/watches", r#"{"target": "*", "watcher": "counter/x"}"#).await,
        call(&app, Method::DELETE, "/watches?target=*&watcher=counter%2Fx", "").await,
    ];
    for reply in refused {
        assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
    }
    // The write routes on their own paths simply do not exist here.
    let absent = [
        call(&app, Method::POST, &format!("{actor}/messages"), r#"{"type": "Add", "payload": {"n": 1}}"#).await,
        call(&app, Method::POST, &format!("{actor}/mailbox/pause"), "").await,
        call(&app, Method::POST, &format!("{actor}/mailbox/resume"), "").await,
        call(&app, Method::POST, &format!("{actor}/mailbox/purge"), "").await,
        call(&app, Method::POST, &format!("{actor}/turn/cancel"), "").await,
        call(&app, Method::PUT, &format!("{actor}/state"), r#"{"state": {}, "expectedVersion": 0}"#).await,
        call(&app, Method::POST, "/types/counter/pause", "").await,
        call(&app, Method::POST, "/types/counter/resume", "").await,
        call(&app, Method::POST, "/actors/bulk-pause", r#"{"prefix": "counter/"}"#).await,
        call(&app, Method::POST, "/actors/bulk-resume", r#"{"prefix": "counter/"}"#).await,
        call(&app, Method::POST, "/actors/bulk-delete", r#"{"prefix": "counter/"}"#).await,
        call(&app, Method::POST, "/messages/x/cancel", "").await,
        call(&app, Method::POST, "/messages/x/retry", "").await,
        call(&app, Method::POST, "/messages/x/deliver-now", "").await,
    ];
    for reply in absent {
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.text);
    }
    // Not routes of the read router: `/messages/{id}` serves GET and nothing else.
    for path in ["/messages/bulk-cancel", "/messages/bulk-retry", "/messages/bulk-dismiss"] {
        assert_eq!(call(&app, Method::POST, path, "{}").await.status, StatusCode::METHOD_NOT_ALLOWED);
    }
    assert!(system.get_actor(&format!("counter/{id}").parse().unwrap()).await.unwrap().is_some());
}

#[tokio::test(start_paused = true)]
async fn one_type_is_served_by_name() {
    let system = node_with(memory_store(), |b| b.host(CounterActor)).await;
    let app = actor_api(system);
    let found = get_json(&app, "/types/counter").await;
    assert_eq!(found["name"], "counter");
    // Scenario: The view of a type.
    let keys: Vec<&str> = found.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["name", "hash", "state", "messages", "version", "baseVersion", "paused"]);
    assert_problem(&get(&app, "/types/nope").await, 404, cicada::api::problem_types::NO_SUCH_TYPE);
}

/// The scopes an operation's security names, each as a requirement of its own: none for `security: []`.
fn scopes_of(operation: &Value) -> Vec<String> {
    let security = operation["security"].as_array().expect("every operation has security");
    let scope = |one: &Value| {
        assert_eq!(one.as_object().unwrap().keys().collect::<Vec<_>>(), ["bearer"]);
        let scopes = one["bearer"].as_array().unwrap();
        assert_eq!(scopes.len(), 1, "{operation}");
        scopes[0].as_str().unwrap().to_owned()
    };
    security.iter().map(scope).collect()
}

/// management-api, Scenarios: A client generated from the document knows the token; An operator route describes both
/// refusals; The health check is open.
#[tokio::test(start_paused = true)]
async fn the_documents_name_each_route_s_scopes_and_refusals() {
    let system = node_with(memory_store(), |b| b).await;
    let full = get_json(&actor_api(system.clone()), "/openapi.json").await;
    assert_eq!(full, openapi_document());
    let read = get_json(&actor_api_read(system), "/openapi.json").await;
    for document in [&full, &read] {
        let bearer = &document["components"]["securitySchemes"]["bearer"];
        assert_eq!((&bearer["type"], &bearer["scheme"]), (&json!("http"), &json!("bearer")));
        assert!(bearer["description"].as_str().unwrap().contains("one of them is enough"), "{bearer}");
        for (method, path) in operations(document) {
            let operation = &document["paths"][&path][&method];
            let scopes = scopes_of(operation);
            let responses = &operation["responses"];
            let refuses =
                |code: &str| responses[code]["content"][cicada_axum::PROBLEM_JSON]["schema"]["$ref"].is_string();
            assert_eq!(refuses("401"), !scopes.is_empty(), "{method} {path}: 401 exactly when it needs a token");
            let every_token = scopes.is_empty() || scopes == ["read", "worker"];
            assert_eq!(refuses("403"), !every_token, "{method} {path}: 403 where a known token can be refused");
            assert_eq!(scopes, scopes_of(&full["paths"][&path][&method]), "{method} {path}: the same in both");
        }
    }
    let with = |wanted: &str| {
        let named = |m: &str, p: &str| scopes_of(&full["paths"][p][m]).iter().any(|scope| scope == wanted);
        let found = operations(&full).into_iter().filter(|(m, p)| named(m, p));
        let mut found: Vec<(String, String)> = found.map(|(m, p)| (m.to_uppercase(), p)).collect();
        found.sort();
        found
    };
    let mut worker = WORKER_ROUTES.map(|(method, path)| (method.to_owned(), path.to_owned())).to_vec();
    worker.sort();
    assert_eq!(with("worker"), worker);
    let mut reads: Vec<_> = operations(&full).into_iter().map(|(m, p)| (m.to_uppercase(), p)).collect();
    reads.retain(|(method, path)| method == "GET" && path != "/health");
    reads.sort();
    assert_eq!(with("read"), reads, "every GET but the open one, and nothing else");
    assert_eq!(scopes_of(&full["paths"]["/leases"]["post"]), ["worker"]);
    assert_eq!(scopes_of(&full["paths"]["/actors/{type}/{key}"]["delete"]), ["operator"]);
    let health = &full["paths"]["/health"]["get"];
    assert_eq!(health["security"], json!([]));
    assert!(health["responses"].get("401").is_none() && health["responses"].get("403").is_none());
}

/// management-api, Scenario: A new problem type does not break an older client.
#[test]
fn the_problem_type_lists_every_problem_type_as_examples_without_an_enum() {
    let document = openapi_document();
    let problem_type = &document["components"]["schemas"]["Problem"]["properties"]["type"];
    assert_eq!(problem_type["examples"], json!(cicada::api::problem_types::ALL));
    assert_eq!(problem_type["type"], "string");
    assert!(problem_type.get("enum").is_none(), "an enum would break an older client on a new type");
}

/// A document describes itself, and holds no schema that nothing refers to.
#[test]
fn the_document_has_its_own_route_and_only_schemas_that_are_used() {
    let document = openapi_document();
    let get = &document["paths"]["/openapi.json"]["get"];
    assert_eq!(get["operationId"], "getOpenapiDocument");
    assert_eq!(scopes_of(get), ["read", "worker"]);
    let schema = &get["responses"]["200"]["content"]["application/json"]["schema"];
    assert_eq!((&schema["type"], &schema["additionalProperties"]), (&json!("object"), &json!(true)), "{schema}");
    let text = document.to_string();
    for name in document["components"]["schemas"].as_object().unwrap().keys() {
        assert!(text.contains(&format!("\"#/components/schemas/{name}\"")), "nothing refers to {name}");
    }
}

/// The routes of another crate or of a host: a document that `actor_api_documenting` serves with its own.
#[tokio::test(start_paused = true)]
async fn the_routes_of_others_are_in_the_served_document_and_a_clash_is_an_error() {
    let system = node_with(memory_store(), |b| b).await;
    let documenting = |others: &[ApiRoutes]| actor_api_documenting(system.clone(), ApiConfig::default(), others);
    let part = |path: &str, schemas: Value| {
        let schema = json!({"$ref": "#/components/schemas/Report"});
        let ok = json!({"description": "ok", "content": {"application/json": {"schema": schema}}});
        let document = json!({
            "paths": {path: {"get": {"operationId": "getReport", "responses": {"200": ok}}}},
            "components": {"schemas": schemas},
        });
        ApiRoutes::new(axum::Router::new(), document)
    };
    let report = json!({"Report": {"type": "string"}});
    let others = [part("/reports", report.clone()), axum::Router::new().into()];
    let served = get_json(&documenting(&others).unwrap().into(), "/openapi.json").await;
    assert_eq!(served["paths"]["/reports"]["get"]["security"], json!([{"bearer": ["operator"]}]), "states no scope");
    assert_eq!(served["components"]["schemas"]["Report"], report["Report"]);
    assert!(served["paths"]["/actors"].is_object());

    let other = part("/other", json!({"Report": {"type": "integer"}}));
    let clash = documenting(&[others[0].clone(), other]).unwrap_err().to_string();
    assert!(clash.contains("`Report`"), "{clash}");
    let taken = documenting(&[part("/actors", report)]).unwrap_err().to_string();
    assert!(taken.contains("GET /actors"), "{taken}");
}

/// A host that answers its errors with `cicada::api::Problem` has that schema as `schemars` writes it, in its own
/// document by a generator or by `schema_for!`; the node's says more of `type`.
#[tokio::test(start_paused = true)]
async fn a_host_route_that_answers_with_the_problem_of_cicada_is_no_clash() {
    let system = node_with(memory_store(), |b| b).await;
    let mut settings = schemars::generate::SchemaSettings::draft2020_12();
    settings.definitions_path = "/components/schemas".into();
    let mut generator = settings.into_generator();
    generator.subschema_for::<cicada::api::Problem>();
    let generated = json!(generator.take_definitions(true)["Problem"]);
    let mut own_types = json!(schemars::schema_for!(cicada::api::Problem));
    own_types["properties"]["type"]["examples"] = json!(["https://shop.example/out-of-stock"]);

    for problem in [generated, own_types] {
        let schema = json!({"$ref": "#/components/schemas/Problem"});
        let failed = json!({"description": "no", "content": {"application/problem+json": {"schema": schema}}});
        let document = json!({
            "paths": {"/orders": {"get": {"operationId": "getOrders", "responses": {"default": failed}}}},
            "components": {"schemas": {"Problem": problem}},
        });
        let host = ApiRoutes::new(axum::Router::new(), document);
        let api = actor_api_documenting(system.clone(), ApiConfig::default(), &[host]).unwrap();
        let served = get_json(&api.into(), "/openapi.json").await;
        assert!(served["paths"]["/orders"].is_object());
        let merged = &served["components"]["schemas"]["Problem"]["properties"]["type"];
        let node = &openapi_document()["components"]["schemas"]["Problem"]["properties"]["type"];
        assert_eq!(merged["description"], node["description"], "what the node says of it stays");
        let mut types = node["examples"].as_array().unwrap().clone();
        types.extend(problem["properties"]["type"]["examples"].as_array().into_iter().flatten().cloned());
        assert_eq!(merged["examples"], json!(types));
    }
}
