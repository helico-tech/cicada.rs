//! How many statements a page of the list of flow runs needs (ADR 0133): as many for 100 runs as for one, on SQLite. It
//! counts what sqlx logs, for the whole process, so this file holds one test.
#![cfg(feature = "http")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use cicada::prelude::*;
use cicada::runtime::CreateActorResult;
use cicada::store::SqliteOptions;
use cicada::{CreateOptions, Store};
use cicada_actors::{Flow, FlowActor, FlowRuns, Step, flow_routes};
use serde_json::{Value, json};
use tower::ServiceExt;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};

static STATEMENTS: AtomicUsize = AtomicUsize::new(0);

struct CountStatements;

impl<S: tracing::Subscriber> Layer<S> for CountStatements {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() == "sqlx::query" {
            STATEMENTS.fetch_add(1, Ordering::SeqCst);
        }
    }
}

struct Review;

impl Flow for Review {
    const TYPE: &'static str = "review";
    type Input = u32;
    type Output = ();

    async fn run(&self, step: &mut Step, _: u32) -> HandlerResult {
        step.signal("go").await
    }
}

/// The page at `path` and the number of statements that it took.
async fn page(routes: &Router, path: &str) -> (Value, usize) {
    let before = STATEMENTS.load(Ordering::SeqCst);
    let request = Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = routes.clone().oneshot(request).await.unwrap();
    assert!(response.status().is_success(), "{path}");
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (serde_json::from_slice(&bytes).unwrap(), STATEMENTS.load(Ordering::SeqCst) - before)
}

#[tokio::test]
async fn a_page_of_100_runs_takes_as_many_statements_as_a_page_of_one() {
    let counted = tracing_subscriber::registry().with(CountStatements.with_filter(LevelFilter::DEBUG));
    tracing::subscriber::set_global_default(counted).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Store::sqlite(dir.path().join("runs.db"), SqliteOptions::default()).await.unwrap();
    let system = ActorSystem::builder(store.clone()).host(FlowActor::new(Review)).project(FlowRuns).build();
    let routes: Router = flow_routes(system.clone()).into();
    system.start().await.unwrap();
    // Every second run is stuck: its message is gone, so the page reads its state as well.
    for n in 0..100 {
        let run = ActorAddress::parse(&format!("review/r{n:03}")).unwrap();
        let state = json!({"input": n, "armed": if n % 2 == 1 { json!("gone") } else { json!(null) }, "journal":
            [{"kind": "signal", "id": "go", "until": null, "outcome": null}]});
        let created = system.create_actor_with(&run, state, CreateOptions::new()).await.unwrap();
        assert!(matches!(created, CreateActorResult::Created), "{created:?}");
    }
    let mut listed = 0;
    for _ in 0..600 {
        let (all, _) = page(&routes, "/flows").await;
        listed = all["items"].as_array().unwrap().len();
        if listed == 100 && all["complete"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(listed, 100, "the list is built");
    // Nothing else reads the store from here on.
    system.stop().await;

    let stuck = |page: &Value| page["items"].as_array().unwrap().iter().filter(|run| run["stuck"].is_object()).count();
    let mut statements = Vec::new();
    for (path, runs, stuck_runs) in [
        ("/flows?prefix=review/r001&limit=1", 1, 1),
        ("/flows?limit=100", 100, 50),
        ("/flows?stuck=true&limit=1", 1, 1),
        ("/flows?stuck=true&limit=100", 50, 50),
    ] {
        let (found, taken) = page(&routes, path).await;
        assert_eq!((found["items"].as_array().unwrap().len(), stuck(&found)), (runs, stuck_runs), "{path}");
        statements.push(taken);
    }
    assert!(statements[0] > 0, "sqlx logs what it runs");
    assert!(statements.iter().all(|taken| *taken == statements[0]), "{statements:?}");
    println!("{statements:?} statements a page");
    store.close().await;
}
