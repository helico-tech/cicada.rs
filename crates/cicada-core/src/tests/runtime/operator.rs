//! Operator actions on the runtime, in virtual time: the node table, turn cancel, pause, retry and delivering now.

use std::sync::Arc;
use std::time::Duration;

use super::common::*;
use crate::address::ActorAddress;
use crate::runtime::{
    BulkResult, BulkSelection, FailureSelection, NodeConfig, NodeHealth, OpError, ReplaceActorStateResult, RetryResult,
};
use crate::schema::SchemaCheck;
use crate::store::{
    ActorFilter, ActorSelection, Backend, CommitRequest, CommitResult, CreateResult, DeleteResult, DeliverNowResult,
    MessageId, MessageStatus, OutcomeStatus, OutcomesQuery, RemoveTypeResult, Store, StoreError, StoreResult,
};
use crate::{ActorSystem, SendOptions};
use async_trait::async_trait;
use serde_json::json;
use tokio::time::{Instant, sleep};

fn a() -> Counter {
    Counter::new("a")
}

// The counter type with a maximum turn of 5 minutes.
counter_type!(SlowCounter, Duration::from_secs(300));

fn slow_node(store: impl IntoStore, name: &str) -> ActorSystem {
    node(store, name).host(SlowCounter).build()
}

/// Runs the system's one due turn in a task of its own.
fn run_one(system: &ActorSystem) -> tokio::task::JoinHandle<usize> {
    let system = system.clone();
    tokio::spawn(async move { system.run_due_turns(1).await.unwrap() })
}

/// Delays every commit by `0`, as a slow store would.
struct SlowCommit(Duration);

#[async_trait]
impl Faults for SlowCommit {
    async fn commit(&self, inner: &dyn Backend, commit: CommitRequest) -> StoreResult<CommitResult> {
        sleep(self.0).await;
        inner.commit(commit).await
    }
}

// ---- nodes ----

#[tokio::test(start_paused = true)]
async fn a_started_node_is_listed_alive_goes_suspect_and_dead_and_its_row_goes_on_stop() {
    let memory = virtual_store();
    let system = node(memory.clone(), "n1").host(CounterActor).build();
    system.start().await.unwrap();
    settle().await;
    let nodes = system.nodes().await.unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id.as_str(), "n1");
    assert_eq!(nodes[0].hosted, [type_name::<Counter>()]);
    assert_eq!(nodes[0].status, NodeHealth::Alive);
    assert_eq!(nodes[0].started_at, nodes[0].last_seen);
    assert!(nodes[0].running_turns.is_empty());
    assert_eq!(system.node(&nodes[0].id).await.unwrap().unwrap().id.as_str(), "n1");

    // Heartbeats stop: the status follows the age of the last one.
    system.stop().await;
    assert!(system.nodes().await.unwrap().is_empty(), "stop removes the row");
    memory
        .heartbeat_node(&crate::store::NodeId::new("gone").unwrap(), &Default::default(), &Default::default())
        .await
        .unwrap();
    sleep(Duration::from_secs(29)).await;
    assert_eq!(system.nodes().await.unwrap()[0].status, NodeHealth::Alive);
    sleep(Duration::from_secs(1)).await;
    assert_eq!(system.nodes().await.unwrap()[0].status, NodeHealth::Suspect);
    sleep(Duration::from_secs(90)).await;
    assert_eq!(system.nodes().await.unwrap()[0].status, NodeHealth::Dead, "dead from 2 minutes");
}

#[tokio::test(start_paused = true)]
async fn a_node_heartbeats_every_10_seconds_also_when_it_hosts_nothing() {
    let memory = virtual_store();
    let system = ActorSystem::builder(memory.clone()).config(node_config("sender")).build();
    system.start().await.unwrap();
    settle().await;
    let first = system.nodes().await.unwrap().remove(0);
    assert!(first.hosted.is_empty(), "a send-only node has a row too");
    sleep(Duration::from_secs(25)).await;
    let later = system.nodes().await.unwrap().remove(0);
    assert_eq!(later.status, NodeHealth::Alive);
    assert_eq!(crate::time::between(first.last_seen, later.last_seen), Duration::from_secs(20));
    assert_eq!(later.started_at, first.started_at);
    system.stop().await;
}

/// Scenarios: Captured details on a heartbeat; Row-producing and row-free execution.
#[tokio::test(start_paused = true)]
async fn a_started_node_reports_its_version_and_label_and_an_initialized_one_has_no_row() {
    let memory = virtual_store();
    let config = NodeConfig { label: Some("  billing 🦀 2.4  ".into()), ..node_config("labelled") };
    let system = ActorSystem::builder(memory.clone()).config(config).host(CounterActor).build();
    system.initialize().await.unwrap();
    assert_eq!(system.run_due_turns(10).await.unwrap(), 0);
    assert!(system.nodes().await.unwrap().is_empty(), "initialize and run_due_turns add no row");

    system.start().await.unwrap();
    settle().await;
    let row = system.nodes().await.unwrap().remove(0);
    assert_eq!(row.label.as_deref(), Some("  billing 🦀 2.4  "), "kept as given");
    assert_eq!(row.cicada_version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
    // The host name is the OS's, or absent when its lookup gives none: never a value of the test's choosing.
    assert!(row.hostname.as_ref().is_none_or(|h| !h.trim().is_empty() && !h.contains('\0')));
    assert_eq!((row.status, row.started_at), (NodeHealth::Alive, row.last_seen));

    // Every heartbeat writes the same details; the lifecycle is unchanged.
    sleep(Duration::from_secs(25)).await;
    let later = system.nodes().await.unwrap().remove(0);
    assert_eq!(crate::time::between(row.last_seen, later.last_seen), Duration::from_secs(20));
    assert_eq!(later.started_at, row.started_at);
    assert_eq!((later.hostname, later.cicada_version, later.label), (row.hostname, row.cicada_version, row.label));
    system.stop().await;
    assert!(system.nodes().await.unwrap().is_empty(), "stop removes the row");
}

/// Scenario: A container with a stable name. The row and `ActorSystem::hostname` hold the configured host name.
#[tokio::test(start_paused = true)]
async fn a_configured_hostname_is_written_to_the_row_and_returned_by_the_node() {
    let memory = virtual_store();
    let config = NodeConfig { hostname: Some("runner-1".into()), ..node_config("named") };
    let system = ActorSystem::builder(memory.clone()).config(config).build();
    assert_eq!(system.hostname(), Some("runner-1"), "known before the start");
    system.start().await.unwrap();
    settle().await;
    let row = system.nodes().await.unwrap().remove(0);
    assert_eq!(row.hostname.as_deref(), Some("runner-1"));
    system.stop().await;

    let own = ActorSystem::builder(memory).config(node_config("own")).build();
    assert!(own.hostname().is_none_or(|h| !h.trim().is_empty() && !h.contains('\0')), "the machine's own, or none");
}

#[tokio::test(start_paused = true)]
async fn a_send_only_node_without_a_label_has_its_version_and_no_label() {
    let memory = virtual_store();
    let system = ActorSystem::builder(memory.clone()).config(node_config("sender")).build();
    system.start().await.unwrap();
    settle().await;
    let row = system.nodes().await.unwrap().remove(0);
    assert!(row.hosted.is_empty());
    assert_eq!((row.cicada_version.as_deref(), row.label), (Some(env!("CARGO_PKG_VERSION")), None));
    system.stop().await;
}

/// The row holds the settings a node runs with: those set, those derived and the store's.
#[tokio::test(start_paused = true)]
async fn a_started_node_writes_the_settings_it_runs_with_to_its_row() {
    let store = Store::memory_with(Arc::new(crate::store::SystemClock), Duration::from_secs(3600));
    let config = NodeConfig {
        lease_ttl: Duration::from_secs(60),
        heartbeat_interval: None,
        concurrency: 3,
        max_lost_claims: None,
        ..node_config("set")
    };
    let system = ActorSystem::builder(store).config(config.clone()).host(CounterActor).build();
    let expected = crate::runtime::NodeSettings {
        store: "memory".into(),
        concurrency: 3,
        lease_ttl: Duration::from_secs(60),
        heartbeat_interval: Duration::from_secs(20),
        default_max_turn: config.default_max_turn,
        max_lost_claims: None,
        outcome_retention: Duration::from_secs(3600),
        shutdown_grace_period: config.shutdown_grace_period,
    };
    assert_eq!(system.settings(), expected, "known before the start");
    system.start().await.unwrap();
    settle().await;
    let row = system.nodes().await.unwrap().remove(0);
    assert_eq!(row.settings, Some(expected));
    system.stop().await;
}

// ---- turn cancel ----

/// turn-management, Scenario: A handler is cancelled (with an observer).
#[tokio::test(start_paused = true)]
async fn cancel_takes_effect_within_one_heartbeat_with_no_effects_and_the_observer_is_told_cancelled() {
    let memory = virtual_store();
    let events = Events::default();
    let system = node(memory.clone(), "n1").host(SlowCounter).observe(Recorder::new(&events)).build();
    system.create(&a(), &CounterState::total(1)).await.unwrap();
    let running = accepted(system.send(&a(), CounterMsg::Sleep { millis: 300_000 }).await.unwrap());
    let next = accepted(system.send(&a(), CounterMsg::Add { n: 1 }).await.unwrap());
    let started = Instant::now();
    let runner = run_one(&system);
    settle().await;

    let turn = system.running_turn(&a().address()).await.unwrap().expect("a turn is running");
    assert_eq!(turn.message_id, running.id);
    assert!(!turn.cancel_requested);
    assert_eq!(system.nodes().await.unwrap().len(), 0, "no row without a started node");

    assert!(system.cancel_turn(&a().address()).await.unwrap());
    assert!(system.running_turn(&a().address()).await.unwrap().unwrap().cancel_requested);
    assert_eq!(runner.await.unwrap(), 1);
    assert_eq!(started.elapsed(), Duration::from_secs(10), "cancelled at the first heartbeat");

    let outcome = outcome_of(&memory, &running.id).await.unwrap();
    assert_eq!(outcome.status, OutcomeStatus::Cancelled);
    assert_eq!(outcome.error, None);
    assert_eq!(state_of::<CounterState>(&memory, &a().address()).await.total, 1, "no effects");
    assert_eq!(events.all(), ["start:Sleep:1", "end:Cancelled:sent=0"]);
    assert_eq!(system.running_turn(&a().address()).await.unwrap(), None);

    // The mailbox moves on to the next message, in a new epoch.
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(outcome_of(&memory, &next.id).await.unwrap().status, OutcomeStatus::Done);
    assert_eq!(state_of::<CounterState>(&memory, &a().address()).await.total, 2);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_turn_with_retry_left_is_not_retried() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    let options = SendOptions::new().retry(
        crate::retry::RetryPolicy::new(5, crate::retry::Backoff::fixed(Duration::from_secs(1)).unwrap()).unwrap(),
    );
    let m = accepted(system.send_with(&a(), CounterMsg::Sleep { millis: 300_000 }, options).await.unwrap());
    let runner = run_one(&system);
    settle().await;
    system.cancel_turn(&a().address()).await.unwrap();
    runner.await.unwrap();
    assert_eq!(outcome_of(&memory, &m.id).await.unwrap().status, OutcomeStatus::Cancelled);
    assert!(memory.pending(&a().address(), None, 10).await.unwrap().items.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_handler_that_already_returned_is_not_cancelled_and_commits_done() {
    let memory = virtual_store();
    let store = Faulty::new(memory.clone(), SlowCommit(Duration::from_secs(15)));
    let system = slow_node(store.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    let m = accepted(system.send(&a(), CounterMsg::Add { n: 7 }).await.unwrap());
    let runner = run_one(&system);
    // The handler returned at once; the commit takes 15 s, so a heartbeat (at 10 s) sees the request while it waits.
    sleep(Duration::from_secs(1)).await;
    assert!(system.cancel_turn(&a().address()).await.unwrap());
    runner.await.unwrap();
    assert_eq!(outcome_of(&memory, &m.id).await.unwrap().status, OutcomeStatus::Done, "G6: the handler returned");
    assert_eq!(state_of::<CounterState>(&memory, &a().address()).await.total, 7);
}

#[tokio::test(start_paused = true)]
async fn a_request_from_an_earlier_epoch_does_not_cancel_a_later_turn() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    accepted(system.send(&a(), CounterMsg::Sleep { millis: 1_000 }).await.unwrap());
    let later = accepted(system.send(&a(), CounterMsg::Sleep { millis: 30_000 }).await.unwrap());

    // The request lands before the first turn ends, but it ends before its next heartbeat: the request stays recorded
    // under the first turn's epoch.
    let runner = run_one(&system);
    settle().await;
    assert!(system.cancel_turn(&a().address()).await.unwrap());
    runner.await.unwrap();

    let started = Instant::now();
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(started.elapsed(), Duration::from_secs(30), "the later turn runs to its end");
    assert_eq!(outcome_of(&memory, &later.id).await.unwrap().status, OutcomeStatus::Done);
}

// ---- repair of a state ----

/// The recipe of the operations guide (ADR 0143), on a started node: an actor whose state no longer decodes fails every
/// message; pause it, wait until no turn runs, replace the state, resume it, and retry what failed since.
#[tokio::test(start_paused = true)]
async fn a_state_that_no_longer_decodes_is_repaired_and_what_failed_since_runs() {
    let memory = virtual_store();
    let system = node(memory.clone(), "n1").host(CounterActor).build();
    system.start().await.unwrap();
    settle().await;
    let address = a().address();
    // As a build with another state type left it.
    assert_eq!(memory.create(&address, json!({"total": "ten"}), None).await.unwrap(), CreateResult::Created);
    let since = memory.now().await.unwrap();
    let mut failed = Vec::new();
    for n in [1, 2] {
        failed.push(accepted(system.send(&a(), CounterMsg::Add { n }).await.unwrap()).id);
    }
    settle().await;
    for id in &failed {
        assert_eq!(outcome_of(&memory, id).await.expect("ended").status, OutcomeStatus::Failed);
    }

    assert!(system.pause_mailbox(&address).await.unwrap());
    system.send(&a(), CounterMsg::Add { n: 4 }).await.unwrap();
    while system.running_turn(&address).await.unwrap().is_some() {
        sleep(Duration::from_millis(100)).await;
    }
    let broken = system.get_actor(&address).await.unwrap().unwrap();
    for wrong in [json!({"total": "11"}), json!(null)] {
        let refused = system.replace_state(&address, wrong.clone(), broken.version).await.unwrap();
        assert!(matches!(refused, ReplaceActorStateResult::InvalidState(_)), "{wrong}: {refused:?}");
    }
    let repaired = json!({"total": 10, "log": []});
    let replaced = system.replace_state(&address, repaired.clone(), broken.version).await.unwrap();
    let ReplaceActorStateResult::Replaced(now) = replaced else { panic!("{replaced:?}") };
    assert_eq!((&now.state, now.version, now.paused), (&repaired, broken.version + 1, true));

    assert!(system.resume_mailbox(&address).await.unwrap());
    settle().await;
    let total = async || system.get_actor(&address).await.unwrap().unwrap().state["total"].clone();
    assert_eq!(total().await, json!(14), "the message that waited");
    let query = OutcomesQuery::new().address(&address).since(since);
    let retried = system.bulk_retry(FailureSelection::Matching(query)).await.unwrap();
    assert_eq!((retried.affected, retried.more), (2, false));
    settle().await;
    assert_eq!(total().await, json!(17), "and what failed before the repair");
    system.stop().await;
}

/// Every refusal of a replaced state on a running node, and that the running turn commits as if nobody had asked.
#[tokio::test(start_paused = true)]
async fn a_state_is_not_replaced_under_a_running_turn_nor_over_a_newer_version() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    let address = a().address();
    let state = || json!({"total": 5, "log": []});
    let absent = system.replace_state(&address, state(), 0).await.unwrap();
    assert_eq!(absent, ReplaceActorStateResult::NoSuchInstance);
    let unknown = ActorAddress::parse("nobody/1").unwrap();
    assert_eq!(system.replace_state(&unknown, state(), 0).await.unwrap(), ReplaceActorStateResult::NoSuchType);

    system.create(&a(), &CounterState::default()).await.unwrap();
    system.send(&a(), CounterMsg::Sleep { millis: 60_000 }).await.unwrap();
    let turn = run_one(&system);
    sleep(Duration::from_secs(1)).await;
    assert_eq!(system.replace_state(&address, state(), 0).await.unwrap(), ReplaceActorStateResult::TurnRunning);
    assert_eq!(turn.await.unwrap(), 1);
    let newer = system.replace_state(&address, state(), 0).await.unwrap();
    assert_eq!(newer, ReplaceActorStateResult::VersionChanged { version: 1 });

    let no: SchemaCheck<'_> = &|_, _| false;
    let refused = system.replace_state_checked(&address, state(), 1, no).await.unwrap();
    let ReplaceActorStateResult::InvalidState(why) = refused else { panic!("{refused:?}") };
    assert_eq!(why, "State does not match the registered schema; GET /types/counter has it");
    let kept = system.get_actor(&address).await.unwrap().unwrap();
    assert_eq!((kept.version, &kept.state["log"]), (1, &json!(["sleep:60000", "woke"])));
}

// ---- pause, purge ----

#[tokio::test(start_paused = true)]
async fn a_paused_mailbox_runs_nothing_until_resumed_and_the_snapshot_says_so() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    assert!(system.pause_mailbox(&a().address()).await.unwrap());
    assert!(system.get_actor(&a().address()).await.unwrap().unwrap().paused);
    let m = accepted(system.send(&a(), CounterMsg::Add { n: 3 }).await.unwrap());
    assert_eq!(system.run_due_turns(10).await.unwrap(), 0, "paused: not claimed");
    assert!(!system.mailbox(&a().address(), None, 10).await.unwrap().unwrap().items[0].running);

    assert!(system.resume_mailbox(&a().address()).await.unwrap());
    assert_eq!(system.run_due_turns(10).await.unwrap(), 1);
    assert_eq!(outcome_of(&memory, &m.id).await.unwrap().status, OutcomeStatus::Done);

    assert!(!system.pause_mailbox(&Counter::new("nope").address()).await.unwrap());
}

/// A paused type on a started node (ADR 0140): the turn that runs ends, an actor created during the pause waits with the
/// others, and the resume wakes the dispatch loop, which would else sleep for its poll interval.
#[tokio::test(start_paused = true)]
async fn a_paused_type_starts_no_turn_also_of_a_new_actor_and_its_resume_wakes_the_node_at_once() {
    let memory = virtual_store();
    let config = NodeConfig { poll_interval: Duration::from_secs(3600), ..node_config("n1") };
    let system = ActorSystem::builder(memory.clone()).config(config).host(SlowCounter).build();
    let counter = type_name::<Counter>();
    assert!(!system.pause_type(&counter).await.unwrap(), "not registered yet");
    system.start().await.unwrap();
    system.create(&a(), &CounterState::default()).await.unwrap();
    let running = accepted(system.send(&a(), CounterMsg::Sleep { millis: 30_000 }).await.unwrap());
    let queued = accepted(system.send(&a(), CounterMsg::Add { n: 1 }).await.unwrap());
    settle().await;
    assert!(system.running_turn(&a().address()).await.unwrap().is_some());

    assert!(system.pause_type(&counter).await.unwrap());
    assert_eq!(system.paused_types().await.unwrap(), [counter.clone()].into());
    let new = Counter::new("new");
    system.create(&new, &CounterState::default()).await.unwrap();
    let to_new = accepted(system.send(&new, CounterMsg::Add { n: 1 }).await.unwrap());
    sleep(Duration::from_secs(60)).await;
    assert_eq!(outcome_of(&memory, &running.id).await.unwrap().status, OutcomeStatus::Done, "the running turn ends");
    for waiting in [&queued, &to_new] {
        assert!(outcome_of(&memory, &waiting.id).await.is_none(), "{} waits", waiting.id);
    }
    assert!(!system.get_actor(&new.address()).await.unwrap().unwrap().paused, "its type is paused, not the actor");

    assert!(system.resume_type(&counter).await.unwrap());
    sleep(Duration::from_millis(50)).await;
    for waiting in [&queued, &to_new] {
        let outcome = outcome_of(&memory, &waiting.id).await.expect("handled at once, not after the next poll");
        assert_eq!(outcome.status, OutcomeStatus::Done);
    }
    assert!(system.paused_types().await.unwrap().is_empty());
    system.stop().await;
}

#[tokio::test(start_paused = true)]
async fn the_mailbox_marks_the_running_message_and_purge_spares_it() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    let running = accepted(system.send(&a(), CounterMsg::Sleep { millis: 30_000 }).await.unwrap());
    let queued = accepted(system.send(&a(), CounterMsg::Add { n: 1 }).await.unwrap());
    let runner = run_one(&system);
    settle().await;

    let mailbox = system.mailbox(&a().address(), None, 10).await.unwrap().unwrap();
    assert_eq!(mailbox.items.len(), 2);
    assert!(mailbox.items[0].running && mailbox.items[0].message.id == running.id);
    assert!(!mailbox.items[1].running);

    assert_eq!(system.purge_mailbox(&a().address()).await.unwrap(), Some(1));
    assert_eq!(outcome_of(&memory, &queued.id).await.unwrap().status, OutcomeStatus::Purged);
    runner.await.unwrap();
    assert_eq!(outcome_of(&memory, &running.id).await.unwrap().status, OutcomeStatus::Done, "the running one finishes");
}

// ---- retry and deliver now ----

#[tokio::test(start_paused = true)]
async fn retry_sends_a_failed_or_cancelled_message_again_as_a_new_message_and_refuses_the_rest() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    let options = SendOptions::new().id(crate::store::MessageId::new("orig").unwrap()).correlation_id("corr");
    let sent = accepted(system.send_with(&a(), CounterMsg::Boom { reason: "no".into() }, options).await.unwrap());
    system.run_due_turns(1).await.unwrap();
    let outcome = outcome_of(&memory, &sent.id).await.unwrap();
    assert_eq!(outcome.status, OutcomeStatus::Failed);
    let failed = outcome.envelope;

    let again = match system.retry_message(&failed.id).await.unwrap() {
        RetryResult::Accepted(m) => m,
        other => panic!("expected Accepted, got {other:?}"),
    };
    assert_ne!(again.id, failed.id);
    assert_eq!(again.caused_by, Some(failed.id.clone()));
    assert_eq!(again.to, failed.to);
    assert_eq!(again.message_type, failed.message_type);
    assert_eq!(again.payload, failed.payload);
    assert_eq!(again.correlation_id.as_deref(), Some("corr"));
    assert_eq!(again.attempt, 0, "a new message");
    assert_eq!(again.from, None);

    // Refused while it is pending, and once done.
    assert!(matches!(system.retry_message(&again.id).await.unwrap(), RetryResult::NotRetryable { .. }));
    let done = accepted(system.send(&a(), CounterMsg::Add { n: 1 }).await.unwrap());
    system.run_due_turns(10).await.unwrap(); // the boom again, then the add
    assert!(matches!(system.retry_message(&done.id).await.unwrap(), RetryResult::NotRetryable { .. }));

    assert_eq!(system.retry_message(&crate::store::MessageId::random()).await.unwrap(), RetryResult::NotFound);
    system.delete_actor(&a().address()).await.unwrap();
    assert_eq!(system.retry_message(&failed.id).await.unwrap(), RetryResult::NoSuchInstance(a().address()));
}

#[tokio::test(start_paused = true)]
async fn deliver_now_makes_a_delayed_message_run_now() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    let delayed = accepted(
        system
            .send_with(&a(), CounterMsg::Add { n: 1 }, SendOptions::new().delay(Duration::from_secs(3600)))
            .await
            .unwrap(),
    );
    assert_eq!(system.run_due_turns(1).await.unwrap(), 0, "not due yet");
    assert!(matches!(system.deliver_now(&delayed.id).await.unwrap(), DeliverNowResult::Delivered(_)));
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1, "due at once");
    assert_eq!(outcome_of(&memory, &delayed.id).await.unwrap().status, OutcomeStatus::Done);
    assert!(matches!(system.deliver_now(&delayed.id).await.unwrap(), DeliverNowResult::AlreadyFinished(_)));
}

// ---- bulk actions ----

async fn pending_ids(memory: &dyn Backend) -> Vec<crate::store::MessageId> {
    memory.list_pending(&"counter/".into(), None, 1000).await.unwrap().items.into_iter().map(|m| m.id).collect()
}

#[tokio::test(start_paused = true)]
async fn bulk_cancel_by_filter_and_ids_counts_only_what_it_cancelled() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    for id in ["a", "b"] {
        system.create(&Counter::new(id), &CounterState::default()).await.unwrap();
    }
    for id in ["a", "b"] {
        system.send(&Counter::new(id), CounterMsg::Add { n: 1 }).await.unwrap();
        system.send(&Counter::new(id), CounterMsg::Boom { reason: "x".into() }).await.unwrap();
    }
    let result = system
        .bulk_cancel(BulkSelection::Filter { prefix: "counter/a".to_owned(), message_type: Some("Add".to_owned()) })
        .await
        .unwrap();
    assert_eq!((result.affected, result.more), (1, false));

    let ids = pending_ids(&memory).await;
    assert_eq!(ids.len(), 3);
    let result = system.bulk_cancel(BulkSelection::Ids(ids)).await.unwrap();
    assert_eq!((result.affected, result.more), (3, false));

    let too_many = (0..1001).map(|i| crate::store::MessageId::new(format!("m{i}")).unwrap()).collect();
    assert!(system.bulk_cancel(BulkSelection::Ids(too_many)).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn bulk_retry_by_filter_skips_already_retried_messages() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    for _ in 0..3 {
        system.send(&a(), CounterMsg::Boom { reason: "no".into() }).await.unwrap();
    }
    system.run_due_turns(1).await.unwrap();
    system.run_due_turns(1).await.unwrap();
    system.run_due_turns(1).await.unwrap();
    let everything = || FailureSelection::Matching(OutcomesQuery::new().prefix("counter/"));

    let first = system.bulk_retry(everything()).await.unwrap();
    assert_eq!((first.affected, first.more), (3, false));
    assert_eq!(memory.pending(&a().address(), None, 10).await.unwrap().items.len(), 3);

    // Calling again sends nothing twice: each failure has a retry already.
    let again = system.bulk_retry(everything()).await.unwrap();
    assert_eq!((again.affected, again.more), (0, false));
    assert_eq!(memory.pending(&a().address(), None, 10).await.unwrap().items.len(), 3);

    // A failed message of another type is not matched; a filter of its type retries it.
    let result =
        system.bulk_retry(FailureSelection::Matching(OutcomesQuery::new().message_type("Nope"))).await.unwrap();
    assert_eq!((result.affected, result.more), (0, false));
}

/// `count` counters `many-0000` and so on, each with one message that adds 1.
async fn many_counters(system: &ActorSystem, count: usize) {
    for n in 0..count {
        let counter = Counter::new(&format!("many-{n:04}"));
        system.create(&counter, &CounterState::default()).await.unwrap();
        system.send(&counter, CounterMsg::Add { n: 1 }).await.unwrap();
    }
}

/// The recipe of the operations guide: a type that has actors cannot be removed, so repeated calls empty it first.
#[tokio::test(start_paused = true)]
async fn a_type_is_emptied_by_repeated_calls_and_then_removed() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    many_counters(&system, 2_003).await;
    let (counter, all) = ("counter".parse().unwrap(), || ActorSelection::Matching("counter/".into()));
    assert_eq!(system.remove_type(&counter).await.unwrap(), RemoveTypeResult::InUse);
    let mut calls = Vec::new();
    loop {
        let did = system.bulk_delete_actors(all()).await.unwrap();
        calls.push(did.affected);
        if !did.more {
            break;
        }
    }
    assert_eq!(calls, [1000, 1000, 3]);
    assert_eq!(system.remove_type(&counter).await.unwrap(), RemoveTypeResult::Removed);
    assert_eq!(system.stats("").await.unwrap().pending, 0, "their messages are gone too");
}

/// A delete that takes long stops with `more`, and each call deletes one at least, by filter and by address alike.
#[tokio::test(start_paused = true)]
async fn a_bulk_delete_that_takes_long_answers_that_more_is_left() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    many_counters(&system, 5).await;
    let filter = ActorSelection::Matching(ActorFilter::prefix("counter/many-000"));
    assert_eq!(system.bulk_delete_for(filter, Duration::ZERO).await.unwrap(), BulkResult { affected: 1, more: true });
    let left = memory.list(&"".into(), None, 10).await.unwrap().items;
    assert_eq!(left.len(), 4);
    // The first is gone, so it does not count as the one of its call.
    let these =
        || ActorSelection::Addresses([Counter::new("many-0000").address()].into_iter().chain(left.clone()).collect());
    for more in [true, true, true, false] {
        let did = system.bulk_delete_for(these(), Duration::ZERO).await.unwrap();
        assert_eq!(did, BulkResult { affected: 1, more });
    }
}

/// A store that cannot delete one actor.
struct Undeletable(ActorAddress);

#[async_trait]
impl Faults for Undeletable {
    async fn delete(
        &self,
        inner: &dyn Backend,
        address: &ActorAddress,
        event: &MessageId,
    ) -> StoreResult<DeleteResult> {
        if *address == self.0 {
            return Err(StoreError::unavailable("the tree is too large"));
        }
        inner.delete(address, event).await
    }
}

/// An actor that cannot be deleted is named, with how many went before it, and a repeat stops at it again.
#[tokio::test(start_paused = true)]
async fn a_bulk_delete_that_fails_names_the_actor_at_which_it_stopped() {
    let stuck = Counter::new("many-0002").address();
    let memory = virtual_store();
    let system = node(Faulty::new(memory.clone(), Undeletable(stuck.clone())), "n1").host(CounterActor).build();
    many_counters(&system, 5).await;
    let filter = || ActorSelection::Matching(ActorFilter::prefix("counter/many-"));
    for went in [2, 0] {
        let error = system.bulk_delete_actors(filter()).await.unwrap_err();
        let text = format!(
            "Actors deleted: {went}. The delete of {stuck} then failed: store unavailable: the tree is too large"
        );
        assert_eq!(error.to_string(), text);
        assert!(
            matches!(error, OpError::DeleteStopped { address, deleted, .. } if address == stuck && deleted == went)
        );
        assert_eq!(memory.list(&"".into(), None, 10).await.unwrap().items.len(), 3);
    }
}

#[tokio::test(start_paused = true)]
async fn a_bulk_pause_caps_at_a_thousand_and_a_bulk_resume_wakes_the_node() {
    let memory = virtual_store();
    let system = node(memory.clone(), "n1").host(CounterActor).build();
    many_counters(&system, 1_002).await;
    let all = || ActorSelection::Matching(ActorFilter::prefix("counter/many-"));
    let first = system.bulk_pause_actors(all()).await.unwrap();
    assert_eq!(first, BulkResult { affected: 1000, more: true });
    assert_eq!(system.bulk_pause_actors(all()).await.unwrap(), BulkResult { affected: 2, more: false });
    system.start().await.unwrap();
    sleep(Duration::from_secs(60)).await;
    assert_eq!(system.stats("").await.unwrap().pending, 1_002, "nothing ran");

    // A filter of its own for the flag narrows it, and one for what is done already takes none.
    let unpaused = ActorSelection::Matching(ActorFilter::prefix("counter/").paused(false));
    assert_eq!(system.bulk_resume_actors(unpaused).await.unwrap().affected, 0);
    let one = ActorSelection::Addresses(vec![Counter::new("many-0000").address()]);
    assert_eq!(system.bulk_resume_actors(one).await.unwrap(), BulkResult { affected: 1, more: false });
    settle().await;
    assert_eq!(system.stats("").await.unwrap().pending, 1_001, "it ran at once");
    system.stop().await;
}

/// Nothing is done for a selection without a restriction, or beyond its bounds.
#[tokio::test(start_paused = true)]
async fn an_empty_or_too_large_selection_of_actors_is_refused() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    let too_many = (0..1001).map(|n| Counter::new(&n.to_string()).address()).collect();
    for refused in [
        ActorSelection::Addresses(vec![]),
        ActorSelection::Addresses(too_many),
        ActorSelection::Matching(ActorFilter::new()),
        ActorSelection::Matching("".into()),
        ActorSelection::Matching(ActorFilter::new().paused(true)),
        ActorSelection::Matching(ActorFilter::prefix("counter/").label("team", "")),
    ] {
        for did in [
            system.bulk_pause_actors(refused.clone()).await,
            system.bulk_resume_actors(refused.clone()).await,
            system.bulk_delete_actors(refused.clone()).await,
        ] {
            assert!(matches!(did, Err(OpError::Invalid(_))), "{refused:?}: {did:?}");
        }
    }
    assert!(!system.get_actor(&a().address()).await.unwrap().expect("not deleted").paused);
}

#[tokio::test(start_paused = true)]
async fn a_turn_cancel_commit_after_a_request_never_runs_the_message_again() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    let m = accepted(system.send(&a(), CounterMsg::Sleep { millis: 300_000 }).await.unwrap());
    let runner = run_one(&system);
    settle().await;
    system.cancel_turn(&a().address()).await.unwrap();
    runner.await.unwrap();
    sleep(Duration::from_secs(300)).await;
    assert_eq!(system.run_due_turns(1).await.unwrap(), 0, "G6: a cancelled turn does not run again");
    assert!(matches!(memory.status(&m.id).await.unwrap(), Some(MessageStatus::Finished(_))));
}

#[tokio::test(start_paused = true)]
async fn bulk_filter_caps_at_a_thousand_and_reports_more() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    for _ in 0..1003 {
        system.send(&a(), CounterMsg::Add { n: 1 }).await.unwrap();
    }
    let all = || BulkSelection::Filter { prefix: "".to_owned(), message_type: Some("Add".to_owned()) };
    let first = system.bulk_cancel(all()).await.unwrap();
    assert_eq!((first.affected, first.more), (1000, true));
    let second = system.bulk_cancel(all()).await.unwrap();
    assert_eq!((second.affected, second.more), (3, false));
}

#[tokio::test(start_paused = true)]
async fn bulk_retry_by_filter_caps_at_a_thousand_and_does_not_repeat_on_the_next_call() {
    let memory = virtual_store();
    let system = slow_node(memory.clone(), "n1");
    system.create(&a(), &CounterState::default()).await.unwrap();
    for _ in 0..1003 {
        system.send(&a(), CounterMsg::Boom { reason: "no".into() }).await.unwrap();
    }
    while system.run_due_turns(1).await.unwrap() > 0 {}
    let all = || FailureSelection::Matching(OutcomesQuery::new().prefix("counter/").message_type("Boom"));
    let first = system.bulk_retry(all()).await.unwrap();
    assert_eq!((first.affected, first.more), (1000, true));
    let second = system.bulk_retry(all()).await.unwrap();
    assert_eq!((second.affected, second.more), (3, false), "the first thousand are not retried again");
    assert_eq!(system.bulk_retry(all()).await.unwrap().affected, 0);
}

// ---- real time: blocking code cannot be stopped, only followed ----

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Blocker {
    id: String,
}

impl crate::ActorRef for Blocker {
    const TYPE: &'static str = "blocker";
    type Message = BlockerMsg;
}

#[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "type")]
enum BlockerMsg {
    /// Blocks its thread (does not yield) for `millis`.
    Block { millis: u64 },
}

struct BlockerActor(Arc<std::sync::atomic::AtomicBool>);

impl crate::Actor for BlockerActor {
    type Ref = Blocker;
    type State = crate::NoState;

    async fn handle(&self, _turn: &mut crate::Turn<Self>, message: BlockerMsg) -> crate::HandlerResult {
        let BlockerMsg::Block { millis } = message;
        std::thread::sleep(Duration::from_millis(millis));
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn blocking_code_runs_until_it_returns_and_then_the_commit_is_cancelled() {
    let store = Store::memory();
    let returned = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut config = node_config("n1");
    config.lease_ttl = Duration::from_secs(4);
    config.heartbeat_interval = Some(Duration::from_millis(50));
    let system = ActorSystem::builder(store.clone()).config(config).host(BlockerActor(returned.clone())).build();
    let blocker = Blocker { id: "b".into() };
    system.create(&blocker, &crate::NoState {}).await.unwrap();
    let m = accepted(system.send(&blocker, BlockerMsg::Block { millis: 500 }).await.unwrap());
    let runner = run_one(&system);
    let address = crate::ActorRef::address(&blocker).unwrap();
    while store.running_turn(&address).await.unwrap().is_none() {
        tokio::task::yield_now().await;
    }
    assert!(system.cancel_turn(&address).await.unwrap(), "the request comes before the handler ended");
    runner.await.unwrap();
    assert!(returned.load(std::sync::atomic::Ordering::SeqCst), "blocking code ran to its end");
    assert_eq!(
        outcome_of(&store, &m.id).await.unwrap().status,
        OutcomeStatus::Cancelled,
        "yet the commit is cancelled"
    );
}
