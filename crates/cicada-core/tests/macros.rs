//! The macros of `cicada-macros` against the same types written by hand: one contract, one address, one behaviour
//! (ADR 0120). The two modules of a pair differ in nothing else. The macros in a crate without serde and schemars are
//! in `crates/cicada-macros/tests/actor.rs`, what they refuse in its `tests/refused.rs`.

use cicada::actor::contract_of;
use cicada::prelude::*;
use cicada::testing::TestActors;

mod counter_by_hand {
    use cicada::prelude::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct Counter {
        pub id: String,
    }

    impl ActorRef for Counter {
        const TYPE: &'static str = "counter";
        type Message = CounterMsg;
    }

    #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    #[serde(tag = "type")]
    pub enum CounterMsg {
        Add { amount: i64 },
    }

    #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
    pub struct CounterState {
        pub total: i64,
    }

    pub struct CounterActor;

    impl Actor for CounterActor {
        type Ref = Counter;
        type State = CounterState;

        async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult {
            let CounterMsg::Add { amount } = message;
            turn.state_mut().total += amount;
            Ok(())
        }
    }
}

mod counter {
    use cicada::prelude::*;

    #[cicada::actor_ref(type = "counter", message = CounterMsg)]
    pub struct Counter {
        pub id: String,
    }

    #[cicada::message]
    pub enum CounterMsg {
        Add { amount: i64 },
    }

    #[cicada::state]
    #[derive(Default)]
    pub struct CounterState {
        pub total: i64,
    }

    pub struct CounterActor;

    impl Actor for CounterActor {
        type Ref = Counter;
        type State = CounterState;

        async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult {
            let CounterMsg::Add { amount } = message;
            turn.state_mut().total += amount;
            Ok(())
        }
    }
}

/// What a real type has: renames, defaults, limits of the schema, a newtype variant, nested types, doc comments, a type
/// name in a constant and a key of two parts.
mod order_by_hand {
    use cicada::prelude::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(into = "String", try_from = "String")]
    pub struct Order {
        pub shop: String,
        pub number: String,
    }

    impl ActorRef for Order {
        const TYPE: &'static str = super::ORDER;
        type Message = OrderMsg;
    }

    /// What an order takes.
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(tag = "type", rename_all_fields = "camelCase")]
    pub enum OrderMsg {
        /// Adds a line.
        AddLine {
            /// How many.
            #[schemars(range(min = 1, max = 100))]
            item_count: u32,
            #[serde(default)]
            note_text: Option<String>,
        },
        Ship(Shipment),
        #[serde(rename = "Close")]
        CloseNow,
    }

    /// Where it goes.
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Shipment {
        pub house_number: u16,
        pub carrier: Carrier,
    }

    #[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
    pub enum Carrier {
        #[default]
        Post,
        Other(String),
    }

    #[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
    #[serde(default)]
    pub struct OrderState {
        pub lines: Vec<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub shipment: Option<Shipment>,
    }

    super::order_actor!();
}

mod order {
    use cicada::prelude::*;

    #[cicada::actor_ref(type = super::ORDER, message = OrderMsg)]
    #[derive(PartialEq)]
    #[serde(into = "String", try_from = "String")]
    pub struct Order {
        pub shop: String,
        pub number: String,
    }

    /// What an order takes.
    #[cicada::message]
    #[derive(Debug, Clone, PartialEq)] // `Debug` is the macro's own too
    #[serde(rename_all_fields = "camelCase")]
    pub enum OrderMsg {
        /// Adds a line.
        AddLine {
            /// How many.
            #[schemars(range(min = 1, max = 100))]
            item_count: u32,
            #[serde(default)]
            note_text: Option<String>,
        },
        Ship(Shipment),
        #[serde(rename = "Close")]
        CloseNow,
    }

    /// Where it goes.
    #[cicada::state]
    #[derive(Clone, PartialEq)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Shipment {
        pub house_number: u16,
        pub carrier: Carrier,
    }

    #[cicada::state]
    #[derive(Clone, PartialEq, Default)]
    pub enum Carrier {
        #[default]
        Post,
        Other(String),
    }

    #[cicada::state]
    #[derive(Clone, Default)]
    #[serde(default)]
    pub struct OrderState {
        pub lines: Vec<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub shipment: Option<Shipment>,
    }

    super::order_actor!();
}

const ORDER: &str = "shop.order";

/// The parts of the order that no macro of the crate writes, for both modules.
macro_rules! order_actor {
    () => {
        impl From<Order> for String {
            fn from(order: Order) -> Self {
                format!("{}:{}", order.shop, order.number)
            }
        }

        impl TryFrom<String> for Order {
            type Error = String;

            fn try_from(key: String) -> Result<Self, String> {
                let (shop, number) = key.split_once(':').ok_or("an order is shop:number")?;
                Ok(Self { shop: shop.into(), number: number.into() })
            }
        }

        pub struct OrderActor;

        impl Actor for OrderActor {
            type Ref = Order;
            type State = OrderState;

            async fn handle(&self, _: &mut Turn<Self>, _: OrderMsg) -> HandlerResult {
                Ok(())
            }
        }
    };
}
use order_actor;

/// The contract of `A`: its text, with the doc comments, and its hash.
fn contract<A: Actor>() -> (String, String) {
    let contract = contract_of::<A>().unwrap();
    (contract.to_json().to_string(), contract.hash().to_owned())
}

#[test]
fn a_type_with_the_macros_has_the_contract_of_the_same_type_by_hand() {
    assert_eq!(contract::<counter::CounterActor>(), contract::<counter_by_hand::CounterActor>());
    assert_eq!(contract::<order::OrderActor>(), contract::<order_by_hand::OrderActor>());
    let (text, _) = contract::<order::OrderActor>();
    for part in ["Adds a line.", "How many.", "itemCount", "\"maximum\":100", "\"Close\"", "houseNumber"] {
        assert!(text.contains(part), "{part} is not in {text}");
    }
}

#[test]
fn a_ref_with_the_macro_has_the_address_of_the_same_ref_by_hand() {
    #[cicada::actor_ref(type = "maintenance.cleanup", message = counter::CounterMsg)]
    struct Cleanup;

    #[cicada::actor_ref(type = "tenant", message = counter::CounterMsg)]
    struct Tenant(String);

    let by_hand = counter_by_hand::Counter { id: "a b".into() }.address().unwrap();
    assert_eq!(counter::Counter { id: "a b".into() }.address().unwrap(), by_hand);
    let order = order::Order { shop: "acme".into(), number: "7".into() };
    assert_eq!(order.address().unwrap().as_str(), "shop.order/acme:7");
    assert_eq!(order, "acme:7".to_owned().try_into().unwrap());
    assert_eq!(Cleanup.address().unwrap().as_str(), "maintenance.cleanup/_");
    assert_eq!(Tenant("acme".into()).address().unwrap().as_str(), "tenant/acme");
}

/// A field that serde leaves out both ways is no part of the key, whether one option says so or two.
#[test]
fn a_ref_with_a_field_that_serde_skips_both_ways_has_the_key_of_its_other_field() {
    #[cicada::actor_ref(type = "tenant", message = counter::CounterMsg)]
    struct Skipped {
        id: String,
        #[serde(skip)]
        _seen: u32,
    }

    #[cicada::actor_ref(type = "tenant", message = counter::CounterMsg)]
    struct SkippedInTwo {
        id: String,
        #[serde(skip_serializing, skip_deserializing)]
        _seen: u32,
    }

    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
    struct ByHand {
        id: String,
        #[serde(skip_serializing, skip_deserializing)]
        _seen: u32,
    }

    impl ActorRef for ByHand {
        const TYPE: &'static str = "tenant";
        type Message = counter::CounterMsg;
    }

    let by_hand = ByHand { id: "acme".into(), _seen: 1 }.address().unwrap();
    assert_eq!(by_hand.as_str(), "tenant/acme");
    assert_eq!(Skipped { id: "acme".into(), _seen: 1 }.address().unwrap(), by_hand);
    assert_eq!(SkippedInTwo { id: "acme".into(), _seen: 1 }.address().unwrap(), by_hand);
}

#[tokio::test(start_paused = true)]
async fn an_actor_with_the_macros_runs() {
    let test = TestActors::builder().with(|node| node.host(counter::CounterActor)).build().await.unwrap();
    let counter = counter::Counter { id: "a".into() };
    test.create(&counter, &counter::CounterState::default()).await;
    test.send(&counter, counter::CounterMsg::Add { amount: 5 }).await;
    test.run_until_idle().await;
    let state: counter::CounterState = test.state(&counter).await;
    assert_eq!(state.total, 5);
}
