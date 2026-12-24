//! A version per type on the runtime (ADR 0100), on virtual time: a node with a higher version replaces the
//! registration at its start, older nodes finish their running turn and claim nothing more of the type without
//! spinning while their other types go on, a start checks every type before it registers any, and a version out of
//! bounds fails the start.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use super::common::*;
use crate::actor::contract_of;
use crate::address::TypeName;
use crate::prelude::*;
use crate::runtime::{LeaseTurnsResult, StartProblem, Worker, WorkerConfig};
use crate::store::{NodeId, OutcomeStatus};

/// type `billing.invoice`, key `{id}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Invoice {
    id: String,
}

impl ActorRef for Invoice {
    const TYPE: &'static str = "billing.invoice";
    type Message = InvoiceMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum InvoiceMsg {
    Add {
        amount: i64,
    },
    /// Waits until the test opens the gate.
    Slow,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct InvoiceState {
    total: i64,
}

/// Version 1 of the invoice; its `Slow` turn waits for `gate` after telling `entered`.
#[derive(Default)]
struct InvoiceV1 {
    entered: Arc<Notify>,
    gate: Arc<Notify>,
}

impl Actor for InvoiceV1 {
    type Ref = Invoice;
    type State = InvoiceState;

    async fn handle(&self, turn: &mut Turn<Self>, message: InvoiceMsg) -> HandlerResult {
        match message {
            InvoiceMsg::Add { amount } => turn.state_mut().total += amount,
            InvoiceMsg::Slow => {
                self.entered.notify_one();
                self.gate.notified().await;
            }
        }
        Ok(())
    }
}

/// The state of version 2: `due` is new, with a default, so it reads every state version 1 stored.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct InvoiceStateV2 {
    total: i64,
    #[serde(default)]
    due: Option<String>,
}

/// Version 2 of the invoice: another contract, with a raised version.
struct InvoiceV2;

impl Actor for InvoiceV2 {
    type Ref = Invoice;
    type State = InvoiceStateV2;
    const VERSION: u32 = 2;

    async fn handle(&self, turn: &mut Turn<Self>, message: InvoiceMsg) -> HandlerResult {
        if let InvoiceMsg::Add { amount } = message {
            turn.state_mut().total += amount;
            turn.state_mut().due = Some("soon".into());
        }
        Ok(())
    }
}

/// Version 2 of the invoice without the raised version: another contract at the same version.
struct InvoiceV2Unraised;

impl Actor for InvoiceV2Unraised {
    type Ref = Invoice;
    type State = InvoiceStateV2;

    async fn handle(&self, _: &mut Turn<Self>, _: InvoiceMsg) -> HandlerResult {
        Ok(())
    }
}

/// type `note`, key `{id}`: another type of the old node, which goes on.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Note {
    id: String,
}

impl ActorRef for Note {
    const TYPE: &'static str = "note";
    type Message = NoteMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum NoteMsg {
    Write,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct NoteState {
    written: u32,
}

struct NoteActor;

impl Actor for NoteActor {
    type Ref = Note;
    type State = NoteState;

    async fn handle(&self, turn: &mut Turn<Self>, _: NoteMsg) -> HandlerResult {
        turn.state_mut().written += 1;
        Ok(())
    }
}

/// The note with another state: another contract at version 1.
struct NoteChanged;

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct NoteStateChanged {
    lines: Vec<String>,
}

impl Actor for NoteChanged {
    type Ref = Note;
    type State = NoteStateChanged;

    async fn handle(&self, _: &mut Turn<Self>, _: NoteMsg) -> HandlerResult {
        Ok(())
    }
}

/// An invoice whose version is out of bounds.
struct InvoiceAtZero;

impl Actor for InvoiceAtZero {
    type Ref = Invoice;
    type State = InvoiceState;
    const VERSION: u32 = 0;

    async fn handle(&self, _: &mut Turn<Self>, _: InvoiceMsg) -> HandlerResult {
        Ok(())
    }
}

/// An invoice whose base version is out of bounds.
struct InvoiceBaseTooHigh;

impl Actor for InvoiceBaseTooHigh {
    type Ref = Invoice;
    type State = InvoiceState;
    const BASE_VERSION: u32 = u32::MAX;

    async fn handle(&self, _: &mut Turn<Self>, _: InvoiceMsg) -> HandlerResult {
        Ok(())
    }
}

fn invoice(id: &str) -> Invoice {
    Invoice { id: id.to_owned() }
}

fn note(id: &str) -> Note {
    Note { id: id.to_owned() }
}

fn invoice_type() -> TypeName {
    TypeName::parse(Invoice::TYPE).unwrap()
}

/// The registered version and hash of `name`.
async fn registered(system: &ActorSystem, name: &TypeName) -> (u32, String) {
    let types = system.types().await.unwrap();
    let t = types.iter().find(|t| t.name() == name).expect("registered");
    (t.definition.version, t.definition.contract_hash.clone())
}

/// Scenarios: An older node stops claiming a replaced type; An older node does not spin; A worker with the old
/// contract; A newer version replaces the registration.
#[tokio::test(start_paused = true)]
async fn a_newer_node_takes_a_type_over_and_the_older_one_finishes_its_turn_and_goes_on_with_its_other_types() {
    let store = virtual_store();
    let v1 = Arc::new(InvoiceV1::default());
    let a = node(store.clone(), "node-a").host(ActorType::shared(v1.clone())).host(NoteActor).build();
    a.initialize().await.unwrap();
    a.create(&invoice("running"), &InvoiceState::default()).await.unwrap();
    a.create(&invoice("waiting"), &InvoiceState { total: 5 }).await.unwrap();
    a.create(&note("n"), &NoteState::default()).await.unwrap();
    let slow = accepted(a.send(&invoice("running"), InvoiceMsg::Slow).await.unwrap());
    let running = tokio::spawn({
        let a = a.clone();
        async move { a.run_due_turns(1).await.unwrap() }
    });
    v1.entered.notified().await;

    let b = node(store.clone(), "node-b").host(InvoiceV2).build();
    b.initialize().await.unwrap();
    let v2 = contract_of::<InvoiceV2>().unwrap();
    assert_eq!(registered(&a, &invoice_type()).await, (2, v2.hash().to_owned()), "B's start replaced it");

    let add = accepted(a.send(&invoice("waiting"), InvoiceMsg::Add { amount: 1 }).await.unwrap());
    assert_eq!(a.next_due_at().await.unwrap(), None, "A does not count the replaced type: it does not spin");
    assert_eq!(a.run_due_turns(10).await.unwrap(), 0, "A claims nothing of the replaced type");
    accepted(a.send(&note("n"), NoteMsg::Write).await.unwrap());
    assert_eq!(a.run_due_turns(10).await.unwrap(), 1, "A goes on with its other types");

    let worker = NodeId::new("old-worker").unwrap();
    let old = BTreeMap::from([(invoice_type(), contract_of::<InvoiceV1>().unwrap().hash().to_owned())]);
    let leased = b.lease_turns(&worker, &old, 1).await.unwrap();
    assert!(matches!(leased, LeaseTurnsResult::ContractMismatch { .. }), "{leased:?}");

    v1.gate.notify_one();
    assert_eq!(running.await.unwrap(), 1);
    assert_eq!(a.outcome(&slow.id).await.unwrap().map(|o| o.status), Some(OutcomeStatus::Done), "it commits");
    assert_eq!(b.run_due_turns(10).await.unwrap(), 1, "B runs the waiting message");
    assert_eq!(b.outcome(&add.id).await.unwrap().map(|o| o.status), Some(OutcomeStatus::Done));
    let state = b.get_actor(&invoice("waiting").address().unwrap()).await.unwrap().expect("the invoice").state;
    assert_eq!(state, serde_json::json!({"total": 6, "due": "soon"}), "version 2 read version 1's state");

    let again = node(store, "node-a-again").host(ActorType::shared(v1)).build().initialize().await.unwrap_err();
    let [StartProblem::ContractConflict { reason, .. }] = &again.problems[..] else {
        panic!("one conflict: {again:?}");
    };
    assert!(reason.contains("version 2 is registered, this contract has 1"), "{reason}");
}

/// Scenario: One conflict stops the whole start, for a node and for a worker.
#[tokio::test(start_paused = true)]
async fn one_conflict_stops_the_whole_start_and_registers_nothing() {
    let store = virtual_store();
    let first = node(store.clone(), "first").host(InvoiceV1::default()).host(NoteActor).build();
    first.initialize().await.unwrap();
    let v1 = contract_of::<InvoiceV1>().unwrap().hash().to_owned();

    let e = node(store.clone(), "second").host(InvoiceV2).host(NoteChanged).build().initialize().await.unwrap_err();
    let [StartProblem::ContractConflict { type_name, reason, .. }] = &e.problems[..] else {
        panic!("one conflict: {e:?}");
    };
    assert_eq!(type_name.as_str(), "note");
    assert!(reason.contains("raise VERSION, or give the type a new name"), "{reason}");
    assert_eq!(registered(&first, &invoice_type()).await, (1, v1.clone()), "the invoice is not replaced");

    let config = WorkerConfig { worker_id: NodeId::new("w").unwrap(), ..WorkerConfig::default() };
    let worker = Worker::builder(first.clone()).host(InvoiceV2).host(NoteChanged).config(config).build();
    let e = worker.initialize().await.unwrap_err();
    assert!(
        matches!(&e.problems[..], [StartProblem::ContractConflict { type_name, .. }] if type_name.as_str() == "note")
    );
    assert_eq!(registered(&first, &invoice_type()).await, (1, v1), "a worker's start registers nothing either");

    let e = node(store, "third").host(InvoiceV2Unraised).build().initialize().await.unwrap_err();
    assert!(e.to_string().contains("raise VERSION"), "{e}");
}

/// ADR 0114: a node that replaces contracts starts with one changed at the same version and with a lower version, and
/// runs the message that waited; the same start without it is refused as before.
#[tokio::test(start_paused = true)]
async fn a_node_that_replaces_contracts_starts_with_any_contract() {
    let store = virtual_store();
    let first = node(store.clone(), "first").host(InvoiceV2).host(NoteActor).build();
    first.initialize().await.unwrap();
    first.create_actor(&invoice("a").address().unwrap(), serde_json::json!({"total": 1})).await.unwrap();
    accepted(first.send(&invoice("a"), InvoiceMsg::Add { amount: 2 }).await.unwrap());

    let refused = node(store.clone(), "refused").host(InvoiceV1::default()).host(NoteChanged).build();
    assert_eq!(refused.initialize().await.unwrap_err().problems.len(), 2, "a lower version and a changed contract");

    let dev = node(store, "dev").host(InvoiceV1::default()).host(NoteChanged).replace_contracts().build();
    dev.initialize().await.unwrap();
    let v1 = contract_of::<InvoiceV1>().unwrap().hash().to_owned();
    assert_eq!(registered(&dev, &invoice_type()).await, (1, v1));
    let changed = contract_of::<NoteChanged>().unwrap().hash().to_owned();
    assert_eq!(registered(&dev, &TypeName::parse("note").unwrap()).await, (1, changed));
    assert_eq!(first.run_due_turns(10).await.unwrap(), 0, "the replaced contract claims nothing");
    assert_eq!(dev.run_due_turns(10).await.unwrap(), 1);
    let state = dev.get_actor(&invoice("a").address().unwrap()).await.unwrap().expect("the invoice").state;
    assert_eq!(state["total"], 3);
}

fn worker(source: &ActorSystem, id: &str) -> crate::runtime::WorkerBuilder {
    let config = WorkerConfig { worker_id: NodeId::new(id).unwrap(), ..WorkerConfig::default() };
    Worker::builder(source.clone()).config(config)
}

/// ADR 0114: a worker of a node that replaces contracts starts with one changed at the same version and with a lower
/// version, and its turns run with it. The worker with the old contract stops, and its error says why.
#[tokio::test(start_paused = true)]
async fn a_node_that_replaces_contracts_takes_those_of_its_workers() {
    let dev = node(virtual_store(), "dev").host(NoteActor).replace_contracts().build();
    dev.initialize().await.unwrap();
    let raised = worker(&dev, "raised").host(InvoiceV2).build();
    raised.initialize().await.unwrap();
    dev.create_actor(&invoice("a").address().unwrap(), serde_json::json!({"total": 1})).await.unwrap();
    accepted(dev.send(&invoice("a"), InvoiceMsg::Add { amount: 2 }).await.unwrap());

    let lower = worker(&dev, "lower").host(InvoiceV1::default()).build();
    lower.initialize().await.unwrap();
    let v1 = contract_of::<InvoiceV1>().unwrap().hash().to_owned();
    assert_eq!(registered(&dev, &invoice_type()).await, (1, v1.clone()));
    assert_eq!(lower.run_due_turns(10).await.unwrap(), 1);
    let state = dev.get_actor(&invoice("a").address().unwrap()).await.unwrap().expect("the invoice").state;
    assert_eq!(state["total"], 3);

    worker(&dev, "changed").host(InvoiceV2Unraised).build().initialize().await.unwrap();
    let changed = contract_of::<InvoiceV2Unraised>().unwrap().hash().to_owned();
    assert_eq!(registered(&dev, &invoice_type()).await, (1, changed.clone()));
    lower.run_due_turns(10).await.unwrap_err();
    let why = lower.stopped().await.expect("the replaced contract stops the worker").to_string();
    assert_eq!(
        why,
        format!(
            "The source has billing.invoice registered as {changed}, this worker has {v1}: the contract was replaced \
             after this worker started. Start it again with the current code"
        )
    );
}

/// ADR 0114: a type that the replacing node hosts itself keeps the version rule against others, with a reason of its
/// own; its own contract and a higher version register as anywhere.
#[tokio::test(start_paused = true)]
async fn a_node_that_replaces_contracts_keeps_the_types_it_hosts() {
    let dev = node(virtual_store(), "dev").host(InvoiceV1::default()).replace_contracts().build();
    dev.initialize().await.unwrap();
    let e = worker(&dev, "w").host(InvoiceV2Unraised).build().initialize().await.unwrap_err();
    let [StartProblem::ContractConflict { reason, .. }] = &e.problems[..] else { panic!("one conflict: {e:?}") };
    assert_eq!(
        reason,
        "This node hosts type billing.invoice with another contract: start the node again with the code of the worker, \
         or give one of the two types a new name"
    );
    let v1 = contract_of::<InvoiceV1>().unwrap();
    assert_eq!(registered(&dev, &invoice_type()).await, (1, v1.hash().to_owned()));

    dev.register_contract(&contract_of::<InvoiceV2>().unwrap()).await.unwrap();
    assert_eq!(registered(&dev, &invoice_type()).await.0, 2, "a higher version replaces, as on any node");
    dev.register_contract(&v1).await.unwrap();
    assert_eq!(registered(&dev, &invoice_type()).await, (1, v1.hash().to_owned()), "the contract of the node itself");
}

/// Scenario: Versions out of bounds.
#[tokio::test(start_paused = true)]
async fn a_version_out_of_bounds_fails_the_start_and_registers_nothing() {
    for (system, bound) in [
        (node(virtual_store(), "zero").host(InvoiceAtZero).build(), "VERSION 0 is out of bounds"),
        (node(virtual_store(), "base").host(InvoiceBaseTooHigh).build(), "BASE_VERSION 4294967295 is out of bounds"),
    ] {
        let e = system.initialize().await.unwrap_err();
        let [StartProblem::Other(line)] = &e.problems[..] else { panic!("one problem: {e:?}") };
        assert!(line.contains("Invoice") && line.contains(bound), "{line}");
        assert!(system.types().await.unwrap().is_empty(), "nothing is registered");
    }
    assert!(contract_of::<InvoiceAtZero>().is_err());
}
