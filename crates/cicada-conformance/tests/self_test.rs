//! The self-test: the Rust `Worker` over `ActorClient`, with a client like `cicada worker`'s (no redirects, a time limit
//! per call), hosts the conformance app of `fixtures/worker.json` and runs its start-up steps; the referee runs it
//! through every scenario at once, and every rule passes or is not applicable.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use cicada::runtime::{NodeState, Worker, WorkerConfig};
use cicada::store::NodeId;
use cicada_client::{ActorClient, HttpActorApi};
use cicada_conformance::app::{Probe, start};
use cicada_conformance::{Launcher, Verdict, WorkerEnv, run};

// ---- the worker in-process ----

/// Starts the Rust worker in this process, as `cicada worker --server` does with the three variables.
struct InProcess;

struct Running {
    worker: Option<Worker>,
    start_up: tokio::task::JoinHandle<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.start_up.abort();
        if let Some(worker) = self.worker.take() {
            tokio::spawn(async move { worker.stop_with_grace(Duration::ZERO).await });
        }
    }
}

#[async_trait]
impl Launcher for InProcess {
    type Worker = Running;

    async fn start(&self, env: &WorkerEnv) -> Result<Running, String> {
        let mut headers = reqwest::header::HeaderMap::new();
        let mut token = reqwest::header::HeaderValue::try_from(format!("Bearer {}", env.token)).unwrap();
        token.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, token);
        // As `cicada worker`'s client: the token, a time limit of 10 s on every call (its turn timeout), no redirects
        // and no retries.
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let client = ActorClient::with_client(&env.server, http);
        let config = WorkerConfig { worker_id: NodeId::new(env.node_id.clone()).unwrap(), ..WorkerConfig::default() };
        let worker = Worker::builder(client.clone()).host(Probe::default()).config(config).build();
        let api = HttpActorApi::new(client, &worker);
        let started = worker.start().await;
        // The start-up steps of fixtures/worker.json.
        let start_up = tokio::spawn(async move {
            let _ = start(Arc::new(api)).await;
        });
        // A worker that does not start ends, as the process does.
        let worker = match started {
            Ok(()) => Some(worker),
            Err(_) => None,
        };
        Ok(Running { worker, start_up })
    }

    fn stop(&self, running: &mut Running) {
        if let Some(worker) = running.worker.clone() {
            tokio::spawn(async move { worker.stop().await });
        }
    }

    fn ended(&self, running: &mut Running) -> bool {
        running.worker.as_ref().is_none_or(|w| w.state() == NodeState::Stopped)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_rust_worker_passes_every_scenario() {
    let report = run(InProcess, None).await.unwrap();
    let json = serde_json::to_string_pretty(&report).unwrap();
    assert!(report.calls > 0);
    for rule in &report.rules {
        assert_ne!(rule.verdict, Verdict::Fail, "{}\n{json}", report.summary());
        assert!(!rule.scenarios.is_empty(), "{} is judged by some scenario", rule.id);
    }
    assert_eq!(report.exit_status(), 0);
}
