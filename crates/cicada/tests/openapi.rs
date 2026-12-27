//! `docs/openapi.json`, the OpenAPI document of every route that the crates describe. Only this crate can depend on all
//! of them, so a schema name that two of them use for different things fails here, and not at the start of a user's node.

use std::collections::BTreeSet;

use axum::body::{Body, to_bytes};
use axum::http::Request;
use cicada::actors::flow_routes;
use cicada::agents::AgentRunRoutes;
use cicada::axum::{ApiConfig, ApiRoutes, actor_api_documenting};
use cicada::containers::{ContainerRoutes, FakeRuntime};
use cicada::{ActorSystem, Store};
use serde_json::Value;
use tower::ServiceExt;

const COMMITTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/openapi.json");

/// What a node with the routes of every crate answers at `GET /openapi.json`. A crate that gets described routes adds
/// them here.
async fn served() -> Value {
    let system = ActorSystem::builder(Store::memory()).build();
    let containers = ContainerRoutes::new(FakeRuntime::new()).build(system.clone());
    let runs = AgentRunRoutes::new().build(system.clone());
    let parts: [ApiRoutes; 3] = [flow_routes(system.clone()), containers, runs];
    let api = actor_api_documenting(system, ApiConfig::default(), &parts).unwrap();
    let request = Request::get("/openapi.json").body(Body::empty()).unwrap();
    let response = axum::Router::from(api).oneshot(request).await.unwrap();
    serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap()
}

#[tokio::test]
async fn the_committed_document_is_current() {
    let current = serde_json::to_string_pretty(&served().await).unwrap() + "\n";
    if std::env::var("CICADA_UPDATE_OPENAPI").is_ok_and(|v| v == "true") {
        std::fs::write(COMMITTED, &current).unwrap();
    }
    let on_disk = std::fs::read_to_string(COMMITTED).unwrap_or_default();
    assert!(on_disk == current, "docs/openapi.json is out of date; run the tests with CICADA_UPDATE_OPENAPI=true");
}

/// A client is generated from the ids, so each names one operation; and every operation says what token it needs.
#[tokio::test]
async fn each_operation_has_an_id_of_its_own_and_a_scope() {
    let document = served().await;
    let mut ids = BTreeSet::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            let id = operation["operationId"].as_str().unwrap_or_else(|| panic!("{method} {path} has no id"));
            assert!(ids.insert(id.to_owned()), "two operations are {id}");
            assert!(operation["security"].is_array(), "{method} {path}");
        }
    }
    assert!(ids.contains("getOpenapiDocument") && ids.contains("startFlowRun"), "{ids:?}");
}
