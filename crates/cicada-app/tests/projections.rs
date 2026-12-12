//! `App::project` through `App::run_with` (`app-projections`, specs/projections): the node of `serve` keeps the rows
//! current, and a projection whose source no `App::host` names refuses `serve` and `worker` before the store opens.

mod common;

use cicada::prelude::*;
use cicada::projection::{Projection, Rows, SourceActor};
use cicada::store::SqliteOptions;
use cicada::{ActorSystem, Store};
use cicada_app::{App, AppError};
use serde::{Deserialize, Serialize};

use crate::common::{Counter, CounterActor, CounterMsg, CounterState, Running, TempDb, eventually, run};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CountRow {
    count: i64,
}

/// One row per actor of `source`, with its count.
struct Counts(&'static str);

impl Projection for Counts {
    const NAME: &'static str = "counts";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &[];
    type Row = CountRow;

    fn sources(&self) -> &[&str] {
        std::slice::from_ref(&self.0)
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<CountRow>, HandlerError> {
        let state: CounterState = serde_json::from_value(actor.state.clone())?;
        Ok(Rows::new().row("count", state.count, CountRow { count: state.count }))
    }
}

/// The count rows in the SQLite file of `db`, as another process reads them.
async fn counts(db: &TempDb) -> Vec<i64> {
    let store = Store::sqlite(&db.path, SqliteOptions::default()).await.unwrap();
    let page = ActorSystem::builder(store.clone()).build().rows::<Counts>().page().await.unwrap();
    store.close().await;
    page.items.into_iter().map(|item| item.row.count).collect()
}

/// Scenario: A change reaches the rows (through `App`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_node_of_serve_keeps_the_rows_of_its_projections_current() {
    let db = TempDb::new();
    let app = App::new().host(CounterActor).project(Counts("counter")).on_start(|api| async move {
        let counter = Counter { name: "c1".into() };
        let node = api.store_node().expect("a node on the store");
        node.create(&counter, &CounterState::default()).await?;
        node.send(&counter, CounterMsg::Add { amount: 3 }).await?;
        Ok(())
    });
    let (node, _) = Running::serve(app, &db.env(), &["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"]).await;
    eventually("the row of c1 with its count", || async { counts(&db).await == [3] }).await;
    node.stop().await.unwrap();
}

/// Scenario: Start refusals (of `App`).
#[tokio::test]
async fn a_projection_whose_source_no_host_names_refuses_serve_and_worker_before_the_store_opens() {
    let db = TempDb::new();
    for list in [&["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"][..], &["myapp", "worker"]] {
        let app = App::new().host(CounterActor).project(Counts("unknown"));
        let error: AppError = run(app, &db.env(), list).await.unwrap_err();
        assert_eq!(error.exit_code(), 2, "{error}");
        assert_eq!(error.to_string(), "projection counts: its source unknown is a type that no App::host names");
    }
    assert!(!db.path.exists(), "no store was opened");
}
