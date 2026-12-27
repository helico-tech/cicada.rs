//! What a token of each scope reaches (ADR 0126), on a node that serves the described routes of every crate, as `App`
//! guards them. Only this crate can depend on all of them.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use cicada::actors::{TopicActor, flow_routes};
use cicada::agents::AgentRunRoutes;
use cicada::app::{App, Env};
use cicada::containers::{ContainerRoutes, FakeRuntime};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tower::ServiceExt;

/// The columns of [`WORKER`], for a `worker` token that is limited to types (ADR 0146): what it reaches with a type
/// that it hosts, one that it only calls, and another one.
const OPEN: [bool; 3] = [true, true, true];
const HOSTS: [bool; 3] = [true, false, false];
const CALLS: [bool; 3] = [true, true, false];
const OF_OTHERS: [bool; 3] = [false, true, false];

/// What a `worker` token reaches: the routes of a worker and of a program that starts work. Every other write needs
/// `operator`, and every `GET` takes a `read` token; a route that is added later is checked by these two rules. One
/// that takes a `worker` token needs a line here, which says what a limited token gets there.
const WORKER: [(&str, &str, [bool; 3]); 25] = [
    ("GET", "/openapi.json", OPEN),
    ("GET", "/node", OPEN),
    ("GET", "/types", OPEN),
    ("GET", "/types/{name}", OPEN),
    ("PUT", "/types/{name}", HOSTS),
    ("POST", "/leases", HOSTS),
    ("POST", "/leases/renew", HOSTS),
    ("POST", "/leases/release", HOSTS),
    ("POST", "/leases/complete", HOSTS),
    ("PUT", "/actors/{type}/{key}", CALLS),
    ("POST", "/actors/{type}/{key}/messages", CALLS),
    ("PUT", "/watches", HOSTS),
    ("GET", "/flows/types", OPEN),
    ("GET", "/flows/{type}/{key}", CALLS),
    ("PUT", "/flows/{type}/{key}", CALLS),
    ("POST", "/flows/{type}/{key}/signals", CALLS),
    ("POST", "/flows/{type}/{key}/cancel", CALLS),
    ("POST", "/flows/{type}/{key}/retry", CALLS),
    ("GET", "/containers/{type}/{key}", OF_OTHERS),
    ("GET", "/containers/{type}/{key}/log", OF_OTHERS),
    ("GET", "/containers/{type}/{key}/log/stream", OF_OTHERS),
    ("GET", "/agent-runs/{type}/{key}/transcript", OF_OTHERS),
    ("GET", "/agent-runs/{type}/{key}/files", OF_OTHERS),
    ("GET", "/agent-runs/{type}/{key}/files/content", OF_OTHERS),
    ("POST", "/agent-runs/{type}/{key}/stop", OF_OTHERS),
];

/// The types of the columns, for the limit [`LIMIT`].
const TYPES: [&str; 3] = ["shop.order", "crm.report", "cicada.topic"];
const LIMIT: &str = " hosts=shop.* calls=crm.report";

const SCOPES: [&str; 3] = ["read", "worker", "operator"];

/// The token of the scope `name`.
fn token(name: &str) -> String {
    format!("{name}-0123456789abcdef0123456789abcdef")
}

/// The answer to `method path` with the token of `scope`.
async fn ask(routes: &Router, method: &Method, path: &str, scope: Option<&str>) -> axum::response::Response {
    ask_with(routes, method, path, scope, Body::empty()).await
}

/// [`ask`] with a body.
async fn ask_with(
    routes: &Router,
    method: &Method,
    path: &str,
    scope: Option<&str>,
    body: Body,
) -> axum::response::Response {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(scope) = scope {
        request = request.header("authorization", format!("Bearer {}", token(scope)));
    }
    routes.clone().oneshot(request.body(body).unwrap()).await.unwrap()
}

/// A body for a route that names its actors there, for the type `name`; empty for another one.
fn body(template: &str, name: &str) -> Body {
    let actor = format!("{name}/x");
    let body = match template {
        "/leases" => json!({"owner": "w", "types": {name: "sha256:0"}, "limit": 1}),
        "/leases/renew" | "/leases/release" => json!({"actor": actor, "epoch": 1}),
        "/leases/complete" => {
            let report = json!({"kind": "returned", "state": {"kind": "unchanged"}, "effects": {}});
            json!({"actor": actor, "epoch": 1, "messageId": "m", "report": report})
        }
        "/actors/{type}/{key}" => json!({"state": {}}),
        "/watches" => json!({"target": actor, "watcher": actor}),
        _ => return Body::empty(),
    };
    Body::from(body.to_string())
}

#[tokio::test]
async fn each_scope_reaches_what_the_table_says_on_every_described_route() {
    let folder = tempfile::tempdir().unwrap();
    let store = folder.path().join("a.db");
    let (send, receive) = oneshot::channel();
    let line = |scope: &str, name: &str, words: &str| {
        let digest = Sha256::digest(token(name));
        format!("{scope} sha256:{}{words}\n", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
    };
    // A crate that gets described routes adds them here: the test compares the document with `docs/openapi.json`.
    let app = App::new()
        .host(TopicActor)
        .routes(flow_routes)
        .routes(|system| ContainerRoutes::new(FakeRuntime::new()).build(system))
        .routes(|system| AgentRunRoutes::new().build(system))
        .tokens(SCOPES.map(|scope| line(scope, scope, "")).concat() + &line("worker", "limited", LIMIT))
        .http(move |routes, _| {
            let _ = send.send(routes.clone());
            routes
        });
    let args = ["app", "serve", "--listen", "127.0.0.1:0", "--store", store.to_str().unwrap()].map(Into::into).to_vec();
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn(app.run_with(args, Env::new(), std::io::sink(), async move {
        let _ = stopped.await;
    }));
    let Ok(routes) = receive.await else { panic!("serve ended: {:?}", serving.await) };

    let served = ask(&routes, &Method::GET, "/openapi.json", Some("read")).await;
    let served: Value = serde_json::from_slice(&to_bytes(served.into_body(), usize::MAX).await.unwrap()).unwrap();
    let committed: Value = serde_json::from_str(include_str!("../../../docs/openapi.json")).unwrap();
    assert_eq!(served["paths"], committed["paths"], "the routes of every crate");

    let mut worker = 0;
    for (template, item) in served["paths"].as_object().unwrap() {
        let path: Vec<&str> = template.split('/').map(|part| if part.starts_with('{') { "x" } else { part }).collect();
        let path = path.join("/");
        for key in item.as_object().unwrap().keys() {
            let method: Method = key.to_uppercase().parse().unwrap();
            let open = template == "/health";
            let row = WORKER.iter().find(|(m, route, _)| (*m, *route) == (method.as_str(), template));
            let for_worker = row.is_some();
            worker += usize::from(for_worker);
            let reads = method == Method::GET;
            let methods = if reads { vec![method, Method::HEAD] } else { vec![method] };
            for method in methods {
                let none = ask(&routes, &method, &path, None).await.status();
                assert_eq!(none == StatusCode::UNAUTHORIZED, !open, "{method} {template} without a token: {none}");
                for (scope, reached) in SCOPES.into_iter().zip([reads, open || for_worker, true]) {
                    let status = ask(&routes, &method, &path, Some(scope)).await.status();
                    assert_eq!(status != StatusCode::FORBIDDEN, reached, "{method} {template} as {scope}: {status}");
                    assert_ne!(status, StatusCode::UNAUTHORIZED, "{method} {template} as {scope}");
                }
                let reached = if open { OPEN } else { row.map_or([false; 3], |(.., reached)| *reached) };
                for (name, reached) in TYPES.into_iter().zip(reached) {
                    let path = template.replace("{type}", name).replace("{name}", name).replace("{key}", "x");
                    let answer = ask_with(&routes, &method, &path, Some("limited"), body(template, name)).await;
                    let status = answer.status();
                    assert_eq!(status != StatusCode::FORBIDDEN, reached, "{method} {path} with a limit: {status}");
                }
            }
        }
    }
    assert_eq!(worker, WORKER.len(), "each route of the table is in the document");
    // Left out of the table on purpose: keys are easy to guess, and the files can hold secrets (ADR 0141).
    for path in ["/containers/x/x/files", "/containers/x/x/files/content?path=/out/a"] {
        assert_eq!(ask(&routes, &Method::GET, path, Some("worker")).await.status(), StatusCode::FORBIDDEN, "{path}");
    }
    stop.send(()).unwrap();
    serving.await.unwrap().unwrap();
}
