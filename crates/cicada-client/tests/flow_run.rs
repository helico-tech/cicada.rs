//! Flow runs and ready-made actors through an `ActorClient` alone, without a `Worker`, against a served node.

mod common;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{MatchedPath, Request};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::IntoResponse;
use cicada::api::flows::{
    BulkCancelFlowRunsRequest, BulkRetryFlowRunsRequest, FlowRunInclude, FlowRunStatus, FlowRunStuckReason,
    StartFlowRunRequest,
};
use cicada::prelude::*;
use cicada::runtime::{CreateActorResult, NodeConfig, Worker, WorkerConfig};
use cicada::store::{MessageId, SqliteOptions};
use cicada::{ActorApiError, CreateOptions, Store};
use cicada_actors::{
    Flow, FlowActor, FlowOutcome, FlowRun, FlowRuns, FlowStatus, Permits, PermitsActor, PermitsState, Step, flow_routes,
};
use cicada_axum::{ApiConfig, ApiRoutes, Scope, actor_api, actor_api_documenting};
use cicada_client::{ActorClient, FlowRunsQuery};
use common::*;
use serde_json::json;

/// Counts the letters of its input, after a sleep of an hour for `later`; `bad` fails, and `ask` counts
/// those of a signal; `once`, `twice` and `worker` each fail the first time.
struct Count;

/// The texts that failed already.
static FAILED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

impl Flow for Count {
    const TYPE: &'static str = "count";
    type Input = String;
    type Output = usize;

    async fn run(&self, step: &mut Step, text: String) -> Result<usize, HandlerError> {
        match text.as_str() {
            "bad" => return Err(HandlerError::permanent("bad text")),
            "later" => step.sleep("nap", Duration::from_secs(3600)).await?,
            "ask" => return Ok(step.signal::<String>("text").await?.len()),
            _ => {}
        }
        step.run("count", |_key| async move {
            if matches!(text.as_str(), "once" | "twice" | "worker") && FAILED.lock().unwrap().insert(text.clone()) {
                return Err(HandlerError::permanent("a bug"));
            }
            Ok(text.len())
        })
        .await
    }
}

const WAIT: Duration = Duration::from_secs(30);

async fn client() -> ActorClient {
    let system = node_with(|node| node.host(FlowActor::new(Count)).host(PermitsActor)).await;
    ActorClient::new(serve(actor_api(system)).await)
}

#[tokio::test]
async fn a_client_alone_starts_a_run_and_awaits_its_end() {
    let client = client().await;
    let run = FlowRun::<Count>::named("c1").start(&client, "abc".to_owned()).await.unwrap();
    assert!(run.created());
    let done = FlowOutcome::FlowDone { run: run.run().address().unwrap(), output: 3 };
    assert_eq!(run.result(WAIT).await.unwrap(), done);
    assert_eq!(run.status().await.unwrap(), FlowStatus::Done);

    let failed = FlowRun::<Count>::named("c2").start(&client, "bad".to_owned()).await.unwrap();
    let outcome = failed.result(WAIT).await.unwrap();
    assert!(matches!(&outcome, FlowOutcome::FlowFailed { reason, .. } if reason == "bad text"), "{outcome:?}");
}

#[tokio::test]
async fn a_client_alone_times_out_on_a_run_and_cancels_it() {
    let client = client().await;
    FlowRun::<Count>::named("c1").start(&client, "later".to_owned()).await.unwrap();
    let run = FlowRun::<Count>::named("c1").handle(&client);
    let error = run.result(Duration::from_millis(200)).await.unwrap_err();
    assert!(matches!(error, ActorApiError::TimedOut(_)), "{error}");
    run.cancel().await.unwrap();
    assert!(matches!(run.result(WAIT).await.unwrap(), FlowOutcome::FlowCancelled { .. }));

    let missing = FlowRun::<Count>::named("nobody").handle(&client).result(WAIT).await.unwrap_err();
    assert!(matches!(missing, ActorApiError::NoSuchInstance(_)), "{missing}");
}

#[tokio::test]
async fn a_client_alone_signals_a_run() {
    let client = client().await;
    let run = FlowRun::<Count>::named("c1").start(&client, "ask".to_owned()).await.unwrap();
    run.signal("text", "abcd").await.unwrap();
    assert!(matches!(run.result(WAIT).await.unwrap(), FlowOutcome::FlowDone { output: 4, .. }));
    let refused = run.signal("the text", "abcd").await.unwrap_err();
    assert!(matches!(refused, ActorApiError::Invalid(_)), "{refused}");
}

/// On a server without the flow routes: with a token of the scope `worker` a run starts, takes a signal and is
/// cancelled, but the reads of its state are refused at once.
#[tokio::test]
async fn a_worker_token_starts_and_cancels_a_run_and_does_not_read_it() {
    let system = node_with(|node| node.host(FlowActor::new(Count))).await;
    let client = ActorClient::new(serve(for_a_worker(api(&system))).await);
    let run = FlowRun::<Count>::named("c1").start(&client, "ask".to_owned()).await.unwrap();
    for refused in [run.status().await.unwrap_err(), run.result(WAIT).await.unwrap_err()] {
        assert!(matches!(&refused, ActorApiError::Fatal(why) if why.contains("403")), "{refused:?}");
    }
    run.signal("other", "abcd").await.unwrap();
    run.cancel().await.unwrap();
    let ended = FlowRun::<Count>::named("c1").handle(&system).result(WAIT).await.unwrap();
    assert!(matches!(ended, FlowOutcome::FlowCancelled { .. }), "{ended:?}");
}

#[tokio::test]
async fn a_client_alone_retries_a_failed_run() {
    let client = client().await;
    let run = FlowRun::<Count>::named("c1").start(&client, "once".to_owned()).await.unwrap();
    assert!(matches!(run.result(WAIT).await.unwrap(), FlowOutcome::FlowFailed { .. }));
    run.retry().await.unwrap();
    assert!(matches!(run.result(WAIT).await.unwrap(), FlowOutcome::FlowDone { output: 4, .. }));
    let refused = run.retry().await.unwrap_err();
    assert_eq!(refused, ActorApiError::Invalid("count/c1 is done; only a failed run can be retried".into()));
}

#[tokio::test]
async fn a_client_alone_sets_up_a_pool_with_ensure() {
    let client = client().await;
    let builds = Permits::named("builds");
    assert!(builds.ensure(&client, PermitsState::new(2, 10).unwrap()).await.unwrap(), "created");
    assert!(!builds.ensure(&client, PermitsState::new(4, 10).unwrap()).await.unwrap(), "existed: resized");
    let resized = |s: PermitsState| (s.capacity == 4).then_some(());
    client.wait_state(&builds, WAIT, resized).await.unwrap();
}

// ---- the flow routes (ADR 0122) ----

/// `routes` as a token of the scope `worker` reaches them: `serve` checks each part by its own scopes too.
fn for_a_worker(routes: ApiRoutes) -> axum::Router {
    let scopes = Arc::new(routes.scopes());
    axum::Router::from(routes).layer(middleware::from_fn(move |request: Request, next: Next| {
        let scopes = scopes.clone();
        async move {
            let template = request.extensions().get::<MatchedPath>().map(MatchedPath::as_str);
            if scopes.needed(request.method(), template).is_some_and(|needed| !needed.contains(&Scope::Worker)) {
                return (StatusCode::FORBIDDEN, "the token has not the scope of the route").into_response();
            }
            next.run(request).await
        }
    }))
}

fn api(system: &ActorSystem) -> ApiRoutes {
    actor_api_documenting(system.clone(), ApiConfig::default(), &[]).unwrap()
}

fn address(run: &str) -> ActorAddress {
    ActorAddress::parse(run).unwrap()
}

/// The handle reads the run through the flow routes, so everything it does works with a `worker` token.
#[tokio::test]
async fn with_the_flow_routes_a_worker_token_reads_and_retries_a_run() {
    let system = node_with(|node| node.host(FlowActor::new(Count))).await;
    let app = for_a_worker(api(&system)).merge(for_a_worker(flow_routes(system)));
    let client = ActorClient::new(serve(app).await);

    let run = FlowRun::<Count>::named("r1").start(&client, "ask".to_owned()).await.unwrap();
    assert_eq!(run.status().await.unwrap(), FlowStatus::Running);
    let late = run.result(Duration::from_millis(200)).await.unwrap_err();
    assert!(matches!(late, ActorApiError::TimedOut(_)), "{late}");
    let refused = run.retry().await.unwrap_err();
    assert_eq!(refused, ActorApiError::Invalid("count/r1 is running; only a failed run can be retried".into()));
    run.signal("text", "abcd").await.unwrap();
    assert!(matches!(run.result(WAIT).await.unwrap(), FlowOutcome::FlowDone { output: 4, .. }));

    let failed = FlowRun::<Count>::named("r2").start(&client, "twice".to_owned()).await.unwrap();
    assert!(matches!(failed.result(WAIT).await.unwrap(), FlowOutcome::FlowFailed { .. }));
    failed.retry().await.unwrap();
    assert!(matches!(failed.result(WAIT).await.unwrap(), FlowOutcome::FlowDone { output: 5, .. }));

    let missing = FlowRun::<Count>::named("nobody").handle(&client).status().await.unwrap_err();
    assert!(matches!(missing, ActorApiError::NoSuchInstance(_)), "{missing}");
}

/// A `403` for a run is about that run when the flow routes are at this address: the handle gives its reason. Else no
/// route is there, and the handle reads the state of the actor.
#[tokio::test]
async fn a_refusal_of_a_run_is_not_taken_for_a_missing_route() {
    for (closed, refused) in [("/flows/count/", true), ("/flows/", false)] {
        let system = node_with(|node| node.host(FlowActor::new(Count))).await;
        FlowRun::<Count>::named("r1").start(&system, "ask".to_owned()).await.unwrap();
        let app = actor_api(system.clone()).merge(flow_routes(system));
        let app = app.layer(middleware::from_fn(move |request: Request, next: Next| async move {
            if request.uri().path().starts_with(closed) {
                return (StatusCode::FORBIDDEN, "not this run").into_response();
            }
            next.run(request).await
        }));
        let client = ActorClient::new(serve(app).await);
        let status = FlowRun::<Count>::named("r1").handle(&client).status().await;
        if refused {
            assert!(matches!(&status, Err(ActorApiError::Fatal(why)) if why.contains("not this run")), "{status:?}");
        } else {
            assert_eq!(status.unwrap(), FlowStatus::Running);
        }
    }
}

/// A node that hosts nothing, and a worker over HTTP that hosts the flow: every route works by the registered contract.
#[tokio::test]
async fn a_flow_that_only_a_worker_over_http_hosts_has_the_five_routes() {
    let system = node_with(|node| node).await;
    let base = serve(actor_api(system.clone()).merge(flow_routes(system))).await;
    let client = ActorClient::new(&base);
    let config = WorkerConfig { poll_interval: Duration::from_millis(50), ..WorkerConfig::default() };
    let worker = Worker::builder(ActorClient::new(&base)).config(config).host(FlowActor::new(Count)).build();
    worker.start().await.unwrap();

    let run = address("count/w1");
    let refused = client.start_run(&run, json!(5)).await.unwrap_err();
    assert_eq!(refused.problem().unwrap().status, 422, "{refused}");
    assert!(client.start_run(&run, json!("ask")).await.unwrap().created);
    assert!(!client.start_run(&run, json!("other")).await.unwrap().created);
    let id = MessageId::new("s1").unwrap();
    assert!(!client.signal_run(&run, "text", json!("abcd"), Some(id.clone())).await.unwrap().duplicate);
    assert!(client.signal_run(&run, "text", json!("abcd"), Some(id)).await.unwrap().duplicate);
    let done = client.wait_run(&run, WAIT, 0).await.unwrap().unwrap();
    assert_eq!((done.status, done.output), (FlowRunStatus::Done, Some(json!(4))));

    let cancelled = address("count/w2");
    client.start_run(&cancelled, json!("ask")).await.unwrap();
    client.cancel_run(&cancelled).await.unwrap();
    assert_eq!(client.wait_run(&cancelled, WAIT, 0).await.unwrap().unwrap().status, FlowRunStatus::Cancelled);

    let failed = address("count/w3");
    client.start_run(&failed, json!("worker")).await.unwrap();
    let end = client.wait_run(&failed, WAIT, 0).await.unwrap().unwrap();
    assert_eq!((end.status, end.not_retryable), (FlowRunStatus::Failed, None));
    let retried = client.retry_run(&failed).await.unwrap();
    assert_eq!(retried.retries, 1);
    let end = client.wait_run(&failed, WAIT, retried.retries).await.unwrap().unwrap();
    assert_eq!((end.status, end.output, end.retries), (FlowRunStatus::Done, Some(json!(6)), 1));

    assert_eq!(client.get_run(&address("count/nobody")).await.unwrap(), None);
    worker.stop().await;
}

/// Every condition of the query reaches the server.
#[tokio::test]
async fn the_runs_of_every_flow_are_listed_by_the_conditions_of_a_query() {
    let system = node_with(|node| node.host(FlowActor::new(Count)).project(FlowRuns)).await;
    let client = ActorClient::new(serve(flow_routes(system.clone()).into()).await);
    let labelled = CreateOptions::new().label("team", "core");
    let initial = serde_json::to_value(FlowRun::<Count>::initial("ask".to_owned())).unwrap();
    let created = system.create_actor_with(&address("count/a"), initial, labelled).await.unwrap();
    assert_eq!(created, CreateActorResult::Created);
    client.start_run(&address("count/b"), json!("abc")).await.unwrap();
    let done = FlowRunsQuery::new().status(FlowRunStatus::Done);
    eventually(async || client.list_runs(&done).await.unwrap().items.len() == 1).await;

    let started = client.get_run(&address("count/b")).await.unwrap().unwrap().started_at;
    let found = async |query: FlowRunsQuery| {
        let page = client.list_runs(&query).await.unwrap();
        assert!(page.complete);
        page.items.into_iter().map(|run| run.key).collect::<Vec<_>>()
    };
    let all = FlowRunsQuery::new;
    let long = Duration::from_secs(60);
    assert_eq!(found(all().flow_type("count").flow_type("other").oldest_first()).await, ["a", "b"]);
    assert_eq!(found(all().status(FlowRunStatus::Running).status(FlowRunStatus::Failed)).await, ["a"]);
    assert_eq!(found(all().prefix("count/b")).await, ["b"]);
    assert_eq!(found(all().label("team", "core")).await, ["a"]);
    assert!(found(all().parent(&address("count/a"))).await.is_empty());
    assert_eq!(found(all().started_since(started - long).started_until(started + long)).await.len(), 2);
    assert!(found(all().started_since(started + long)).await.is_empty());
    assert!(found(all().started_until(started - long)).await.is_empty());
    assert_eq!(found(all().ended_since(started)).await, ["b"]);
    assert_eq!(found(all().ended_until(started + long)).await, ["b"]);
    assert!(found(all().ended_until(started)).await.is_empty());
    let first = client.list_runs(&all().oldest_first().limit(1)).await.unwrap();
    assert_eq!(found(all().oldest_first().limit(1).after(first.next.unwrap())).await, ["b"]);
}

/// A run that was only created, by a start that was cut off, is stuck: the client finds it, reads its steps and moves
/// it on.
#[tokio::test]
async fn a_client_finds_a_stuck_run_reads_its_steps_and_moves_it_on() {
    let system = node_with(|node| node.host(FlowActor::new(Count)).project(FlowRuns)).await;
    let client = ActorClient::new(serve(flow_routes(system.clone()).into()).await);
    let labels = [("team".to_owned(), "core".to_owned())].into();
    let request = StartFlowRunRequest { input: json!("ask"), labels };
    assert!(client.start_run_with(&address("count/a"), &request).await.unwrap().created);
    let initial = serde_json::to_value(FlowRun::<Count>::initial("ask".to_owned())).unwrap();
    assert_eq!(system.create_actor(&address("count/b"), initial).await.unwrap(), CreateActorResult::Created);

    let stuck = FlowRunsQuery::new().stuck();
    eventually(async || client.list_runs(&stuck).await.unwrap().items.iter().any(|run| run.key == "b")).await;
    let run = address("count/b");
    let seen = client.get_run(&run).await.unwrap().unwrap();
    assert_eq!(seen.stuck.unwrap().reason, FlowRunStuckReason::NotStarted);
    assert_eq!((seen.input, seen.steps), (None, None), "only when asked for");
    assert_eq!(client.retry_run(&run).await.unwrap().retries, 0);
    client.signal_run(&run, "text", json!("abcd"), None).await.unwrap();
    client.wait_run(&run, WAIT, 0).await.unwrap().unwrap();

    let include = [FlowRunInclude::Input, FlowRunInclude::Results];
    let done = client.get_run_with(&run, &include).await.unwrap().unwrap();
    assert_eq!((done.stuck, done.input), (None, Some(json!("ask"))));
    let steps: Vec<_> = done.steps.unwrap().into_iter().map(|step| (step.id, step.result)).collect();
    assert_eq!(steps, [("text".to_owned(), Some(json!("abcd")))]);
    let labelled = client.get_run_with(&address("count/a"), &[]).await.unwrap().unwrap();
    assert_eq!(labelled.labels, request.labels);
}

#[tokio::test]
async fn a_client_cancels_and_retries_many_runs() {
    let system = node_with(|node| node.host(FlowActor::new(Count)).project(FlowRuns)).await;
    let client = ActorClient::new(serve(flow_routes(system.clone()).into()).await);
    for (key, input) in [("a1", "ask"), ("a2", "ask"), ("b", "bad")] {
        let labels = [("team".to_owned(), "core".to_owned())].into();
        let request = StartFlowRunRequest { input: json!(input), labels };
        client.start_run_with(&address(&format!("count/{key}")), &request).await.unwrap();
    }
    let ended = client.wait_run(&address("count/b"), WAIT, 0).await.unwrap().unwrap().ended_at.unwrap();
    let failed = FlowRunsQuery::new().status(FlowRunStatus::Failed);
    eventually(async || client.list_runs(&failed).await.unwrap().items.len() == 1).await;
    eventually(async || client.list_runs(&FlowRunsQuery::new()).await.unwrap().items.len() == 3).await;

    let retry = async |request: BulkRetryFlowRunsRequest| client.bulk_retry_runs(&request).await.unwrap().affected;
    let mut request = BulkRetryFlowRunsRequest::prefix("count/");
    request.ended_since = Some(ended + Duration::from_secs(60));
    assert_eq!(retry(request.clone()).await, 0, "none failed that late");
    (request.ended_since, request.ended_until) = (None, Some(ended));
    assert_eq!(retry(request.clone()).await, 0, "none failed that early");
    (request.prefix, request.ended_since) = (None, Some(ended));
    request.ended_until = Some(ended + Duration::from_secs(60));
    assert_eq!(retry(request).await, 1);
    client.wait_run(&address("count/b"), WAIT, 1).await.unwrap().unwrap();
    assert_eq!(retry(BulkRetryFlowRunsRequest::runs([address("count/b"), address("count/a1")])).await, 1);

    let cancel = async |request: BulkCancelFlowRunsRequest| client.bulk_cancel_runs(&request).await.unwrap();
    let mut request = BulkCancelFlowRunsRequest::prefix("");
    request.stuck = Some(true);
    assert_eq!(cancel(request).await.affected, 0);
    assert_eq!(cancel(BulkCancelFlowRunsRequest::runs([address("count/a1")])).await.affected, 1);
    let labels = [("team".to_owned(), "core".to_owned())].into();
    let rest = cancel(BulkCancelFlowRunsRequest { labels, ..BulkCancelFlowRunsRequest::default() }).await;
    assert!(rest.affected >= 1 && !rest.more, "{rest:?}");
    for key in ["count/a1", "count/a2"] {
        let run = client.wait_run(&address(key), WAIT, 0).await.unwrap().unwrap();
        assert_eq!(run.status, FlowRunStatus::Cancelled);
    }
    let refused = client.bulk_cancel_runs(&BulkCancelFlowRunsRequest::default()).await.unwrap_err();
    assert_eq!(refused.problem().unwrap().status, 400);
}

/// Many waits at once hold no connection of a store that has few, and one whose client goes away ends with it.
#[tokio::test]
async fn waits_hold_nothing_of_the_store_and_end_with_their_client() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::sqlite(dir.path().join("a.db"), SqliteOptions::default()).await.unwrap();
    let config = NodeConfig { poll_interval: Duration::from_millis(50), ..NodeConfig::default() };
    let system = ActorSystem::builder(store).config(config).host(FlowActor::new(Count)).build();
    system.start().await.unwrap();
    static OPEN: AtomicUsize = AtomicUsize::new(0);
    struct Held;
    impl Drop for Held {
        fn drop(&mut self) {
            OPEN.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let counted = middleware::from_fn(async |request: Request, next: Next| {
        OPEN.fetch_add(1, Ordering::SeqCst);
        let _held = Held;
        next.run(request).await
    });
    let client = ActorClient::new(serve(axum::Router::from(flow_routes(system)).layer(counted)).await);
    let run = address("count/c1");
    client.start_run(&run, json!("ask")).await.unwrap();

    let waits: Vec<_> = (0..64)
        .map(|_| {
            let (client, run) = (client.clone(), run.clone());
            tokio::spawn(async move { client.wait_run(&run, WAIT, 0).await })
        })
        .collect();
    let gone: Vec<_> = (0..8)
        .map(|_| {
            let (client, run) = (client.clone(), run.clone());
            tokio::spawn(async move { client.wait_run(&run, WAIT, 0).await })
        })
        .collect();
    eventually(async || OPEN.load(Ordering::SeqCst) == 72).await;
    for wait in &gone {
        wait.abort();
    }
    eventually(async || OPEN.load(Ordering::SeqCst) == 64).await;

    client.signal_run(&run, "text", json!("abcd"), None).await.unwrap();
    for wait in waits {
        assert_eq!(wait.await.unwrap().unwrap().unwrap().output, Some(json!(4)));
    }
}
