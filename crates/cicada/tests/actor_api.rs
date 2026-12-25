//! The actor API of start-up code (ADR 0086), on a node on the store in virtual time: `ActorApi` through
//! `&dyn ActorApi`, its results and the kind of each refusal. Public API only.

use std::sync::Arc;

use cicada::prelude::*;
use cicada::runtime::SendReceipt;
use cicada::testing::TestActors;
use cicada::{ActorApi, ActorApiError, ActorCalls, Failed, Stopped, Store, WatchTarget};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Counter {
    id: String,
}

impl ActorRef for Counter {
    const TYPE: &'static str = "counter";
    type Message = CounterMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CounterMsg {
    Add { amount: i64 },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct CounterState {
    total: i64,
}

struct CounterActor;

impl Actor for CounterActor {
    type Ref = Counter;
    type State = CounterState;

    async fn handle(&self, turn: &mut Turn<Self>, msg: CounterMsg) -> HandlerResult {
        let CounterMsg::Add { amount } = msg;
        turn.state_mut().total += amount;
        Ok(())
    }
}

/// A counter of another shape under the same type name: its contract conflicts with `CounterActor`'s.
struct OtherCounterActor;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OtherCounter {
    id: String,
}

impl ActorRef for OtherCounter {
    const TYPE: &'static str = "counter";
    type Message = OtherCounterMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum OtherCounterMsg {
    Reset,
}

impl Actor for OtherCounterActor {
    type Ref = OtherCounter;
    type State = CounterState;

    async fn handle(&self, _: &mut Turn<Self>, _: OtherCounterMsg) -> HandlerResult {
        Ok(())
    }
}

/// A watcher: its family declares `Failed` and `Stopped`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Guard {
    id: String,
}

impl ActorRef for Guard {
    const TYPE: &'static str = "guard";
    type Message = GuardMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum GuardMsg {
    Failed(Failed),
    Stopped(Stopped),
}

struct GuardActor;

impl Actor for GuardActor {
    type Ref = Guard;
    type State = NoState;

    async fn handle(&self, _: &mut Turn<Self>, _: GuardMsg) -> HandlerResult {
        Ok(())
    }
}

async fn node() -> TestActors {
    TestActors::builder().with(|node| node.host(CounterActor).host(GuardActor)).build().await.unwrap()
}

fn counter(id: &str) -> Counter {
    Counter { id: id.to_owned() }
}

fn address(text: &str) -> ActorAddress {
    text.parse().unwrap()
}

fn with_id(id: &str) -> SendOptions {
    SendOptions { id: Some(MessageId::new(id).unwrap()), ..SendOptions::default() }
}

fn api(test: &TestActors) -> &dyn ActorApi {
    test.system()
}

#[tokio::test(start_paused = true)]
async fn create_is_true_then_false() {
    let test = node().await;
    let api = api(&test);
    assert!(api.create(&counter("c1"), &CounterState::default()).await.unwrap());
    assert!(!api.create(&counter("c1"), &CounterState { total: 5 }).await.unwrap());
    assert_eq!(test.state::<_, CounterState>(&counter("c1")).await.total, 0, "the existing actor is untouched");
}

/// The typed calls are on both traits' objects, and an `ActorApi` converts into `ActorCalls`.
#[tokio::test(start_paused = true)]
async fn the_state_reads_as_the_last_commit_left_it() {
    let test = node().await;
    let calls: &dyn ActorCalls = api(&test);
    assert!(calls.create(&counter("c1"), &CounterState { total: 1 }).await.unwrap());
    calls.send(&counter("c1"), CounterMsg::Add { amount: 2 }).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(calls.read_state(&address("counter/c1")).await.unwrap(), Some(json!({ "total": 3 })));
    assert_eq!(calls.read_state(&address("counter/c2")).await.unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn a_delete_is_true_once_and_false_for_an_absent_actor() {
    let test = node().await;
    let api = api(&test);
    api.create(&counter("c1"), &CounterState::default()).await.unwrap();
    api.create(&counter("c2"), &CounterState::default()).await.unwrap();
    assert!(api.delete(&counter("c1")).await.unwrap());
    assert!(!test.exists(&counter("c1")).await);
    assert!(!api.delete(&counter("c1")).await.unwrap(), "it is gone");
    let calls: &dyn ActorCalls = api;
    assert!(calls.delete(&counter("c2")).await.unwrap());
    assert!(!calls.delete_actor(&address("counter/c2")).await.unwrap());
    assert!(!calls.delete_actor(&address("nowhere/x")).await.unwrap(), "nor of a type without a registration");
}

#[tokio::test(start_paused = true)]
async fn a_send_gives_a_receipt_and_the_same_id_again_is_a_duplicate() {
    let test = node().await;
    let api = api(&test);
    api.create(&counter("c1"), &CounterState::default()).await.unwrap();
    let first = api.send_with(&counter("c1"), CounterMsg::Add { amount: 2 }, with_id("m-1")).await.unwrap();
    assert_eq!(first.id.as_str(), "m-1");
    assert_eq!(first.deliver_at, Some(test.now()));
    assert!(!first.duplicate);
    let again = api.send_with(&counter("c1"), CounterMsg::Add { amount: 2 }, with_id("m-1")).await.unwrap();
    assert_eq!(again, SendReceipt { duplicate: true, ..first });
    test.run_until_idle().await;
    assert_eq!(test.state::<_, CounterState>(&counter("c1")).await.total, 2, "enqueued once");
    let fresh = api.send(&counter("c1"), CounterMsg::Add { amount: 1 }).await.unwrap();
    assert!(!fresh.duplicate, "a send without an id gets a fresh one: {fresh:?}");
}

#[tokio::test(start_paused = true)]
async fn an_unregistered_type_is_no_such_type() {
    let test = node().await;
    let api = api(&test);
    let nowhere = address("nowhere/x");
    let create = api.create_actor_with(&nowhere, json!({}), CreateOptions::default()).await;
    assert!(matches!(create, Err(ActorApiError::NoSuchType(_))), "{create:?}");
    let send = api.send_message(&nowhere, "Add", json!({}), SendOptions::default()).await;
    assert!(matches!(send, Err(ActorApiError::NoSuchType(_))), "{send:?}");
    let watch = api.watch(&WatchTarget::Every, &nowhere).await;
    assert!(matches!(watch, Err(ActorApiError::NoSuchType(_))), "{watch:?}");
}

#[tokio::test(start_paused = true)]
async fn a_send_to_or_a_watch_by_an_absent_instance_is_no_such_instance() {
    let test = node().await;
    let api = api(&test);
    let send = api.send(&counter("absent"), CounterMsg::Add { amount: 1 }).await;
    assert!(matches!(send, Err(ActorApiError::NoSuchInstance(_))), "{send:?}");
    let watch = api.watch(&WatchTarget::Every, &address("guard/absent")).await;
    assert!(matches!(watch, Err(ActorApiError::NoSuchInstance(_))), "{watch:?}");
}

#[tokio::test(start_paused = true)]
async fn refusals_of_the_request_are_invalid() {
    let test = node().await;
    let api = api(&test);
    let c1 = address("counter/c1");
    let bad_state = api.create_actor_with(&c1, json!({ "total": "many" }), CreateOptions::default()).await;
    assert!(matches!(bad_state, Err(ActorApiError::Invalid(_))), "{bad_state:?}");
    let null_state = api.create_actor_with(&c1, json!(null), CreateOptions::default()).await;
    assert!(matches!(null_state, Err(ActorApiError::Invalid(_))), "{null_state:?}");
    api.create(&counter("c1"), &CounterState::default()).await.unwrap();

    let unknown = api.send_message(&c1, "Nope", json!({}), SendOptions::default()).await;
    assert!(matches!(unknown, Err(ActorApiError::Invalid(_))), "{unknown:?}");
    let bad_payload = api.send_message(&c1, "Add", json!({ "amount": "two" }), SendOptions::default()).await;
    assert!(matches!(bad_payload, Err(ActorApiError::Invalid(_))), "{bad_payload:?}");

    api.create(&counter("c2"), &CounterState::default()).await.unwrap();
    api.send_with(&counter("c1"), CounterMsg::Add { amount: 1 }, with_id("m-1")).await.unwrap();
    let conflict = api.send_with(&counter("c2"), CounterMsg::Add { amount: 1 }, with_id("m-1")).await;
    assert!(matches!(conflict, Err(ActorApiError::Invalid(_))), "{conflict:?}");

    let not_a_watcher = api.watch(&WatchTarget::Every, &c1).await;
    assert!(matches!(not_a_watcher, Err(ActorApiError::Invalid(_))), "{not_a_watcher:?}");
}

/// `CounterMsg` as another version of the type has it: `amount` is a text, and `Reset` is new.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum NewerCounterMsg {
    Add { amount: String },
    Reset,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NewerCounter {
    id: String,
}

impl ActorRef for NewerCounter {
    const TYPE: &'static str = "counter";
    type Message = NewerCounterMsg;
}

/// `ActorSystem::send` itself, so that `system.send(..).await?` is enough: each text names the actor and the cure.
#[tokio::test(start_paused = true)]
async fn a_refused_send_of_the_system_is_an_error_that_names_the_actor_and_the_cure() {
    async fn send<R: ActorRef>(system: &ActorSystem, to: &R, msg: R::Message) -> Result<(), ActorApiError> {
        system.send(to, msg).await?;
        Ok(())
    }
    let test = node().await;
    let a = counter("a");

    let absent = send(test.system(), &a, CounterMsg::Add { amount: 1 }).await.unwrap_err();
    assert_eq!(
        absent.to_string(),
        "no such instance: counter/a does not exist: create it first, or let its type do that with \
         `Actor::create_on_send`"
    );

    let empty = ActorSystem::builder(Store::memory()).build();
    let unknown = send(&empty, &a, CounterMsg::Add { amount: 1 }).await.unwrap_err();
    assert!(matches!(unknown, ActorApiError::NoSuchType(_)), "{unknown:?}");
    assert_eq!(
        unknown.to_string(),
        "no such type: No registered type matches counter/a: first start a node or a worker that hosts 'counter'"
    );

    let newer = NewerCounter { id: "a".into() };
    let cure = "build the sender and the host from the same version of the type";
    let payload = send(test.system(), &newer, NewerCounterMsg::Add { amount: "two".into() }).await.unwrap_err();
    assert!(matches!(payload, ActorApiError::Invalid(_)), "{payload:?}");
    let text = payload.to_string();
    let start = "invalid request: counter/a refused the message: Payload of 'Add' cannot be decoded: ";
    assert!(text.starts_with(start) && text.ends_with(&format!(": {cure}")), "{text}");

    let message = send(test.system(), &newer, NewerCounterMsg::Reset).await.unwrap_err();
    assert!(matches!(message, ActorApiError::Invalid(_)), "{message:?}");
    assert_eq!(
        message.to_string(),
        format!(
            "invalid request: counter/a refused the message: The type counter does not accept 'Reset' messages: {cure}"
        )
    );
}

#[tokio::test(start_paused = true)]
async fn a_caller_that_expects_an_absent_actor_matches_the_variant() {
    let test = node().await;
    test.create(&counter("here"), &CounterState::default()).await;
    let mut absent = Vec::new();
    for id in ["here", "gone"] {
        match test.system().send(&counter(id), CounterMsg::Add { amount: 1 }).await {
            Ok(receipt) => assert!(!receipt.duplicate),
            Err(ActorApiError::NoSuchInstance(_)) => absent.push(id),
            Err(e) => panic!("{e}"),
        }
    }
    assert_eq!(absent, ["gone"]);
}

/// `ActorSystem::send_to`, a message of any family to an address: the receipt and the refusals of `send`.
#[tokio::test(start_paused = true)]
async fn a_send_to_an_address_gives_a_receipt_and_the_same_refusals() {
    let test = node().await;
    let system = test.system();
    let to = address("counter/a");
    let add = CounterMsg::Add { amount: 2 };
    let absent = system.send_to(&to, &add, SendOptions::new()).await.unwrap_err();
    assert!(matches!(&absent, ActorApiError::NoSuchInstance(why) if why.starts_with("counter/a ")), "{absent:?}");

    test.create(&counter("a"), &CounterState::default()).await;
    let first = system.send_to(&to, &add, with_id("m-1")).await.unwrap();
    assert_eq!((first.id.as_str(), first.duplicate), ("m-1", false));
    assert!(system.send_to(&to, &add, with_id("m-1")).await.unwrap().duplicate);
    let taken = system.send_to(&address("counter/b"), &add, with_id("m-1")).await.unwrap_err();
    let text = "counter/b refused the message: The id m-1 was already accepted for a 'Add' message to counter/a";
    assert_eq!(taken, ActorApiError::Invalid(text.to_owned()));
    let unknown = system.send_to(&to, &NewerCounterMsg::Reset, SendOptions::new()).await.unwrap_err();
    assert!(matches!(&unknown, ActorApiError::Invalid(why) if why.contains("does not accept 'Reset'")), "{unknown:?}");
    test.run_until_idle().await;
    assert_eq!(test.state::<_, CounterState>(&counter("a")).await.total, 2, "delivered once");
}

#[tokio::test(start_paused = true)]
async fn a_refused_create_or_watch_of_the_system_is_an_error_too() {
    let test = node().await;
    let system = test.system();
    assert!(system.create(&counter("a"), &CounterState::default()).await.unwrap(), "created");
    assert!(!system.create(&counter("a"), &CounterState::default()).await.unwrap(), "it existed");
    let bad = system.create(&counter("b"), &json!({ "total": "many" })).await.unwrap_err();
    let start = "invalid request: counter/b was not created: State cannot be decoded: ";
    assert!(matches!(bad, ActorApiError::Invalid(_)) && bad.to_string().starts_with(start), "{bad}");
    let empty = ActorSystem::builder(Store::memory()).build();
    let unknown = empty.create(&counter("a"), &CounterState::default()).await.unwrap_err();
    assert!(matches!(unknown, ActorApiError::NoSuchType(_)), "{unknown:?}");

    let absent = system.watch(&WatchTarget::Every, &address("guard/g")).await.unwrap_err();
    let unfit = system.watch(&WatchTarget::Every, &address("counter/a")).await.unwrap_err();
    let start = "invalid request: The watcher counter/a is refused: counter cannot watch: ";
    assert!(unfit.to_string().starts_with(start), "{unfit}");
    assert_eq!(absent.to_string(), "no such instance: The watcher guard/g does not exist: create it first");
    assert!(matches!(absent, ActorApiError::NoSuchInstance(_)), "{absent:?}");
    let guard = Guard { id: "g".into() };
    assert!(system.create(&guard, &NoState {}).await.unwrap());
    assert!(system.watch(&WatchTarget::Every, &address("guard/g")).await.unwrap(), "new");
    assert!(!system.watch(&WatchTarget::Every, &address("guard/g")).await.unwrap(), "stored already");
}

#[tokio::test(start_paused = true)]
async fn a_watch_of_every_type_is_true_then_false() {
    let test = node().await;
    let api = api(&test);
    let guard = Guard { id: "g".into() };
    api.create(&guard, &NoState {}).await.unwrap();
    let watcher = address("guard/g");
    assert!(api.watch(&WatchTarget::Every, &watcher).await.unwrap());
    assert!(!api.watch(&WatchTarget::Every, &watcher).await.unwrap());
}

#[tokio::test(start_paused = true)]
async fn identity_and_the_store_node_match_the_struct() {
    let test = node().await;
    let api = api(&test);
    assert_eq!(api.node_id(), test.system().node_id());
    assert_eq!(api.hosted_types(), test.system().hosted_types());
    assert_eq!(api.hosted_types().len(), 2);
    let node = api.store_node().expect("a node on the store is its own store node");
    assert_eq!(node.node_id(), test.system().node_id());
    assert_eq!(node.hosted_types(), api.hosted_types());
}

#[tokio::test(start_paused = true)]
async fn the_trait_is_usable_from_an_arc() {
    let test = node().await;
    let api: Arc<dyn ActorApi> = Arc::new(test.system().clone());
    assert!(api.create(&counter("c1"), &CounterState::default()).await.unwrap());
    assert!(test.exists(&counter("c1")).await);
}

#[tokio::test(start_paused = true)]
async fn a_closed_store_is_unavailable() {
    let store = Store::memory();
    let system = ActorSystem::builder(store.clone()).host(CounterActor).build();
    system.initialize().await.unwrap();
    store.close().await;
    let api: &dyn ActorApi = &system;
    let create = api.create(&counter("c1"), &CounterState::default()).await;
    assert!(matches!(create, Err(ActorApiError::Unavailable(_))), "{create:?}");
    let delete = api.delete(&counter("c1")).await;
    assert!(matches!(delete, Err(ActorApiError::Unavailable(_))), "{delete:?}");
}

#[tokio::test(start_paused = true)]
async fn a_node_whose_contract_conflicts_is_fatal() {
    let store = Store::memory();
    let first = ActorSystem::builder(store.clone()).host(CounterActor).build();
    first.initialize().await.unwrap();
    let second = ActorSystem::builder(store).host(OtherCounterActor).build();
    let api: &dyn ActorApi = &second;
    let create = api.create(&OtherCounter { id: "c1".into() }, &CounterState::default()).await;
    assert!(matches!(create, Err(ActorApiError::Fatal(_))), "{create:?}");
}
