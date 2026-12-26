//! Projections that find their source types by contract (`Projection::takes`, ADR 0124), on virtual time: a type that
//! is registered late, one that is removed or changes its contract, two projections that take one type, and the hints of the rows that go with an actor
//! of a type that is no source any more.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::common::*;
use crate::address::{ActorAddress, TypeName};
use crate::contract::Contract;
use crate::projection::{
    Projection, ProjectionChange, ProjectionChanges, ProjectionState, ProjectionStatus, Rows, SourceActor,
};
use crate::store::{
    Backend, CommitRequest, CommitResult, CreateResult, EnqueueResult, MessageId, NodeId, OutgoingMessage,
    RegisterResult, RemoveTypeResult, StateChange, Store, StoreError, StoreResult, TurnOutcome, TypeDef,
};
use crate::testing::TestActors;
use crate::{ActorSystem, HandlerError};

/// Longer than the 60 seconds between scans.
const NEXT_SCAN: Duration = Duration::from_secs(65);
/// Long enough for a hint and the scan it starts, and far shorter than the time to the next scan.
const SOON: Duration = Duration::from_secs(2);

/// One row per actor: its address.
fn address_row(actor: &SourceActor) -> Result<Rows<String>, HandlerError> {
    if actor.state == json!("broken") {
        return Err(HandlerError::msg("no rows for a broken state"));
    }
    Ok(Rows::new().row("address", 0, actor.address.to_string()))
}

/// Takes every type that accepts the message `List`, and names the counters.
struct Lists;

impl Projection for Lists {
    const NAME: &'static str = "lists";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &[];
    type Row = String;

    fn sources(&self) -> &[&str] {
        &["counter"]
    }

    fn takes(&self, contract: &Contract) -> bool {
        contract.accepts("List")
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<String>, HandlerError> {
        address_row(actor)
    }
}

/// Takes every type that accepts `List` or `Show`, names none, and panics at the type `bomb`.
struct Shows;

impl Projection for Shows {
    const NAME: &'static str = "shows";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &[];
    type Row = String;

    fn sources(&self) -> &[&str] {
        &[]
    }

    fn takes(&self, contract: &Contract) -> bool {
        assert_ne!(contract.type_name().as_str(), "bomb");
        contract.accepts("List") || contract.accepts("Show")
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<String>, HandlerError> {
        address_row(actor)
    }
}

/// Counts the scans: each reads the registered types once. Fails the next `fail` of them.
#[derive(Clone, Default)]
struct Scans {
    seen: Arc<AtomicUsize>,
    fail: Arc<AtomicUsize>,
}

impl Scans {
    fn count(&self) -> usize {
        self.seen.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl Faults for Scans {
    async fn list_types(&self, inner: &dyn Backend) -> StoreResult<Vec<TypeDef>> {
        self.seen.fetch_add(1, Ordering::SeqCst);
        if self.fail.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() {
            return Err(StoreError::unavailable("the database is down"));
        }
        inner.list_types().await
    }
}

/// Registers `name` at `version` with the messages `accepts`.
async fn register(store: &Store, name: &str, version: u32, accepts: &[&str]) {
    let messages = accepts.iter().map(|message| ((*message).to_owned(), json!({"type": "object"}))).collect();
    let contract = Contract::new(TypeName::parse(name).unwrap(), json!({}), messages).versioned(version, 0);
    let result = store.register(contract.to_type_def()).await.unwrap();
    assert!(matches!(result, RegisterResult::Registered(_) | RegisterResult::Replaced { .. }), "{name}: {result:?}");
}

async fn create(store: &Store, address: &str, state: Value) {
    let address = ActorAddress::parse(address).unwrap();
    assert_eq!(store.create(&address, state, None).await.unwrap(), CreateResult::Created);
}

async fn delete(store: &Store, address: &str) {
    let address = ActorAddress::parse(address).unwrap();
    store.delete(&address, &MessageId::random()).await.unwrap();
}

async fn remove_type(store: &Store, name: &str) {
    assert_eq!(store.remove_type(&TypeName::parse(name).unwrap()).await.unwrap(), RemoveTypeResult::Removed);
}

/// Commits a turn of the actor at `address` that writes `state`.
async fn commit(store: &Store, address: &str, state: Value) {
    let address = ActorAddress::parse(address).unwrap();
    let sent = store.enqueue(OutgoingMessage::new(address.clone(), "Show", json!({}))).await.unwrap();
    assert!(matches!(sent, EnqueueResult::Enqueued(_)), "{sent:?}");
    let def = store.list_types().await.unwrap().into_iter().find(|def| def.name == *address.type_name()).unwrap();
    let types = crate::tests::hashed([def.name], &def.contract_hash);
    let node = NodeId::new("turns").unwrap();
    let claim = store.claim_due(&types, &node, Duration::from_secs(30), 1).await.unwrap().remove(0);
    let mut request = CommitRequest::new(address, claim.epoch, claim.message.id, TurnOutcome::Done);
    request.state = StateChange::NewState(state);
    assert!(matches!(store.commit(request).await.unwrap(), CommitResult::Committed { .. }));
}

/// The hints of `P` on `system`, those of the start read.
async fn follow<P: Projection>(system: &ActorSystem) -> ProjectionChanges {
    let mut changes = system.projection(P::NAME).expect("it is declared").changes();
    hints(&mut changes).await;
    changes
}

/// The hints that `changes` gives soon: the address of each changed source, or `resync`.
async fn hints(changes: &mut ProjectionChanges) -> Vec<String> {
    let mut hints = Vec::new();
    let _ = tokio::time::timeout(SOON, async {
        while let Some(change) = changes.next().await {
            hints.push(match change {
                ProjectionChange::Changed { source } => source.to_string(),
                ProjectionChange::Resync => "resync".to_owned(),
            });
        }
    })
    .await;
    hints
}

/// The addresses in the rows of `P`.
async fn listed<P: Projection<Row = String>>(system: &ActorSystem) -> Vec<String> {
    let page = system.rows::<P>().page().await.unwrap();
    page.items.into_iter().map(|item| item.row).collect()
}

async fn status(system: &ActorSystem) -> ProjectionStatus {
    system.projections().await.unwrap().remove(0)
}

/// A node on `store` that declares `projection`, started and idle, and the scans of its store.
async fn started<P: Projection>(store: &Store, projection: P) -> (ActorSystem, Scans) {
    let scans = Scans::default();
    let system = node(Faulty::new(store.clone(), scans.clone()), "a").project(projection).build();
    system.start().await.unwrap();
    tokio::time::sleep(SOON).await;
    assert_eq!(status(&system).await.state, ProjectionState::Complete);
    (system, scans)
}

#[tokio::test(start_paused = true)]
async fn a_type_registered_late_appears_without_waiting_for_the_next_scan() {
    let store = virtual_store();
    let (system, scans) = started(&store, Lists).await;
    assert_eq!(status(&system).await.sources, ["counter"], "the types it names, registered or not");

    register(&store, "late", 1, &["List"]).await;
    let before = scans.count();
    create(&store, "late/a", json!({})).await;
    tokio::time::sleep(SOON).await;
    assert_eq!(listed::<Lists>(&system).await, ["late/a"]);
    assert_eq!(scans.count(), before + 1, "the hint of an unknown type started one scan");
    assert_eq!(status(&system).await.sources, ["counter", "late"]);

    create(&store, "late/b", json!({})).await;
    tokio::time::sleep(SOON).await;
    assert_eq!(listed::<Lists>(&system).await, ["late/a", "late/b"]);
    assert_eq!(scans.count(), before + 1, "its next actor needs none");
    system.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_type_it_does_not_take_starts_one_scan_and_gives_no_rows() {
    let store = virtual_store();
    let (system, scans) = started(&store, Lists).await;
    let before = scans.count();
    register(&store, "plain", 1, &["Show"]).await;
    for key in ["a", "b", "c"] {
        create(&store, &format!("plain/{key}"), json!({})).await;
        tokio::time::sleep(SOON).await;
    }
    assert_eq!(scans.count(), before + 1, "one for the unknown type, none for its later actors");
    assert!(listed::<Lists>(&system).await.is_empty());
    assert_eq!(status(&system).await.sources, ["counter"]);
    system.stop().await;
}

/// The scan that a hint of an unknown type starts fails: the next one, after the back-off, finds the type.
#[tokio::test(start_paused = true)]
async fn a_type_registered_during_a_failed_scan_is_found_after_the_back_off() {
    let store = virtual_store();
    let (system, scans) = started(&store, Lists).await;
    scans.fail.store(1, Ordering::SeqCst);
    register(&store, "late", 1, &["List"]).await;
    create(&store, "late/a", json!({})).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(listed::<Lists>(&system).await.is_empty(), "the store failed");
    tokio::time::sleep(SOON).await;
    assert_eq!(listed::<Lists>(&system).await, ["late/a"]);
    system.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_removed_type_is_no_source_after_the_next_scan_and_is_found_again_when_it_comes_back() {
    let store = virtual_store();
    register(&store, "late", 1, &["List"]).await;
    create(&store, "late/a", json!({})).await;
    let (system, _) = started(&store, Lists).await;
    assert_eq!(listed::<Lists>(&system).await, ["late/a"]);

    delete(&store, "late/a").await;
    remove_type(&store, "late").await;
    assert!(listed::<Lists>(&system).await.is_empty(), "the rows went with the actor");
    tokio::time::sleep(NEXT_SCAN).await;
    let now = status(&system).await;
    assert_eq!((now.sources, now.state), (vec!["counter".to_owned()], ProjectionState::Complete));

    register(&store, "late", 1, &["List"]).await;
    create(&store, "late/b", json!({})).await;
    tokio::time::sleep(SOON).await;
    assert_eq!(listed::<Lists>(&system).await, ["late/b"]);
    system.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_type_that_changes_its_contract_counts_by_the_new_one_from_the_next_scan() {
    let store = virtual_store();
    register(&store, "changing", 1, &["Show"]).await;
    create(&store, "changing/a", json!({})).await;
    let (system, _) = started(&store, Lists).await;
    assert!(listed::<Lists>(&system).await.is_empty());

    register(&store, "changing", 2, &["List"]).await;
    tokio::time::sleep(NEXT_SCAN).await;
    assert_eq!(listed::<Lists>(&system).await, ["changing/a"], "the actors it had are found");
    assert_eq!(status(&system).await.sources, ["changing", "counter"]);

    // Taken no more: its rows stay, no new ones come, and a delete still removes them.
    register(&store, "changing", 3, &["Show"]).await;
    tokio::time::sleep(NEXT_SCAN).await;
    assert_eq!(status(&system).await.sources, ["counter"]);
    create(&store, "changing/b", json!({})).await;
    tokio::time::sleep(NEXT_SCAN).await;
    assert_eq!(listed::<Lists>(&system).await, ["changing/a"]);
    delete(&store, "changing/a").await;
    assert!(listed::<Lists>(&system).await.is_empty());
    system.stop().await;
}

/// The type is refused by its new contract, so its rows stay until its actors go: each delete is told.
#[tokio::test(start_paused = true)]
async fn deleting_an_actor_of_a_type_no_longer_taken_sends_changed() {
    let store = virtual_store();
    register(&store, "changing", 1, &["List"]).await;
    for address in ["changing/a", "changing/b"] {
        create(&store, address, json!({})).await;
    }
    let (system, _) = started(&store, Lists).await;
    register(&store, "changing", 2, &["Show"]).await;
    tokio::time::sleep(NEXT_SCAN).await;
    assert_eq!(status(&system).await.sources, ["counter"]);

    let mut changes = follow::<Lists>(&system).await;
    delete(&store, "changing/a").await;
    assert_eq!(hints(&mut changes).await, ["changing/a"]);
    assert_eq!(listed::<Lists>(&system).await, ["changing/b"]);

    // Made again before the runner looks: the rows went with its earlier life.
    delete(&store, "changing/b").await;
    create(&store, "changing/b", json!({})).await;
    assert_eq!(hints(&mut changes).await, ["changing/b"]);
    assert!(listed::<Lists>(&system).await.is_empty());
    system.stop().await;
}

/// A node that starts after the type was refused never had it as a source, but the store has its rows.
#[tokio::test(start_paused = true)]
async fn a_node_started_after_a_type_was_refused_sends_changed_for_its_deleted_actors() {
    let store = virtual_store();
    register(&store, "changing", 1, &["List"]).await;
    create(&store, "changing/a", json!({})).await;
    started(&store, Lists).await.0.stop().await;
    register(&store, "changing", 2, &["Show"]).await;

    let (system, _) = started(&store, Lists).await;
    assert_eq!(status(&system).await.sources, ["counter"]);
    assert_eq!(listed::<Lists>(&system).await, ["changing/a"]);
    let mut changes = follow::<Lists>(&system).await;
    delete(&store, "changing/a").await;
    assert_eq!(hints(&mut changes).await, ["changing/a"]);
    system.stop().await;
}

/// The scan that a hint of an unknown type starts goes before the hint of the delete, and finds the type gone.
#[tokio::test(start_paused = true)]
async fn an_actor_deleted_with_its_type_before_the_next_scan_sends_changed() {
    let store = virtual_store();
    register(&store, "late", 1, &["List"]).await;
    create(&store, "late/a", json!({})).await;
    let (system, scans) = started(&store, Lists).await;
    let mut changes = follow::<Lists>(&system).await;
    let before = scans.count();

    // The runner does not run in between: the in-memory store never waits.
    delete(&store, "late/a").await;
    remove_type(&store, "late").await;
    register(&store, "plain", 1, &["Show"]).await;
    create(&store, "plain/a", json!({})).await;
    assert_eq!(scans.count(), before);
    assert_eq!(hints(&mut changes).await, ["late/a"]);
    assert!(scans.count() > before);

    // And after a scan that found the type gone already.
    register(&store, "late", 1, &["List"]).await;
    create(&store, "late/b", json!({})).await;
    assert_eq!(hints(&mut changes).await, ["late/b"], "it is found again");
    system.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_type_that_never_was_a_source_sends_no_hint() {
    let store = virtual_store();
    register(&store, "plain", 1, &["Show"]).await;
    create(&store, "plain/a", json!({})).await;
    let (system, _) = started(&store, Lists).await;
    let mut changes = follow::<Lists>(&system).await;
    create(&store, "plain/b", json!({})).await;
    assert!(hints(&mut changes).await.is_empty(), "a create");
    delete(&store, "plain/b").await;
    assert!(hints(&mut changes).await.is_empty(), "a delete");
    delete(&store, "plain/a").await;
    remove_type(&store, "plain").await;
    assert!(hints(&mut changes).await.is_empty(), "the last delete, with its type");
    register(&store, "plain", 1, &["Show"]).await;
    create(&store, "plain/a", json!({})).await;
    delete(&store, "plain/a").await;
    assert!(hints(&mut changes).await.is_empty(), "the type again");
    system.stop().await;
}

/// An actor of a type that is refused now has its old rows, whatever it commits.
#[tokio::test(start_paused = true)]
async fn an_actor_of_a_type_no_longer_taken_that_commits_sends_no_hint() {
    let store = virtual_store();
    register(&store, "changing", 1, &["List"]).await;
    create(&store, "changing/a", json!({})).await;
    let (system, _) = started(&store, Lists).await;
    register(&store, "changing", 2, &["Show"]).await;
    tokio::time::sleep(NEXT_SCAN).await;
    let mut changes = follow::<Lists>(&system).await;
    for _ in 0..2 {
        commit(&store, "changing/a", json!({"n": 1})).await;
        assert!(hints(&mut changes).await.is_empty(), "this node made its rows, in the same life");
    }

    // One made since is new to this node, which cannot tell that it had no rows: one hint too many, once.
    create(&store, "changing/b", json!({})).await;
    assert_eq!(hints(&mut changes).await, ["changing/b"]);
    commit(&store, "changing/b", json!({"n": 1})).await;
    assert!(hints(&mut changes).await.is_empty());
    assert_eq!(listed::<Lists>(&system).await, ["changing/a"]);
    system.stop().await;
}

/// An actor that fails keeps the version from completing, but not after its type is no source any more.
#[tokio::test(start_paused = true)]
async fn a_failing_actor_of_a_type_no_longer_taken_holds_nothing_back() {
    let store = virtual_store();
    register(&store, "changing", 1, &["List"]).await;
    create(&store, "changing/a", json!("broken")).await;
    let system = node(store.clone(), "a").project(Lists).build();
    system.start().await.unwrap();
    tokio::time::sleep(SOON).await;
    let now = status(&system).await;
    assert_eq!((now.failing, now.state), (1, ProjectionState::Building));
    register(&store, "changing", 2, &["Show"]).await;
    tokio::time::sleep(NEXT_SCAN).await;
    let now = status(&system).await;
    assert_eq!((now.failing, now.state), (0, ProjectionState::Complete));
    system.stop().await;
}

#[tokio::test(start_paused = true)]
async fn two_projections_that_take_one_type_each_have_their_rows() {
    let store = virtual_store();
    register(&store, "early", 1, &["List"]).await;
    create(&store, "early/a", json!({})).await;
    let system = node(store.clone(), "a").project(Lists).project(Shows).build();
    system.start().await.unwrap();
    tokio::time::sleep(SOON).await;
    register(&store, "late", 1, &["List"]).await;
    register(&store, "shown", 1, &["Show"]).await;
    create(&store, "late/a", json!({})).await;
    create(&store, "shown/a", json!({})).await;
    tokio::time::sleep(SOON).await;
    assert_eq!(listed::<Lists>(&system).await, ["early/a", "late/a"]);
    assert_eq!(listed::<Shows>(&system).await, ["early/a", "late/a", "shown/a"]);
    let sources: Vec<_> = system.projections().await.unwrap().into_iter().map(|status| status.sources).collect();
    assert_eq!(sources, [vec!["counter", "early", "late"], vec!["early", "late", "shown"]]);

    // Taken no more by the one, still by the other.
    register(&store, "late", 2, &["Show"]).await;
    tokio::time::sleep(NEXT_SCAN).await;
    create(&store, "late/b", json!({})).await;
    tokio::time::sleep(SOON).await;
    assert_eq!(listed::<Lists>(&system).await, ["early/a", "late/a"]);
    assert_eq!(listed::<Shows>(&system).await, ["early/a", "late/a", "late/b", "shown/a"]);
    system.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_takes_that_panics_leaves_out_its_type_alone() {
    let store = virtual_store();
    let bomb = Contract::new(TypeName::parse("bomb").unwrap(), json!({}), BTreeMap::new());
    store.register(bomb.to_type_def()).await.unwrap();
    // A contract that does not decode, as only a hand can write one.
    let no_contract = TypeDef {
        name: TypeName::parse("odd").unwrap(),
        contract: json!("no contract"),
        contract_hash: "h".into(),
        version: 1,
        base_version: 0,
    };
    store.register(no_contract).await.unwrap();
    create(&store, "bomb/a", json!({})).await;
    register(&store, "shown", 1, &["Show"]).await;
    create(&store, "shown/a", json!({})).await;
    let (system, _) = started(&store, Shows).await;
    assert_eq!(listed::<Shows>(&system).await, ["shown/a"]);
    system.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_type_whose_takes_panics_is_logged_once_for_each_contract() {
    let lines = Events::default();
    let _guard = MessageLog::install(&lines, "Projection shows: the type bomb ");
    let store = virtual_store();
    register(&store, "bomb", 1, &["Show"]).await;
    let (system, scans) = started(&store, Shows).await;
    let before = scans.count();
    assert_eq!(lines.all().len(), 1, "{:?}", lines.all());
    for _ in 0..2 {
        tokio::time::sleep(NEXT_SCAN).await;
    }
    assert!(scans.count() >= before + 2);
    assert_eq!(lines.all().len(), 1, "{:?}", lines.all());

    register(&store, "bomb", 2, &["List"]).await;
    for _ in 0..2 {
        tokio::time::sleep(NEXT_SCAN).await;
    }
    assert_eq!(lines.all().len(), 2, "the new contract, once: {:?}", lines.all());
    system.stop().await;
}

/// Under `TestActors` each scan of `run_until_idle` finds the types too.
#[tokio::test(start_paused = true)]
async fn run_until_idle_finds_the_types_registered_since() {
    let actors = TestActors::builder().with(|n| n.host(CounterActor).project(Lists)).build().await.unwrap();
    actors.create(&Counter::new("c1"), &CounterState::total(0)).await;
    let store = actors.store();
    register(store, "late", 1, &["List"]).await;
    create(store, "late/a", json!({})).await;
    let began = Instant::now();
    actors.run_until_idle().await;
    assert_eq!(listed::<Lists>(actors.system()).await, ["counter/c1", "late/a"]);
    assert_eq!(began.elapsed(), Duration::ZERO);
}
