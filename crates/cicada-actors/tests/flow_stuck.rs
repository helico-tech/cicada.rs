//! Why a flow run does not go on, over HTTP (ADR 0133), on virtual time with `TestActors`: a run whose next turn is
//! gone is stuck, alone and in the list, one that only waits is not, and `retry` moves a stuck run on.
#![cfg(feature = "http")]

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use cicada::prelude::*;
use cicada::runtime::{CreateActorResult, FailureSelection, SendResult};
use cicada::store::{MessageStatus, OutcomesQuery};
use cicada::time::format_instant;
use cicada_actors::{Flow, FlowActor, FlowMsg, FlowOutcome, FlowRun, FlowRuns, FlowState, Step, Target, flow_routes};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;

const SECOND: Duration = Duration::from_secs(1);

/// Sleeps 10 seconds and then does what its input says: `ask` waits for the signal `go`, `ask-long` for at most an
/// hour, `flaky` fails twice, and any other text is done. While the code of this node is `broken` it no longer knows
/// the saved sleep, so its turns fail and leave the run as it is.
struct Work {
    broken: Arc<AtomicBool>,
}

impl Flow for Work {
    const TYPE: &'static str = "test.work";
    type Input = String;
    type Output = String;

    async fn run(&self, step: &mut Step, text: String) -> Result<String, HandlerError> {
        let nap = if self.broken.load(Ordering::SeqCst) { "rest" } else { "nap" };
        step.sleep(nap, 10 * SECOND).await?;
        match text.as_str() {
            "ask" => step.signal("go").await,
            "ask-long" => {
                let _ = step.signal_timeout::<String>("go", 3600 * SECOND).await?;
                Ok(text)
            }
            "flaky" => {
                step.run("mail", |_key| async {
                    let failed = FAILURES.fetch_add(1, Ordering::SeqCst) < 2;
                    if failed { Err(std::io::Error::other("no mail server")) } else { Ok(()) }
                })
                .await?;
                Ok(text)
            }
            _ => Ok(text),
        }
    }
}

/// How often the step of `flaky` ran; only one test uses it.
static FAILURES: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Whether the code of this node cannot read the input of a [`Child`], so that a turn of it fails before the flow.
    static UNREADABLE: Cell<bool> = const { Cell::new(false) };
}

/// The input of a [`Child`].
#[derive(Clone, Serialize, JsonSchema)]
struct Build(String);

impl<'de> Deserialize<'de> for Build {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let build = String::deserialize(deserializer)?;
        if UNREADABLE.get() { Err(serde::de::Error::custom("no such build")) } else { Ok(Self(build)) }
    }
}

struct Child;

impl Flow for Child {
    const TYPE: &'static str = "test.child";
    type Input = Build;
    type Output = String;

    async fn run(&self, _step: &mut Step, build: Build) -> Result<String, HandlerError> {
        Ok(build.0)
    }
}

/// Starts the child of its own key and ends with its output.
struct Parent;

impl Flow for Parent {
    const TYPE: &'static str = "test.parent";
    type Input = String;
    type Output = String;

    async fn run(&self, step: &mut Step, key: String) -> Result<String, HandlerError> {
        let (run, initial) = (FlowRun::<Child>::named(&key), FlowState::new(Build("built".into())));
        let child = step.request_flow::<Child>("child", Target::child(&run, &initial)).await?;
        match step.wait("child-ended", &child).await? {
            FlowOutcome::FlowDone { output, .. } => Ok(output),
            other => Err(HandlerError::permanent(format!("{other:?}"))),
        }
    }
}

/// Its first step fails.
struct Down;

impl Flow for Down {
    const TYPE: &'static str = "test.down";
    type Input = ();
    type Output = ();

    async fn run(&self, step: &mut Step, _input: ()) -> HandlerResult {
        step.run("mail", |_key| async { Err::<(), _>(std::io::Error::other("no mail server")) }).await
    }
}

struct Node {
    test: TestActors,
    routes: Router,
    broken: Arc<AtomicBool>,
}

impl Node {
    async fn new() -> Self {
        let broken = Arc::new(AtomicBool::new(false));
        let flow = Work { broken: broken.clone() };
        let test = TestActors::builder()
            .with(|node| {
                let node = node
                    .host(FlowActor::new(flow))
                    .host(FlowActor::new(Child))
                    .host(FlowActor::new(Parent))
                    .host(FlowActor::new(Down));
                node.project(FlowRuns)
            })
            .retention(24 * 3600 * SECOND)
            .build()
            .await
            .unwrap();
        let routes = flow_routes(test.system().clone()).into();
        Self { test, routes, broken }
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let request = Request::builder().method(method).uri(path);
        let request = match body {
            Some(body) => request.header("content-type", "application/json").body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        };
        let response = self.routes.clone().oneshot(request.unwrap()).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// Starts the run `key` of `text`, up to its sleep.
    async fn start(&self, key: &str, text: &str) {
        let body = Some(json!({"input": text}));
        assert_eq!(self.call("PUT", &format!("/flows/test.work/{key}"), body).await.0, StatusCode::CREATED);
        self.test.run_until_idle().await;
    }

    /// The run alone, which is the same in the list.
    async fn run(&self, key: &str) -> Value {
        let (status, mut run) = self.call("GET", &format!("/flows/test.work/{key}"), None).await;
        assert_eq!(status, StatusCode::OK, "{run}");
        let (_, list) = self.call("GET", &format!("/flows?prefix=test.work/{key}"), None).await;
        let output = run.as_object_mut().unwrap().remove("output");
        assert_eq!(list["items"], json!([run]), "the list says the same");
        if let Some(output) = output {
            run["output"] = output;
        }
        run
    }

    /// The keys of the stuck runs in the list, by name.
    async fn stuck_runs(&self) -> Vec<String> {
        let (status, list) = self.call("GET", "/flows?stuck=true", None).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        let mut keys = keys(&list);
        keys.sort_unstable();
        keys
    }

    async fn retry(&self, key: &str) -> (StatusCode, Value) {
        self.call("POST", &format!("/flows/test.work/{key}/retry"), None).await
    }

    /// Breaks the code of the flow, so that the next turn of a run fails for good, and mends it afterwards.
    async fn fail_the_next_turn(&self) {
        self.broken.store(true, Ordering::SeqCst);
        self.test.advance_time_by(10 * SECOND).await;
        self.broken.store(false, Ordering::SeqCst);
    }

    /// The copy that a retry sent of the finished message `id`.
    async fn retried_by(&self, id: &Value) -> Option<String> {
        let id = MessageId::new(id.as_str().unwrap()).unwrap();
        match self.test.system().status(&id).await.unwrap().expect("the message is kept") {
            MessageStatus::Finished(outcome) => outcome.retried_by.map(|id| id.to_string()),
            _ => panic!("{id} has not ended"),
        }
    }
}

/// The keys of the runs of a page.
fn keys(page: &Value) -> Vec<String> {
    page["items"].as_array().unwrap().iter().map(|run| run["key"].as_str().unwrap().to_owned()).collect()
}

fn work(key: &str) -> FlowRun<Work> {
    FlowRun::named(key)
}

/// A turn that failed for good writes no state: the run still says that it runs. Its retry sends the failed message
/// again, whose outcome is then marked, and the run goes on where it stopped.
#[tokio::test(start_paused = true)]
async fn a_run_whose_turn_failed_is_stuck_until_it_is_retried() {
    let node = Node::new().await;
    node.start("w1", "abc").await;
    node.start("other", "ask").await;
    node.fail_the_next_turn().await;
    let failed_at = format_instant(node.test.now());

    let run = node.run("w1").await;
    assert_eq!(
        (&run["status"], &run["nextTurnAt"], &run["turnRunning"]),
        (&json!("running"), &json!(null), &json!(false))
    );
    let stuck = &run["stuck"];
    assert_eq!((&stuck["reason"], &stuck["since"]), (&json!("failed"), &json!(failed_at)), "{run}");
    assert!(stuck["error"].as_str().is_some_and(|why| why.contains("`nap`")), "{run}");
    assert_eq!(node.stuck_runs().await, ["other", "w1"]);

    let failed = stuck["message"].clone();
    let (status, sent) = node.retry("w1").await;
    assert_eq!((status, &sent["retries"]), (StatusCode::ACCEPTED, &json!(0)), "{sent}");
    assert_eq!(node.retried_by(&failed).await.as_deref(), sent["id"].as_str());
    let (status, problem) = node.retry("w1").await;
    assert_eq!((status, &problem["type"]), (StatusCode::CONFLICT, &json!("urn:cicada:problem:flow-run-conflict")));
    assert_eq!(problem["detail"], "test.work/w1 is running and goes on; only a failed or a stuck run can be retried");

    node.test.run_until_idle().await;
    let done = node.run("w1").await;
    assert_eq!((&done["status"], &done["output"], &done["retries"]), (&json!("done"), &json!("abc"), &json!(0)));
    assert_eq!((&done["stuck"], &node.stuck_runs().await[..]), (&json!(null), &["other".to_owned()][..]));
}

/// A dismissed failure is left out of a bulk retry by filter, and a retry of its run still sends it.
#[tokio::test(start_paused = true)]
async fn a_stuck_run_whose_failure_was_dismissed_goes_on_with_a_retry() {
    let node = Node::new().await;
    node.start("w1", "abc").await;
    node.fail_the_next_turn().await;
    let every = || FailureSelection::Matching(OutcomesQuery::new());
    assert_eq!(node.test.system().bulk_dismiss(every()).await.unwrap().affected, 1);
    assert_eq!(node.test.system().bulk_retry(every()).await.unwrap().affected, 0);
    assert_eq!(node.stuck_runs().await, ["w1"], "nobody moved it on");
    assert_eq!(node.retry("w1").await.0, StatusCode::ACCEPTED);
    node.test.run_until_idle().await;
    assert_eq!(node.run("w1").await["output"], "abc");
}

/// The deadline of a wait counts too: a signal still moves the run, the deadline does not.
#[tokio::test(start_paused = true)]
async fn a_run_whose_message_was_purged_or_cancelled_is_stuck() {
    let node = Node::new().await;
    node.start("purged", "abc").await;
    node.start("cancelled", "abc").await;
    node.start("waits", "ask-long").await;
    node.test.advance_time_by(5 * SECOND).await;
    let system = node.test.system();
    let (purged, cancelled) = (armed(&node.test, "purged").await, armed(&node.test, "cancelled").await);
    system.purge_mailbox(&work("purged").address().unwrap()).await.unwrap();
    system.cancel(&cancelled).await.unwrap();
    let run = node.run("purged").await;
    let since = format_instant(node.test.now());
    let gone = |reason: &str, id: &MessageId| json!({"reason": reason, "error": null, "since": since, "message": id});
    assert_eq!(run["stuck"], gone("purged", &purged));
    assert_eq!(node.run("cancelled").await["stuck"], gone("cancelled", &cancelled));
    node.test.advance_time_by(10 * SECOND).await;
    assert_eq!(node.run("waits").await["stuck"], json!(null));
    system.purge_mailbox(&work("waits").address().unwrap()).await.unwrap();
    let waits = node.run("waits").await;
    assert_eq!((&waits["waiting"], &waits["stuck"]["reason"]), (&json!("go"), &json!("purged")));
    assert_eq!(node.stuck_runs().await, ["cancelled", "purged", "waits"]);

    for key in ["purged", "cancelled"] {
        assert_eq!(node.retry(key).await.0, StatusCode::ACCEPTED);
        node.test.run_until_idle().await;
        assert_eq!(node.run(key).await["output"], "abc", "{key}");
    }
    for id in [&purged, &cancelled] {
        assert!(node.retried_by(&json!(id)).await.is_some(), "{id} is sent again");
    }

    // Past its retention nothing tells what became of the message.
    node.test.advance_time_by(48 * 3600 * SECOND).await;
    let waits = node.run("waits").await;
    assert_eq!((&waits["stuck"]["reason"], &waits["stuck"]["since"]), (&json!("unknown"), &json!(null)));
    assert_eq!(node.retry("waits").await.0, StatusCode::ACCEPTED);
    node.test.run_until_idle().await;
    assert_eq!(node.run("waits").await["status"], "done", "its deadline has passed");
}

/// The id of the one message that waits for the run `key`.
async fn armed(test: &TestActors, key: &str) -> MessageId {
    let pending = test.pending(&work(key)).await;
    assert_eq!(pending.len(), 1, "{pending:?}");
    pending[0].id.clone()
}

/// The process ended between the create of the run and its first message.
#[tokio::test(start_paused = true)]
async fn a_start_that_was_cut_off_is_stuck_and_a_retry_starts_it() {
    let node = Node::new().await;
    node.test.create(&work("w1"), &FlowRun::<Work>::initial("abc".into())).await;
    node.test.run_until_idle().await;
    let not_started = json!({"reason": "notStarted", "error": null, "since": null, "message": null});
    assert_eq!(node.run("w1").await["stuck"], not_started);
    // A signal that waits does not begin the run.
    node.test.system().pause_mailbox(&work("w1").address().unwrap()).await.unwrap();
    node.test.send(&work("w1"), FlowMsg::signal("go", "x").unwrap()).await;
    assert_eq!(node.run("w1").await["stuck"], not_started);
    node.test.system().resume_mailbox(&work("w1").address().unwrap()).await.unwrap();

    assert_eq!(node.retry("w1").await.0, StatusCode::ACCEPTED);
    assert_eq!(node.run("w1").await["stuck"], json!(null), "its first message waits");
    node.test.advance_time_by(10 * SECOND).await;
    assert_eq!(node.run("w1").await["output"], "abc");
}

impl Node {
    /// The run of the flow `test.{flow}` with the key `key`.
    async fn of(&self, flow: &str, key: &str) -> Value {
        let (status, run) = self.call("GET", &format!("/flows/test.{flow}/{key}"), None).await;
        assert_eq!(status, StatusCode::OK, "{run}");
        run
    }

    /// Moves the child `key` on, by a retry or by starting it again.
    async fn move_on(&self, key: &str, method: &str) {
        let path = format!("/flows/test.child/{key}");
        let (status, answer) = match method {
            "PUT" => self.call("PUT", &path, Some(json!({"input": "another"}))).await,
            _ => self.call("POST", &format!("{path}/retry"), None).await,
        };
        assert!(status.is_success(), "{method} {key}: {answer}");
    }
}

/// The first message of a child holds where its outcome goes. However that message ended, moving the child on sends it
/// again as it was, so the parent gets the outcome.
#[tokio::test(start_paused = true)]
async fn a_child_whose_start_was_lost_is_started_again_with_the_route_to_its_parent() {
    let node = Node::new().await;
    let system = node.test.system().clone();
    for reason in ["failed", "cancelled", "purged"] {
        for method in ["POST", "PUT"] {
            let key = format!("{reason}-{method}");
            let child = FlowRun::<Child>::named(&key);
            let address = child.address().unwrap();
            // The parent commits its request, and the child's first message meets its end.
            let input = Some(json!({"input": key}));
            assert_eq!(node.call("PUT", &format!("/flows/test.parent/{key}"), input).await.0, StatusCode::CREATED);
            while node.test.pending_at(&address).await.is_empty() {
                assert_eq!(system.run_due_turns(1).await.unwrap(), 1, "the parent starts its child");
            }
            let start = node.test.pending(&child).await.remove(0);
            match reason {
                "cancelled" => drop(system.cancel(&start.id).await.unwrap()),
                "purged" => drop(system.purge_mailbox(&address).await.unwrap()),
                _ => UNREADABLE.set(true),
            }
            node.test.run_until_idle().await;
            UNREADABLE.set(false);

            let stuck = node.of("child", &key).await["stuck"].clone();
            assert_eq!((&stuck["reason"], &stuck["message"]), (&json!(reason), &json!(start.id)), "{stuck}");
            assert_eq!(stuck["since"], json!(format_instant(node.test.now())));
            assert_eq!(stuck["error"].as_str().is_some_and(|why| why.contains("no such build")), reason == "failed");
            assert_eq!(node.of("parent", &key).await["waiting"], "child-ended");

            node.move_on(&key, method).await;
            assert!(node.retried_by(&json!(start.id)).await.is_some(), "{key}");
            node.test.run_until_idle().await;
            let parent = node.of("parent", &key).await;
            assert_eq!((&parent["status"], &parent["output"]), (&json!("done"), &json!("built")), "{key}: {parent}");
        }
    }
}

/// Past the retention of that first message nothing tells the child its caller any more: a retry runs it, and the
/// parent waits. A `Start` that names the parent and its request ends the parent, before the child ended and after.
#[tokio::test(start_paused = true)]
async fn a_child_whose_start_is_no_longer_kept_answers_once_a_start_names_its_parent_again() {
    let node = Node::new().await;
    let system = node.test.system().clone();
    for retried in [false, true] {
        let key = format!("retried-{retried}");
        let child = FlowRun::<Child>::named(&key);
        let address = child.address().unwrap();
        let input = Some(json!({"input": key}));
        assert_eq!(node.call("PUT", &format!("/flows/test.parent/{key}"), input).await.0, StatusCode::CREATED);
        while node.test.pending_at(&address).await.is_empty() {
            assert_eq!(system.run_due_turns(1).await.unwrap(), 1, "the parent starts its child");
        }
        system.purge_mailbox(&address).await.unwrap();
        node.test.advance_time_by(48 * 3600 * SECOND).await;
        assert_eq!(node.of("child", &key).await["stuck"]["reason"], "notStarted");
        if retried {
            node.move_on(&key, "POST").await;
            node.test.run_until_idle().await;
            assert_eq!(node.of("child", &key).await["status"], "done");
        }
        let (_, parent) = node.call("GET", &format!("/flows/test.parent/{key}?include=steps"), None).await;
        assert_eq!((&parent["waiting"], &parent["stuck"]), (&json!("child-ended"), &json!(null)), "{parent}");

        let request = parent["steps"].as_array().unwrap().iter().find(|step| step["id"] == "child").unwrap();
        assert_eq!((&request["kind"], &request["to"]), (&json!("request"), &json!(address)));
        let start = json!({"reply": {"run": parent["run"], "request": request["message"]}});
        let sent = node.test.send_raw(&address, "Start", start, SendOptions::new()).await;
        assert!(matches!(sent, SendResult::Accepted(_)), "{sent:?}");
        node.test.run_until_idle().await;
        let parent = node.of("parent", &key).await;
        assert_eq!((&parent["status"], &parent["output"]), (&json!("done"), &json!("built")), "{key}: {parent}");
    }
}

/// The copy that a retry sent can fail too: the run then tells and retries the newest, and no failure stays open.
#[tokio::test(start_paused = true)]
async fn a_retry_that_fails_again_is_the_one_to_retry() {
    let node = Node::new().await;
    node.call("PUT", "/flows/test.child/c1", Some(json!({"input": "abc"}))).await;
    UNREADABLE.set(true);
    node.test.run_until_idle().await;
    let mut failed = Vec::new();
    for _ in 0..3 {
        node.test.advance_time_by(SECOND).await;
        let stuck = node.of("child", "c1").await["stuck"].clone();
        assert_eq!(stuck["reason"], "failed");
        assert!(!failed.contains(&stuck["message"]), "the newest of {failed:?}");
        failed.push(stuck["message"].clone());
        let (status, sent) = node.call("POST", "/flows/test.child/c1/retry", None).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(node.retried_by(&stuck["message"]).await.as_deref(), sent["id"].as_str());
        node.test.run_until_idle().await;
        let again = node.of("child", "c1").await["stuck"].clone();
        assert_eq!((&again["message"], &again["since"]), (&sent["id"], &json!(format_instant(node.test.now()))));
    }
    UNREADABLE.set(false);
    node.move_on("c1", "POST").await;
    node.test.run_until_idle().await;
    assert_eq!(node.of("child", "c1").await["output"], "abc");
    let open = node.test.failures().await.into_iter().filter(|failure| failure.retried_by.is_none()).count();
    assert_eq!(open, 0);
}

/// A later turn, too: its first failure is not the last word.
#[tokio::test(start_paused = true)]
async fn a_later_turn_that_fails_again_is_the_one_to_retry() {
    let node = Node::new().await;
    node.start("w1", "abc").await;
    node.fail_the_next_turn().await;
    let first = node.run("w1").await["stuck"]["message"].clone();
    assert_eq!(node.retry("w1").await.0, StatusCode::ACCEPTED);
    node.fail_the_next_turn().await;
    let stuck = node.run("w1").await["stuck"].clone();
    assert_eq!(stuck["reason"], "failed");
    assert_ne!(stuck["message"], first, "the copy armed the next turn, which failed");
    assert_eq!(node.retry("w1").await.0, StatusCode::ACCEPTED);
    node.test.run_until_idle().await;
    assert_eq!(node.run("w1").await["output"], "abc");
    assert!(node.retried_by(&first).await.is_some() && node.retried_by(&stuck["message"]).await.is_some());
}

/// The state of a run is text that a worker may write: what it names is no way to the message of another actor.
#[tokio::test(start_paused = true)]
async fn a_state_that_names_the_message_of_another_run_neither_shows_nor_sends_it() {
    let node = Node::new().await;
    node.start("victim", "abc").await;
    node.fail_the_next_turn().await;
    let foreign = node.run("victim").await["stuck"]["message"].clone();
    let state = json!({"input": "abc", "status": "running", "armed": foreign});
    let address = work("x").address().unwrap();
    let created = node.test.system().create_actor_with(&address, state, CreateOptions::new()).await.unwrap();
    assert!(matches!(created, CreateActorResult::Created), "{created:?}");

    let unknown = json!({"reason": "unknown", "error": null, "since": null, "message": foreign});
    node.test.run_until_idle().await;
    assert_eq!(node.run("x").await["stuck"], unknown);
    let (status, sent) = node.retry("x").await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(node.retried_by(&foreign).await, None);
    assert!(node.test.pending(&work("victim")).await.is_empty());
    let own = node.test.pending(&work("x")).await;
    assert_eq!((own.len(), Some(own[0].id.as_str())), (1, sent["id"].as_str()));
    assert_eq!(own[0].message_type, "Continue");
}

/// Of the retries at one moment one sends the message; the others see that it is marked, or that the run goes on.
#[tokio::test(start_paused = true)]
async fn of_the_retries_at_one_moment_one_is_accepted() {
    let node = Node::new().await;
    node.start("w1", "abc").await;
    node.fail_the_next_turn().await;
    let answers = futures::future::join_all((0..6).map(|_| node.retry("w1"))).await;
    let accepted = answers.iter().filter(|(status, _)| *status == StatusCode::ACCEPTED).count();
    assert_eq!((accepted, node.test.pending(&work("w1")).await.len()), (1, 1), "{answers:?}");
    for (status, problem) in answers.iter().filter(|(status, _)| *status != StatusCode::ACCEPTED) {
        assert_eq!((*status, &problem["type"]), (StatusCode::CONFLICT, &json!("urn:cicada:problem:flow-run-conflict")));
    }
}

/// A run that is cancelling ignores a `Cancel`, so one that waits moves nothing on.
#[tokio::test(start_paused = true)]
async fn a_cancel_that_waits_moves_a_running_run_on_and_no_cancelling_one() {
    let node = Node::new().await;
    let system = node.test.system().clone();
    let running = json!({"input": "abc", "status": "running", "armed": "gone"});
    let cancelling = json!({"input": "abc", "status": "cancelling", "armed": "gone"});
    for (key, state) in [("running", running), ("cancelling", cancelling)] {
        let address = work(key).address().unwrap();
        let created = system.create_actor_with(&address, state, CreateOptions::new()).await.unwrap();
        assert!(matches!(created, CreateActorResult::Created), "{created:?}");
        assert!(system.pause_mailbox(&address).await.unwrap());
        assert_eq!(node.call("POST", &format!("/flows/test.work/{key}/cancel"), None).await.0, StatusCode::ACCEPTED);
    }
    node.test.run_until_idle().await;
    assert_eq!(node.run("running").await["stuck"], json!(null));
    assert_eq!(node.run("cancelling").await["stuck"]["reason"], "unknown");
}

/// Between two turns, in a sleep, in a wait without a deadline, and once it was retried while its mailbox is paused.
#[tokio::test(start_paused = true)]
async fn a_run_that_goes_on_is_not_stuck() {
    let node = Node::new().await;
    let body = Some(json!({"input": "ask"}));
    node.call("PUT", "/flows/test.work/w1", body).await;
    let (_, queued) = node.call("GET", "/flows/test.work/w1", None).await;
    assert_eq!((&queued["stuck"], &queued["nextTurnAt"]), (&json!(null), &json!(format_instant(node.test.now()))));

    node.test.run_until_idle().await;
    let asleep = node.run("w1").await;
    let wakes = format_instant(node.test.now() + 10 * SECOND);
    assert_eq!((&asleep["stuck"], &asleep["waiting"]), (&json!(null), &json!(null)));
    assert_eq!(asleep["nextTurnAt"], json!(wakes), "the end of the sleep");

    let address = work("w1").address().unwrap();
    let system = node.test.system();
    assert!(system.pause_mailbox(&address).await.unwrap());
    node.test.advance_time_by(10 * SECOND).await;
    let paused = node.run("w1").await;
    assert_eq!(
        (&paused["stuck"], &paused["paused"], &paused["nextTurnAt"]),
        (&json!(null), &json!(true), &json!(wakes))
    );
    system.purge_mailbox(&address).await.unwrap();
    assert_eq!(node.run("w1").await["stuck"]["reason"], "purged");
    assert_eq!(node.retry("w1").await.0, StatusCode::ACCEPTED);
    let retried = node.run("w1").await;
    assert_eq!((&retried["stuck"], &retried["paused"]), (&json!(null), &json!(true)), "the mailbox holds its message");
    system.resume_mailbox(&address).await.unwrap();

    node.test.run_until_idle().await;
    let waits = node.run("w1").await;
    assert_eq!((&waits["waiting"], &waits["stuck"], &waits["nextTurnAt"]), (&json!("go"), &json!(null), &json!(null)));
    assert!(node.stuck_runs().await.is_empty());
}

/// A step that is tried again says how often it failed, with what, and when the next attempt is due.
#[tokio::test(start_paused = true)]
async fn a_run_tells_the_failures_of_the_step_it_is_at() {
    let node = Node::new().await;
    node.start("w1", "flaky").await;
    node.test.advance_time_by(10 * SECOND).await;
    let run = node.run("w1").await;
    assert_eq!((&run["failures"], &run["stuck"]), (&json!(1), &json!(null)), "{run}");
    assert!(run["lastError"].as_str().unwrap().contains("no mail server"), "{run}");
    assert!(run["nextTurnAt"].as_str().unwrap() > format_instant(node.test.now()).as_str(), "{run}");
    node.test.advance_time_by(3600 * SECOND).await;
    let done = node.run("w1").await;
    assert_eq!((&done["status"], &done["failures"], &done["lastError"]), (&json!("done"), &json!(0), &json!(null)));
}

/// The first turn of a run commits nothing when its first step fails, yet it tells the failures.
#[tokio::test(start_paused = true)]
async fn a_run_tells_the_failures_of_its_first_step() {
    let node = Node::new().await;
    node.call("PUT", "/flows/test.down/d1", Some(json!({"input": null}))).await;
    node.test.run_until_idle().await;
    let run = node.of("down", "d1").await;
    assert_eq!((&run["failures"], &run["stuck"]), (&json!(1), &json!(null)), "{run}");
    assert!(run["lastError"].as_str().unwrap().contains("no mail server"), "{run}");
}

/// The list knows only from the store which runs are stuck: a page looks through the active runs and stops at its
/// limit.
#[tokio::test(start_paused = true)]
async fn the_pages_of_the_stuck_runs_hold_each_once() {
    let node = Node::new().await;
    for key in ["a", "b", "c", "d", "e"] {
        node.start(key, "ask").await;
        node.test.advance_time_by(SECOND).await;
    }
    for key in ["a", "c", "e"] {
        node.test.system().purge_mailbox(&work(key).address().unwrap()).await.unwrap();
    }
    let (_, first) = node.call("GET", "/flows?stuck=true&limit=2", None).await;
    assert_eq!(keys(&first), ["e", "c"]);
    let cursor: String = first["next"].as_str().unwrap().bytes().map(|b| format!("%{b:02X}")).collect();
    let (_, second) = node.call("GET", &format!("/flows?stuck=true&limit=2&cursor={cursor}"), None).await;
    assert_eq!((keys(&second), &second["next"]), (vec!["a".to_owned()], &json!(null)));
    assert_eq!(node.call("GET", "/flows?stuck=yes", None).await.0, StatusCode::BAD_REQUEST);
    for name in ["endedSince", "endedUntil"] {
        let both = node.call("GET", &format!("/flows?stuck=true&{name}=2026-01-01T00:00:00Z"), None).await;
        assert_eq!(both.0, StatusCode::BAD_REQUEST, "a stuck run has not ended");
        assert!(both.1["detail"].as_str().unwrap().contains(name), "{both:?}");
    }
    let (_, all) = node.call("GET", "/flows?stuck=false", None).await;
    assert_eq!(keys(&all).len(), 5);
}

/// The labels of a start find the run; a run that exists keeps its own.
#[tokio::test(start_paused = true)]
async fn a_run_is_started_with_labels() {
    let node = Node::new().await;
    let start = async |labels: Value| {
        node.call("PUT", "/flows/test.work/w1", Some(json!({"input": "abc", "labels": labels}))).await
    };
    let (status, problem) = start(json!({"Team": "core"})).await;
    assert_eq!((status, &problem["type"]), (StatusCode::BAD_REQUEST, &json!("urn:cicada:problem:bad-request")));
    assert!(!node.test.exists(&work("w1")).await);
    assert_eq!(start(json!({"team": "core"})).await.0, StatusCode::CREATED);
    assert_eq!(start(json!({"team": "web"})).await.0, StatusCode::OK);
    node.test.run_until_idle().await;
    assert_eq!(node.run("w1").await["labels"], json!({"team": "core"}));
    let (_, found) = node.call("GET", "/flows?label=team%3Dcore", None).await;
    assert_eq!(found["items"][0]["key"], "w1");
}
