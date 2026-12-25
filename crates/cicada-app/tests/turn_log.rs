//! The turn log of `serve` and `worker`: on by default, one line per failed turn, and off when the host or the operator
//! says so. Every test captures the log on its one thread, through the filter that `App::run` has by default: tracing
//! caches whether a log line is wanted per call site.

mod common;

use std::net::IpAddr;
use std::time::Duration;

use cicada::observer::{ObservedTurn, TurnObserver, TurnStart};
use cicada::prelude::*;
use cicada::runtime::CreateActorResult;
use cicada::store::SqliteOptions;
use cicada::{ActorCalls, ActorSystem, Store};
use cicada_actors::{Flow, FlowActor, FlowRun, Step};
use cicada_app::App;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing_subscriber::prelude::*;

use crate::common::{CounterMsg, Out, Running, TempDb, eventually, run};

const SERVE: &[&str] = &["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"];

/// type `counter`, whose handler refuses a negative amount and panics on zero.
struct Strict;

impl Actor for Strict {
    type Ref = common::Counter;
    type State = common::CounterState;

    async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult {
        match message {
            CounterMsg::Add { amount } if amount < 0 => Err(HandlerError::msg(format!("{amount} is negative"))),
            CounterMsg::Add { amount } => {
                assert_eq!(amount.signum(), 1);
                turn.state_mut().count += amount;
                Ok(())
            }
            CounterMsg::Hold { .. } => Err(HandlerError::permanent("nothing to hold")),
        }
    }
}

/// The log of this thread while the guard lives, at the default level of `App::run`.
fn capture() -> (Out, tracing::subscriber::DefaultGuard) {
    let log = Out::default();
    let writer = log.clone();
    let lines = tracing_subscriber::fmt::layer().with_ansi(false).with_writer(move || writer.clone());
    let filter = cicada_app::log_filter("info,sqlx=warn").unwrap();
    (log, tracing_subscriber::registry().with(lines.with_filter(filter)).set_default())
}

/// The lines of `log` that name `actor`.
fn lines(log: &Out, actor: &str) -> Vec<String> {
    log.text().lines().filter(|line| line.contains(actor)).map(str::to_owned).collect()
}

/// A node without types on the SQLite file of `db`, as another process has it: it creates, sends and reads.
async fn outside(db: &TempDb) -> (ActorSystem, Store) {
    let store = Store::sqlite(&db.path, SqliteOptions::default()).await.unwrap();
    (ActorSystem::builder(store.clone()).build(), store)
}

/// Creates `actor` with `state`, sends it `message` with `options` and waits until that failed or was handled; the
/// stored error, when it failed.
async fn turn_of(
    db: &TempDb,
    actor: &str,
    state: Value,
    message: (&str, Value),
    options: SendOptions,
) -> Option<String> {
    let (node, store) = outside(db).await;
    let actor = ActorAddress::parse(actor).unwrap();
    let created = node.create_actor(&actor, state).await.unwrap();
    assert!(matches!(created, CreateActorResult::Created | CreateActorResult::Exists(_)), "{created:?}");
    let (message_type, payload) = message;
    let sent = node.send_message(&actor, message_type, payload, options).await.unwrap();
    let cicada::SendResult::Accepted(sent) = sent else { panic!("{sent:?}") };
    eventually("the turn ended", || async {
        node.pending(&actor, None, 1).await.unwrap().expect("the actor exists").items.is_empty()
    })
    .await;
    let error = node.outcome(&sent.id).await.unwrap().expect("an outcome").error;
    store.close().await;
    error
}

/// One message to `counter/bad` that fails and one to `counter/good` that does not, on `serve` of `app` with the flags
/// `more`; what was logged of the two.
async fn a_bad_and_a_good_turn(app: App, more: &[&str], variable: Option<&str>) -> (Vec<String>, Vec<String>) {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let mut env = db.env();
    env.extend(variable.map(|value| ("CICADA_TURN_LOG".to_owned(), value.to_owned())));
    let (node, _) = Running::serve(app.host(Strict), &env, &[SERVE, more].concat()).await;
    for (actor, amount) in [("counter/bad", -1), ("counter/good", 1)] {
        let message = ("Add", json!({"amount": amount}));
        turn_of(&db, actor, json!({"count": 0}), message, SendOptions::new()).await;
    }
    node.stop().await.unwrap();
    (lines(&log, "counter/bad"), lines(&log, "counter/good"))
}

#[tokio::test]
async fn a_failed_turn_is_one_line_and_one_that_ends_well_none() {
    let (bad, good) = a_bad_and_a_good_turn(App::new(), &[], None).await;
    assert_eq!(bad.len(), 1, "{bad:?}");
    for part in ["WARN", "cicada::turns", "turn failed, not retried: -1 is negative", r#"msg="Add""#, " id="] {
        assert!(bad[0].contains(part), "{part} in {bad:?}");
    }
    assert!(good.is_empty(), "{good:?}");
}

#[tokio::test]
async fn a_failed_turn_with_an_attempt_left_says_when_it_is_retried() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let (node, _) = Running::serve(App::new().host(Strict), &db.env(), SERVE).await;
    let retry = RetryPolicy::new(2, Backoff::fixed(Duration::from_millis(100)).unwrap()).unwrap();
    let message = ("Add", json!({"amount": -1}));
    turn_of(&db, "counter/bad", json!({"count": 0}), message, SendOptions::new().retry(retry)).await;
    node.stop().await.unwrap();
    let bad = lines(&log, "counter/bad");
    assert_eq!(bad.len(), 2, "one per attempt: {bad:?}");
    assert!(
        bad[0].contains("turn failed, retried: -1 is negative") && bad[0].contains("retry=\"in PT0.100S\""),
        "{bad:?}"
    );
    assert!(bad[1].contains("turn failed, not retried: -1 is negative"), "{bad:?}");
}

#[tokio::test]
async fn a_reason_of_several_lines_is_folded_into_one_line() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let (node, _) = Running::serve(App::new().host(Strict), &db.env(), SERVE).await;
    let message = ("Add", json!({"amount": 0}));
    let stored = turn_of(&db, "counter/bad", json!({"count": 0}), message, SendOptions::new()).await.unwrap();
    node.stop().await.unwrap();
    let bad = lines(&log, "counter/bad");
    let folded = "assertion `left == right` failed left: 0 right: 1 actor=\"counter/bad\"";
    assert!(bad.len() == 1 && bad[0].contains("turn failed, not retried: ") && bad[0].contains(folded), "{bad:?}");
    assert!(stored.contains("failed\n  left: 0\n right: 1"), "the stored reason stays as it is: {stored:?}");
}

#[tokio::test]
async fn the_host_and_the_operator_turn_it_off_and_the_operator_wins() {
    for (app, more, variable) in [
        (App::new(), &["--turn-log", "off"][..], None),
        (App::new(), &[], Some("off")),
        (App::new(), &["--turn-log", "off"], Some("on")),
        (App::new().quiet_turns(), &[], None),
    ] {
        let (bad, good) = a_bad_and_a_good_turn(app, more, variable).await;
        assert!(bad.is_empty() && good.is_empty(), "{more:?} {variable:?}: {bad:?} {good:?}");
    }
    for (more, variable) in [(&["--turn-log", "on"][..], None), (&[], Some("on"))] {
        let (bad, _) = a_bad_and_a_good_turn(App::new().quiet_turns(), more, variable).await;
        assert_eq!(bad.len(), 1, "{more:?} {variable:?}: {bad:?}");
    }
}

#[tokio::test]
async fn a_value_that_is_neither_on_nor_off_is_a_usage_error() {
    let (_log, _logging) = capture();
    let db = TempDb::new();
    let mut env = db.env();
    let flag = run(App::new().host(Strict), &env, &["myapp", "worker", "--turn-log", "loud"]).await.unwrap_err();
    env.insert("CICADA_TURN_LOG".into(), "loud".into());
    let variable = run(App::new().host(Strict), &env, SERVE).await.unwrap_err();
    for (error, source) in [(flag, "--turn-log"), (variable, "CICADA_TURN_LOG")] {
        let text = error.to_string();
        assert!(error.exit_code() == 2 && text.contains(source) && text.contains("expected on or off"), "{text}");
    }
    assert!(!db.path.exists(), "no store was opened");
}

#[tokio::test]
async fn a_worker_on_the_store_has_the_log_too() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let (began, ready) = tokio::sync::oneshot::channel();
    let app = App::new().host(Strict).on_start(|_| async move {
        let _ = began.send(());
        Ok(())
    });
    let node = Running::spawn(app, &db.env(), &["myapp", "worker"]);
    ready.await.unwrap();
    let message = ("Hold", json!({"millis": 1}));
    turn_of(&db, "counter/bad", json!({"count": 0}), message, SendOptions::new()).await;
    node.stop().await.unwrap();
    let bad = lines(&log, "counter/bad");
    assert!(bad.len() == 1 && bad[0].contains("turn failed, not retried: nothing to hold"), "{bad:?}");
}

#[tokio::test]
async fn a_worker_over_http_has_the_log_too() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let (server, base) =
        Running::serve(App::new().host(Strict), &db.env(), &[SERVE, &["--types", "none"]].concat()).await;
    let mut env = common::no_config();
    env.insert("CICADA_POLL_INTERVAL".into(), "50ms".into());
    let worker = Running::spawn(App::new().host(Strict), &env, &["myapp", "worker", "--server", &base]);
    eventually("the worker registered its type", || async {
        let (node, store) = outside(&db).await;
        let types = node.types().await.unwrap();
        store.close().await;
        !types.is_empty()
    })
    .await;
    let message = ("Add", json!({"amount": -1}));
    turn_of(&db, "counter/bad", json!({"count": 0}), message, SendOptions::new()).await;
    worker.stop().await.unwrap();
    server.stop().await.unwrap();
    let bad = lines(&log, "counter/bad");
    assert!(bad.len() == 1 && bad[0].contains("turn failed, not retried: -1 is negative"), "{bad:?}");
}

/// type `host`, whose state holds an address that its schema does not check.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Host {
    name: String,
}

impl ActorRef for Host {
    const TYPE: &'static str = "host";
    type Message = HostMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum HostMsg {
    Probe,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct HostState {
    #[schemars(with = "String")]
    address: IpAddr,
}

struct HostActor;

impl Actor for HostActor {
    type Ref = Host;
    type State = HostState;

    async fn handle(&self, _: &mut Turn<Self>, _: HostMsg) -> HandlerResult {
        tracing::info!("probed");
        Ok(())
    }
}

/// Runs each handler in the span `work{work_id}`, as a host with fields of its own does.
struct WorkSpan;

impl TurnObserver for WorkSpan {
    fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
        turn.set_span(tracing::info_span!("work", work_id = "w-1"));
        Box::new(())
    }
}

#[tokio::test]
async fn a_handler_s_lines_carry_the_span_of_the_log_unless_the_host_sets_its_own() {
    for (app, span) in [
        (App::new(), r#"turn{actor="host/a" msg="Probe"}"#),
        (App::new().observe(WorkSpan), r#"work{work_id="w-1"}"#),
        (App::new().quiet_turns(), "INFO turn_log"),
    ] {
        let (log, _logging) = capture();
        let db = TempDb::new();
        let (node, _) = Running::serve(app.host(HostActor), &db.env(), SERVE).await;
        turn_of(&db, "host/a", json!({"address": "::1"}), ("Probe", json!({})), SendOptions::new()).await;
        node.stop().await.unwrap();
        let probed = lines(&log, "probed");
        assert!(probed.len() == 1 && probed[0].contains(&format!("{span}: ")), "{span}: {probed:?}");
    }
}

#[tokio::test]
async fn a_stored_state_that_does_not_decode_gives_a_line() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let (node, _) = Running::serve(App::new().host(HostActor), &db.env(), SERVE).await;
    turn_of(&db, "host/a", json!({"address": "nowhere"}), ("Probe", json!({})), SendOptions::new()).await;
    node.stop().await.unwrap();
    let failed = lines(&log, "host/a");
    assert_eq!(failed.len(), 1, "{failed:?}");
    for part in ["turn failed, not retried: ", "State", "invalid IP address", r#"msg="Probe""#] {
        assert!(failed[0].contains(part), "{part} in {failed:?}");
    }
}

#[tokio::test]
async fn a_message_that_does_not_decode_gives_one_line() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let (node, _) = Running::serve(App::new().host(Strict), &db.env(), SERVE).await;
    turn_of(&db, "counter/bad", json!({"count": 0}), ("Add", json!({"amount": "x"})), SendOptions::new()).await;
    node.stop().await.unwrap();
    let failed = lines(&log, "counter/bad");
    assert!(failed.len() == 1 && failed[0].contains("turn failed, not retried: "), "{failed:?}");
}

/// The flow `deploy`, whose first step has the id of the field: another one is a changed program.
struct Deploy(&'static str);

impl Flow for Deploy {
    const TYPE: &'static str = "deploy";
    type Input = ();
    type Output = ();

    async fn run(&self, step: &mut Step, _: ()) -> HandlerResult {
        step.run(self.0, |_key| async { Ok::<_, HandlerError>(()) }).await?;
        step.sleep("pause", Duration::from_secs(1)).await
    }
}

#[tokio::test]
async fn a_flow_whose_replay_does_not_match_its_journal_gives_a_line() {
    let (log, _logging) = capture();
    let db = TempDb::new();
    let app = App::new().host(FlowActor::new(Deploy("fetch"))).on_start(|api| async move {
        FlowRun::<Deploy>::named("d1").start(&*api, ()).await?;
        Ok(())
    });
    let (node, _) = Running::serve(app, &db.env(), SERVE).await;
    let run = ActorAddress::parse("deploy/d1").unwrap();
    eventually("the run sleeps", || async {
        let (node, store) = outside(&db).await;
        let state = ActorCalls::read_state(&node, &run).await.unwrap().unwrap();
        store.close().await;
        state["journal"].as_array().is_some_and(|journal| journal.len() == 2)
    })
    .await;
    node.stop().await.unwrap();
    assert!(lines(&log, "deploy/d1").is_empty(), "{}", log.text());

    let (node, _) = Running::serve(App::new().host(FlowActor::new(Deploy("download"))), &db.env(), SERVE).await;
    eventually("the replay failed", || async { !lines(&log, "deploy/d1").is_empty() }).await;
    node.stop().await.unwrap();
    let failed = lines(&log, "deploy/d1");
    let why =
        "turn failed, not retried: the flow calls step `download` where its journal holds step `fetch` at entry 1";
    assert!(failed.len() == 1 && failed[0].contains(why), "{failed:?}");
}
