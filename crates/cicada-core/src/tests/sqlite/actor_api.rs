//! The actor API of a node on SQLite (ADR 0086): corrupt stored data is `Fatal`, and how each `OpError` maps.

use std::sync::Arc;

use super::common::TempDb;
use crate::prelude::*;
use crate::runtime::{OpError, StartError, StartProblem};
use crate::store::{Store, StoreError};
use crate::testing::VirtualClock;
use crate::{ActorApi, ActorApiError};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Parcel {
    id: String,
}

impl ActorRef for Parcel {
    const TYPE: &'static str = "parcel";
    type Message = ParcelMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum ParcelMsg {
    Open,
}

struct ParcelActor;

impl Actor for ParcelActor {
    type Ref = Parcel;
    type State = serde_json::Value;

    async fn handle(&self, _: &mut Turn<Self>, _: ParcelMsg) -> HandlerResult {
        Ok(())
    }
}

/// Scenario: A corrupt row. A second create of an actor whose stored state cannot be read is `Fatal`: its `Exists`
/// answer reads the row.
#[tokio::test]
async fn a_create_of_an_actor_with_a_corrupt_row_is_fatal() {
    let db = TempDb::new();
    let store = Store::from_backend(Arc::new(db.open(Arc::new(VirtualClock::default())).await));
    let system = ActorSystem::builder(store.clone()).host(ParcelActor).build();
    system.initialize().await.unwrap();
    let api: &dyn ActorApi = &system;
    let b = Parcel { id: "1".into() };
    assert!(api.create(&b, &json!({})).await.unwrap());
    db.exec("UPDATE actors SET state = '{not json' WHERE address = 'parcel/1'").await;
    let again = api.create(&b, &json!({})).await;
    assert!(matches!(again, Err(ActorApiError::Fatal(_))), "{again:?}");
    store.close().await;
}

#[test]
fn each_op_error_maps_to_its_kind() {
    let start = StartError { problems: vec![StartProblem::Other("a setting is out of range".into())] };
    let stopped = |source| OpError::DeleteStopped { address: "parcel/1".parse().unwrap(), deleted: 2, source };
    let cases = [
        (OpError::Invalid("bad".into()), "invalid"),
        (OpError::Store(StoreError::Invalid("refused".into())), "invalid"),
        (OpError::Store(StoreError::unavailable("down")), "unavailable"),
        (OpError::Store(StoreError::Corrupt("garbled".into())), "fatal"),
        (stopped(StoreError::unavailable("down")), "unavailable"),
        (stopped(StoreError::Corrupt("garbled".into())), "fatal"),
        (OpError::Start(start), "fatal"),
    ];
    for (error, kind) in cases {
        let text = error.to_string();
        let mapped = ActorApiError::from(error);
        let got = match &mapped {
            ActorApiError::Invalid(_) => "invalid",
            ActorApiError::Unavailable(_) => "unavailable",
            ActorApiError::Fatal(_) => "fatal",
            other => panic!("{text}: {other:?}"),
        };
        assert_eq!(got, kind, "{text}");
        assert!(mapped.to_string().contains(&text), "the detail is kept: {mapped} for {text}");
    }
}
