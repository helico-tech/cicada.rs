//! Flow runs and ready-made actors through an `ActorClient` alone, without a `Worker`, against a served node.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::extract::{MatchedPath, Request};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::IntoResponse;
use cicada::ActorApiError;
use cicada::prelude::*;
use cicada_actors::{Flow, FlowActor, FlowOutcome, FlowRun, FlowStatus, Permits, PermitsActor, PermitsState, Step};
use cicada_axum::{Scope, actor_api, route_scope};
use cicada_client::ActorClient;
use common::*;

/// Counts the letters of its input, after a sleep of an hour for `later`; `bad` fails, and `ask` counts
/// those of a signal; `once` fails the first time.
struct Count;

static FAILED_ONCE: AtomicBool = AtomicBool::new(false);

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
            if text == "once" && !FAILED_ONCE.swap(true, Ordering::SeqCst) {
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

/// With a token of the scope `worker` a run starts, takes a signal and is cancelled, but the reads of its state are
/// refused at once.
#[tokio::test]
async fn a_worker_token_starts_and_cancels_a_run_and_does_not_read_it() {
    let system = node_with(|node| node.host(FlowActor::new(Count))).await;
    // The answer of `serve` to a worker token, by the same table of routes.
    let worker = middleware::from_fn(async |request: Request, next: Next| {
        let template = request.extensions().get::<MatchedPath>().map_or("", |path| path.as_str());
        if route_scope(request.method(), template) == Some(Scope::Operator) {
            return (StatusCode::FORBIDDEN, "the token has not the scope operator").into_response();
        }
        next.run(request).await
    });
    let client = ActorClient::new(serve(actor_api(system.clone()).layer(worker)).await);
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
