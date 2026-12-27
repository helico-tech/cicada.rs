//! What a token of each scope reaches (ADR 0126), on a node that serves the described routes of every crate, as `App`
//! guards them. Only this crate can depend on all of them.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use cicada::actors::{TopicActor, flow_routes};
use cicada::app::{App, Env};
use cicada::containers::{ContainerRoutes, FakeRuntime};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tower::ServiceExt;

/// What a `worker` token reaches: the routes of a worker and of a program that starts work. Every other write needs
/// `operator`, and every `GET` takes a `read` token; a route that is added later is checked by these two rules.
const WORKER: [(&str, &str); 21] = [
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
    ("GET", "/flows/types"),
    ("GET", "/flows/{type}/{key}"),
    ("PUT", "/flows/{type}/{key}"),
    ("POST", "/flows/{type}/{key}/signals"),
    ("POST", "/flows/{type}/{key}/cancel"),
    ("POST", "/flows/{type}/{key}/retry"),
    ("GET", "/containers/{type}/{key}"),
    ("GET", "/containers/{type}/{key}/log"),
    ("GET", "/containers/{type}/{key}/log/stream"),
];

const SCOPES: [&str; 3] = ["read", "worker", "operator"];

/// The token of the scope `name`.
fn token(name: &str) -> String {
    format!("{name}-0123456789abcdef0123456789abcdef")
}

/// The answer to `method path` with the token of `scope`.
async fn ask(routes: &Router, method: &Method, path: &str, scope: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(scope) = scope {
        request = request.header("authorization", format!("Bearer {}", token(scope)));
    }
    routes.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
}

#[tokio::test]
async fn each_scope_reaches_what_the_table_says_on_every_described_route() {
    let folder = tempfile::tempdir().unwrap();
    let store = folder.path().join("a.db");
    let (send, receive) = oneshot::channel();
    let line = |scope: &str| {
        let digest = Sha256::digest(token(scope));
        format!("{scope} sha256:{}\n", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
    };
    // A crate that gets described routes adds them here: the test compares the document with `docs/openapi.json`.
    let app = App::new()
        .host(TopicActor)
        .routes(flow_routes)
        .routes(|system| ContainerRoutes::new(FakeRuntime::new()).build(system))
        .tokens(SCOPES.map(line).concat())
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
            let for_worker = WORKER.contains(&(method.as_str(), template));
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
