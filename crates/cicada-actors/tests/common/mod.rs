//! Shared test types: a worker that does what its messages say, and a witness that keeps every `Failed` it is told.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::{CompleteTurnResult, LeaseTurnsResult, TurnFailure, TurnReport};
use cicada::store::{Message, NodeId, OutcomeStatus};
use cicada::{Failed, FailureCause, OutcomesQuery, Stopped, TypeName, WatchTarget};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};

/// `worker/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worker {
    pub id: String,
}

impl ActorRef for Worker {
    const TYPE: &'static str = "worker";
    type Message = WorkerMsg;
}

pub fn worker(id: &str) -> Worker {
    Worker { id: id.into() }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
pub enum WorkerMsg {
    /// The start message: notes `begin`.
    Begin,
    /// Adds one.
    Work,
    /// Fails: the cause `handler`.
    Fail,
    /// Refuses for good: the cause `refused`.
    Refuse,
    /// Sleeps past its maximum turn: the cause `timeout`.
    Hang,
    /// Sends to an actor that does not exist: the cause `commit`.
    Orphan,
    /// Fails with a store error inside: the cause `node`.
    StoreDown,
    /// Writes a state that the type cannot read again: the next message fails with the cause `state`.
    Poison,
    /// Stops.
    StopSelf,
    /// A message of a published topic, noted with its text.
    Note { text: String },
    /// Fails on its first run; a run that retries it notes its text.
    FailOnce { text: String },
    /// A batch, noted as its items in JSON.
    Items { items: Vec<serde_json::Value> },
    /// A batch that fails on its first run; a run that retries it notes its items in JSON.
    ItemsFailOnce { items: Vec<serde_json::Value> },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerState {
    #[serde(default)]
    pub n: u32,
    #[serde(default)]
    pub log: Vec<String>,
    /// Written as a text when set, which reads back as no boolean.
    #[serde(default, serialize_with = "poison", skip_serializing_if = "std::ops::Not::not")]
    pub poisoned: bool,
}

fn poison<S: serde::Serializer>(_: &bool, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str("poisoned")
}

pub const WORKER_MAX_TURN: Duration = Duration::from_secs(1);

pub struct WorkerActor;

impl Actor for WorkerActor {
    type Ref = Worker;
    type State = WorkerState;
    const MAX_TURN: Option<Duration> = Some(WORKER_MAX_TURN);

    async fn handle(&self, turn: &mut Turn<Self>, message: WorkerMsg) -> HandlerResult {
        match message {
            WorkerMsg::Begin => turn.state_mut().log.push("begin".into()),
            WorkerMsg::Work => turn.state_mut().n += 1,
            WorkerMsg::Fail => return Err(HandlerError::msg("boom")),
            WorkerMsg::Refuse => return Err(turn.fail("no")),
            WorkerMsg::Hang => tokio::time::sleep(WORKER_MAX_TURN * 10).await,
            WorkerMsg::Orphan => {
                turn.send(&worker("absent"), WorkerMsg::Work)?;
            }
            WorkerMsg::StoreDown => {
                return Err(HandlerError::new(cicada::store::StoreError::unavailable("the store is down")));
            }
            WorkerMsg::Poison => turn.state_mut().poisoned = true,
            WorkerMsg::StopSelf => turn.stop(),
            WorkerMsg::Note { text } => turn.state_mut().log.push(text),
            WorkerMsg::FailOnce { .. } if turn.message().failures == 0 => return Err(HandlerError::msg("first run")),
            WorkerMsg::FailOnce { text } => turn.state_mut().log.push(text),
            WorkerMsg::Items { items } => turn.state_mut().log.push(serde_json::to_string(&items).unwrap()),
            WorkerMsg::ItemsFailOnce { .. } if turn.message().failures == 0 => {
                return Err(HandlerError::msg("first run"));
            }
            WorkerMsg::ItemsFailOnce { items } => turn.state_mut().log.push(serde_json::to_string(&items).unwrap()),
        }
        Ok(())
    }
}

/// `witness/_`: watches what the test says and keeps every `Failed` it is told.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Witness;

impl ActorRef for Witness {
    const TYPE: &'static str = "witness";
    type Message = WitnessMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
#[allow(clippy::large_enum_variant)]
pub enum WitnessMsg {
    Failed(Failed),
    Stopped(Stopped),
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Told {
    pub failed: Vec<Failed>,
}

pub struct WitnessActor;

impl Actor for WitnessActor {
    type Ref = Witness;
    type State = Told;

    async fn handle(&self, turn: &mut Turn<Self>, message: WitnessMsg) -> HandlerResult {
        if let WitnessMsg::Failed(failed) = message {
            turn.state_mut().failed.push(failed);
        }
        Ok(())
    }
}

/// Creates the witness on the node of `test`, watching `target`.
pub async fn witness(test: &TestActors, target: &str) {
    test.create(&Witness, &Told::default()).await;
    test.system().watch(&WatchTarget::parse(target).unwrap(), &addr(&Witness)).await.unwrap();
}

/// Every `Failed` the witness was told.
pub async fn told(test: &TestActors) -> Vec<Failed> {
    test.state::<_, Told>(&Witness).await.failed
}

pub fn addr<R: ActorRef>(r: &R) -> ActorAddress {
    r.address().unwrap()
}

pub fn types<R: ActorRef>() -> BTreeSet<TypeName> {
    BTreeSet::from([TypeName::parse(R::TYPE).unwrap()])
}

/// The status of the outcome of `message`; `None` while it is pending.
pub async fn status(test: &TestActors, message: &Message) -> Option<OutcomeStatus> {
    test.outcome(message).await.map(|o| o.status)
}

/// Whether `message` is unknown to the store's lookup: neither pending nor running, and no outcome is listed, as for a
/// message sent with `Retention::REMOVE_ON_DONE` that ended `done`.
pub async fn hidden(test: &TestActors, message: &Message) -> bool {
    test.system().status(&message.id).await.unwrap().is_none()
}

/// The message types of the outcomes listed under `prefix`, in the order they finished.
pub async fn listed(test: &TestActors, prefix: &str) -> Vec<String> {
    let page = test.system().outcomes(&OutcomesQuery::new().prefix(prefix).limit(500)).await.unwrap();
    page.items.into_iter().map(|o| o.envelope.message_type).collect()
}

/// Runs the next due turn of an actor of type `R` as a node that fails it with `cause`, without its handler: with
/// `node`, a read of the store that failed. Its own retry policy counts when it is `retryable`. Returns the message.
pub async fn fail_next_turn<R: ActorRef>(test: &TestActors, cause: FailureCause, retryable: bool) -> Message {
    let system = test.system();
    let name = TypeName::parse(R::TYPE).unwrap();
    let registered = system.types().await.unwrap().into_iter().map(|t| t.definition);
    let hash = registered.into_iter().find(|t| t.name == name).expect("a registered type").contract_hash;
    let owner = NodeId::new("faulty").unwrap();
    let leased = system.lease_turns(&owner, &BTreeMap::from([(name, hash)]), 1).await.unwrap();
    let LeaseTurnsResult::Leased(mut turns) = leased else { panic!("{leased:?}") };
    let turn = turns.pop().expect("a due turn");
    let report = TurnReport::Failed(TurnFailure { cause, retryable, reason: "injected".into(), default_retry: None });
    let completed = system.complete_turn(&turn.actor, turn.epoch, &turn.message.id, report).await.unwrap();
    assert!(matches!(completed, CompleteTurnResult::Completed(_)), "{completed:?}");
    turn.message
}
