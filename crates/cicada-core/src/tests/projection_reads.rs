//! The read of a projection's rows on every store (`app-projections`, specs/projections, "An app reads the rows in
//! code"): the rows are written by the scans `TestActors` runs, in the test's task.

use crate::projection::RowsError;
use crate::store::{PageCursor, SqliteOptions, Store};
use crate::tests::projection_fixture::{Control, Strict, Totals};
use crate::tests::runtime::common::{Counter, CounterActor, CounterState, node};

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
