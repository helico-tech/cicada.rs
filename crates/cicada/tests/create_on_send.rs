//! `Actor::create_on_send` (ADR 0118) on a node, in virtual time: a message creates the actor that is not there, from
//! outside, from a turn and from a node that does not host the type. Public API only.

use std::time::Duration;

use cicada::actor::contract_of;
use cicada::prelude::*;
use cicada::store::{MessageId, OutcomeStatus};
use cicada::testing::TestActors;
use cicada::turn::TurnError;
use cicada::{Actor, ActorAddress, ActorSystem, SendResult};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// A counter of one item of a tenant, with the key `tenant:item`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Tally {
    tenant: String,
    item: String,
}

impl TryFrom<String> for Tally {
    type Error = String;
    fn try_from(key: String) -> Result<Self, String> {
        let (tenant, item) = key.split_once(':').ok_or("a key is tenant:item")?;
        Ok(tally(tenant, item))
    }
}

impl From<Tally> for String {
    fn from(t: Tally) -> String {
        format!("{}:{}", t.tenant, t.item)
    }
}

impl ActorRef for Tally {
    const TYPE: &'static str = "tally";
    type Message = TallyMsg;
}

fn tally(tenant: &str, item: &str) -> Tally {
    Tally { tenant: tenant.to_owned(), item: item.to_owned() }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum TallyMsg {
    Add { n: i64 },
}

#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct TallyState {
    total: i64,
}

struct TallyActor;

impl Actor for TallyActor {
    type Ref = Tally;
    type State = TallyState;

    fn create_on_send() -> Option<TallyState> {
        Some(TallyState { total: 100 })
    }

    async fn handle(&self, turn: &mut Turn<Self>, message: TallyMsg) -> HandlerResult {
        let TallyMsg::Add { n } = message;
        turn.state_mut().total += n;
        Ok(())
    }
}

/// An actor without a first state, which sends for the tests.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Shop {
    name: String,
}

impl ActorRef for Shop {
    const TYPE: &'static str = "shop";
    type Message = ShopMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum ShopMsg {
    Sell {
        item: String,
    },
    /// Sends to another shop, which does not exist.
    Refer {
        shop: String,
    },
    /// Sends `Add` to an address and keeps why that was refused.
    SendRaw {
        to: String,
    },
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
struct ShopState {
    sold: i64,
    refused: Option<String>,
}

struct ShopActor;

impl Actor for ShopActor {
    type Ref = Shop;
    type State = ShopState;

    async fn handle(&self, turn: &mut Turn<Self>, message: ShopMsg) -> HandlerResult {
        turn.state_mut().sold += 1;
        match message {
            ShopMsg::Sell { item } => {
                turn.send(&tally("acme", &item), TallyMsg::Add { n: 1 })?;
                turn.send(&tally("acme", &item), TallyMsg::Add { n: 10 })?;
            }
            ShopMsg::Refer { shop } => {
                turn.send(&tally("acme", "referred"), TallyMsg::Add { n: 1 })?;
                turn.send(&Shop { name: shop }, ShopMsg::Sell { item: "pen".into() })?;
            }
            ShopMsg::SendRaw { to } => {
                let to = ActorAddress::parse(&to)?;
                match turn.send_raw(&to, "Add", json!({"n": 1}), SendOptions::new()).await {
                    Err(TurnError::Invalid(why)) => turn.state_mut().refused = Some(why),
                    other => drop(other?),
                }
            }
        }
        Ok(())
    }
}

async fn actors() -> TestActors {
    TestActors::builder().with(|node| node.host(TallyActor).host(ShopActor)).build().await.unwrap()
}

async fn total(test: &TestActors, to: &Tally) -> i64 {
    test.state::<_, TallyState>(to).await.total
}

#[tokio::test(start_paused = true)]
async fn a_send_creates_the_actor_with_its_first_state_and_delivers() {
    let test = actors().await;
    let pens = tally("acme", "pen");
    let sent = test.system().send(&pens, TallyMsg::Add { n: 1 }).await.unwrap();
    assert!(matches!(sent, SendResult::Accepted(_)), "{sent:?}");
    assert_eq!(total(&test, &pens).await, 100, "it exists before its first turn");
    test.run_until_idle().await;
    assert_eq!(total(&test, &pens).await, 101);
    test.system().send(&pens, TallyMsg::Add { n: 1 }).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(total(&test, &pens).await, 102, "the next one finds it");

    let given = tally("acme", "given");
    test.create(&given, &TallyState { total: 7 }).await;
    test.system().send(&given, TallyMsg::Add { n: 1 }).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(total(&test, &given).await, 8, "an explicit create gives another first state");
}

#[tokio::test(start_paused = true)]
async fn a_send_with_a_delay_creates_the_actor_at_once_and_delivers_later() {
    let test = actors().await;
    let pens = tally("acme", "pen");
    let later = SendOptions::new().delay(Duration::from_secs(60));
    test.system().send_with(&pens, TallyMsg::Add { n: 1 }, later).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(total(&test, &pens).await, 100);
    test.advance_time_by(Duration::from_secs(60)).await;
    assert_eq!(total(&test, &pens).await, 101);
}

#[tokio::test(start_paused = true)]
async fn two_sends_at_the_same_moment_create_one_actor_and_both_are_delivered() {
    let test = actors().await;
    let pens = tally("acme", "pen");
    let (one, two) = tokio::join!(
        test.system().send(&pens, TallyMsg::Add { n: 1 }),
        test.system().send(&pens, TallyMsg::Add { n: 10 })
    );
    assert!(matches!((one.unwrap(), two.unwrap()), (SendResult::Accepted(_), SendResult::Accepted(_))));
    test.run_until_idle().await;
    assert_eq!(total(&test, &pens).await, 111);
    assert_eq!(test.list("tally/").await.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_send_from_a_turn_creates_the_actor_and_to_a_type_without_a_first_state_the_turn_fails() {
    let test = actors().await;
    let shop = Shop { name: "corner".into() };
    test.create(&shop, &ShopState::default()).await;
    test.send(&shop, ShopMsg::Sell { item: "pen".into() }).await;
    test.run_until_idle().await;
    assert_eq!(total(&test, &tally("acme", "pen")).await, 111);

    let refer = test.send(&shop, ShopMsg::Refer { shop: "absent".into() }).await;
    test.run_until_idle().await;
    let outcome = test.outcome(&refer).await.unwrap();
    assert_eq!(outcome.status, OutcomeStatus::Failed);
    assert_eq!(outcome.error.as_deref(), Some("Send to absent instance shop/absent"));
    assert!(!test.exists(&tally("acme", "referred")).await, "the failed turn created nothing");
    assert_eq!(test.state::<_, ShopState>(&shop).await.sold, 1);
}

#[tokio::test(start_paused = true)]
async fn a_node_that_does_not_host_the_type_creates_the_actor_too() {
    let test = actors().await;
    let other = ActorSystem::builder(test.store().clone()).build();
    let pens = tally("acme", "pen");
    let sent = other.send(&pens, TallyMsg::Add { n: 1 }).await.unwrap();
    assert!(matches!(sent, SendResult::Accepted(_)), "{sent:?}");
    test.run_until_idle().await;
    assert_eq!(total(&test, &pens).await, 101);
}

#[tokio::test(start_paused = true)]
async fn a_refused_send_creates_nothing() {
    let test = actors().await;
    let system = test.system();
    let there = tally("acme", "there");
    let id = || SendOptions::new().id(MessageId::new("once").unwrap());
    system.send_with(&there, TallyMsg::Add { n: 1 }, id()).await.unwrap();

    let absent = tally("acme", "absent");
    let address = ActorRef::address(&absent).unwrap();
    let refused = system.send_message(&address, "Add", json!({"n": "x"}), SendOptions::new()).await.unwrap();
    assert!(matches!(refused, SendResult::InvalidPayload { .. }), "{refused:?}");
    let refused = system.send_message(&address, "Nope", json!({}), SendOptions::new()).await.unwrap();
    assert!(matches!(refused, SendResult::UnknownType { .. }), "{refused:?}");
    let refused = system.send_with(&absent, TallyMsg::Add { n: 1 }, id()).await.unwrap();
    assert!(matches!(refused, SendResult::IdConflict(_)), "{refused:?}");
    assert_eq!(test.list("tally/").await, [ActorRef::address(&there).unwrap()]);
}

#[tokio::test(start_paused = true)]
async fn a_key_that_the_ref_cannot_read_is_refused_and_creates_nothing() {
    let test = actors().await;
    let bad = ActorAddress::parse("tally/no-colon").unwrap();
    let refused = test.system().send_message(&bad, "Add", json!({"n": 1}), SendOptions::new()).await.unwrap_err();
    assert!(refused.to_string().contains("a key is tenant:item"), "{refused}");
    let shop = Shop { name: "corner".into() };
    test.create(&shop, &ShopState::default()).await;
    test.send(&shop, ShopMsg::SendRaw { to: bad.to_string() }).await;
    test.run_until_idle().await;
    let why = test.state::<_, ShopState>(&shop).await.refused.expect("refused at the call");
    assert!(why.contains("a key is tenant:item"), "{why}");
    assert!(test.list("tally/").await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_deleted_actor_starts_again_from_the_first_state() {
    let test = actors().await;
    let pens = tally("acme", "pen");
    for _ in 0..2 {
        test.system().send(&pens, TallyMsg::Add { n: 1 }).await.unwrap();
        test.run_until_idle().await;
        assert_eq!(total(&test, &pens).await, 101);
        test.system().delete_actor(&ActorRef::address(&pens).unwrap()).await.unwrap();
        assert!(!test.exists(&pens).await);
    }
}

/// Defines an actor of the type `tally` whose first state is `$first`, of the type `$state`.
macro_rules! starts_with {
    ($actor:ident, $state:ty, $first:expr) => {
        struct $actor;
        impl Actor for $actor {
            type Ref = Tally;
            type State = $state;
            fn create_on_send() -> Option<$state> {
                Some($first)
            }
            async fn handle(&self, _: &mut Turn<Self>, _: TallyMsg) -> HandlerResult {
                Ok(())
            }
        }
    };
}

starts_with!(NullActor, Option<i64>, None);
starts_with!(NulActor, String, "a\0b".to_owned());
starts_with!(IdActor, String, MessageId::random().to_string());

/// Encodes to a number and decodes from a text.
#[derive(Serialize, Deserialize, JsonSchema)]
struct OneWay {
    #[serde(serialize_with = "as_number")]
    n: String,
}

fn as_number<S: serde::Serializer>(_: &str, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_i64(1)
}

starts_with!(OneWayActor, OneWay, OneWay { n: "1".into() });

#[test]
fn a_first_state_that_no_actor_can_start_with_is_a_fault_of_the_definition() {
    let why = |contract: Result<cicada::contract::Contract, _>| -> String {
        let e: cicada::actor::DefinitionError = contract.unwrap_err();
        e.to_string()
    };
    assert!(why(contract_of::<NullActor>()).starts_with("create_on_send: The first state is null"));
    assert_eq!(why(contract_of::<NulActor>()), "create_on_send: The first state contains a NUL character");
    assert!(why(contract_of::<IdActor>()).starts_with("create_on_send: Two calls gave different states"));
    assert!(why(contract_of::<OneWayActor>()).starts_with("create_on_send: The state cannot be decoded again"));
    assert_eq!(contract_of::<TallyActor>().unwrap().create_on_send(), Some(&json!({"total": 100})));
    assert_eq!(contract_of::<ShopActor>().unwrap().create_on_send(), None);
}
