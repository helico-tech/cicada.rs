//! Cancelling and retrying many flow runs in one call, over HTTP (ADR 0136), on virtual time with `TestActors`; the
//! test that repairs a state in the store runs on SQLite in real time.
#![cfg(feature = "http")]

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::runtime::{CreateActorResult, FailureSelection, RegisterContractResult, RetryResult};
use cicada::store::{Message, OutcomeStatus, OutcomesQuery, SqliteOptions};
use cicada::time::format_instant;
use cicada::{CreateOptions, Store, TypeName};
use cicada_actors::{Flow, FlowActor, FlowMsg, FlowOutcome, FlowRun, FlowRuns, FlowState, Step, Target, flow_routes};
use cicada_test::{TestActors, VirtualClock};
use serde_json::{Value, json};
use tower::ServiceExt;

const SECOND: Duration = Duration::from_secs(1);

const CANCEL: &str = "/flows/bulk-cancel";
const RETRY: &str = "/flows/bulk-retry";

/// Does what its input says: `ask` waits for the signal `go`, `child` runs a child that asks, `family` runs one that
/// mails and fails with it, and any other text is sent as a mail, which fails while the mail server is `down`.
struct Mail {
    down: Arc<AtomicBool>,
}

impl Flow for Mail {
    const TYPE: &'static str = "test.mail";
    type Input = String;
    type Output = String;

    async fn run(&self, step: &mut Step, text: String) -> Result<String, HandlerError> {
        match text.as_str() {
            "ask" => step.signal("go").await,
            "child" => {
                let (run, initial) = (FlowRun::<Mail>::named("z-child"), FlowState::new("ask".to_owned()));
                let child = step.request_flow::<Mail>("child", Target::child(&run, &initial)).await?;
                let _: FlowOutcome<String> = step.wait("child-ended", &child).await?;
                Ok(text)
            }
            "family" => {
                let (run, initial) = (FlowRun::<Mail>::named("z-child"), FlowState::new("hi".to_owned()));
                let child = step.request_flow::<Mail>("child", Target::child(&run, &initial)).await?;
                match step.wait("child-ended", &child).await? {
                    FlowOutcome::FlowDone { output, .. } => Ok(output),
                    ended => Err(HandlerError::permanent(format!("the child: {ended:?}"))),
                }
            }
            _ => {
                let down = self.down.load(Ordering::SeqCst);
                let mail = async move |_key| {
                    if down { Err(HandlerError::permanent("no mail server")) } else { Ok("mailed".to_owned()) }
                };
                step.run("mail", mail).await
            }
        }
    }
}

thread_local! {
    /// Whether the code cannot read a [`Text`] any more, as after a deploy that changed it.
    static CHANGED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, serde::Serialize, JsonSchema)]
struct Text(String);

impl<'de> serde::Deserialize<'de> for Text {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        if CHANGED.get() { Err(serde::de::Error::custom("no text any more")) } else { Ok(Self(text)) }
    }
}

/// A flow whose saved input the code can stop to understand, so that its turns fail before the flow.
struct Changing;

impl Flow for Changing {
    const TYPE: &'static str = "test.changing";
    type Input = Text;
    type Output = String;

    async fn run(&self, _step: &mut Step, Text(text): Text) -> Result<String, HandlerError> {
        Ok(text)
    }
}

struct Node {
    test: TestActors,
    routes: Router,
    down: Arc<AtomicBool>,
}

impl Node {
    async fn new() -> Self {
        Self::with(true).await
    }

    async fn with(list: bool) -> Self {
        let down = Arc::new(AtomicBool::new(false));
        let flow = Mail { down: down.clone() };
        let test = TestActors::builder()
            .with(move |node| {
                let node = node.host(FlowActor::new(flow)).host(FlowActor::new(Changing));
                if list { node.project(FlowRuns) } else { node }
            })
            .retention(24 * 3600 * SECOND)
            .build()
            .await
            .unwrap();
        let routes = flow_routes(test.system().clone()).into();
        Self { test, routes, down }
    }

    async fn call(&self, path: &str, body: Value) -> (StatusCode, Value) {
        post(&self.routes, path, body).await
    }

    /// What the call did: how many runs it acted on, and whether more are left.
    async fn bulk(&self, path: &str, body: Value) -> (u64, bool) {
        bulk(&self.routes, path, body).await
    }

    /// Creates the run `key` with `state`, and runs what is due.
    async fn create(&self, key: &str, state: Value) {
        self.create_labelled(key, state, "web").await;
        self.test.run_until_idle().await;
    }

    async fn create_labelled(&self, key: &str, state: Value, team: &str) {
        let options = CreateOptions::new().label("team", team);
        let created = self.test.system().create_actor_with(&run(key).address().unwrap(), state, options).await;
        assert!(matches!(created, Ok(CreateActorResult::Created)), "{created:?}");
    }

    /// Starts the run `key` of `text`.
    async fn start(&self, key: &str, text: &str) {
        assert!(self.test.create(&run(key), &FlowRun::<Mail>::initial(text.to_owned())).await);
        self.test.send(&run(key), FlowMsg::Continue).await;
        self.test.run_until_idle().await;
    }

    async fn state(&self, key: &str) -> Value {
        self.test.state_json(&run(key)).await.expect("the run exists")
    }

    async fn status(&self, key: &str) -> String {
        // A new run saves no status before its first turn.
        self.state(key).await["status"].as_str().unwrap_or("running").to_owned()
    }

    async fn pending(&self, key: &str) -> Vec<Message> {
        self.test.pending(&run(key)).await
    }
}

async fn post(routes: &Router, path: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder().method("POST").uri(path).header("content-type", "application/json");
    let response = routes.clone().oneshot(request.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// How many runs the list has.
async fn listed(routes: &Router) -> usize {
    let response = routes.clone().oneshot(Request::get("/flows").body(Body::empty()).unwrap()).await.unwrap();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice::<Value>(&bytes).unwrap()["items"].as_array().map_or(0, Vec::len)
}

async fn bulk(routes: &Router, path: &str, body: Value) -> (u64, bool) {
    let (status, answer) = post(routes, path, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{path} {body}: {answer}");
    (answer["affected"].as_u64().unwrap(), answer["more"].as_bool().unwrap())
}

fn run(key: &str) -> FlowRun<Mail> {
    FlowRun::named(key)
}

/// A run whose main code failed, which a retry runs again.
fn failed() -> Value {
    json!({"input": "hi", "status": "failed", "failure": "no mail server", "mainFailed": true})
}

/// A run that was cancelled and whose cleanup failed, which nobody can retry.
fn not_retryable() -> Value {
    json!({"input": "hi", "status": "failed", "failure": "cleanup: no mail server"})
}

/// A run whose next turn is gone.
fn stuck() -> Value {
    json!({"input": "hi", "status": "running", "armed": "gone"})
}

/// Asks again while there are more, as a program does, and gives how many runs each call acted on.
async fn until_no_more(node: &Node, path: &str, body: Value) -> Vec<u64> {
    let mut calls = Vec::new();
    loop {
        let (affected, more) = node.bulk(path, body.clone()).await;
        calls.push(affected);
        node.test.advance_time_by(SECOND).await;
        node.test.run_until_idle().await;
        if !more {
            return calls;
        }
        assert!(calls.len() < 10, "it does not end: {calls:?}");
    }
}

/// The cause is not mended: each run fails again. Those that did are left out by the time of the list, so the calls get
/// to the oldest and end. The state says it, also while the list still has the first failure.
#[tokio::test(start_paused = true)]
async fn repeated_calls_with_an_end_come_to_one_when_every_run_fails_again() {
    let node = Node::new().await;
    node.down.store(true, Ordering::SeqCst);
    let mut state = failed();
    state["endedAt"] = json!(format_instant(node.test.now()));
    node.create("oldest", state.clone()).await;
    node.test.advance_time_by(SECOND).await;
    for n in 0..1200 {
        node.create_labelled(&format!("r{n:04}"), state.clone(), "web").await;
    }
    node.test.run_until_idle().await;
    let looked_at = format_instant(node.test.now());
    let body = json!({"prefix": "test.mail/", "endedUntil": looked_at});
    assert_eq!(until_no_more(&node, RETRY, body.clone()).await, [1000, 201]);
    for key in ["oldest", "r0000", "r1199"] {
        assert_eq!((node.status(key).await, &node.state(key).await["retries"]), ("failed".into(), &json!(1)), "{key}");
    }
    assert_eq!(node.bulk(RETRY, body).await, (0, false));
    let later = json!({"prefix": "test.mail/oldest", "endedUntil": format_instant(node.test.now() + SECOND)});
    assert_eq!(node.bulk(RETRY, later).await, (1, false), "a later end takes them once more");
}

/// The list can be a moment behind: the state of the run says when it ended.
#[tokio::test(start_paused = true)]
async fn a_run_that_failed_again_is_left_out_while_the_list_has_its_first_end() {
    let node = Node::new().await;
    node.down.store(true, Ordering::SeqCst);
    node.start("r1", "hi").await;
    node.test.advance_time_by(SECOND).await;
    let body = json!({"prefix": "", "endedUntil": format_instant(node.test.now())});
    assert_eq!(node.bulk(RETRY, body.clone()).await, (1, false));
    while node.test.system().run_due_turns(1).await.unwrap() > 0 {}
    let rows = node.test.system().rows::<FlowRuns>().page().await.unwrap().items;
    assert_eq!((node.state("r1").await["retries"].clone(), rows[0].row.retries), (json!(1), 0), "the list is behind");
    assert_eq!(node.bulk(RETRY, body).await, (0, false));
}

/// A retry whose turn fails leaves the state as it was, with the end of the first failure. That it failed is known by
/// its message.
#[tokio::test(start_paused = true)]
async fn repeated_calls_with_an_end_come_to_one_when_the_turns_of_the_retries_fail() {
    let node = Node::new().await;
    let mut state = failed();
    state["endedAt"] = json!(format_instant(node.test.now()));
    let changing = |n: usize| FlowRun::<Changing>::named(format!("r{n:04}"));
    for n in 0..1001 {
        let run = changing(n).address().unwrap();
        let created = node.test.system().create_actor_with(&run, state.clone(), CreateOptions::new()).await;
        assert!(matches!(created, Ok(CreateActorResult::Created)), "{created:?}");
    }
    node.test.advance_time_by(SECOND).await;
    node.test.run_until_idle().await;
    CHANGED.set(true);
    let body = json!({"prefix": "", "endedUntil": format_instant(node.test.now())});
    assert_eq!(until_no_more(&node, RETRY, body.clone()).await, [1000, 1]);
    assert_eq!(node.test.failures().await.len(), 1001);
    assert_eq!(node.test.state_json(&changing(0)).await.unwrap(), state, "the turn saved nothing");
    assert_eq!(node.bulk(RETRY, body).await, (0, false));
    CHANGED.set(false);
    let later = json!({"prefix": "", "endedUntil": format_instant(node.test.now() + SECOND)});
    assert_eq!(until_no_more(&node, RETRY, later).await, [1000, 1]);
    assert_eq!(node.test.state_json(&changing(0)).await.unwrap()["status"], "done");
}

/// The list of a node that was just started has no run yet, and a call by address needs none.
#[tokio::test(start_paused = true)]
async fn the_answer_says_whether_the_list_was_complete() {
    let node = Node::new().await;
    node.create_labelled("r1", failed(), "web").await;
    let filter = json!({"prefix": "test.mail/"});
    let answer = node.call(RETRY, filter.clone()).await.1;
    assert_eq!(answer, json!({"affected": 0, "more": false, "complete": false}));
    let answer = node.call(CANCEL, filter.clone()).await.1;
    assert_eq!(answer, json!({"affected": 0, "more": false, "complete": false}));
    let answer = node.call(RETRY, json!({"runs": ["test.mail/r1"]})).await.1;
    assert_eq!(answer, json!({"affected": 1, "more": false, "complete": true}));
    node.test.run_until_idle().await;
    assert_eq!(node.call(RETRY, filter).await.1, json!({"affected": 0, "more": false, "complete": true}));
}

/// The list gives the newest runs first, and none of its first 1200 can be retried.
#[tokio::test(start_paused = true)]
async fn repeated_calls_reach_the_runs_behind_1200_that_cannot_be_retried() {
    let node = Node::new().await;
    for n in 0..300 {
        node.create_labelled(&format!("old-{n:04}"), failed(), "web").await;
    }
    node.test.advance_time_by(SECOND).await;
    for n in 0..1200 {
        node.create_labelled(&format!("new-{n:04}"), not_retryable(), "web").await;
    }
    node.test.run_until_idle().await;

    let (mut reached, mut calls) = (0, 0);
    loop {
        let (affected, more) = node.bulk(RETRY, json!({"prefix": "test.mail/"})).await;
        (reached, calls) = (reached + affected, calls + 1);
        node.test.run_until_idle().await;
        if !more {
            break;
        }
        assert!(calls < 10, "it does not end");
    }
    assert_eq!((reached, calls), (300, 1));
    for n in [0, 150, 299] {
        assert_eq!(node.status(&format!("old-{n:04}")).await, "done");
    }
    assert_eq!(node.status("new-0000").await, "failed");
    assert_eq!(node.bulk(RETRY, json!({"prefix": ""})).await, (0, false));
}

/// `more` counts only runs that could be acted on: beyond the thousandth first one that could, and then ones that
/// cannot.
#[tokio::test(start_paused = true)]
async fn a_call_stops_at_1000_runs_and_says_whether_one_more_could_go() {
    let node = Node::new().await;
    for n in 0..5 {
        node.create_labelled(&format!("refused-{n}"), not_retryable(), "web").await;
    }
    node.test.advance_time_by(SECOND).await;
    for n in 0..1001 {
        node.create_labelled(&format!("r{n:04}"), failed(), "web").await;
    }
    node.test.run_until_idle().await;
    assert_eq!(node.bulk(RETRY, json!({"prefix": "test.mail/"})).await, (1000, true));
    // The runs have not handled the first call yet, and the second does not take them again.
    assert_eq!(node.bulk(RETRY, json!({"prefix": "test.mail/"})).await, (1, false));

    let node = Node::new().await;
    for n in 0..5 {
        node.create_labelled(&format!("refused-{n}"), not_retryable(), "web").await;
    }
    node.test.advance_time_by(SECOND).await;
    for n in 0..1000 {
        node.create_labelled(&format!("r{n:04}"), failed(), "web").await;
    }
    node.test.run_until_idle().await;
    assert_eq!(node.bulk(RETRY, json!({"prefix": "test.mail/"})).await, (1000, false));
}

#[tokio::test(start_paused = true)]
async fn two_calls_in_a_row_send_each_run_one_message() {
    let node = Node::new().await;
    for (key, state) in [("failed", failed()), ("stuck", stuck())] {
        node.create(key, state).await;
    }
    node.start("asks", "ask").await;
    // By a filter and by addresses, and all at one moment.
    let filter = |stuck: bool| json!({"prefix": "test.mail/", "stuck": stuck});
    let runs = json!({"runs": ["test.mail/failed", "test.mail/stuck", "test.mail/failed"]});
    let calls = [filter(false), filter(true), runs.clone(), filter(false), filter(true), runs];
    let answers = futures::future::join_all(calls.clone().map(|body| node.bulk(RETRY, body))).await;
    assert_eq!(answers.iter().map(|(affected, _)| affected).sum::<u64>(), 2, "{answers:?}");
    for body in calls {
        assert_eq!(node.bulk(RETRY, body.clone()).await, (0, false), "{body}");
    }
    for (key, message) in [("failed", "Retry"), ("stuck", "Continue")] {
        let pending = node.pending(key).await;
        assert_eq!(pending.iter().map(|m| m.message_type.as_str()).collect::<Vec<_>>(), [message]);
    }
    let asks = json!({"runs": ["test.mail/asks"]});
    let answers = futures::future::join_all([asks.clone(), asks].map(|body| node.bulk(CANCEL, body))).await;
    assert_eq!(answers.iter().map(|(affected, _)| affected).sum::<u64>(), 1, "{answers:?}");
    assert_eq!(node.bulk(CANCEL, json!({"prefix": "test.mail/asks"})).await, (0, false));
    assert_eq!(node.pending("asks").await.len(), 1);

    node.test.run_until_idle().await;
    assert_eq!(node.status("failed").await, "done");
    assert_eq!(node.status("stuck").await, "done");
    assert_eq!(node.status("asks").await, "cancelled");
    assert!(node.test.failures().await.is_empty());
}

/// A retry of one run that waits is not doubled by a call for many.
#[tokio::test(start_paused = true)]
async fn a_run_that_has_a_retry_before_it_gets_no_other() {
    let node = Node::new().await;
    node.create("r1", failed()).await;
    node.test.send(&run("r1"), FlowMsg::Retry).await;
    assert_eq!(node.bulk(RETRY, json!({"prefix": ""})).await, (0, false));
    assert_eq!(node.pending("r1").await.len(), 1);
}

/// The message of the first call is known by its id. When it ended without an effect, the next call sends another.
#[tokio::test(start_paused = true)]
async fn a_message_that_was_cancelled_or_purged_is_sent_again() {
    let node = Node::new().await;
    let system = node.test.system().clone();
    node.create("r1", failed()).await;
    let mut ids = Vec::new();
    for undo in ["cancelled", "purged", "cancelled", "handled"] {
        assert_eq!(node.bulk(RETRY, json!({"prefix": ""})).await, (1, false), "{undo}");
        let sent = node.pending("r1").await.remove(0);
        match undo {
            "cancelled" => drop(system.cancel(&sent.id).await.unwrap()),
            "purged" => drop(system.purge_mailbox(&run("r1").address().unwrap()).await.unwrap()),
            _ => {}
        }
        assert!(!ids.contains(&sent.id), "{ids:?}");
        ids.push(sent.id);
    }
    node.test.run_until_idle().await;
    assert_eq!(node.status("r1").await, "done");

    // An operator may send the cancelled message again: that copy counts as the message of the call.
    node.create("r2", failed()).await;
    assert_eq!(node.bulk(RETRY, json!({"runs": ["test.mail/r2"]})).await, (1, false));
    let sent = node.pending("r2").await.remove(0);
    drop(system.cancel(&sent.id).await.unwrap());
    let RetryResult::Accepted(copy) = system.retry_message(&sent.id).await.unwrap() else { panic!("not sent") };
    drop(system.cancel(&copy.id).await.unwrap());
    assert_eq!(node.bulk(RETRY, json!({"runs": ["test.mail/r2"]})).await, (1, false));
    assert_eq!(node.pending("r2").await.len(), 1);
}

/// A run that fails again has one retry more, so the next call takes it again.
#[tokio::test(start_paused = true)]
async fn a_run_that_fails_again_is_retried_by_the_next_call() {
    let node = Node::new().await;
    node.down.store(true, Ordering::SeqCst);
    node.start("r1", "hi").await;
    for retries in 1..=2 {
        assert_eq!(node.status("r1").await, "failed");
        assert_eq!(node.bulk(RETRY, json!({"prefix": "test.mail/"})).await, (1, false));
        node.test.run_until_idle().await;
        assert_eq!(node.state("r1").await["retries"], json!(retries));
    }
    node.down.store(false, Ordering::SeqCst);
    assert_eq!(node.bulk(RETRY, json!({"prefix": "test.mail/"})).await, (1, false));
    node.test.run_until_idle().await;
    assert_eq!(node.status("r1").await, "done");
}

/// The addresses need no list. What cannot be acted on is skipped: a run that is gone, one that is done and an actor
/// that is no flow.
#[tokio::test(start_paused = true)]
async fn addresses_work_without_the_list_and_skip_what_cannot_be_acted_on() {
    let node = Node::with(false).await;
    node.create("failed", failed()).await;
    node.create("stuck", stuck()).await;
    node.create("refused", not_retryable()).await;
    node.start("done", "hi").await;
    node.start("asks", "ask").await;
    // Its state reads as a flow's and it takes the messages, but without a `Continue` its type is no flow.
    let messages = ["Cancel", "Retry"].map(|name| (name.to_owned(), json!(true))).into();
    let contract = Contract::new(TypeName::parse("test.note").unwrap(), json!({"type": "object"}), messages);
    let registered = node.test.system().register_contract(&contract).await.unwrap();
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
    let note = ActorAddress::parse("test.note/n1").unwrap();
    let created = node.test.system().create_actor_with(&note, stuck(), CreateOptions::new()).await.unwrap();
    assert!(matches!(created, CreateActorResult::Created));
    let runs = json!({"runs": ["test.mail/failed", "test.mail/stuck", "test.mail/refused",
        "test.mail/done", "test.mail/asks", "test.note/n1", "test.mail/gone", "test.other/x"]});

    assert_eq!(node.bulk(RETRY, runs.clone()).await, (2, false));
    node.test.run_until_idle().await;
    assert_eq!((node.status("failed").await.as_str(), node.status("stuck").await.as_str()), ("done", "done"));
    assert_eq!(node.bulk(CANCEL, runs).await, (1, false));
    node.test.run_until_idle().await;
    assert_eq!(node.status("asks").await, "cancelled");
    assert!(node.test.pending_at(&note).await.is_empty() && node.test.failures().await.is_empty());

    for path in [CANCEL, RETRY] {
        let (status, problem) = node.call(path, json!({"prefix": "test.mail/"})).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(problem["type"], "urn:cicada:problem:no-such-projection");
        assert!(problem["detail"].as_str().unwrap().contains(".project(cicada_actors::FlowRuns)"), "{problem}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_filter_takes_the_runs_that_the_list_shows_with_it() {
    let node = Node::new().await;
    let ended = |at: &str| {
        let mut state = failed();
        state["endedAt"] = json!(at);
        state
    };
    let now = format_instant(node.test.now());
    node.create_labelled("old", ended("2020-01-01T00:00:00Z"), "core").await;
    node.create_labelled("new", ended(&now), "core").await;
    node.create_labelled("web", ended(&now), "web").await;
    node.create_labelled("stuck", stuck(), "core").await;
    node.create_labelled("other", stuck(), "web").await;
    node.test.run_until_idle().await;
    let pending = async || {
        let mut keys = Vec::new();
        for key in ["old", "new", "web", "stuck", "other"] {
            if !node.pending(key).await.is_empty() {
                keys.push(key);
            }
        }
        node.test.system().purge_mailbox(&run("old").address().unwrap()).await.unwrap();
        for key in &keys {
            node.test.system().purge_mailbox(&run(key).address().unwrap()).await.unwrap();
        }
        keys
    };
    for (path, body, expected) in [
        (RETRY, json!({"labels": {"team": "core"}}), vec!["old", "new"]),
        (RETRY, json!({"endedSince": now}), vec!["new", "web"]),
        (RETRY, json!({"endedUntil": now}), vec!["old"]),
        (RETRY, json!({"endedSince": now, "labels": {"team": "core"}, "prefix": null}), vec!["new"]),
        (RETRY, json!({"prefix": "test.mail/o"}), vec!["old"]),
        (RETRY, json!({"prefix": "test.mail/", "stuck": true}), vec!["stuck", "other"]),
        (RETRY, json!({"labels": {"team": "web"}, "stuck": true}), vec!["other"]),
        (RETRY, json!({"prefix": "test.mai"}), vec!["old", "new", "web"]),
        (CANCEL, json!({"labels": {"team": "web"}}), vec!["other"]),
        (CANCEL, json!({"prefix": "", "stuck": true}), vec!["stuck", "other"]),
    ] {
        assert_eq!(node.bulk(path, body.clone()).await, (expected.len() as u64, false), "{path} {body}");
        assert_eq!(pending().await, expected, "{path} {body}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_cancel_takes_the_runs_that_run_and_only_the_stuck_ones_when_asked() {
    let node = Node::new().await;
    node.start("asks", "ask").await;
    node.create("stuck", stuck()).await;
    node.create("cancelling", json!({"input": "hi", "status": "cancelling", "armed": "gone"})).await;
    node.create("failed", failed()).await;
    assert_eq!(node.bulk(CANCEL, json!({"prefix": "", "stuck": true})).await, (1, false));
    node.test.run_until_idle().await;
    assert_eq!((node.status("stuck").await.as_str(), node.status("asks").await.as_str()), ("cancelled", "running"));
    assert_eq!(node.bulk(CANCEL, json!({"prefix": ""})).await, (1, false));
    node.test.run_until_idle().await;
    assert_eq!(node.status("asks").await, "cancelled");
    assert_eq!((node.status("cancelling").await, node.status("failed").await), ("cancelling".into(), "failed".into()));
    // A run that is stuck in its cleanup goes on with a retry.
    assert_eq!(node.bulk(RETRY, json!({"prefix": "", "stuck": true})).await, (1, false));
    node.test.run_until_idle().await;
    assert_eq!(node.status("cancelling").await, "cancelled");
}

/// A parent whose child was cancelled first would take that as the child's answer and go on.
#[tokio::test(start_paused = true)]
async fn a_cancel_asks_a_parent_before_its_child() {
    let node = Node::new().await;
    node.start("a-parent", "child").await;
    assert_eq!((node.status("a-parent").await, node.status("z-child").await), ("running".into(), "running".into()));
    assert_eq!(node.bulk(CANCEL, json!({"prefix": "test.mail/"})).await, (2, false));
    assert_eq!(node.test.system().run_due_turns(1).await.unwrap(), 1);
    assert_eq!((node.status("a-parent").await, node.status("z-child").await), ("cancelling".into(), "running".into()));
    node.test.run_until_idle().await;
    assert_eq!(node.status("z-child").await, "cancelled");
}

/// The order of the addresses in the body counts for nothing: the runs are asked by their age, as with a filter.
#[tokio::test(start_paused = true)]
async fn addresses_are_asked_by_the_age_of_the_runs() {
    let node = Node::new().await;
    for (parent, text) in [("zz-asks", "child"), ("zz-mails", "family")] {
        node.down.store(true, Ordering::SeqCst);
        assert!(node.test.create(&run(parent), &FlowRun::<Mail>::initial(text.to_owned())).await);
        // Its child is younger, by the time between the start and the first turn.
        node.test.advance_time_by(SECOND).await;
        node.test.send(&run(parent), FlowMsg::Continue).await;
        node.test.run_until_idle().await;
        node.down.store(false, Ordering::SeqCst);
        let others: Vec<_> = (0..20).map(|n| format!("{text}-{n:02}")).collect();
        for key in &others {
            node.create(key, if text == "child" { stuck() } else { failed() }).await;
        }
        let mut runs: Vec<_> = others.iter().map(|key| format!("test.mail/{key}")).collect();
        let (path, first, last) = match text {
            "child" => (CANCEL, "z-child", parent),
            _ => (RETRY, parent, "z-child"),
        };
        runs.insert(0, format!("test.mail/{first}"));
        runs.push(format!("test.mail/{last}"));
        assert_eq!(node.bulk(path, json!({"runs": runs})).await, (22, false), "{path}");
        let asked = |key: &'static str| async { node.pending(key).await.remove(0).seq };
        assert!(asked(last).await < asked(first).await, "{path}");
        node.test.run_until_idle().await;
        let end = if path == CANCEL { "cancelled" } else { "done" };
        assert_eq!((node.status(parent).await, node.status("z-child").await), (end.into(), end.into()), "{path}");
        assert!(node.test.failures().await.is_empty(), "{:?}", node.test.failures().await);
        assert!(node.test.system().delete_actor(&run(parent).address().unwrap()).await.is_ok());
        node.test.run_until_idle().await;
    }
}

/// A child gets its retry before its parent, whose own retry then finds it at work or done.
#[tokio::test(start_paused = true)]
async fn a_retry_of_a_parent_and_its_child_mends_both() {
    let node = Node::new().await;
    node.down.store(true, Ordering::SeqCst);
    node.start("a-parent", "family").await;
    assert_eq!((node.status("a-parent").await, node.status("z-child").await), ("failed".into(), "failed".into()));
    node.down.store(false, Ordering::SeqCst);
    assert_eq!(node.bulk(RETRY, json!({"prefix": "test.mail/"})).await, (2, false));
    node.test.run_until_idle().await;
    assert_eq!((node.status("a-parent").await, node.status("z-child").await), ("done".into(), "done".into()));
    assert!(node.test.failures().await.is_empty(), "{:?}", node.test.failures().await);
}

/// No accident on every run: a filter that says nothing, or two forms that contradict each other, does nothing.
#[tokio::test(start_paused = true)]
async fn a_call_without_a_filter_or_with_both_forms_is_refused() {
    let node = Node::new().await;
    node.create("failed", failed()).await;
    node.create("stuck", stuck()).await;
    let many = json!({"runs": vec!["test.mail/failed"; 1001]});
    for path in [CANCEL, RETRY] {
        for body in [
            json!({}),
            json!({"stuck": true}),
            json!({"stuck": false}),
            json!({"labels": {}}),
            json!({"prefix": null, "stuck": true}),
            json!({"runs": ["test.mail/failed"], "prefix": ""}),
            json!({"runs": ["test.mail/failed"], "labels": {"team": "web"}}),
            json!({"runs": ["test.mail/failed"], "stuck": true}),
            json!({"runs": ["no address"]}),
            json!({"type": "test.mail"}),
            json!({"labels": {"Team": "web"}}),
            many.clone(),
        ] {
            let (status, problem) = node.call(path, body.clone()).await;
            assert_eq!((status, &problem["type"]), (StatusCode::BAD_REQUEST, &json!("urn:cicada:problem:bad-request")));
            assert!(problem["detail"].is_string(), "{path} {body}: {problem}");
        }
        let empty = Request::builder().method("POST").uri(path).body(Body::empty()).unwrap();
        assert_eq!(node.routes.clone().oneshot(empty).await.unwrap().status(), StatusCode::BAD_REQUEST);
    }
    for body in [
        json!({"prefix": "", "stuck": true, "endedSince": "2026-01-01T00:00:00Z"}),
        json!({"prefix": "", "stuck": true, "endedUntil": "2026-01-01T00:00:00Z"}),
        json!({"runs": ["test.mail/failed"], "endedSince": "2026-01-01T00:00:00Z"}),
        json!({"runs": ["test.mail/failed"], "endedUntil": "2026-01-01T00:00:00Z"}),
    ] {
        assert_eq!(node.call(RETRY, body.clone()).await.0, StatusCode::BAD_REQUEST, "{body}");
    }
    assert_eq!(node.call(CANCEL, json!({"endedSince": "2026-01-01T00:00:00Z"})).await.0, StatusCode::BAD_REQUEST);
    assert!(node.pending("failed").await.is_empty() && node.pending("stuck").await.is_empty());
    assert_eq!(node.bulk(RETRY, json!({"runs": []})).await, (0, false));
}

/// Changed code cannot read the saved input any more, so the turn of the `Retry` fails before the flow and leaves the
/// run as it is. After the repair the id of that failure lets the next call send again.
#[tokio::test]
async fn a_run_whose_retry_failed_is_retried_again_once_its_state_is_repaired() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("runs.db");
    let store = Store::sqlite(&path, SqliteOptions::default()).await.unwrap();
    let flow = Mail { down: Arc::default() };
    let system = ActorSystem::builder(store.clone()).host(FlowActor::new(flow)).build();
    system.initialize().await.unwrap();
    let routes: Router = flow_routes(system.clone()).into();
    let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display())).await.unwrap();
    let write = async |key: &str, state: Value| {
        let sql = "UPDATE actors SET state = ? WHERE address = ?";
        let done = sqlx::query(sql).bind(state.to_string()).bind(format!("test.mail/{key}")).execute(&pool).await;
        assert_eq!(done.unwrap().rows_affected(), 1);
    };
    for key in ["old", "odd"] {
        let created = system.create_actor_with(&run(key).address().unwrap(), failed(), CreateOptions::new()).await;
        assert!(matches!(created, Ok(CreateActorResult::Created)), "{created:?}");
    }
    let mut old = failed();
    old["input"] = json!({"text": "hi"});
    write("old", old).await;
    write("odd", json!({"status": "failed"})).await;

    let runs = json!({"runs": ["test.mail/odd", "test.mail/old", "test.mail/old"]});
    let mut sent = Vec::new();
    for _ in 0..2 {
        assert_eq!(bulk(&routes, RETRY, runs.clone()).await, (1, false), "the state of `odd` is no flow's");
        let address = run("old").address().unwrap();
        let pending = system.pending(&address, None, 10).await.unwrap().unwrap().items;
        assert_eq!(pending.len(), 1, "{pending:?}");
        assert_eq!(bulk(&routes, RETRY, runs.clone()).await, (0, false), "it waits");
        while system.run_due_turns(10).await.unwrap() > 0 {}
        sent.push(system.outcome(&pending[0].id).await.unwrap().unwrap());
        if sent.len() == 1 {
            write("old", failed()).await;
        }
    }
    assert_eq!((sent[0].status, sent[1].status), (OutcomeStatus::Failed, OutcomeStatus::Done), "{sent:?}");
    let state = system.get_actor(&run("old").address().unwrap()).await.unwrap().unwrap().state;
    assert_eq!((&state["status"], &state["output"], &state["retries"]), (&json!("done"), &json!("mailed"), &json!(1)));
    pool.close().await;
    store.close().await;
}

/// The code cannot read these runs, so their `Cancel` fails and leaves them as they are. The calls get to the younger
/// run behind them and end. With the code mended a failed `Cancel` is sent again as any failed message, or by address.
#[tokio::test(start_paused = true)]
async fn repeated_cancels_come_to_an_end_when_the_cancels_fail() {
    let node = Node::new().await;
    let changing = |n: usize| FlowRun::<Changing>::named(format!("r{n:04}"));
    let status = async |n: usize| node.test.state_json(&changing(n)).await.unwrap()["status"].clone();
    for n in 0..1001 {
        let run = changing(n).address().unwrap();
        let created = node.test.system().create_actor_with(&run, stuck(), CreateOptions::new()).await;
        assert!(matches!(created, Ok(CreateActorResult::Created)), "{created:?}");
    }
    node.test.advance_time_by(SECOND).await;
    node.start("healthy", "ask").await;
    CHANGED.set(true);
    let body = json!({"prefix": "test."});
    assert_eq!(until_no_more(&node, CANCEL, body.clone()).await, [1000, 2]);
    assert_eq!(node.status("healthy").await, "cancelled");
    assert_eq!(node.test.failures().await.len(), 1001, "each was asked once");
    assert_eq!(node.bulk(CANCEL, body.clone()).await, (0, false));
    assert_eq!(node.bulk(CANCEL, json!({"prefix": "test.", "stuck": true})).await, (0, false));

    // By address it always asks.
    let first = json!({"runs": ["test.changing/r0000"]});
    assert_eq!(node.bulk(CANCEL, first.clone()).await, (1, false));
    node.test.run_until_idle().await;
    CHANGED.set(false);
    assert_eq!(node.bulk(CANCEL, body.clone()).await, (0, false), "nothing tells it that the code is mended");
    assert_eq!(node.bulk(CANCEL, first).await, (1, false));
    node.test.run_until_idle().await;
    assert_eq!((status(0).await, status(1).await), (json!("cancelled"), json!("running")));

    let failures = || FailureSelection::Matching(OutcomesQuery::new().prefix("test.changing/").message_type("Cancel"));
    while node.test.system().bulk_retry(failures()).await.unwrap().more {}
    node.test.run_until_idle().await;
    assert_eq!((status(1).await, status(1000).await), (json!("cancelled"), json!("cancelled")));
    assert_eq!(node.bulk(CANCEL, body).await, (0, false));
}

/// A run that goes on after its `Cancel` failed is not left out for good, and a purged `Cancel` is sent again.
#[tokio::test(start_paused = true)]
async fn a_run_that_took_a_turn_after_its_failed_cancel_is_asked_again() {
    let node = Node::new().await;
    let run = FlowRun::<Changing>::named("r1");
    let address = run.address().unwrap();
    let created = node.test.system().create_actor_with(&address, stuck(), CreateOptions::new()).await;
    assert!(matches!(created, Ok(CreateActorResult::Created)), "{created:?}");
    node.test.run_until_idle().await;
    let body = json!({"prefix": "test.changing/"});
    CHANGED.set(true);
    assert_eq!(until_no_more(&node, CANCEL, body.clone()).await, [1]);
    assert_eq!(node.bulk(CANCEL, body.clone()).await, (0, false));
    CHANGED.set(false);
    node.test.send(&run, FlowMsg::Signal { name: "later".to_owned(), value: json!(1) }).await;
    node.test.run_until_idle().await;
    assert_eq!(node.bulk(CANCEL, body.clone()).await, (1, false));
    node.test.system().purge_mailbox(&address).await.unwrap();
    assert_eq!(node.bulk(CANCEL, body).await, (1, false), "the purged one did nothing");
    node.test.run_until_idle().await;
    assert_eq!(node.test.state_json(&run).await.unwrap()["status"], "cancelled");
}

/// The list orders by whole milliseconds, and a parent can create its child in the one of its own start.
#[tokio::test(start_paused = true)]
async fn a_filter_asks_runs_of_one_millisecond_by_their_age() {
    for (path, state, order) in [(CANCEL, stuck(), ["z-old", "a-new"]), (RETRY, failed(), ["a-new", "z-old"])] {
        let clock = Arc::new(VirtualClock::default());
        let store = Store::memory_with(clock.clone(), 3600 * SECOND);
        let flow = Mail { down: Arc::default() };
        let system = ActorSystem::builder(store).host(FlowActor::new(flow)).project(FlowRuns).build();
        system.initialize().await.unwrap();
        for key in ["z-old", "a-new"] {
            let address = run(key).address().unwrap();
            let created = system.create_actor_with(&address, state.clone(), CreateOptions::new()).await;
            assert!(matches!(created, Ok(CreateActorResult::Created)), "{created:?}");
            clock.advance_by(Duration::from_micros(10));
        }
        let routes: Router = flow_routes(system.clone()).into();
        system.start().await.unwrap();
        while listed(&routes).await < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        system.stop().await;

        assert_eq!(bulk(&routes, path, json!({"prefix": ""})).await, (2, false));
        let mut asked = Vec::new();
        for key in ["z-old", "a-new"] {
            let pending = system.pending(&run(key).address().unwrap(), None, 10).await.unwrap().unwrap().items;
            asked.push((pending[0].seq, key));
        }
        asked.sort();
        assert_eq!([asked[0].1, asked[1].1], order, "{path}");
    }
}
