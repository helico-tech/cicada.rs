//! Projections under `TestActors` (`app-projections`, specs/projections, "Tests run projections on virtual time"),
//! through the public API only: `run_until_idle` runs the scans once the turns are idle, and a failing actor waits out
//! its back-off on virtual time.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cicada::ActorSystem;
use cicada::prelude::*;
use cicada::projection::{Projection, ProjectionState, RemoveProjectionResult, Rows, SourceActor};
use cicada::testing::TestActors;
use serde::{Deserialize, Serialize};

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

    async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult {
        let CounterMsg::Add { amount } = message;
        turn.state_mut().total += amount;
        Ok(())
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct TotalRow {
    total: i64,
}

/// One row per counter; `rows` fails while `broken` is set.
struct Totals {
    broken: Arc<AtomicBool>,
}

impl Projection for Totals {
    const NAME: &'static str = "totals";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &[];
    type Row = TotalRow;

    fn sources(&self) -> &[&str] {
        &["counter"]
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<TotalRow>, HandlerError> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(HandlerError::msg("broken"));
        }
        let state: CounterState = serde_json::from_value(actor.state.clone())?;
        Ok(Rows::new().row("total", state.total, TotalRow { total: state.total }))
    }
}

async fn test_with(broken: &Arc<AtomicBool>) -> TestActors {
    let totals = Totals { broken: broken.clone() };
    TestActors::builder().with(|node| node.host(CounterActor).project(totals)).build().await.unwrap()
}

async fn rows(test: &TestActors) -> Vec<(String, i64)> {
    let page = test.system().rows::<Totals>().page().await.unwrap();
    page.items.into_iter().map(|item| (item.source.to_string(), item.row.total)).collect()
}

/// Scenario: Rows after the turns.
#[tokio::test(start_paused = true)]
async fn run_until_idle_leaves_the_rows_holding_the_state_the_turns_left() {
    let test = test_with(&Arc::default()).await;
    let counter = Counter { id: "c1".into() };
    test.create(&counter, &CounterState::default()).await;
    test.send(&counter, CounterMsg::Add { amount: 2 }).await;
    test.send(&counter, CounterMsg::Add { amount: 3 }).await;
    assert_eq!(test.run_until_idle().await, 2, "rows are not turns");
    assert_eq!(rows(&test).await, [("counter/c1".to_owned(), 5)]);
    let status = test.system().projections().await.unwrap().remove(0);
    assert_eq!((status.state, status.failing), (ProjectionState::Complete, 0));
    assert_eq!(test.run_until_idle().await, 0, "and nothing more to do");
}

/// A stored projection that a node does not declare is named by that node alone.
#[tokio::test(start_paused = true)]
async fn a_node_names_the_stored_projections_that_it_does_not_declare() {
    let test = test_with(&Arc::default()).await;
    test.create(&Counter { id: "c1".into() }, &CounterState::default()).await;
    test.run_until_idle().await;
    let declared = test.system().projections().await.unwrap().remove(0);
    assert!(test.system().undeclared_projections().await.unwrap().is_empty());

    let other = cicada::ActorSystem::builder(test.store().clone()).build();
    let [stored] = &other.undeclared_projections().await.unwrap()[..] else { panic!("one projection") };
    assert_eq!((&stored.name, stored.versions.len()), (&declared.name, 1));
    assert_eq!((stored.versions[0].version, stored.versions[0].complete), (declared.version, true));
}

/// Scenario: A failing actor in a test.
#[tokio::test(start_paused = true)]
async fn a_failing_actor_waits_out_its_back_off_on_virtual_time() {
    let broken = Arc::new(AtomicBool::new(true));
    let test = test_with(&broken).await;
    let counter = Counter { id: "c1".into() };
    test.create(&counter, &CounterState::default()).await;
    test.send(&counter, CounterMsg::Add { amount: 4 }).await;
    test.run_until_idle().await;
    let status = test.system().projections().await.unwrap().remove(0);
    assert_eq!((status.state, status.failing), (ProjectionState::Building, 1));
    assert_eq!(status.failing_actors[0].error, "broken");
    assert!(rows(&test).await.is_empty());

    broken.store(false, Ordering::SeqCst);
    test.run_until_idle().await;
    assert!(rows(&test).await.is_empty(), "still waiting out its back-off");
    test.advance_time_by(Duration::from_secs(1)).await;
    assert_eq!(rows(&test).await, [("counter/c1".to_owned(), 4)]);
    let status = test.system().projections().await.unwrap().remove(0);
    assert_eq!((status.state, status.failing), (ProjectionState::Complete, 0));
}

/// Code review 1, note 1: a full scan drops a failing actor it no longer finds, also when no time passed.
#[tokio::test(start_paused = true)]
async fn a_failing_actor_that_is_deleted_no_longer_holds_back_completion() {
    let test = test_with(&Arc::new(AtomicBool::new(true))).await;
    let counter = Counter { id: "c1".into() };
    test.create(&counter, &CounterState::default()).await;
    test.run_until_idle().await;
    let status = test.system().projections().await.unwrap().remove(0);
    assert_eq!((status.state, status.failing), (ProjectionState::Building, 1));

    test.system().delete_actor(&counter.address().unwrap()).await.unwrap();
    test.run_until_idle().await;
    let status = test.system().projections().await.unwrap().remove(0);
    assert_eq!((status.state, status.failing), (ProjectionState::Complete, 0));
}

/// `projection-api`, decision 1: a declared projection read by name, without its types; another name is `None`.
#[tokio::test(start_paused = true)]
async fn a_declared_projection_is_read_by_name_with_its_rows_as_json() {
    let test = test_with(&Arc::default()).await;
    let counter = Counter { id: "c1".into() };
    test.create(&counter, &CounterState::default()).await;
    test.send(&counter, CounterMsg::Add { amount: 5 }).await;
    test.run_until_idle().await;

    assert!(test.system().projection("other").is_none(), "a name the node does not declare");
    let totals = test.system().projection("totals").expect("declared");
    assert_eq!((totals.name(), totals.version(), totals.filters()), ("totals", 1, &[][..]));
    assert_eq!(totals.sources(), ["counter"]);
    let schema = totals.schema();
    assert_eq!(schema["title"], "TotalRow", "{schema}");
    assert_eq!(schema["properties"]["total"]["type"], "integer", "{schema}");

    let page = totals.rows().page().await.unwrap();
    assert_eq!((page.version, page.complete, page.next), (1, true, None));
    let rows: Vec<_> = page.items.iter().map(|item| (item.source.to_string(), item.row.clone())).collect();
    assert_eq!(rows, [("counter/c1".to_owned(), serde_json::json!({"total": 5}))]);
    let status = totals.status().await.unwrap();
    assert_eq!((status.name.as_str(), status.state), ("totals", ProjectionState::Complete));

    let error = totals.rows().filter("colour", "red").page().await.unwrap_err();
    assert_eq!(error.to_string(), "totals declares no filter 'colour': it declares none");
}

/// Scenario: A projection the node declares (in the core). The node refuses to remove what it declares, and keeps its
/// rows.
#[tokio::test(start_paused = true)]
async fn a_node_does_not_remove_a_projection_it_declares() {
    let test = test_with(&Arc::default()).await;
    let counter = Counter { id: "c1".into() };
    test.create(&counter, &CounterState::default()).await;
    test.run_until_idle().await;
    assert_eq!(test.system().remove_projection("totals").await.unwrap(), RemoveProjectionResult::Declared);
    assert_eq!(rows(&test).await, [("counter/c1".to_owned(), 0)]);
}

/// Scenario: Removed while another node declares it. A node that does not declare it removes every version, and the
/// node that runs it builds the version again at its next scan; a second removal, and a name no projection can have,
/// find nothing.
#[tokio::test(start_paused = true)]
async fn a_projection_removed_through_another_node_is_built_again_by_the_node_that_runs_it() {
    let test = test_with(&Arc::default()).await;
    let counter = Counter { id: "c1".into() };
    test.create(&counter, &CounterState::default()).await;
    test.send(&counter, CounterMsg::Add { amount: 7 }).await;
    test.run_until_idle().await;
    assert_eq!(rows(&test).await, [("counter/c1".to_owned(), 7)]);

    let other = ActorSystem::builder(test.store().clone()).build();
    assert_eq!(other.remove_projection("totals").await.unwrap(), RemoveProjectionResult::Removed { versions: 1 });
    let page = test.system().rows::<Totals>().page().await.unwrap();
    assert_eq!((page.items.len(), page.complete), (0, false), "every row and version is gone");
    assert_eq!(other.remove_projection("totals").await.unwrap(), RemoveProjectionResult::Absent);
    assert_eq!(other.remove_projection("Not A Name").await.unwrap(), RemoveProjectionResult::Absent);

    test.run_until_idle().await;
    assert_eq!(rows(&test).await, [("counter/c1".to_owned(), 7)], "built again");
    let status = test.system().projections().await.unwrap().remove(0);
    assert_eq!((status.state, status.served_version), (ProjectionState::Complete, Some(1)));
}
