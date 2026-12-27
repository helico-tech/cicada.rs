//! End-to-end dispatch on PostgreSQL: several nodes (each with its own store and pool) on one schema, real time.

use super::common::test_db;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::common::{TestDb, eventually};
use crate::prelude::*;
use crate::runtime::CreateActorResult;
use crate::runtime::SendReceipt;
use crate::runtime::{NodeConfig, NodeState, take_pool_warnings};
use crate::store::postgres::{PostgresOptions, PostgresStore};
use crate::store::{ActorSelection, Backend, MessageStatus, NodeId, OutcomeStatus, RemoveTypeResult, Store};
use crate::tests::conformance::outcome_record;
use crate::time;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Player {
    name: String,
}

impl ActorRef for Player {
    const TYPE: &'static str = "player";
    type Message = PlayerMsg;
}

fn player(name: &str) -> Player {
    Player { name: name.into() }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum PlayerMsg {
    Ball { hits: u32, until: u32 },
    Tick { left: u32 },
    Slow { millis: u64 },
    Ping,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct PlayerState {
    opponent: String,
    #[serde(default)]
    hits: u32,
    #[serde(default)]
    ticks: u32,
    #[serde(default)]
    slow: u32,
    #[serde(default)]
    pings: u32,
}

impl PlayerState {
    fn new(opponent: &str) -> Self {
        Self { opponent: opponent.into(), hits: 0, ticks: 0, slow: 0, pings: 0 }
    }
}

/// Records whether two turns of one instance ever overlap (G1).
#[derive(Clone, Default)]
struct Overlaps {
    in_turn: Arc<Mutex<HashSet<String>>>,
    seen: Arc<AtomicBool>,
}

struct PlayerActor {
    overlaps: Overlaps,
}

impl PlayerActor {
    async fn guarded(&self, name: &str) {
        if !self.overlaps.in_turn.lock().unwrap().insert(name.to_owned()) {
            self.overlaps.seen.store(true, Ordering::SeqCst);
        }
        tokio::time::sleep(Duration::from_millis(5)).await; // widen the window in which an overlap would be seen
        self.overlaps.in_turn.lock().unwrap().remove(name);
    }
}

impl Actor for PlayerActor {
    type Ref = Player;
    type State = PlayerState;

    async fn handle(&self, turn: &mut Turn<Self>, message: PlayerMsg) -> HandlerResult {
        let name = turn.self_ref().name.clone();
        match message {
            PlayerMsg::Ball { hits, until } => {
                self.guarded(&name).await;
                turn.state_mut().hits += 1;
                if hits < until {
                    let opponent = player(&turn.state().opponent);
                    turn.send(&opponent, PlayerMsg::Ball { hits: hits + 1, until })?;
                }
            }
            PlayerMsg::Tick { left } => {
                self.guarded(&name).await;
                turn.state_mut().ticks += 1;
                if left > 1 {
                    turn.send_self_with(
                        PlayerMsg::Tick { left: left - 1 },
                        SendOptions::new().delay(Duration::from_millis(100)),
                    )?;
                }
            }
            PlayerMsg::Slow { millis } => {
                if turn.message().attempt == 1 {
                    tokio::time::sleep(Duration::from_millis(millis)).await;
                }
                turn.state_mut().slow += 1;
            }
            PlayerMsg::Ping => {
                self.guarded(&name).await; // recorded, so that the test of serial turns under load sees an overlap
                turn.state_mut().pings += 1;
            }
        }
        Ok(())
    }
}

struct Cluster {
    db: TestDb,
    overlaps: Overlaps,
    systems: Mutex<Vec<ActorSystem>>,
}

impl Cluster {
    fn new(db: TestDb) -> Self {
        Self { db, overlaps: Overlaps::default(), systems: Mutex::new(Vec::new()) }
    }

    async fn store(&self) -> Arc<PostgresStore> {
        self.db.open_with(PostgresOptions { max_pool_size: 6, ..self.db.config() }).await
    }

    async fn node(&self, name: &str, poll: Duration, hosting: bool) -> ActorSystem {
        let store = self.store().await;
        self.node_on(name, poll, hosting, store)
    }

    fn node_on(&self, name: &str, poll: Duration, hosting: bool, store: Arc<PostgresStore>) -> ActorSystem {
        let mut builder = ActorSystem::builder(Store::from_backend(store)).config(NodeConfig {
            node_id: NodeId::new(name).unwrap(),
            // Long enough for a machine short of CPU to renew it; no test waits for a node's lease to run out.
            lease_ttl: Duration::from_secs(10),
            poll_interval: poll,
            concurrency: 4,
            ..NodeConfig::default()
        });
        if hosting {
            builder = builder.host(PlayerActor { overlaps: self.overlaps.clone() });
        }
        let system = builder.build();
        self.systems.lock().unwrap().push(system.clone());
        system
    }

    async fn cleanup(&self) {
        let systems: Vec<ActorSystem> = std::mem::take(&mut *self.systems.lock().unwrap());
        for system in systems {
            system.stop_with_grace(Duration::ZERO).await;
        }
        self.db.cleanup().await;
    }

    fn overlapped(&self) -> bool {
        self.overlaps.seen.load(Ordering::SeqCst)
    }
}

const POLL: Duration = Duration::from_millis(200);

async fn state(store: &dyn Backend, name: &str) -> PlayerState {
    let address = player(name).address().unwrap();
    let record = store.get(&address).await.unwrap().expect("player exists");
    serde_json::from_value(record.state).unwrap()
}

fn accepted(receipt: SendReceipt) -> SendReceipt {
    assert!(!receipt.duplicate, "{receipt:?}");
    receipt
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_nodes_play_ping_pong_run_timers_and_recover_stopped_and_crashed_nodes_turns() {
    let cluster = Cluster::new(test_db!("rt"));
    let first = cluster.node("first", POLL, true).await;
    let second = cluster.node("second", POLL, true).await;
    first.start().await.unwrap();
    second.start().await.unwrap();
    let store = first.store().clone();
    let wait = Duration::from_secs(120); // some 2 s, but this runs beside builds

    first.create(&player("ping"), &PlayerState::new("pong")).await.unwrap();
    second.create(&player("pong"), &PlayerState::new("ping")).await.unwrap();
    first.send(&player("ping"), PlayerMsg::Ball { hits: 1, until: 40 }).await.unwrap();
    second.send(&player("pong"), PlayerMsg::Tick { left: 5 }).await.unwrap();
    // A delayed send is not handled before its time.
    let sent_at = store.now().await.unwrap();
    let delayed = accepted(
        first
            .send_with(&player("ping"), PlayerMsg::Ping, SendOptions::new().delay(Duration::from_secs(1)))
            .await
            .unwrap(),
    );
    eventually(wait, "40 hits and 5 ticks", || async {
        state(&store, "ping").await.hits + state(&store, "pong").await.hits == 40
            && state(&store, "pong").await.ticks == 5
    })
    .await;
    assert_eq!(state(&store, "ping").await.hits, 20);
    assert_eq!(state(&store, "pong").await.hits, 20);
    eventually(wait, "the delayed ping", || async { outcome_record(&store, &delayed.id).await.is_some() }).await;
    let finished_at = outcome_record(&store, &delayed.id).await.unwrap().finished_at;
    assert!(finished_at >= time::add(sent_at, Duration::from_secs(1)).unwrap(), "delayed message handled early");
    assert_eq!(state(&store, "ping").await.pings, 1);

    // Stop a node mid-turn: its lease is released and another node completes the message: attempt 2, or 3 when
    // a machine short of CPU made a node lose its lease as well. A lease may be lost (G1); the effect stays one.
    second.stop_with_grace(Duration::ZERO).await;
    let third = cluster.node("third", POLL, true).await;
    let slow = accepted(first.send(&player("pong"), PlayerMsg::Slow { millis: 30_000 }).await.unwrap());
    eventually(wait, "the slow turn runs", || async {
        matches!(store.status(&slow.id).await.unwrap(), Some(MessageStatus::Running { .. }))
    })
    .await;
    first.stop_with_grace(Duration::from_millis(100)).await;
    third.start().await.unwrap();
    eventually(wait, "the slow message finishes", || async { outcome_record(&store, &slow.id).await.is_some() }).await;
    let outcome = outcome_record(&store, &slow.id).await.unwrap();
    assert_eq!(outcome.status, OutcomeStatus::Done);
    assert!((2..=3).contains(&outcome.envelope.attempt), "attempt {}", outcome.envelope.attempt);
    assert_eq!(state(&store, "pong").await.slow, 1);

    // A crashed node never commits nor releases: the turn is re-run after the lease TTL.
    third.stop_with_grace(Duration::ZERO).await;
    let crashed = cluster.store().await;
    let sender = cluster.node("sender", POLL, false).await;
    let lost = accepted(sender.send(&player("ping"), PlayerMsg::Slow { millis: 0 }).await.unwrap());
    let types = crate::tests::hashes_of::<PlayerActor>();
    let claim =
        crashed.claim_due(&types, &NodeId::new("crashed").unwrap(), Duration::from_secs(1), 1).await.unwrap().remove(0);
    assert_eq!(claim.message.id, lost.id);
    crashed.close().await;
    let fourth = cluster.node("fourth", POLL, true).await;
    fourth.start().await.unwrap();
    eventually(wait, "the lost message finishes", || async { outcome_record(&store, &lost.id).await.is_some() }).await;
    let outcome = outcome_record(&store, &lost.id).await.unwrap();
    assert!((2..=3).contains(&outcome.envelope.attempt), "attempt {}", outcome.envelope.attempt);
    assert!(outcome.envelope.lost_claims >= 1, "the crashed node's claim counts as lost");
    assert_eq!(state(&store, "ping").await.slow, 1);
    assert!(outcome.finished_at >= claim.lease_until, "re-run only after the lease expired");
    assert!(!cluster.overlapped(), "turns of one instance overlapped");
    cluster.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn turns_of_one_instance_stay_serial_under_load_from_several_nodes() {
    let cluster = Cluster::new(test_db!("rt"));
    let mut nodes = Vec::new();
    for i in 0..3 {
        let node = cluster.node(&format!("n{i}"), POLL, true).await;
        node.start().await.unwrap();
        nodes.push(node);
    }
    let names: Vec<String> = (0..4).map(|i| format!("p{i}")).collect();
    for name in &names {
        nodes[0].create(&player(name), &PlayerState::new(name)).await.unwrap();
    }
    // Every node sends to every instance concurrently.
    let sends = nodes.iter().flat_map(|node| {
        names
            .iter()
            .flat_map(move |name| (0..10).map(move |_| async move { node.send(&player(name), PlayerMsg::Ping).await }))
    });
    let ids: Vec<_> = futures::future::join_all(sends).await.into_iter().map(|r| accepted(r.unwrap()).id).collect();
    assert_eq!(ids.len(), 120);
    let store = nodes[0].store().clone();
    eventually(Duration::from_secs(30), "every ping finishes", || async {
        for id in &ids {
            if outcome_record(&store, id).await.is_none() {
                return false;
            }
        }
        true
    })
    .await;
    for id in &ids {
        assert_eq!(outcome_record(&store, id).await.unwrap().status, OutcomeStatus::Done);
    }
    for name in &names {
        assert_eq!(state(&store, name).await.pings, 30);
    }
    assert!(!cluster.overlapped(), "turns of one instance overlapped");
    cluster.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listen_notify_wakes_a_node_long_before_its_poll_interval() {
    let cluster = Cluster::new(test_db!("rt"));
    let host_store = cluster.store().await;
    let host = cluster.node_on("host", Duration::from_secs(10), true, host_store.clone());
    let sender = cluster.node("sender", POLL, false).await;
    host.start().await.unwrap();
    sender.start().await.unwrap();
    eventually(Duration::from_secs(10), "the host listens", || async { host_store.is_listening() }).await;
    tokio::time::sleep(Duration::from_millis(300)).await; // let the host's dispatch loop settle into its 10 s sleep

    sender.create(&player("far"), &PlayerState::new("far")).await.unwrap();
    let mark = Instant::now();
    let now = accepted(sender.send(&player("far"), PlayerMsg::Ping).await.unwrap());
    eventually(Duration::from_secs(1), "the ping is handled", || async {
        outcome_record(&*host_store, &now.id).await.is_some()
    })
    .await;
    assert!(mark.elapsed() < Duration::from_secs(1));

    // A delayed send wakes the node too, which then sleeps only until the message is due.
    let delayed_mark = Instant::now();
    let delayed = accepted(
        sender
            .send_with(&player("far"), PlayerMsg::Ping, SendOptions::new().delay(Duration::from_millis(1500)))
            .await
            .unwrap(),
    );
    eventually(Duration::from_secs(4), "the delayed ping is handled", || async {
        outcome_record(&*host_store, &delayed.id).await.is_some()
    })
    .await;
    assert!(delayed_mark.elapsed() >= Duration::from_millis(1500));
    assert_eq!(state(&*host_store, "far").await.pings, 2);
    cluster.cleanup().await;
}

/// The resume of a type on one node wakes the nodes that host it (ADR 0140), also for an actor created meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_resume_of_a_type_wakes_another_node_long_before_its_poll_interval() {
    let cluster = Cluster::new(test_db!("rt"));
    let host_store = cluster.store().await;
    let host = cluster.node_on("host", Duration::from_secs(10), true, host_store.clone());
    let operator = cluster.node("operator", POLL, false).await;
    host.start().await.unwrap();
    operator.start().await.unwrap();
    eventually(Duration::from_secs(10), "the host listens", || async { host_store.is_listening() }).await;

    let name = player("late").address().unwrap().type_name().clone();
    assert!(operator.pause_type(&name).await.unwrap());
    operator.create(&player("late"), &PlayerState::new("late")).await.unwrap();
    let waiting = accepted(operator.send(&player("late"), PlayerMsg::Ping).await.unwrap());
    tokio::time::sleep(Duration::from_millis(500)).await; // the send woke the host, which sleeps for 10 s again
    assert!(outcome_record(&*host_store, &waiting.id).await.is_none(), "its type is paused");

    assert!(operator.resume_type(&name).await.unwrap());
    eventually(Duration::from_secs(2), "the ping is handled", || async {
        outcome_record(&*host_store, &waiting.id).await.is_some()
    })
    .await;
    cluster.cleanup().await;
}

/// The resume of many actors on one node wakes the nodes that host their type (ADR 0144).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bulk_resume_wakes_another_node_long_before_its_poll_interval() {
    let cluster = Cluster::new(test_db!("rt"));
    let host_store = cluster.store().await;
    let host = cluster.node_on("host", Duration::from_secs(10), true, host_store.clone());
    let operator = cluster.node("operator", POLL, false).await;
    host.start().await.unwrap();
    operator.start().await.unwrap();
    eventually(Duration::from_secs(10), "the host listens", || async { host_store.is_listening() }).await;

    let both = || ActorSelection::Matching(format!("{}/held", Player::TYPE).into());
    let mut waiting = Vec::new();
    for name in ["held1", "held2"] {
        operator.create(&player(name), &PlayerState::new(name)).await.unwrap();
    }
    assert_eq!(operator.bulk_pause_actors(both()).await.unwrap().affected, 2);
    for name in ["held1", "held2"] {
        waiting.push(accepted(operator.send(&player(name), PlayerMsg::Ping).await.unwrap()));
    }
    tokio::time::sleep(Duration::from_millis(500)).await; // the sends woke the host, which sleeps for 10 s again
    assert!(outcome_record(&*host_store, &waiting[0].id).await.is_none(), "it is paused");

    assert_eq!(operator.bulk_resume_actors(both()).await.unwrap().affected, 2);
    for message in &waiting {
        eventually(Duration::from_secs(2), "the ping is handled", || async {
            outcome_record(&*host_store, &message.id).await.is_some()
        })
        .await;
    }
    cluster.cleanup().await;
}

/// A create racing the removal of its type either lands first (the removal is refused) or finds the type gone: an
/// actor never stays behind without its type.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_a_type_races_with_creates_without_leaving_an_actor_of_a_removed_type() {
    let cluster = Cluster::new(test_db!("rt"));
    let host = cluster.node("host", POLL, true).await;
    host.initialize().await.unwrap();
    let creator = cluster.node("creator", POLL, false).await;
    let remover = cluster.node("remover", POLL, false).await;
    let store = host.store().clone();
    let def = store.list_types().await.unwrap().remove(0);
    let name = def.name.clone();
    let (mut kept, mut removed) = (0, 0);
    for round in 0..40u64 {
        store.register(def.clone()).await.unwrap();
        let who = player(&format!("race{round}"));
        let state = serde_json::to_value(PlayerState::new("x")).unwrap();
        let address = who.address().unwrap();
        let create = tokio::spawn({
            let (creator, address) = (creator.clone(), address.clone());
            async move { creator.create_actor(&address, state).await }
        });
        let remove = tokio::spawn({
            let (remover, name) = (remover.clone(), name.clone());
            async move {
                // Spread the starts, so that the remove lands before, inside and after the create.
                tokio::time::sleep(Duration::from_micros(150 * round)).await;
                remover.remove_type(&name).await
            }
        });
        let (created, removal) = (create.await.unwrap(), remove.await.unwrap());
        let exists = store.get(&who.address().unwrap()).await.unwrap().is_some();
        let registered = !store.list_types().await.unwrap().is_empty();
        match removal.unwrap() {
            RemoveTypeResult::InUse => {
                assert!(registered && exists && created.unwrap() == CreateActorResult::Created, "round {round}");
                kept += 1;
            }
            RemoveTypeResult::Removed => {
                assert!(!registered && !exists, "round {round}: the actor of a removed type stayed ({created:?})");
                assert_eq!(created.unwrap(), CreateActorResult::NoSuchType, "round {round}");
                removed += 1;
            }
            RemoveTypeResult::Absent => panic!("round {round}: the type was registered"),
        }
        store.delete(&who.address().unwrap(), &MessageId::random()).await.unwrap();
    }
    assert_eq!(kept + removed, 40);
    cluster.cleanup().await;
}

/// Scenarios: A pool that is too small, A pool that is large enough, A node without types (store-backends).
///
/// `start` logs the warning and records it for this thread before it spawns anything, so the test runs on a
/// single-thread runtime and reads that record. It does not catch the event with a subscriber of its own: the other
/// tests of this file log the same warning (their `Cluster::store` pools are small too), and when one of them hits its
/// call site first, `tracing` can cache it as unheard for the whole process. `pool_warning` has unit tests of the text.
#[tokio::test]
async fn a_node_warns_at_start_when_its_pool_is_smaller_than_its_concurrency_plus_4() {
    let cluster = Cluster::new(test_db!("rt"));
    let pool = |max_pool_size| cluster.db.open_with(PostgresOptions { max_pool_size, ..cluster.db.config() });
    assert_eq!(take_pool_warnings(), Vec::<String>::new());

    let small = cluster.node_on("small", POLL, true, pool(6).await);
    small.start().await.unwrap();
    assert_eq!(small.state(), NodeState::Started);
    let warnings = take_pool_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    for part in ["has 6 connections", "the 8 this node needs", "concurrency 4", "max_pool_size", "--concurrency"] {
        assert!(warnings[0].contains(part), "{part:?} in {:?}", warnings[0]);
    }

    let enough = cluster.node_on("enough", POLL, true, pool(8).await);
    enough.start().await.unwrap();
    let sender = cluster.node_on("sender", POLL, false, pool(1).await);
    sender.start().await.unwrap();
    assert_eq!(sender.state(), NodeState::Started);
    assert_eq!(take_pool_warnings(), Vec::<String>::new(), "a pool of concurrency + 4 and a node without types");
    cluster.cleanup().await;
}
