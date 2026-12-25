//! A version per type on the runtime (ADR 0100), on virtual time: a node with a higher version replaces the
//! registration at its start, older nodes finish their running turn and claim nothing more of the type without
//! spinning while their other types go on, a start checks every type before it registers any, and a version out of
//! bounds fails the start. A node or a worker whose contract was replaced checks creates and sends of the type like one
//! without it (ADR 0121).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Notify;

use super::common::*;
use crate::actor::contract_of;
use crate::address::TypeName;
use crate::prelude::*;
use crate::runtime::{
    CreateActorResult, LeaseTurnsResult, OpError, RegisterContractResult, SendResult, StartProblem, Worker,
    WorkerConfig,
};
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
    let created = first.create_actor(&invoice("a").address().unwrap(), serde_json::json!({"total": 1})).await.unwrap();
    assert_eq!(created, CreateActorResult::Created);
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
    let created = dev.create_actor(&invoice("a").address().unwrap(), serde_json::json!({"total": 1})).await.unwrap();
    assert_eq!(created, CreateActorResult::Created);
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

    let answer = dev.register_contract(&contract_of::<InvoiceV2>().unwrap()).await.unwrap();
    assert!(matches!(answer, RegisterContractResult::Replaced { .. }), "{answer:?}");
    assert_eq!(registered(&dev, &invoice_type()).await.0, 2, "a higher version replaces, as on any node");
    let answer = dev.register_contract(&v1).await.unwrap();
    assert!(matches!(answer, RegisterContractResult::Replaced { .. }), "{answer:?}");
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

/// type `bill` in version 1: its name is a number, and its messages and state take no field they do not know.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
struct BillV1Ref(u32);

impl From<BillV1Ref> for String {
    fn from(bill: BillV1Ref) -> Self {
        bill.0.to_string()
    }
}

impl TryFrom<String> for BillV1Ref {
    type Error = String;

    fn try_from(name: String) -> Result<Self, String> {
        name.parse().map(BillV1Ref).map_err(|_| format!("'{name}' is not a number"))
    }
}

impl ActorRef for BillV1Ref {
    const TYPE: &'static str = "bill";
    type Message = BillV1Msg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", deny_unknown_fields)]
enum BillV1Msg {
    Add { amount: i64 },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BillV1State {
    total: i64,
}

struct BillV1;

impl Actor for BillV1 {
    type Ref = BillV1Ref;
    type State = BillV1State;

    async fn handle(&self, turn: &mut Turn<Self>, message: BillV1Msg) -> HandlerResult {
        let BillV1Msg::Add { amount } = message;
        turn.state_mut().total += amount;
        Ok(())
    }
}

/// type `bill` in version 2: any name, the message `Void`, a note on `Add`, and the state field `due` with a default.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct BillV2Ref {
    id: String,
}

impl ActorRef for BillV2Ref {
    const TYPE: &'static str = "bill";
    type Message = BillV2Msg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", deny_unknown_fields)]
enum BillV2Msg {
    Add {
        amount: i64,
        #[serde(default)]
        note: Option<String>,
    },
    Void,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BillV2State {
    total: i64,
    #[serde(default)]
    due: Option<String>,
    #[serde(default)]
    voids: u32,
}

struct BillV2;

impl Actor for BillV2 {
    type Ref = BillV2Ref;
    type State = BillV2State;
    const VERSION: u32 = 2;

    async fn handle(&self, turn: &mut Turn<Self>, message: BillV2Msg) -> HandlerResult {
        match message {
            BillV2Msg::Add { amount, .. } => turn.state_mut().total += amount,
            BillV2Msg::Void => turn.state_mut().voids += 1,
        }
        Ok(())
    }
}

/// type `maker`, key `{id}`: creates a bill by its raw address and state.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Maker {
    id: String,
}

impl ActorRef for Maker {
    const TYPE: &'static str = "maker";
    type Message = MakerMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum MakerMsg {
    Make { name: String },
}

/// Tells `entered` and waits for `gate` before it creates.
#[derive(Default)]
struct MakerActor {
    entered: Arc<Notify>,
    gate: Arc<Notify>,
}

impl Actor for MakerActor {
    type Ref = Maker;
    type State = NoState;

    async fn handle(&self, turn: &mut Turn<Self>, message: MakerMsg) -> HandlerResult {
        let MakerMsg::Make { name } = message;
        self.entered.notify_one();
        self.gate.notified().await;
        turn.create_raw(&bill(&name), json!({"total": 1, "due": "soon"})).await?;
        Ok(())
    }
}

fn bill(name: &str) -> ActorAddress {
    ActorAddress::parse(&format!("bill/{name}")).unwrap()
}

/// The state of the bill `name`.
async fn bill_state(system: &ActorSystem, name: &str) -> serde_json::Value {
    system.get_actor(&bill(name)).await.unwrap().expect("the bill").state
}

/// ADR 0121: while its contract is the registered one, a host checks with its own decoder and ref. Once version 2
/// replaced it, a message only version 2 knows, a new field of a message, a new field of the state and an address only
/// version 2 takes pass the old host and run on the new one, and typed calls of version 1 go on. The new host checks.
/// The old host logs once why it stopped checking.
#[tokio::test(start_paused = true)]
async fn a_host_whose_type_was_replaced_checks_creates_and_sends_like_a_node_without_the_type() {
    let lines = Events::default();
    let _guard = MessageLog::install(&lines, "Type bill ");
    let store = virtual_store();
    let a = node(store.clone(), "node-a").host(BillV1).build();
    a.initialize().await.unwrap();
    let send = async |system: &ActorSystem, message_type: &str, payload| {
        system.send_message(&bill("1"), message_type, payload, SendOptions::new()).await.unwrap()
    };
    let noted = json!({"amount": 2, "note": "thanks"});
    let dated = json!({"total": 1, "due": "soon"});
    a.create(&BillV1Ref(1), &BillV1State::default()).await.unwrap();
    let before = send(&a, "Add", noted.clone()).await;
    assert!(matches!(&before, SendResult::InvalidPayload { error, .. } if error.contains("note")), "{before:?}");
    let before = a.create_actor(&bill("2"), dated.clone()).await.unwrap();
    assert!(matches!(&before, CreateActorResult::InvalidState(e) if e.contains("due")), "{before:?}");
    let before = a.create_actor(&bill("x"), json!({"total": 0})).await.unwrap();
    assert!(matches!(before, CreateActorResult::InvalidAddress(_)), "{before:?}");

    let b = node(store, "node-b").host(BillV2).build();
    b.initialize().await.unwrap();
    let started = lines.all().len();
    accepted_raw(send(&a, "Void", json!({})).await);
    accepted_raw(send(&a, "Add", noted).await);
    accepted(a.send(&BillV1Ref(1), BillV1Msg::Add { amount: 3 }).await.unwrap());
    assert_eq!(a.create_actor(&bill("2"), dated).await.unwrap(), CreateActorResult::Created);
    assert_eq!(a.create_actor(&bill("x"), json!({"total": 0})).await.unwrap(), CreateActorResult::Created);
    assert!(a.create(&BillV1Ref(3), &BillV1State { total: 9 }).await.unwrap());
    let unknown = send(&a, "Burn", json!({})).await;
    assert!(matches!(unknown, SendResult::UnknownType { .. }), "the registered contract still decides: {unknown:?}");

    assert_eq!(a.run_due_turns(10).await.unwrap(), 0);
    for _ in 0..3 {
        assert_eq!(b.run_due_turns(10).await.unwrap(), 1, "one actor runs one message at a time");
    }
    assert_eq!(bill_state(&b, "1").await, json!({"total": 5, "due": null, "voids": 1}));
    assert_eq!(bill_state(&b, "2").await, json!({"total": 1, "due": "soon"}), "stored as it was sent");

    let refused = send(&b, "Add", json!({"amount": "x"})).await;
    assert!(matches!(refused, SendResult::InvalidPayload { .. }), "the registered host decodes: {refused:?}");
    let refused = b.create_actor(&bill("4"), json!({"total": "x"})).await.unwrap();
    assert!(matches!(refused, CreateActorResult::InvalidState(_)), "{refused:?}");
    let wrong = accepted_raw(send(&a, "Add", json!({"amount": "x"})).await);
    assert_eq!(b.run_due_turns(10).await.unwrap(), 1);
    let ended = b.outcome(&wrong.id).await.unwrap().expect("an outcome");
    assert_eq!(ended.status, OutcomeStatus::Failed, "what the old host let through fails in its turn: {ended:?}");

    let logged = &lines.all()[started..];
    let [line] = logged else { panic!("one line for all the calls: {logged:?}") };
    let (v1, v2) = (contract_of::<BillV1>().unwrap(), contract_of::<BillV2>().unwrap());
    assert!(line.starts_with(&format!("Type bill has the contract {} registered", v2.hash())), "{line}");
    assert!(line.contains(&format!("hosts it with {}: ", v1.hash())), "{line}");
    assert!(line.contains("checks creates and sends of the type like a process without it"), "{line}");
}

/// [`BillV2`] at version 1: its contract is another one than that of [`BillV1`] at the same version.
struct BillOther;

impl Actor for BillOther {
    type Ref = BillV2Ref;
    type State = BillV2State;

    async fn handle(&self, _: &mut Turn<Self>, _: BillV2Msg) -> HandlerResult {
        Ok(())
    }
}

/// ADR 0114 and ADR 0121: a node with `replace_contracts` replaces a contract at the same version and at a higher one,
/// and warns which. The replaced host compares the hashes, not the versions: it checks nothing more, whether the
/// registered contract has its own version or a lower one.
#[tokio::test(start_paused = true)]
async fn a_contract_replaced_at_the_same_or_a_lower_version_is_warned_of_and_its_old_host_checks_no_more() {
    let (v1, other, v2) =
        (contract_of::<BillV1>().unwrap(), contract_of::<BillOther>().unwrap(), contract_of::<BillV2>().unwrap());
    assert_eq!((v1.version(), other.version(), v2.version()), (1, 1, 2));
    let advice = "A stored state or message that no longer fits it fails its turn; raise VERSION before a node with \
                  real data runs it";
    let lines = Events::default();
    let _guard = MessageLog::install(&lines, "Type bill: ");

    let store = virtual_store();
    let old = node(store.clone(), "old").host(BillV1).build();
    old.initialize().await.unwrap();
    let dated = json!({"total": 1, "due": "soon"});
    let refused = old.create_actor(&bill("1"), dated.clone()).await.unwrap();
    assert!(matches!(refused, CreateActorResult::InvalidState(_)), "its own contract is registered: {refused:?}");
    let dev = node(store, "dev").host(BillOther).replace_contracts().build();
    dev.initialize().await.unwrap();
    assert_eq!(old.create_actor(&bill("1"), dated.clone()).await.unwrap(), CreateActorResult::Created);
    let change = format!(
        "Type bill: the contract changed at version 1 and replaces the registered one ({} by {}). {advice}",
        v1.hash(),
        other.hash()
    );
    assert_eq!(lines.all(), [change]);

    lines.clear();
    let store = virtual_store();
    let newer = node(store.clone(), "newer").host(BillV2).build();
    newer.initialize().await.unwrap();
    let dev = node(store, "dev").host(BillV1).replace_contracts().build();
    dev.initialize().await.unwrap();
    assert_eq!(newer.create_actor(&bill("x"), json!({"total": "many"})).await.unwrap(), CreateActorResult::Created);
    let change = format!(
        "Type bill: version 1 base 0 replaces the registered version 2 base 0 ({} by {}). {advice}",
        v2.hash(),
        v1.hash()
    );
    assert_eq!(lines.all(), [change]);
}

/// ADR 0121: a message only version 2 knows is stored once under its id, whichever host takes it first.
#[tokio::test(start_paused = true)]
async fn a_repeated_id_across_an_old_and_a_new_host_is_one_message() {
    let store = virtual_store();
    let a = node(store.clone(), "node-a").host(BillV1).build();
    a.initialize().await.unwrap();
    a.create(&BillV1Ref(1), &BillV1State::default()).await.unwrap();
    let b = node(store, "node-b").host(BillV2).build();
    b.initialize().await.unwrap();
    for (id, first, second) in [("old-first", &a, &b), ("new-first", &b, &a)] {
        let send = async |system: &ActorSystem| {
            let options = SendOptions::new().id(MessageId::new(id).unwrap());
            system.send_message(&bill("1"), "Void", json!({}), options).await.unwrap()
        };
        accepted_raw(send(first).await);
        let pending = send(second).await;
        assert!(matches!(&pending, SendResult::Duplicate(Some(m)) if m.id.as_str() == id), "{id}: {pending:?}");
        assert_eq!(b.run_due_turns(10).await.unwrap(), 1, "{id}");
        let ended = send(second).await;
        assert!(matches!(ended, SendResult::Duplicate(_)), "{id}: {ended:?}");
        assert_eq!(b.run_due_turns(10).await.unwrap(), 0, "{id}");
    }
    assert_eq!(bill_state(&b, "1").await["voids"], 2, "each ran once");
}

/// ADR 0121: a turn that runs while version 2 replaces a type its node or worker hosts creates an actor of it by a raw
/// address and a state only version 2 takes, also through the check of every create at the end of the turn.
#[tokio::test(start_paused = true)]
async fn a_turn_on_a_host_whose_type_was_replaced_creates_what_only_the_new_contract_takes() {
    for remote in [false, true] {
        let store = virtual_store();
        let maker = Arc::new(MakerActor::default());
        let hosted = || ActorType::shared(maker.clone());
        let system = if remote {
            node(store.clone(), "server").build()
        } else {
            node(store.clone(), "node-a").host(BillV1).host(hosted()).build()
        };
        system.initialize().await.unwrap();
        let old_worker = worker(&system, "old-worker").host(BillV1).host(hosted()).build();
        if remote {
            old_worker.initialize().await.unwrap();
        }
        let to = Maker { id: "m".to_owned() };
        system.create(&to, &NoState {}).await.unwrap();
        let make = accepted(system.send(&to, MakerMsg::Make { name: "x".to_owned() }).await.unwrap());
        let running = tokio::spawn({
            let system = system.clone();
            async move {
                if remote { old_worker.run_due_turns(1).await.unwrap() } else { system.run_due_turns(1).await.unwrap() }
            }
        });
        maker.entered.notified().await;
        let b = node(store, "node-b").host(BillV2).build();
        b.initialize().await.unwrap();
        maker.gate.notify_one();
        assert_eq!(running.await.unwrap(), 1);
        let ended = b.outcome(&make.id).await.unwrap().expect("an outcome");
        assert_eq!(ended.status, OutcomeStatus::Done, "remote {remote}: {:?}", ended.error);
        assert_eq!(bill_state(&b, "x").await, json!({"total": 1, "due": "soon"}), "remote {remote}");
    }
}

/// [`BillV1`] with a first state.
struct FirstV1;

impl Actor for FirstV1 {
    type Ref = BillV1Ref;
    type State = BillV1State;

    fn create_on_send() -> Option<BillV1State> {
        Some(BillV1State { total: 1 })
    }

    async fn handle(&self, _: &mut Turn<Self>, _: BillV1Msg) -> HandlerResult {
        Ok(())
    }
}

/// [`BillV2`] with another first state.
struct FirstV2;

impl Actor for FirstV2 {
    type Ref = BillV2Ref;
    type State = BillV2State;
    const VERSION: u32 = 2;

    fn create_on_send() -> Option<BillV2State> {
        Some(BillV2State { total: 2, ..BillV2State::default() })
    }

    async fn handle(&self, _: &mut Turn<Self>, _: BillV2Msg) -> HandlerResult {
        Ok(())
    }
}

/// Sends `Void` to the bill whose name it gets, by its raw address.
struct Voider;

impl Actor for Voider {
    type Ref = Maker;
    type State = NoState;

    async fn handle(&self, turn: &mut Turn<Self>, message: MakerMsg) -> HandlerResult {
        let MakerMsg::Make { name } = message;
        turn.send_raw(&bill(&name), "Void", json!({}), SendOptions::new()).await?;
        Ok(())
    }
}

/// ADR 0118 and ADR 0121: a host refuses an address its ref cannot read for a message that would create the actor, but
/// only while its contract is the registered one. After a replace such a message passes, from outside and from a turn,
/// and creates the actor with the first state of the registered contract.
#[tokio::test(start_paused = true)]
async fn a_message_through_a_replaced_host_creates_the_actor_with_the_new_first_state() {
    let store = virtual_store();
    let a = node(store.clone(), "node-a").host(FirstV1).host(Voider).build();
    a.initialize().await.unwrap();
    let add = async |name: &str| a.send_message(&bill(name), "Add", json!({"amount": 1}), SendOptions::new()).await;
    let refused = add("x").await;
    assert!(matches!(&refused, Err(OpError::Invalid(why)) if why.contains("bill/x")), "{refused:?}");
    accepted_raw(add("1").await.unwrap());
    assert_eq!(bill_state(&a, "1").await, json!({"total": 1}));

    let b = node(store, "node-b").host(FirstV2).build();
    b.initialize().await.unwrap();
    accepted_raw(add("x").await.unwrap());
    let second = json!({"total": 2, "due": null, "voids": 0});
    assert_eq!(bill_state(&a, "x").await, second);

    let voider = Maker { id: "v".to_owned() };
    a.create(&voider, &NoState {}).await.unwrap();
    let sent = accepted(a.send(&voider, MakerMsg::Make { name: "y".to_owned() }).await.unwrap());
    assert_eq!(a.run_due_turns(10).await.unwrap(), 1);
    let ended = a.outcome(&sent.id).await.unwrap().expect("an outcome");
    assert_eq!(ended.status, OutcomeStatus::Done, "{:?}", ended.error);
    assert_eq!(bill_state(&a, "y").await, second);
}
