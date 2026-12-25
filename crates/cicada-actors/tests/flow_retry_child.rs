//! A failed run whose child run failed (ADR 0113), on virtual time with `TestActors`: one retry of the parent goes on
//! in the child, for each state the child can be in by then, for several children and for a child of a child.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::prelude::*;
use cicada::store::OutcomeStatus;
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowHandle, FlowMsg, FlowOutcome, FlowReply, FlowRun, FlowState, FlowStatus,
    JournalEntry, Request, Step, Target, Waited,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const SECOND: Duration = Duration::from_secs(1);
const HOUR: Duration = Duration::from_secs(3600);

/// One thing a run does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
enum Op {
    /// A step whose error is passed on.
    Step(String),
    /// Requests the child run of this key, which a cancel of this run cancels.
    Child(String, Plan),
    /// Requests the run of this key, which is on its own.
    Loose(String, Plan),
    /// Waits for the end of that child.
    Wait(String),
    /// Waits for the ends of these children.
    All(Vec<String>),
    /// Waits for the end of the first of these children.
    First(Vec<String>),
    /// Waits an hour for the ends of these children.
    Hour(Vec<String>),
    /// Fails in the flow's own words with the reason of the first child that is not done.
    Check,
    /// Waits for a signal.
    Signal(String),
}

/// What a run does, and the ids of the steps of its cleanup.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Plan {
    ops: Vec<Op>,
    cleanup: Vec<String>,
}

/// The services the steps call: which ids fail, and the key of every call.
#[derive(Debug, Clone, Default)]
struct World {
    broken: Arc<Mutex<BTreeSet<String>>>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl World {
    fn broken(ids: &[&str]) -> Self {
        let world = Self::default();
        world.broken.lock().unwrap().extend(ids.iter().map(|id| (*id).to_owned()));
        world
    }

    fn fix(&self) {
        self.broken.lock().unwrap().clear();
    }

    /// The keys called since the last look, without the type, in order.
    fn called(&self) -> Vec<String> {
        let calls = std::mem::take(&mut *self.calls.lock().unwrap());
        calls.into_iter().map(|key| key.strip_prefix("test.tree/").unwrap().to_owned()).collect()
    }

    fn call(&self, id: &str, key: String) -> Result<String, HandlerError> {
        self.calls.lock().unwrap().push(key);
        if self.broken.lock().unwrap().contains(id) {
            return Err(HandlerError::permanent(format!("{id} is broken")));
        }
        Ok(format!("r-{id}"))
    }
}

struct Tree(World);

type End = FlowOutcome<String>;

impl Flow for Tree {
    const TYPE: &'static str = "test.tree";
    type Input = Plan;
    type Output = String;

    async fn run(&self, step: &mut Step, plan: Plan) -> Result<String, HandlerError> {
        let mut asked: HashMap<String, Request<End>> = HashMap::new();
        let mut ends: Vec<End> = Vec::new();
        let mut last = String::new();
        for op in plan.ops {
            let of = |keys: &[String]| keys.iter().map(|key| asked[key].clone()).collect::<Vec<_>>();
            match op {
                Op::Step(id) => last = step.run(&id, |key| async { self.0.call(&id, key) }).await?,
                Op::Child(key, plan) => {
                    let initial = FlowRun::<Tree>::initial(plan);
                    let run = tree(&key);
                    let child = Target::child(&run, &initial).on_cancel(FlowMsg::Cancel);
                    asked.insert(key.clone(), step.request_flow::<Tree>(&key, child).await?);
                }
                Op::Loose(key, plan) => {
                    let initial = FlowRun::<Tree>::initial(plan);
                    let run = tree(&key);
                    let ask = step.request_flow::<Tree>(&key, Target::create(&run, &initial)).await?;
                    asked.insert(key, ask);
                }
                Op::Wait(key) => ends.push(step.wait(&format!("{key}:end"), &asked[&key]).await?),
                Op::All(keys) => ends.extend(step.wait_all("all", &of(&keys)).await?),
                Op::First(keys) => ends.push(step.wait_first("first", &of(&keys)).await?.1),
                Op::Hour(keys) => {
                    for end in step.wait_all_timeout("hour", &of(&keys), HOUR).await? {
                        match end {
                            Waited::Received(end) => ends.push(end),
                            Waited::TimedOut => return Err(HandlerError::permanent("too late")),
                        }
                    }
                }
                Op::Check => {
                    for end in &ends {
                        match end {
                            FlowOutcome::FlowDone { output, .. } => last.clone_from(output),
                            FlowOutcome::FlowFailed { reason, .. } => {
                                return Err(HandlerError::permanent(format!("no way: {reason}")));
                            }
                            FlowOutcome::FlowCancelled { run } => {
                                return Err(HandlerError::permanent(format!("{run} was cancelled")));
                            }
                        }
                    }
                }
                Op::Signal(name) => last = step.signal(&name).await?,
            }
        }
        Ok(last)
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, plan: Plan) -> HandlerResult {
        for id in plan.cleanup {
            cleanup.run(&id, |key| async { self.0.call(&id, key) }).await?;
        }
        Ok(())
    }
}

fn tree(key: &str) -> FlowRun<Tree> {
    FlowRun::named(key)
}

fn step(id: &str) -> Op {
    Op::Step(id.to_owned())
}

fn wait(key: &str) -> Op {
    Op::Wait(key.to_owned())
}

fn child(key: &str, ops: impl IntoIterator<Item = Op>) -> Op {
    Op::Child(key.to_owned(), plan(ops))
}

fn plan(ops: impl IntoIterator<Item = Op>) -> Plan {
    Plan { ops: ops.into_iter().collect(), cleanup: Vec::new() }
}

fn keys(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|key| (*key).to_owned()).collect()
}

async fn node(world: &World) -> TestActors {
    let trees = FlowActor::new(Tree(world.clone()));
    TestActors::builder().with(|node| node.host(trees)).build().await.unwrap()
}

async fn state(test: &TestActors, key: &str) -> FlowState<Plan, String> {
    test.state(&tree(key)).await
}

fn ids(journal: &[JournalEntry]) -> Vec<&str> {
    journal.iter().map(JournalEntry::id).collect()
}

/// Starts the run `p` of `ops` and drives it to its end, which is a failure for `reason`.
async fn failed<'a>(test: &'a TestActors, ops: impl IntoIterator<Item = Op>, reason: &str) -> FlowHandle<'a, Tree> {
    let run = tree("p").start(test.system(), plan(ops)).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(why(&run).await, reason);
    run
}

/// Why the run failed.
async fn why(run: &FlowHandle<'_, Tree>) -> String {
    match run.result(SECOND).await.unwrap() {
        FlowOutcome::FlowFailed { reason, .. } => reason,
        end => panic!("not failed: {end:?}"),
    }
}

/// Retries the failed run, drives it, and gives the output it is done with.
async fn retried(test: &TestActors, run: &FlowHandle<'_, Tree>) -> String {
    run.retry().await.unwrap();
    test.run_until_idle().await;
    output(run).await
}

async fn output(run: &FlowHandle<'_, Tree>) -> String {
    match run.result(SECOND).await.unwrap() {
        FlowOutcome::FlowDone { output, .. } => output,
        end => panic!("not done: {end:?}"),
    }
}

/// The parent of most tests: a step, a child of three steps that fails at `ship`, its wait, and a last step.
fn parent(cleanup: &[&str]) -> [Op; 5] {
    let ship = Plan { ops: vec![step("pack"), step("ship"), step("mail")], cleanup: keys(cleanup) };
    [step("charge"), Op::Child("c".into(), ship), wait("c"), Op::Check, step("thank")]
}

/// One retry of the parent goes on at the step of the child that failed. Every step that had worked is called once.
#[tokio::test(start_paused = true)]
async fn one_retry_goes_on_at_the_step_of_the_child_that_failed() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let run = failed(&test, parent(&[]), "no way: ship is broken").await;
    let before = state(&test, "p").await;
    assert_eq!((before.failed_step.as_deref(), before.main_failed), (Some("c:end"), true), "the wait is the failure");

    world.fix();
    test.advance_time_by(HOUR).await;
    assert_eq!(retried(&test, &run).await, "r-thank");
    assert_eq!(world.called(), ["p/charge", "c/pack", "c/ship", "c/ship", "c/mail", "p/thank"]);
    for (key, journal) in [("p", &["charge", "c", "c:end", "thank"][..]), ("c", &["pack", "ship", "mail"])] {
        let state = state(&test, key).await;
        assert_eq!((state.status, state.retries, ids(&state.journal)), (FlowStatus::Done, 1, journal.to_vec()));
    }
    let wire = test.state_json(&tree("p")).await.unwrap();
    assert_eq!(wire["replies"][0]["value"]["type"], "FlowDone", "one reply to one request");
    assert_eq!(wire["replies"].as_array().unwrap().len(), 1);
}

/// A child that failed because its own child failed goes on in there, by the same retry of the parent.
#[tokio::test(start_paused = true)]
async fn one_retry_reaches_the_child_of_a_child() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let middle =
        child("m", [step("plan"), child("l", [step("pack"), step("ship")]), wait("l"), Op::Check, step("tidy")]);
    let ops = [step("charge"), middle, wait("m"), Op::Check, step("thank")];
    let run = failed(&test, ops, "no way: no way: ship is broken").await;
    assert_eq!(world.called(), ["p/charge", "m/plan", "l/pack", "l/ship"]);
    // It may fail again, and then a second retry goes the same way.
    run.retry().await.unwrap();
    test.run_until_idle().await;
    assert_eq!(why(&run).await, "no way: no way: ship is broken");
    assert_eq!(world.called(), ["l/ship"]);
    world.fix();
    assert_eq!(retried(&test, &run).await, "r-thank");
    assert_eq!(world.called(), ["l/ship", "m/tidy", "p/thank"]);
    for key in ["p", "m", "l"] {
        assert_eq!(state(&test, key).await.retries, 2, "{key}");
    }
}

/// A child that cannot be retried says so: the parent fails again, and its reason names the child and says why.
#[tokio::test(start_paused = true)]
async fn a_child_that_cannot_be_retried_fails_the_parent_with_the_reason() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let run = failed(&test, parent(&["undo"]), "no way: ship is broken").await;
    world.fix();
    world.called();
    let child = test.state_json(&tree("c")).await;
    for retries in 1..=2 {
        run.retry().await.unwrap();
        test.run_until_idle().await;
        assert_eq!(
            why(&run).await,
            "no way: test.tree/c cannot be retried: its cleanup ran (`undo`) and may have undone earlier steps; start \
             a new run under another key; it failed with: ship is broken"
        );
        assert_eq!(state(&test, "p").await.retries, retries);
    }
    assert_eq!(world.called(), [""; 0]);
    assert_eq!(test.state_json(&tree("c")).await, child, "the child is as it was");
}

/// The same from a child of a child: the refusal goes up the whole tree.
#[tokio::test(start_paused = true)]
async fn the_refusal_of_a_child_of_a_child_reaches_the_parent() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let low = Op::Child("l".into(), Plan { ops: vec![step("ship")], cleanup: keys(&["undo"]) });
    let ops = [child("m", [low, wait("l"), Op::Check]), wait("m"), Op::Check];
    let run = failed(&test, ops, "no way: no way: ship is broken").await;
    run.retry().await.unwrap();
    test.run_until_idle().await;
    let why = why(&run).await;
    assert!(why.starts_with("no way: no way: test.tree/l cannot be retried: its cleanup ran (`undo`)"), "{why}");
}

/// Somebody retried the child by hand first: the parent gets the end of that, also when the child is done already.
#[tokio::test(start_paused = true)]
async fn a_child_that_was_retried_by_hand_answers_with_its_new_end() {
    for ended in [false, true] {
        let world = World::broken(&["ship"]);
        let test = node(&world).await;
        let ops = [child("c", [step("ship"), Op::Signal("go".into())]), wait("c"), Op::Check];
        let run = failed(&test, ops, "no way: ship is broken").await;
        world.fix();
        let child = tree("c").handle(test.system());
        child.retry().await.unwrap();
        if ended {
            child.signal("go", "now").await.unwrap();
        }
        test.run_until_idle().await;
        assert_eq!(child.status().await.unwrap(), if ended { FlowStatus::Done } else { FlowStatus::Running });
        assert_eq!(run.status().await.unwrap(), FlowStatus::Failed, "its wait was decided");

        run.retry().await.unwrap();
        test.run_until_idle().await;
        if !ended {
            assert_eq!(run.status().await.unwrap(), FlowStatus::Running);
            child.signal("go", "now").await.unwrap();
            test.run_until_idle().await;
        }
        assert_eq!(output(&run).await, "now");
        assert_eq!(world.called(), ["c/ship", "c/ship"], "once by hand, and not again");
        assert_eq!(state(&test, "c").await.retries, 1);
    }
}

/// A child that was cancelled after a retry by hand answers that; one that was cancelled in the first place is no
/// failure, so the parent keeps its journal and ends the same way.
#[tokio::test(start_paused = true)]
async fn a_cancelled_child_stays_cancelled() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let ops = [child("c", [step("ship"), Op::Signal("go".into())]), wait("c"), Op::Check];
    let run = failed(&test, ops, "no way: ship is broken").await;
    world.fix();
    let child = tree("c").handle(test.system());
    child.retry().await.unwrap();
    test.run_until_idle().await;
    child.cancel().await.unwrap();
    test.run_until_idle().await;
    for _ in 0..2 {
        run.retry().await.unwrap();
        test.run_until_idle().await;
        assert_eq!(why(&run).await, "test.tree/c was cancelled");
        let state = state(&test, "p").await;
        assert_eq!((state.failed_step, ids(&state.journal)), (None, vec!["c", "c:end"]));
    }
    assert_eq!(state(&test, "c").await.status, FlowStatus::Cancelled);
}

/// A child, or a child of a child, that was deleted meanwhile is created again from the same input and starts at its
/// first step, with the keys it had.
#[tokio::test(start_paused = true)]
async fn a_deleted_child_starts_again() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let middle = child("m", [step("plan"), child("l", [step("pack"), step("ship")]), wait("l"), Op::Check]);
    let run = failed(&test, [middle, wait("m"), Op::Check], "no way: no way: ship is broken").await;
    world.fix();
    world.called();
    test.system().delete_actor(&tree("l").address().unwrap()).await.unwrap();
    assert_eq!(retried(&test, &run).await, "r-ship");
    assert_eq!(world.called(), ["l/pack", "l/ship"]);
    let low = state(&test, "l").await;
    assert_eq!((low.status, low.retries, low.replied), (FlowStatus::Done, 0, true));
}

/// Of the children of a join only those that failed run again; the ends of the others stay.
#[tokio::test(start_paused = true)]
async fn only_the_children_that_failed_run_again() {
    let of = |id: &str| child(id, [step(&format!("pack-{id}")), step(&format!("ship-{id}"))]);
    let world = World::broken(&["ship-b", "ship-d"]);
    let test = node(&world).await;
    let ops = [of("a"), of("b"), of("c"), of("d"), Op::All(keys(&["a", "b", "c", "d"])), Op::Check];
    let run = failed(&test, ops, "no way: ship-b is broken").await;
    world.fix();
    world.called();
    assert_eq!(retried(&test, &run).await, "r-ship-d", "the end of the last child");
    let mut called = world.called();
    called.sort();
    assert_eq!(called, ["b/ship-b", "d/ship-d"]);
}

/// One wait per child: the waits after the failed one are dropped with it, and their replies close them again. A child
/// that failed before the parent reached its wait runs again too, so one retry is enough.
#[tokio::test(start_paused = true)]
async fn children_with_a_wait_each_need_one_retry() {
    let of = |id: &str| child(id, [step(&format!("ship-{id}"))]);
    for check_first in [false, true] {
        let world = World::broken(&["ship-a", "ship-c"]);
        let test = node(&world).await;
        let check = || check_first.then_some(Op::Check);
        let ops = [of("a"), of("b"), of("c"), Op::Signal("go".into()), wait("a")];
        let ops = ops.into_iter().chain(check()).chain([wait("b")]).chain(check()).chain([wait("c"), Op::Check]);
        let run = tree("p").start(test.system(), plan(ops)).await.unwrap();
        test.run_until_idle().await;
        run.signal("go", "now").await.unwrap();
        test.run_until_idle().await;
        assert_eq!(why(&run).await, "no way: ship-a is broken");
        assert_eq!(state(&test, "p").await.failed_step.as_deref(), Some("a:end"));
        world.fix();
        world.called();
        assert_eq!(retried(&test, &run).await, "r-ship-c");
        let mut called = world.called();
        called.sort();
        assert_eq!(called, ["a/ship-a", "c/ship-c"]);
    }
}

/// The end of a slower child that comes while the parent is failed is kept for the wait that the retry opens again: a
/// first join takes it, and a join that timed out has it.
#[tokio::test(start_paused = true)]
async fn a_late_end_of_another_child_is_there_after_the_retry() {
    for first in [true, false] {
        let world = World::broken(&["ship"]);
        let test = node(&world).await;
        let join = if first { Op::First(keys(&["a", "b"])) } else { Op::Hour(keys(&["a", "b"])) };
        let loose = |key: &str, op: Op| Op::Loose(key.to_owned(), plan([op]));
        let ops = [loose("a", step("ship")), loose("b", Op::Signal("go".into())), join, Op::Check];
        let run = tree("p").start(test.system(), plan(ops)).await.unwrap();
        test.run_until_idle().await;
        test.advance_time_by(HOUR).await;
        assert_eq!(why(&run).await, if first { "no way: ship is broken" } else { "too late" });
        tree("b").handle(test.system()).signal("go", "slow").await.unwrap();
        test.run_until_idle().await;
        assert_eq!(state(&test, "p").await.replies.len(), 2);
        world.fix();
        world.called();
        assert_eq!(retried(&test, &run).await, "slow");
        assert_eq!(world.called(), ["a/ship"]);
    }
}

/// A flow that did something after the failed wait keeps its journal and ends the same way: the child is left alone.
#[tokio::test(start_paused = true)]
async fn work_after_the_failed_wait_leaves_the_child_alone() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let ops = [child("c", [step("ship")]), wait("c"), step("refund"), Op::Check];
    let run = failed(&test, ops, "no way: ship is broken").await;
    assert_eq!(state(&test, "p").await.failed_step, None);
    world.fix();
    world.called();
    let child = test.state_json(&tree("c")).await;
    run.retry().await.unwrap();
    test.run_until_idle().await;
    assert_eq!(why(&run).await, "no way: ship is broken");
    assert_eq!(world.called(), [""; 0]);
    assert_eq!(test.state_json(&tree("c")).await, child);
}

/// A step that failed while the child runs: the retry calls the step again, and a child that failed meanwhile too.
#[tokio::test(start_paused = true)]
async fn a_child_that_failed_beside_a_failed_step_runs_again() {
    let world = World::broken(&["ship", "print"]);
    let test = node(&world).await;
    let ops = [child("c", [step("ship")]), Op::Signal("go".into()), step("print"), wait("c"), Op::Check];
    let run = tree("p").start(test.system(), plan(ops)).await.unwrap();
    test.run_until_idle().await;
    run.signal("go", "now").await.unwrap();
    test.run_until_idle().await;
    assert_eq!(why(&run).await, "print is broken");
    world.fix();
    world.called();
    assert_eq!(retried(&test, &run).await, "r-ship");
    let mut called = world.called();
    called.sort();
    assert_eq!(called, ["c/ship", "p/print"]);
}

/// A cancel right after the retry, before the child was asked: that has ended, so the cleanup does not wait for it.
#[tokio::test(start_paused = true)]
async fn a_cancel_before_the_child_is_asked_again_ends_the_parent() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let run = failed(&test, parent(&[]), "no way: ship is broken").await;
    world.called();
    run.retry().await.unwrap();
    run.cancel().await.unwrap();
    test.system().run_due_turns(1).await.unwrap();
    let marked = state(&test, "p").await;
    assert!(matches!(&marked.replies[..], [FlowReply { retry: true, .. }]), "{:?}", marked.replies);
    test.run_until_idle().await;
    assert!(matches!(run.result(SECOND).await.unwrap(), FlowOutcome::FlowCancelled { .. }));
    assert_eq!(world.called(), [""; 0]);
}

/// A cancel while the child runs again goes down to it, as before the retry.
#[tokio::test(start_paused = true)]
async fn a_cancel_after_the_retry_stops_the_child() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let ops = [child("c", [step("ship"), Op::Signal("go".into())]), wait("c"), Op::Check];
    let run = failed(&test, ops, "no way: ship is broken").await;
    world.fix();
    run.retry().await.unwrap();
    test.run_until_idle().await;
    assert_eq!(state(&test, "c").await.status, FlowStatus::Running);
    run.cancel().await.unwrap();
    test.run_until_idle().await;
    assert!(matches!(run.result(SECOND).await.unwrap(), FlowOutcome::FlowCancelled { .. }));
    assert_eq!(state(&test, "c").await.status, FlowStatus::Cancelled);
}

/// Only the caller of a run gets an answer to a `Retry` that the run refuses: anybody else's message fails, and the
/// caller hears nothing.
#[tokio::test(start_paused = true)]
async fn a_retry_from_somebody_else_is_refused_as_before() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    failed(&test, parent(&["undo"]), "no way: ship is broken").await;
    let before = (test.state_json(&tree("c")).await, test.state_json(&tree("p")).await);
    let retry = test.send(&tree("c"), FlowMsg::Retry).await;
    test.run_until_idle().await;
    let outcome = test.outcome(&retry).await.unwrap();
    assert_eq!(outcome.status, OutcomeStatus::Failed);
    assert!(outcome.error.unwrap().contains("test.tree/c cannot be retried"));
    assert_eq!((test.state_json(&tree("c")).await, test.state_json(&tree("p")).await), before);
}

/// A parent that failed on an earlier release did not save where a retry goes back to; its journal tells.
#[tokio::test(start_paused = true)]
async fn a_parent_that_failed_on_an_older_release_reaches_its_child() {
    let world = World::default();
    let test = node(&world).await;
    let ship = plan([step("pack"), step("ship")]);
    let parent: FlowState<Plan, String> = serde_json::from_value(json!({
        "input": plan([Op::Loose("c".into(), ship.clone()), wait("c"), Op::Check]),
        "status": "failed", "failure": "no way: ship is broken",
        "journal": [
            {"kind": "send", "id": "c", "to": "test.tree/c", "message": "m1", "create": "independent",
             "reply": true},
            {"kind": "wait", "id": "c:end", "requests": ["m1"], "mode": "all", "outcome": "received",
             "received": ["m1"]}],
        "replies": [
            {"request": "m1", "value": {"type": "FlowFailed", "run": "test.tree/c", "reason": "ship is broken"}}]}))
    .unwrap();
    let child: FlowState<Plan, String> = serde_json::from_value(json!({
        "input": ship, "status": "failed", "failure": "ship is broken",
        "journal": [{"kind": "step", "id": "pack", "result": "r-pack"}],
        "reply": {"run": "test.tree/p", "request": "m1"}, "replied": true}))
    .unwrap();
    test.create(&tree("p"), &parent).await;
    test.create(&tree("c"), &child).await;
    let run = tree("p").handle(test.system());
    assert_eq!(retried(&test, &run).await, "r-ship");
    assert_eq!(world.called(), ["c/ship"]);
}

/// The mark of a reply is on the wire only while the child is to be asked again.
#[test]
fn the_mark_of_a_reply_is_written_only_when_set() {
    let kept: FlowReply = serde_json::from_value(json!({"request": "m1", "value": null})).unwrap();
    assert!(!kept.retry);
    assert_eq!(serde_json::to_value(&kept).unwrap(), json!({"request": "m1", "value": Value::Null}));
    let marked = serde_json::to_value(FlowReply { retry: true, ..kept }).unwrap();
    assert_eq!(marked, json!({"request": "m1", "value": null, "retry": true}));
}
