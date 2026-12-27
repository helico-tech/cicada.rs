//! The worker list (spec `worker-view`, ADR 0084), on virtual time: lease requests record their worker, throttled to
//! one write per 10 s per serving system and once for concurrent requests; refused requests record nothing; the status
//! follows `last_seen` unless the worker holds a lease; workers stay out of the node view.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use tokio::time::sleep;

use super::common::*;
use super::remote_claim_limit::{JobActor, JobMsg, JobState, job, selection, worker};
use crate::ActorSystem;
use crate::actor::contract_of;
use crate::address::TypeName;
use crate::runtime::{
    LeaseTurnsResult, NodeConfig, NodeHealth, OpError, RegisterContractResult, Worker, WorkerAbout, WorkerConfig,
    WorkerInfo,
};
use crate::store::{Backend, NodeId, StoreResult};

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// Counts the writes of worker rows, each taking `.1` of virtual time.
#[derive(Default)]
struct CountRecords(AtomicUsize, Duration);

#[async_trait]
impl Faults for CountRecords {
    async fn record_worker(
        &self,
        inner: &dyn Backend,
        id: &NodeId,
        hosted: &std::collections::BTreeSet<TypeName>,
        about: Option<&WorkerAbout>,
    ) -> StoreResult<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        sleep(self.1).await;
        inner.record_worker(id, hosted, about).await
    }
}

/// A server that hosts nothing and knows the job contract, with the TTL `ttl`.
async fn server(store: impl IntoStore, ttl: Duration) -> ActorSystem {
    let config = NodeConfig { lease_ttl: ttl, ..node_config("server") };
    let system = node(store, "server").config(config).build();
    let registered = system.register_contract(&contract_of::<JobActor>().unwrap()).await.unwrap();
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
    system
}

async fn lease(system: &ActorSystem) -> LeaseTurnsResult {
    system.lease_turns(&worker(), &selection(), 10).await.unwrap()
}

/// Lets the spawned record writes run: the paused clock moves on only once no task is ready.
async fn settle() {
    sleep(Duration::from_millis(1)).await;
}

async fn only(system: &ActorSystem) -> WorkerInfo {
    let mut workers = system.workers().await.unwrap();
    assert_eq!(workers.len(), 1, "{workers:?}");
    workers.remove(0)
}

#[tokio::test(start_paused = true)]
async fn a_worker_over_the_in_process_source_is_listed_alive_with_its_types_and_no_node_row() {
    let store = virtual_store();
    let server = server(store, secs(30)).await;
    let config = WorkerConfig { worker_id: worker(), ..WorkerConfig::default() };
    let w = Worker::builder(server.clone()).host(JobActor).config(config).build();
    assert_eq!(w.run_due_turns(10).await.unwrap(), 0, "an idle worker finds no work");
    settle().await;
    let row = only(&server).await;
    assert_eq!(row.id, worker());
    assert_eq!(row.hosted, [type_name::<super::remote_claim_limit::Job>()]);
    assert_eq!((row.status, row.running_turns), (NodeHealth::Alive, 0));
    assert_eq!(row.first_seen, row.last_seen);
    assert_eq!(row.about.unwrap().runtime.as_deref(), Some("rust"));
    assert!(server.nodes().await.unwrap().is_empty(), "the worker has no node row");
}

#[tokio::test(start_paused = true)]
async fn a_polling_worker_is_recorded_once_per_ten_seconds() {
    let memory = virtual_store();
    let store = Faulty::new(memory, CountRecords::default());
    let server = server(store.clone(), secs(30)).await;
    lease(&server).await;
    sleep(secs(5)).await;
    let first = only(&server).await;
    lease(&server).await;
    sleep(secs(5)).await;
    assert_eq!(only(&server).await.last_seen, first.last_seen, "5 s later nothing is written");
    lease(&server).await;
    settle().await;
    let third = only(&server).await;
    assert_eq!(third.first_seen, first.first_seen);
    assert_eq!(time_between(first.last_seen, third.last_seen), secs(10), "10 s after the first write it writes");
    assert_eq!(store.faults.0.load(Ordering::SeqCst), 2);
}

fn time_between(from: crate::time::Timestamp, to: crate::time::Timestamp) -> Duration {
    crate::time::between(from, to)
}

#[tokio::test(start_paused = true)]
async fn concurrent_requests_of_one_worker_write_once() {
    let memory = virtual_store();
    // The first write is still in flight when the second request comes.
    let store = Faulty::new(memory, CountRecords(AtomicUsize::new(0), secs(1)));
    let server = server(store.clone(), secs(30)).await;
    let (a, b) = tokio::join!(lease(&server), async {
        sleep(Duration::from_millis(500)).await;
        lease(&server).await
    });
    assert!(matches!((a, b), (LeaseTurnsResult::Leased(_), LeaseTurnsResult::Leased(_))));
    sleep(secs(1)).await;
    assert_eq!(store.faults.0.load(Ordering::SeqCst), 1);
    assert_eq!(only(&server).await.id, worker());
}

#[tokio::test(start_paused = true)]
async fn a_refused_request_records_nothing() {
    let store = virtual_store();
    let server = server(store, secs(30)).await;
    let type_name = TypeName::parse("job").unwrap();
    let wrong = [(type_name, "sha256:other".to_owned())].into();
    let mismatch = server.lease_turns(&worker(), &wrong, 10).await.unwrap();
    assert!(matches!(mismatch, LeaseTurnsResult::ContractMismatch { .. }), "{mismatch:?}");
    let invalid = server.lease_turns(&worker(), &selection(), 0).await;
    assert!(matches!(invalid, Err(OpError::Invalid(_))), "{invalid:?}");
    settle().await;
    assert!(server.workers().await.unwrap().is_empty());
    server.start().await.unwrap();
    server.stop().await;
    let stopped = server.lease_turns(&worker(), &selection(), 10).await;
    assert!(matches!(stopped, Err(OpError::Store(ref e)) if e.is_unavailable()), "{stopped:?}");
    settle().await;
    assert!(server.workers().await.unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_idle_worker_turns_suspect_at_30_seconds_and_dead_at_2_minutes() {
    let store = virtual_store();
    let server = server(store, secs(30)).await;
    lease(&server).await;
    sleep(secs(29)).await;
    assert_eq!(only(&server).await.status, NodeHealth::Alive);
    sleep(secs(1)).await;
    assert_eq!(only(&server).await.status, NodeHealth::Suspect);
    sleep(secs(89)).await;
    assert_eq!(only(&server).await.status, NodeHealth::Suspect);
    sleep(secs(1)).await;
    assert_eq!(only(&server).await.status, NodeHealth::Dead);
    assert!(server.nodes().await.unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_worker_holding_a_lease_stays_alive_with_its_running_turn() {
    let store = virtual_store();
    let server = server(store, secs(600)).await;
    server.create(&job("busy"), &JobState::default()).await.unwrap();
    accepted(server.send(&job("busy"), JobMsg::Run).await.unwrap());
    let LeaseTurnsResult::Leased(leases) = lease(&server).await else { panic!("not leased") };
    assert_eq!(leases.len(), 1);
    sleep(secs(300)).await;
    let row = only(&server).await;
    assert_eq!((row.status, row.running_turns), (NodeHealth::Alive, 1), "{row:?}");
    sleep(secs(301)).await; // the lease expired
    let row = only(&server).await;
    assert_eq!((row.status, row.running_turns), (NodeHealth::Dead, 0), "{row:?}");
}

#[tokio::test(start_paused = true)]
async fn two_serving_systems_each_write_once_per_interval() {
    let memory = virtual_store();
    let store = Faulty::new(memory, CountRecords::default());
    let first = server(store.clone(), secs(30)).await;
    let second = server(store.clone(), secs(30)).await;
    lease(&first).await;
    lease(&second).await;
    lease(&first).await;
    settle().await;
    assert_eq!(store.faults.0.load(Ordering::SeqCst), 2, "the throttle is per serving system");
}

/// The lease does not wait for the worker row: a request dropped after its claims were handed out strands none, and a
/// slow write delays nothing (code review 1).
#[tokio::test(start_paused = true)]
async fn a_lease_returns_its_turns_without_waiting_for_a_slow_worker_record() {
    let memory = virtual_store();
    let store = Faulty::new(memory, CountRecords(AtomicUsize::new(0), secs(60)));
    let server = server(store.clone(), secs(600)).await;
    server.create(&job("a"), &JobState::default()).await.unwrap();
    accepted(server.send(&job("a"), JobMsg::Run).await.unwrap());
    let started = tokio::time::Instant::now();
    let LeaseTurnsResult::Leased(leases) = lease(&server).await else { panic!("not leased") };
    assert_eq!((leases.len(), started.elapsed()), (1, Duration::ZERO), "handed out at once");
    settle().await;
    assert_eq!(store.faults.0.load(Ordering::SeqCst), 1, "the write is in flight");
    assert!(server.workers().await.unwrap().is_empty(), "not written yet");
    sleep(secs(60)).await;
    assert_eq!(only(&server).await.running_turns, 1, "written once the slow write ends");
}

/// What a worker says about itself is in the list, and one opens with its running turns. A lease request without it works
/// as before and shows nothing.
#[tokio::test(start_paused = true)]
async fn a_worker_says_what_it_is_and_opens_with_its_running_turns() {
    let store = virtual_store();
    let server = server(store, secs(30)).await;
    server.create(&job("a"), &JobState::default()).await.unwrap();
    let sent = accepted(server.send(&job("a"), JobMsg::Run).await.unwrap());
    lease(&server).await;
    settle().await;
    let bare = server.worker(&worker()).await.unwrap().unwrap();
    assert_eq!(bare.worker, only(&server).await, "the worker of the list");
    assert_eq!((bare.worker.about, bare.worker.running_turns), (None, 1));
    let turn = &bare.turns[..];
    assert_eq!(turn.iter().map(|t| (&t.message_id, &t.node)).collect::<Vec<_>>(), [(&sent.id, &worker())]);
    assert!(turn[0].started_at.is_some());

    let id = NodeId::new("w-2").unwrap();
    let config = WorkerConfig {
        worker_id: id.clone(),
        concurrency: 4,
        label: Some("scans".into()),
        app_version: Some("2.1".into()),
        ..WorkerConfig::default()
    };
    let w = Worker::builder(server.clone()).host(JobActor).config(config).build();
    w.run_due_turns(1).await.unwrap();
    settle().await;
    let found = server.worker(&id).await.unwrap().unwrap();
    let about = found.worker.about.unwrap();
    assert_eq!((about.label.as_deref(), about.app_version.as_deref()), (Some("scans"), Some("2.1")));
    assert_eq!((about.runtime.as_deref(), about.concurrency), (Some("rust"), Some(4)));
    assert_eq!(about.client_version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
    assert_eq!((about.hostname.as_deref(), found.turns.len()), (server.hostname(), 0));
    assert_eq!(server.worker(&NodeId::new("nobody").unwrap()).await.unwrap(), None);
}

/// Texts that no store can hold, or no table can show, are refused, by the system and at the start of a worker.
#[tokio::test(start_paused = true)]
async fn an_about_out_of_bounds_is_refused() {
    let server = server(virtual_store(), secs(30)).await;
    let bad = [
        WorkerAbout { label: Some("x".repeat(201)), ..WorkerAbout::default() },
        WorkerAbout { hostname: Some("x".repeat(256)), ..WorkerAbout::default() },
        WorkerAbout { runtime: Some("x".repeat(101)), ..WorkerAbout::default() },
        WorkerAbout { client_version: Some("a\0".into()), ..WorkerAbout::default() },
        WorkerAbout { app_version: Some("x".repeat(101)), ..WorkerAbout::default() },
        WorkerAbout { concurrency: Some(0), ..WorkerAbout::default() },
    ];
    for about in bad {
        let refused = server.lease_turns_about(&worker(), &selection(), 1, Some(&about)).await;
        assert!(matches!(&refused, Err(OpError::Invalid(why)) if why.starts_with("about.")), "{refused:?}");
    }
    let most = WorkerAbout { label: Some("é".repeat(200)), ..WorkerAbout::default() };
    server.lease_turns_about(&worker(), &selection(), 1, Some(&most)).await.unwrap();
    for config in [
        WorkerConfig { label: Some(" ".into()), ..WorkerConfig::default() },
        WorkerConfig { app_version: Some("x".repeat(101)), ..WorkerConfig::default() },
    ] {
        let w = Worker::builder(server.clone()).host(JobActor).config(config).build();
        w.initialize().await.unwrap_err();
    }
}
