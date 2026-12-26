//! The upgrade from 0.41 on virtual time: a node starts on a store that holds the permit pool, the placement pool and
//! the dead letters with their contracts of 0.41 (`tests/fixtures`), and the actors keep what they hold.

use std::sync::Arc;
use std::time::Duration;

use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::runtime::{CreateActorResult, RegisterContractResult};
use cicada::testing::{TokioClock, default_start};
use cicada::{ActorSystem, Store};
use cicada_actors::{
    DeadLetters, DeadLettersActor, DeadLettersMsg, PermitNotice, PermitNoticeKind, Permits, PermitsActor, PermitsMsg,
    Placement, PlacementActor, PlacementAnswer, PlacementAnswerKind, PlacementMsg,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const OF_0_41: [&str; 3] = [
    include_str!("fixtures/cicada.permits-0.41.json"),
    include_str!("fixtures/cicada.placement-0.41.json"),
    include_str!("fixtures/cicada.dead-letters-0.41.json"),
];

/// `client/c`: keeps every notice and answer of the pools.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Client {
    id: String,
}

impl ActorRef for Client {
    const TYPE: &'static str = "client";
    type Message = ClientMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum ClientMsg {
    Permit(PermitNotice),
    Placed(PlacementAnswer),
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct Told {
    permits: Vec<PermitNotice>,
    places: Vec<PlacementAnswer>,
}

struct ClientActor;

impl Actor for ClientActor {
    type Ref = Client;
    type State = Told;

    async fn handle(&self, turn: &mut Turn<Self>, message: ClientMsg) -> HandlerResult {
        match message {
            ClientMsg::Permit(notice) => turn.state_mut().permits.push(notice),
            ClientMsg::Placed(answer) => turn.state_mut().places.push(answer),
        }
        Ok(())
    }
}

/// What 0.41 wrote: a permit pool and a placement pool, each with two holders and two waiting requests, and one letter.
/// None of them has a `since`.
fn states() -> [(&'static str, Value); 3] {
    let holds = |request: &str, grant: u64| {
        let to = "client/c";
        json!({"request": request, "to": to, "messageType": "Permit", "grant": grant, "notified": true})
    };
    let waits = |request: &str| json!({"request": request, "to": "client/c", "messageType": "Permit"});
    let permits = json!({"capacity": 2, "maxWaiting": 10, "nextGrant": 5,
        "holders": [holds("p1", 3), holds("p2", 4)], "waiting": [waits("p3"), waits("p4")]});
    let holds = |holder: &str, grant: u64| {
        json!({"holder": holder, "needs": ["arm64"], "to": "client/c", "messageType": "Placed", "grant": grant,
            "node": "mac-1", "notified": true})
    };
    let waits = |holder: &str| json!({"holder": holder, "needs": ["arm64"], "to": "client/c", "messageType": "Placed"});
    let placement = json!({"silence": "PT1M", "maxNodes": 10, "maxWaiting": 10, "maxHolders": 10, "nextGrant": 3,
        "nodes": {"mac-1": {"instance": "i", "labels": ["arm64"], "places": 2, "heardAt": default_start(),
            "status": "silent"}},
        "holders": [holds("r1", 1), holds("r2", 2)], "waiting": [waits("r3"), waits("r4")]});
    let letters = json!({"letters": {"m-1": {"actor": "client/c", "messageType": "Fail", "payload": {},
        "correlationId": null, "from": null, "error": "boom", "cause": "handler", "attempts": 1,
        "recordedAt": default_start(), "seq": 1}}});
    [("cicada.permits/builds", permits), ("cicada.placement/runners", placement), ("cicada.dead-letters/_", letters)]
}

fn at(address: &str) -> ActorAddress {
    ActorAddress::parse(address).unwrap()
}

async fn run(node: &ActorSystem) {
    while node.run_due_turns(10).await.unwrap() > 0 {}
}

#[tokio::test(start_paused = true)]
async fn a_node_starts_on_a_store_with_the_contracts_of_0_41_and_the_actors_keep_their_entries() {
    let store = Store::memory_on(Arc::new(TokioClock::new(default_start())));
    let before = ActorSystem::builder(store.clone()).build();
    before.initialize().await.unwrap();
    for text in OF_0_41 {
        let contract = Contract::from_json(&serde_json::from_str(text).unwrap()).unwrap();
        let registered = before.register_contract(&contract).await.unwrap();
        assert!(matches!(registered, RegisterContractResult::Registered { .. }), "{registered:?}");
    }
    for (address, state) in states() {
        let created = before.create_actor(&at(address), state).await.unwrap();
        assert_eq!(created, CreateActorResult::Created, "{address}");
    }

    let node = ActorSystem::builder(store)
        .host(PermitsActor)
        .host(PlacementActor)
        .host(DeadLettersActor::default())
        .host(ClientActor)
        .build();
    node.initialize().await.expect("the node starts on the old contracts");
    let client = Client { id: "c".into() };
    node.create(&client, &Told::default()).await.unwrap();

    // A turn of each actor reads the old entries and writes them back as they were.
    node.send(&Permits::named("builds"), PermitsMsg::Resize { capacity: 0 }).await.unwrap();
    node.send(&Placement::named("runners"), PlacementMsg::drain("mac-1").unwrap()).await.unwrap();
    let before_the_letter = DeadLettersMsg::DiscardAll { before: Some(default_start()) };
    node.send(&DeadLetters::default(), before_the_letter).await.unwrap();
    run(&node).await;

    let [permits, placement, letters] = states();
    let after = async |address: &str| node.get_actor(&at(address)).await.unwrap().unwrap().state;
    let pool = after(permits.0).await;
    assert_eq!(pool["capacity"], 0, "the turn ran");
    assert_eq!((&pool["holders"], &pool["waiting"]), (&permits.1["holders"], &permits.1["waiting"]));
    let pool = after(placement.0).await;
    assert_eq!(pool["nodes"]["mac-1"]["draining"], true, "the turn ran");
    assert_eq!((&pool["holders"], &pool["waiting"]), (&placement.1["holders"], &placement.1["waiting"]));
    assert_eq!(after(letters.0).await, letters.1);

    // Room again, and a release: the first old request that waits gets the next grant, with its time. The other old
    // entries still have none.
    tokio::time::advance(Duration::from_secs(5)).await;
    let now = json!(default_start() + Duration::from_secs(5));
    node.send(&Permits::named("builds"), PermitsMsg::Resize { capacity: 2 }).await.unwrap();
    node.send(&Permits::named("builds"), PermitsMsg::Release { request: "p1".into(), grant: 3 }).await.unwrap();
    for message in [
        PlacementMsg::offer("mac-1", "i", ["arm64"], 2),
        PlacementMsg::undrain("mac-1"),
        PlacementMsg::release("r1", 1),
    ] {
        node.send(&Placement::named("runners"), message.unwrap()).await.unwrap();
    }
    run(&node).await;

    for (address, old, grant) in [(permits.0, permits.1, 5), (placement.0, placement.1, 3)] {
        let pool = after(address).await;
        let mut granted = old["waiting"][0].clone();
        granted["grant"] = json!(grant);
        granted["notified"] = json!(true);
        granted["since"] = now.clone();
        if address == placement.0 {
            granted["node"] = json!("mac-1");
        }
        assert_eq!(pool["holders"], json!([old["holders"][1], granted]), "{address}");
        assert_eq!(pool["waiting"], json!([old["waiting"][1]]), "{address}");
    }
    let told: Told = serde_json::from_value(after("client/c").await).unwrap();
    let permits: Vec<_> = told.permits.iter().map(|n| (n.request.as_str(), n.kind, n.grant)).collect();
    assert_eq!(permits, [("p3", PermitNoticeKind::Granted, Some(5))], "told once");
    let places: Vec<_> = told.places.iter().map(|a| (a.holder.as_str(), a.kind, a.grant)).collect();
    assert_eq!(places, [("r3", PlacementAnswerKind::Granted, Some(3))], "told once");
}
