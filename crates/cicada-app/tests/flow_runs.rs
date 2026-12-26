//! `FlowRuns` through `App::project`: `serve` lists the runs of a flow it hosts and of one it knows only by its
//! contract. And a projection with an external source: `serve` and `worker` start although no `App::host` names it, log it until
//! its type is registered, and still refuse every other source that is not hosted. Every test captures the log on its
//! one thread: tracing caches whether a log line is wanted per call site.

mod common;

use std::collections::BTreeMap;

use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::projection::{Projection, Rows, SourceActor};
use cicada::runtime::{CreateActorResult, RegisterContractResult};
use cicada::store::SqliteOptions;
use cicada::{ActorSystem, Store, TypeName};
use cicada_actors::{Flow, FlowActor, FlowRun, FlowRuns, Step};
use cicada_app::App;
use serde_json::{Value, json};

use crate::common::{CounterActor, Out, Running, TempDb, eventually, run};

const SERVE: &[&str] = &["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"];
const UNKNOWN: &str = "Projection sign-ups: no type flows.onboarding is registered yet";

/// `chore`: a flow this binary has as a Rust type.
struct Chore;

impl Flow for Chore {
    const TYPE: &'static str = "chore";
    type Input = ();
    type Output = ();

    async fn run(&self, step: &mut Step, _: ()) -> HandlerResult {
        step.run("work", |_key| async { Ok::<_, HandlerError>(()) }).await
    }
}

/// The log of this thread while the guard lives.
fn capture() -> (Out, tracing::subscriber::DefaultGuard) {
    let log = Out::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    (log, tracing::subscriber::set_default(subscriber))
}

/// Registers `flows.onboarding` as a worker in another language does, by its contract, and creates its run `u1`.
async fn register_onboarding(node: &ActorSystem) -> anyhow::Result<()> {
    let messages = BTreeMap::from([("Continue".to_owned(), json!({"type": "object"}))]);
    let state = json!({"type": "object", "properties": {"input": {}, "journal": {"type": "array"}}});
    let contract = Contract::new(TypeName::parse("flows.onboarding")?, state, messages);
    let registered = node.register_contract(&contract).await?;
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
    let run = ActorAddress::parse("flows.onboarding/u1")?;
    let created = node.create_actor(&run, json!({"input": null, "status": "running"})).await?;
    assert_eq!(created, CreateActorResult::Created);
    Ok(())
}

/// A projection of the host's own, of a type that another program hosts.
struct SignUps;

impl Projection for SignUps {
    const NAME: &'static str = "sign-ups";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &[];
    type Row = Value;

    fn sources(&self) -> &[&str] {
        &["flows.onboarding"]
    }

    fn external_sources(&self) -> &[&str] {
        self.sources()
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<Value>, HandlerError> {
        Ok(Rows::new().row("sign-up", 0, json!({"of": actor.address.key()})))
    }
}

/// The sources of the rows of `P` in the SQLite file of `db`, as another process reads them.
async fn sources<P: Projection>(db: &TempDb) -> Vec<String> {
    let store = Store::sqlite(&db.path, SqliteOptions::default()).await.unwrap();
    let page = ActorSystem::builder(store.clone()).build().rows::<P>().page().await.unwrap();
    store.close().await;
    let mut sources: Vec<String> = page.items.into_iter().map(|item| item.source.to_string()).collect();
    sources.sort();
    sources
}

#[tokio::test]
async fn serve_and_worker_start_with_an_external_source_and_log_it_until_its_type_is_registered() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let app = || App::new().host(CounterActor).project(SignUps);
    let serve = app().on_start(|api| async move { register_onboarding(&api.store_node().expect("a node")).await });
    let (node, _) = Running::serve(serve, &db.env(), SERVE).await;
    eventually("the row of the run", || async { sources::<SignUps>(&db).await == ["flows.onboarding/u1"] }).await;
    node.stop().await.unwrap();
    assert_eq!(log.text().matches(UNKNOWN).count(), 1, "{}", log.text());

    let worker = app().on_start(|_| async { anyhow::bail!("started") });
    let error = run(worker, &db.env(), &["myapp", "worker"]).await.unwrap_err();
    assert!(error.to_string().contains("started"), "past the check of the sources: {error}");
    assert_eq!(log.text().matches(UNKNOWN).count(), 1, "registered by now: {}", log.text());
}

#[tokio::test]
async fn serve_lists_the_runs_of_a_flow_it_hosts_and_of_one_it_knows_by_its_contract() {
    let (_log, _logging) = capture();
    let db = TempDb::new();
    let app = App::new().host(FlowActor::new(Chore)).project(FlowRuns).on_start(|api| async move {
        let node = api.store_node().expect("a node on the store");
        register_onboarding(&node).await?;
        FlowRun::<Chore>::named("c1").start(&node, ()).await?;
        Ok(())
    });
    let (node, _) = Running::serve(app, &db.env(), SERVE).await;
    eventually("the rows of both", || async { sources::<FlowRuns>(&db).await == ["chore/c1", "flows.onboarding/u1"] })
        .await;
    node.stop().await.unwrap();
}

/// A projection of the host's own with a mistyped source.
struct Mistyped;

impl Projection for Mistyped {
    const NAME: &'static str = "mistyped";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &[];
    type Row = Value;

    fn sources(&self) -> &[&str] {
        &["countr"]
    }

    async fn rows(&self, _: &SourceActor) -> Result<Rows<Value>, HandlerError> {
        Ok(Rows::new())
    }
}

#[tokio::test]
async fn any_other_source_that_no_host_names_is_still_refused() {
    let (_log, _logging) = capture();
    let db = TempDb::new();
    let refused = |app: App| async {
        let error = run(app, &db.env(), SERVE).await.unwrap_err();
        assert_eq!(error.exit_code(), 2, "{error}");
        error.to_string()
    };
    let app = App::new().host(CounterActor).project(SignUps).project(Mistyped);
    assert_eq!(refused(app).await, "projection mistyped: its source countr is a type that no App::host names");
    assert!(!db.path.exists(), "no store was opened");
}
