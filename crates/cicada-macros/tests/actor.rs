//! An actor in a crate that depends on `cicada` alone: this package's dependencies hold neither `serde` nor `schemars`,
//! so the expansion may name them only through `cicada`.

use cicada::actor::contract_of;
use cicada::prelude::*;

#[cicada::actor_ref(type = "counter", message = CounterMsg)]
struct Counter {
    id: String,
}

#[cicada::message]
enum CounterMsg {
    Add {
        #[serde(default)]
        #[schemars(range(min = 1))]
        amount: i64,
    },
    Import(Import),
}

#[cicada::state]
struct Import {
    file: String,
}

#[cicada::state]
#[derive(Default)]
struct CounterState {
    total: i64,
    files: Vec<String>,
}

struct CounterActor;

impl Actor for CounterActor {
    type Ref = Counter;
    type State = CounterState;

    async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult {
        match message {
            CounterMsg::Add { amount } => turn.state_mut().total += amount,
            CounterMsg::Import(Import { file }) => turn.state_mut().files.push(file),
        }
        Ok(())
    }
}

#[test]
fn an_actor_needs_no_dependency_but_cicada() {
    let _hosted = ActorSystem::builder; // what a host calls; the turn itself runs in crates/cicada-core/tests/macros.rs
    let contract = contract_of::<CounterActor>().unwrap();
    assert!(contract.accepts("Add") && contract.accepts("Import"));
    assert_eq!(Counter { id: "a".into() }.address().unwrap().as_str(), "counter/a");
}
