//! The read of a projection's rows on every store (`app-projections`, specs/projections, "An app reads the rows in
//! code"): the rows are written by the scans `TestActors` runs, in the test's task.

use crate::projection::RowsError;
use crate::store::{PageCursor, SqliteOptions, Store};
use crate::tests::projection_fixture::{Control, Strict, Totals};
use crate::tests::runtime::common::{Counter, CounterActor, CounterState, node};
use crate::{Actor, ActorRef, ActorSystem, CreateOptions, HandlerResult, Turn};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

fn invalid<T: std::fmt::Debug>(result: Result<T, RowsError>, part: &str) {
    match result {
        Err(RowsError::Invalid(text)) => assert!(text.contains(part), "{part:?} in {text:?}"),
        other => panic!("expected invalid with {part:?}, got {other:?}"),
    }
}

/// Scenarios: Before the first write. Nothing complete yet. Filtered and paged. An undeclared filter. Read errors.
async fn reads_on(store: Store) {
    let control = Control::default();
    let v1 = node(store.clone(), "v1").host(CounterActor).project(Totals::<1>(control.clone())).build();
    v1.initialize().await.unwrap();

    let page = v1.rows::<Totals>().page().await.unwrap();
    assert_eq!((page.version, page.complete, page.items.len(), page.next), (1, false, 0, None), "before any write");

    for (key, total) in [("a", 2), ("b", 4), ("c", 2), ("d", 6), ("e", 8), ("f", 1), ("g", 3)] {
        v1.create(&Counter::new(key), &CounterState::total(total)).await.unwrap();
    }
    control.with(|b| b.fail.insert("g".into()));
    assert!(v1.scan_projections().await.unwrap(), "rows written");
    let page = v1.rows::<Totals>().page().await.unwrap();
    assert_eq!((page.version, page.complete, page.items.len()), (1, false, 6), "the rows built so far");

    // Five even rows, by (ord, source, key): a and c share their order.
    let even = || v1.rows::<Totals>().filter("parity", "even").limit(2);
    let first = even().page().await.unwrap();
    let keys = |page: &crate::projection::RowsPage<_>| -> Vec<String> {
        page.items.iter().map(|item: &crate::projection::ProjectedRow<_>| item.source.key().to_owned()).collect()
    };
    assert_eq!(keys(&first), ["a", "c"]);
    assert_eq!((first.items[0].key.as_str(), first.items[0].ord), ("total", 2));
    let second = even().after(first.next.clone().unwrap()).page().await.unwrap();
    assert_eq!(keys(&second), ["b", "d"]);
    let inside = even().after(first.cursor_after(&first.items[0])).page().await.unwrap();
    assert_eq!(keys(&inside), ["c", "b"], "on from inside the first page");
    let third = even().after(second.next.clone().unwrap()).page().await.unwrap();
    assert_eq!((keys(&third), third.next), (vec!["e".to_owned()], None));
    let down = even().descending().page().await.unwrap();
    assert_eq!(keys(&down), ["e", "d"]);

    invalid(v1.rows::<Totals>().filter("repo", "x").page().await, "totals declares no filter 'repo'");
    invalid(v1.rows::<Totals>().filter("parity", "odd").filter("parity", "even").page().await, "given twice");
    invalid(v1.rows::<Totals>().limit(0).page().await, "A limit is 1 to 1000");
    invalid(v1.rows::<Totals>().limit(1001).page().await, "A limit is 1 to 1000");
    invalid(v1.rows::<Totals>().after(PageCursor("nope".into())).page().await, "Invalid cursor");
    invalid(v1.rows::<Strict>().page().await, "of version 1 does not decode");

    conditions_on(&v1, &store).await;

    let v2 = node(store.clone(), "v2").project(Totals::<2>(Control::default())).build();
    v2.initialize().await.unwrap();
    while v2.scan_projections().await.unwrap() {}
    match v1.rows::<Totals>().after(first.next.unwrap()).page().await {
        Err(RowsError::VersionChanged { cursor: 1, current: 2 }) => {}
        other => panic!("expected the version to have changed, got {other:?}"),
    }
    let page = v1.rows::<Totals>().page().await.unwrap();
    assert_eq!((page.version, page.complete, page.items.len()), (2, true, 7), "any node's complete version");
    assert!(page.items.iter().all(|item| item.row.version == 2));

    // A read of one version: the complete one, one that completing it removed, and one that no row is written of yet.
    let page = v1.rows::<Totals>().version(2).page().await.unwrap();
    assert_eq!((page.version, page.complete, page.items.len()), (2, true, 7));
    match v1.rows::<Totals>().version(1).page().await {
        Err(RowsError::VersionRemoved { version: 1, current: 2 }) => {}
        other => panic!("expected version 1 to be removed, got {other:?}"),
    }
    let count = v1.rows::<Totals>().version(1).count_by(&[]).await;
    assert!(matches!(count, Err(RowsError::VersionRemoved { version: 1, current: 2 })), "{count:?}");
    let v3 = node(store.clone(), "v3").project(Totals::<3>(control.clone())).build();
    v3.initialize().await.unwrap();
    let page = v1.rows::<Totals>().version(3).page().await.unwrap();
    assert_eq!((page.version, page.complete, page.items.len()), (3, false, 0), "nothing written yet");
    assert!(v1.rows::<Totals>().version(3).count_by(&["parity"]).await.unwrap().groups.is_empty());
    // One of its actors fails, so it is not complete, and version 2 is what other reads serve.
    assert!(v3.scan_projections().await.unwrap());
    let page = v1.rows::<Totals>().version(3).page().await.unwrap();
    assert_eq!((page.version, page.complete, page.items.len()), (3, false, 6), "the rows built so far");
    let counts = v1.rows::<Totals>().version(3).count_by(&[]).await.unwrap();
    assert_eq!((counts.version, counts.complete, counts.groups[0].count), (3, false, 6));
    assert_eq!(v1.rows::<Totals>().page().await.unwrap().version, 2);
    invalid(v1.rows::<Totals>().version(0).page().await, "starts at 1");
    let cursor = v1.rows::<Totals>().version(3).limit(1).page().await.unwrap().next.unwrap();
    match v1.rows::<Totals>().version(2).after(cursor).page().await {
        Err(RowsError::VersionChanged { cursor: 3, current: 2 }) => {}
        other => panic!("expected a cursor of another version, got {other:?}"),
    }
}

/// An actor that creates counters as its children.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Nest {
    key: String,
}

impl ActorRef for Nest {
    const TYPE: &'static str = "nest";
    type Message = NestMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum NestMsg {
    Lay { counter: String },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct NestState {}

struct NestActor;

impl Actor for NestActor {
    type Ref = Nest;
    type State = NestState;

    async fn handle(&self, turn: &mut Turn<Self>, message: NestMsg) -> HandlerResult {
        let NestMsg::Lay { counter } = message;
        turn.create_child(&Counter::new(&counter), &CounterState::default())?;
        Ok(())
    }
}

/// The conditions of a read and the counts, on the rows of version 1: the totals a 2, b 4, c 2, d 6, e 8 and f 1.
async fn conditions_on(system: &ActorSystem, store: &Store) {
    let keys = |page: crate::projection::RowsPage<_>| -> Vec<String> {
        page.items.iter().map(|item: &crate::projection::ProjectedRow<_>| item.source.key().to_owned()).collect()
    };
    let rows = || system.rows::<Totals>();
    assert_eq!(keys(rows().filter_any("parity", ["even", "odd"]).page().await.unwrap()).len(), 6);
    assert_eq!(keys(rows().filter_any("parity", ["odd"]).page().await.unwrap()), ["f"]);
    assert_eq!(keys(rows().prefix("counter/a").page().await.unwrap()), ["a"]);
    assert!(keys(rows().prefix("other/").page().await.unwrap()).is_empty());
    assert_eq!(keys(rows().ord(2..6).page().await.unwrap()), ["a", "c", "b"]);
    assert_eq!(keys(rows().ord(2..=6).page().await.unwrap()), ["a", "c", "b", "d"]);
    assert_eq!(keys(rows().ord(6..).page().await.unwrap()), ["d", "e"]);
    assert_eq!(keys(rows().ord(..2).page().await.unwrap()), ["f"]);
    let above = (std::ops::Bound::Excluded(6), std::ops::Bound::Unbounded);
    assert_eq!(keys(rows().ord(above).page().await.unwrap()), ["e"]);
    assert_eq!(keys(rows().ord(..).page().await.unwrap()).len(), 6);
    for none in [(i64::MIN, i64::MIN), (i64::MAX, i64::MAX), (4, 4)] {
        assert!(keys(rows().ord(none.0..none.1).page().await.unwrap()).is_empty(), "{none:?}");
    }

    // A counter with a label, and one that is the child of an actor with it, so it has the label too.
    let options = CreateOptions::new().label("team", "core");
    system.create_with(&Counter::new("p"), &CounterState::total(10), options.clone()).await.unwrap();
    let nests = node(store.clone(), "nests").host(NestActor).build();
    let nest = Nest { key: "n".into() };
    nests.create_with(&nest, &NestState::default(), options).await.unwrap();
    nests.send(&nest, NestMsg::Lay { counter: "q".into() }).await.unwrap();
    assert_eq!(nests.run_due_turns(10).await.unwrap(), 1);
    while system.scan_projections().await.unwrap() {}
    assert_eq!(keys(rows().label("team", "core").page().await.unwrap()), ["q", "p"]);
    assert_eq!(keys(rows().parent(&nest.address().unwrap()).page().await.unwrap()), ["q"]);
    assert!(keys(rows().label("team", "core").label("team", "web").page().await.unwrap()).is_empty(), "the last value");
    let narrow = rows().label("team", "core").prefix("counter/p").ord(1..).filter("parity", "even");
    assert_eq!(keys(narrow.page().await.unwrap()), ["p"]);

    let counts = rows().descending().limit(1).count_by(&["parity"]).await.unwrap();
    assert_eq!((counts.version, counts.complete), (1, false));
    let groups: Vec<_> = counts.groups.iter().map(|g| (g.values["parity"].as_str(), g.count)).collect();
    assert_eq!(groups, [("even", 7), ("odd", 1)]);
    let counts = rows().label("team", "core").count_by(&[]).await.unwrap();
    assert_eq!((counts.groups.len(), counts.groups[0].count, counts.groups[0].values.len()), (1, 2, 0));

    for address in [Counter::new("p").address(), nest.address().unwrap()] {
        system.delete_actor(&address).await.unwrap();
    }

    invalid(rows().filter_any("parity", [] as [&str; 0]).page().await, "takes 1 to 100 values");
    invalid(rows().filter("parity", "odd").filter_any("parity", ["even"]).page().await, "given twice");
    invalid(rows().filter_any("repo", ["x"]).count_by(&[]).await, "totals declares no filter 'repo'");
    invalid(rows().count_by(&["repo"]).await, "totals declares no filter 'repo'");
    invalid(rows().count_by(&["parity", "parity"]).await, "by 'parity' twice");
    invalid(rows().label("Team", "core").page().await, "Invalid label filter");
    invalid(rows().prefix("a\0").page().await, "no NUL");
    invalid(rows().version(7).label("Team", "core").page().await, "Invalid label filter");
}

#[tokio::test]
async fn reads_on_the_memory_store() {
    reads_on(Store::memory()).await;
}

#[tokio::test]
async fn reads_on_sqlite() {
    let dir = tempfile::Builder::new().prefix("cicada-projections").tempdir().unwrap();
    let store = Store::sqlite(dir.path().join("actors.db"), SqliteOptions::default()).await.unwrap();
    reads_on(store.clone()).await;
    store.close().await;
}

#[tokio::test]
async fn reads_on_postgres() {
    let db = crate::tests::postgres::common::test_db!("projreads");
    reads_on(Store::from_backend(db.open().await)).await;
    db.cleanup().await;
}
