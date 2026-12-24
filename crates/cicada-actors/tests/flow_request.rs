//! A flow run as the target of a request (ADR 0081), on virtual time with `TestActors`: `Start` and its saved route,
//! one caller per run, the outcome of each end sent in a turn of its own to a flow caller and to an actor caller, late
//! starts, a deleted caller, a lost outcome sent again, the deepest output, a run without a route, and the outcome
//! a run's state gives (`FlowState::outcome`). And an actor that starts a child run with `FlowRun::start_child_in`.

use std::time::Duration;

use cicada::OutcomesQuery;
use cicada::prelude::*;
use cicada::store::{Message, NodeId, OutcomeStatus};
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowMsg, FlowOutcome, FlowRun, FlowState, FlowStatus, ReplyRoute, ReplyTo, Step, Target,
    Waited,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What a child run does: sleeps `sleep` seconds when not zero, fails for good when `fail`, else returns `output`
/// wrapped in `depth` arrays; its cleanup first sleeps `slow_undo` seconds when not zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
struct Job {
    output: Value,
    depth: u32,
    fail: bool,
    sleep: u64,
    /// Seconds the cleanup sleeps before its step `undo`.
    slow_undo: u64,
}

fn returning(output: Value) -> Job {
    Job { output, ..Job::default() }
}

/// `test.child`: the reusable flow that callers start and wait for; its cleanup is the step `undo`.
struct Child;

impl Flow for Child {
    const TYPE: &'static str = "test.child";
    type Input = Job;
    type Output = Value;

    async fn run(&self, step: &mut Step, job: Job) -> Result<Value, HandlerError> {
        if job.sleep > 0 {
            step.sleep("nap", Duration::from_secs(job.sleep)).await?;
        }
        step.run("work", |_key| async { Ok::<_, HandlerError>(()) }).await?;
        if job.fail {
            return Err(HandlerError::permanent("the job failed"));
        }
        Ok((0..job.depth).fold(job.output, |inner, _| Value::Array(vec![inner])))
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, job: Job) -> HandlerResult {
        if job.slow_undo > 0 {
            cleanup.sleep("slow", Duration::from_secs(job.slow_undo)).await?;
        }
        cleanup.run("undo", |_key| async { Ok::<_, HandlerError>(()) }).await
    }
}

fn child(key: &str) -> FlowRun<Child> {
    FlowRun::named(key)
}

async fn child_state(test: &TestActors, key: &str) -> FlowState<Job, Value> {
    test.state(&child(key)).await
}

/// What `test.parent` starts: the child run `key` doing `job`, pinned to `pin` when given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Call {
    key: String,
    job: Job,
    #[serde(default)]
    pin: Option<NodeId>,
}

/// `test.parent`: starts its child run with `request_flow`, waits for it and returns the outcome, with a done output
/// more than three levels deep replaced by its depth, so the parent's own output can be saved.
struct Parent;

impl Flow for Parent {
    const TYPE: &'static str = "test.parent";
    type Input = Call;
    type Output = FlowOutcome<Value>;

    async fn run(&self, step: &mut Step, call: Call) -> Result<FlowOutcome<Value>, HandlerError> {
        let run = child(&call.key);
        let initial = FlowState::new(call.job);
        let target = match call.pin {
            Some(node) => Target::child(&run, &initial).pinned_to(node),
            None => Target::child(&run, &initial),
        };
        let request = step.request_flow::<Child>("start", target).await?;
        Ok(match step.wait("outcome", &request).await? {
            FlowOutcome::FlowDone { run, output } if depth(&output) > 3 => {
                FlowOutcome::FlowDone { run, output: json!({"depth": depth(&output)}) }
            }
            outcome => outcome,
        })
    }
}

fn depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

fn parent(key: &str) -> FlowRun<Parent> {
    FlowRun::named(key)
}

async fn parent_state(test: &TestActors, key: &str) -> FlowState<Call, FlowOutcome<Value>> {
    test.state(&parent(key)).await
}

/// `callers/<key>`: an actor that starts child runs and keeps the outcomes it gets.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Caller(String);

impl ActorRef for Caller {
    const TYPE: &'static str = "callers";
    type Message = CallerMsg;
}

/// The caller's family: its own command and the three outcome variants of `FlowOutcome`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CallerMsg {
    /// Creates the run `key`, independent of the caller, and starts it with an actor route, with `correlation` when
    /// given, in one turn.
    Ask {
        key: String,
        job: Job,
        correlation: Option<String>,
    },
    /// Starts the run `key` as the caller's child, with the caller as its route, with `start_child_in`.
    Adopt {
        key: String,
        job: Job,
    },
    FlowDone {
        run: ActorAddress,
        output: Value,
    },
    FlowCancelled {
        run: ActorAddress,
    },
    FlowFailed {
        run: ActorAddress,
        reason: String,
    },
}

/// One outcome a caller got, with the correlation id of its message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Got {
    outcome: Value,
    correlation: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
struct CallerState {
    got: Vec<Got>,
}

struct CallerActor;

impl Actor for CallerActor {
    type Ref = Caller;
    type State = CallerState;

    async fn handle(&self, turn: &mut Turn<Self>, message: CallerMsg) -> HandlerResult {
        let outcome = match message {
            CallerMsg::Ask { key, job, correlation } => {
                turn.create(&child(&key), &FlowState::<_>::new(job))?;
                let mut route = ReplyRoute::<FlowOutcome<Value>>::actor(turn.self_address().clone());
                if let Some(id) = correlation {
                    route = route.correlation(id);
                }
                turn.send(&child(&key), FlowMsg::start(route))?;
                return Ok(());
            }
            CallerMsg::Adopt { key, job } => {
                child(&key).start_child_in(turn, job)?;
                return Ok(());
            }
            CallerMsg::FlowDone { run, output } => json!({"type": "FlowDone", "run": run, "output": output}),
            CallerMsg::FlowCancelled { run } => json!({"type": "FlowCancelled", "run": run}),
            CallerMsg::FlowFailed { run, reason } => json!({"type": "FlowFailed", "run": run, "reason": reason}),
        };
        let correlation = turn.message().correlation_id.clone();
        turn.state_mut().got.push(Got { outcome, correlation });
        Ok(())
    }
}

async fn got(test: &TestActors, key: &str) -> Vec<Got> {
    test.state::<_, CallerState>(&Caller(key.to_owned())).await.got
}

async fn node() -> TestActors {
    TestActors::builder()
        .with(|node| {
            node.host(FlowActor::new(Child))
                .host(FlowActor::new(Parent))
                .host(CallerActor)
                .host(FlowActor::new(Overseer))
        })
        .build()
        .await
        .unwrap()
}

fn addr(run: &impl ActorRef) -> ActorAddress {
    run.address().unwrap()
}

fn actor_route(caller: &str, correlation: Option<&str>) -> ReplyRoute<FlowOutcome<Value>> {
    let route = ReplyRoute::actor(ActorAddress::parse(&format!("callers/{caller}")).unwrap());
    match correlation {
        Some(id) => route.correlation(id),
        None => route,
    }
}

async fn start_with(test: &TestActors, key: &str, route: ReplyRoute<FlowOutcome<Value>>) -> Message {
    test.send(&child(key), FlowMsg::start(route)).await
}

/// Scenario: A flow starts and awaits a child run.
#[tokio::test(start_paused = true)]
async fn a_flow_starts_and_awaits_a_child_run_and_gets_its_output() {
    let test = node().await;
    test.create(&parent("p"), &FlowState::<_>::new(Call { key: "c".into(), job: returning(json!(7)), pin: None }))
        .await;
    test.send(&parent("p"), FlowMsg::Continue).await;
    test.run_until_idle().await;

    let parent = parent_state(&test, "p").await;
    assert_eq!(parent.status, FlowStatus::Done);
    assert_eq!(parent.output, Some(FlowOutcome::FlowDone { run: addr(&child("c")), output: json!(7) }));
    let child = child_state(&test, "c").await;
    assert_eq!(
        (child.status, child.output, child.armed, child.replied),
        (FlowStatus::Done, Some(json!(7)), None, true)
    );
    let route =
        ReplyTo::<FlowOutcome<Value>>::deserialize(json!({"run": "test.parent/p", "request": request_of(&parent)}))
            .unwrap();
    assert_eq!(child.reply, Some(route.into()));
    assert!(test.failures().await.is_empty(), "nothing failed");
}

/// Scenario: A pinned child, of a flow request: the child run is created pinned, and runs on that node.
#[tokio::test(start_paused = true)]
async fn a_flow_request_pins_the_child_run_it_creates() {
    let test = node().await;
    let here = test.system().node_id().clone();
    let call = Call { key: "c".into(), job: returning(json!(7)), pin: Some(here.clone()) };
    test.create(&parent("p"), &FlowState::<_>::new(call)).await;
    test.send(&parent("p"), FlowMsg::Continue).await;
    test.run_until_idle().await;

    let record = test.system().get_actor(&addr(&child("c"))).await.unwrap().unwrap();
    assert_eq!((record.pinned_to, record.parent), (Some(here), Some(addr(&parent("p")))));
    let parent = parent_state(&test, "p").await;
    assert_eq!(parent.output, Some(FlowOutcome::FlowDone { run: addr(&child("c")), output: json!(7) }));
    request_of(&parent);
}

/// The message id of the parent's request `start`.
fn request_of(state: &FlowState<Call, FlowOutcome<Value>>) -> String {
    match &state.journal[0] {
        cicada_actors::JournalEntry::Send { message, reply: true, create, .. } => {
            assert_eq!(*create, Some(cicada_actors::CreateKind::Child), "the run is the caller's child");
            message.as_str().to_owned()
        }
        other => panic!("not a request: {other:?}"),
    }
}

/// The other two ends reach a flow caller: failed with the reason, after the cleanup; cancelled after the cleanup.
#[tokio::test(start_paused = true)]
async fn a_flow_caller_gets_the_failed_and_the_cancelled_ends() {
    let test = node().await;
    let failing = Job { fail: true, ..Job::default() };
    test.create(&parent("f"), &FlowState::<_>::new(Call { key: "cf".into(), job: failing, pin: None })).await;
    test.send(&parent("f"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    let reason = "the job failed".to_owned();
    assert_eq!(
        parent_state(&test, "f").await.output,
        Some(FlowOutcome::FlowFailed { run: addr(&child("cf")), reason })
    );
    assert_eq!(child_state(&test, "cf").await.cleanup.len(), 1, "the cleanup ran first");

    let sleeping = Job { sleep: 60, ..Job::default() };
    test.create(&parent("x"), &FlowState::<_>::new(Call { key: "cx".into(), job: sleeping, pin: None })).await;
    test.send(&parent("x"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    assert_eq!(child_state(&test, "cx").await.status, FlowStatus::Running, "the child sleeps");
    test.send(&child("cx"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(parent_state(&test, "x").await.output, Some(FlowOutcome::FlowCancelled { run: addr(&child("cx")) }));
    let cancelled = child_state(&test, "cx").await;
    assert_eq!((cancelled.status, cancelled.cleanup.len(), cancelled.replied), (FlowStatus::Cancelled, 1, true));
}

/// Scenario: An actor caller.
#[tokio::test(start_paused = true)]
async fn an_actor_caller_gets_the_outcome_in_its_own_family_with_its_correlation_id() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    let failing = Job { fail: true, ..Job::default() };
    test.send(&Caller("a".into()), CallerMsg::Ask { key: "k1".into(), job: failing, correlation: Some("c1".into()) })
        .await;
    test.send(&Caller("a".into()), CallerMsg::Ask { key: "k2".into(), job: returning(json!("ok")), correlation: None })
        .await;
    test.run_until_idle().await;

    let mut outcomes = got(&test, "a").await;
    outcomes.sort_by_key(|g| g.outcome["run"].as_str().unwrap().to_owned());
    assert_eq!(
        outcomes,
        vec![
            Got {
                outcome: json!({"type": "FlowFailed", "run": "test.child/k1", "reason": "the job failed"}),
                correlation: Some("c1".into()),
            },
            Got { outcome: json!({"type": "FlowDone", "run": "test.child/k2", "output": "ok"}), correlation: None },
        ]
    );
    assert_eq!(child_state(&test, "k1").await.cleanup.len(), 1, "after the cleanup");
}

/// An actor route without a correlation id is saved with the `Start`'s, which the outcome then carries, whatever turn
/// sends it.
#[tokio::test(start_paused = true)]
async fn an_actor_route_without_a_correlation_id_is_saved_with_the_starts() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    test.create(&child("k"), &FlowState::<_>::new(Job { sleep: 60, ..returning(json!(1)) })).await;
    let mut options = SendOptions::new();
    options.correlation_id = Some("from-start".into());
    test.send_with(&child("k"), FlowMsg::start(actor_route("a", None)), options).await;
    test.run_until_idle().await;
    assert_eq!(child_state(&test, "k").await.reply, Some(actor_route("a", Some("from-start"))));
    test.send(&child("k"), FlowMsg::Continue).await; // a poke without a correlation id
    test.advance_time_by(Duration::from_secs(60)).await;
    test.run_until_idle().await;
    let outcomes = got(&test, "a").await;
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].correlation.as_deref(), Some("from-start"));
}

/// Scenario: A second caller.
#[tokio::test(start_paused = true)]
async fn a_second_start_keeps_the_first_route_and_another_route_fails_for_good() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    test.create(&Caller("b".into()), &CallerState::default()).await;
    test.create(&child("k"), &FlowState::<_>::new(Job { sleep: 60, ..returning(json!(1)) })).await;
    start_with(&test, "k", actor_route("a", Some("c1"))).await;
    test.run_until_idle().await;
    let first = child_state(&test, "k").await;

    let same = start_with(&test, "k", actor_route("a", Some("c1"))).await;
    test.run_until_idle().await;
    assert_eq!(test.outcome(&same).await.unwrap().status, OutcomeStatus::Done);
    let restarted = child_state(&test, "k").await;
    assert_eq!(restarted.reply, first.reply, "the same route changes nothing");
    assert_ne!(restarted.armed, first.armed, "but the restart, as a host `Continue`");

    let other = start_with(&test, "k", actor_route("b", Some("c2"))).await;
    test.run_until_idle().await;
    let record = test.outcome(&other).await.unwrap();
    assert_eq!(record.status, OutcomeStatus::Failed);
    assert!(record.error.as_deref().unwrap().contains("has a caller already"), "{record:?}");
    assert_eq!(record.envelope.failures, 0, "for good");
    let kept = child_state(&test, "k").await;
    assert_eq!((kept.reply, kept.armed), (restarted.reply, restarted.armed), "the saved route and the timer stay");

    test.advance_time_by(Duration::from_secs(60)).await;
    test.run_until_idle().await;
    assert_eq!(got(&test, "a").await.len(), 1);
    assert_eq!(got(&test, "b").await, vec![]);
    let late = start_with(&test, "k", actor_route("b", None)).await;
    test.run_until_idle().await;
    assert_eq!(test.outcome(&late).await.unwrap().status, OutcomeStatus::Failed, "also once ended");
    assert_eq!(got(&test, "b").await, vec![]);
}

/// Scenario: A late start.
#[tokio::test(start_paused = true)]
async fn a_start_to_an_ended_run_without_a_route_replies_in_that_turn() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    test.create(&child("k"), &FlowState::<_>::new(returning(json!(5)))).await;
    test.send(&child("k"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    let done = child_state(&test, "k").await;
    assert_eq!((done.status, done.armed, done.reply.clone()), (FlowStatus::Done, None, None), "a host start");

    start_with(&test, "k", actor_route("a", Some("late"))).await;
    assert_eq!(test.run_until_idle().await, 2, "the start, then the caller's turn");
    let outcomes = got(&test, "a").await;
    assert_eq!(
        outcomes,
        vec![Got {
            outcome: json!({"type": "FlowDone", "run": "test.child/k", "output": 5}),
            correlation: Some("late".into())
        }]
    );
    let replied = child_state(&test, "k").await;
    assert_eq!((replied.replied, replied.armed), (true, None));
    test.send(&child("k"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    assert_eq!(got(&test, "a").await.len(), 1, "replied once");
}

/// Scenario: A deleted caller; and a later public `Continue` that sends the outcome again.
#[tokio::test(start_paused = true)]
async fn a_deleted_caller_does_not_keep_the_run_from_ending_and_a_public_continue_sends_again() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    test.send(
        &Caller("a".into()),
        CallerMsg::Ask {
            key: "k".into(),
            job: Job { sleep: 60, ..returning(json!(3)) },
            correlation: Some("c1".into()),
        },
    )
    .await;
    test.run_until_idle().await;
    test.system().delete_actor(&addr(&Caller("a".into()))).await.unwrap();
    test.advance_time_by(Duration::from_secs(60)).await;
    test.run_until_idle().await;
    for _ in 0..10 {
        test.advance_time_by(Duration::from_secs(60)).await;
    }
    test.run_until_idle().await;

    let ended = child_state(&test, "k").await;
    assert_eq!((ended.status, ended.output.clone(), ended.replied), (FlowStatus::Done, Some(json!(3)), false));
    let lost = ended.armed.clone().expect("the outcome's `Continue` stays armed");
    let record = test.system().outcome(&lost).await.unwrap().expect("its outcome");
    assert_eq!(record.status, OutcomeStatus::Failed, "the outcome message failed");
    assert!(test.pending(&child("k")).await.is_empty());

    test.create(&Caller("a".into()), &CallerState::default()).await;
    test.send(&child("k"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    let outcomes = got(&test, "a").await;
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].outcome, json!({"type": "FlowDone", "run": "test.child/k", "output": 3}));
    assert_eq!(outcomes[0].correlation.as_deref(), Some("c1"));
    let replied = child_state(&test, "k").await;
    assert_eq!((replied.replied, replied.armed), (true, None));
}

/// Scenario: A lost outcome sent again.
#[tokio::test(start_paused = true)]
async fn a_purged_outcome_continue_is_sent_again_by_a_public_continue() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    test.create(&child("k"), &FlowState::<_>::new(returning(json!(1)))).await;
    start_with(&test, "k", actor_route("a", Some("c1"))).await;
    // The start, the step, then the end that arms the outcome's `Continue`.
    while child_state(&test, "k").await.status != FlowStatus::Done {
        test.system().run_due_turns(1).await.unwrap();
    }
    let ended = child_state(&test, "k").await;
    assert_eq!((ended.status, ended.replied), (FlowStatus::Done, false));
    let armed = ended.armed.expect("the outcome's `Continue`");
    assert_eq!(test.pending(&child("k")).await.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), vec![armed]);
    test.system().purge_mailbox(&addr(&child("k"))).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(got(&test, "a").await, vec![]);

    test.send(&child("k"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    assert_eq!(got(&test, "a").await.len(), 1);
    let replied = child_state(&test, "k").await;
    assert_eq!((replied.replied, replied.armed), (true, None));
}

/// An output 60 levels deep, the most a run saves, still fits in the outcome that wraps it.
#[tokio::test(start_paused = true)]
async fn an_output_sixty_levels_deep_is_replied() {
    let test = node().await;
    let deep = Job { depth: 60, ..returning(json!(1)) };
    test.create(&parent("p"), &FlowState::<_>::new(Call { key: "c".into(), job: deep, pin: None })).await;
    test.send(&parent("p"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    assert!(test.failures().await.is_empty(), "nothing failed");
    let output = parent_state(&test, "p").await.output;
    assert_eq!(output, Some(FlowOutcome::FlowDone { run: addr(&child("c")), output: json!({"depth": 60}) }));
}

/// A run started by a host `Continue` sends nothing when it ends.
#[tokio::test(start_paused = true)]
async fn a_run_without_a_route_sends_nothing() {
    let test = node().await;
    test.create(&child("k"), &FlowState::<_>::new(returning(json!(1)))).await;
    test.send(&child("k"), FlowMsg::Continue).await;
    assert_eq!(test.run_until_idle().await, 3, "the start, the step, the end; no outcome turn");
    let done = child_state(&test, "k").await;
    assert_eq!((done.status, done.armed, done.reply, done.replied), (FlowStatus::Done, None, None, false));
    let written = test.state_json(&child("k")).await.unwrap();
    assert_eq!((written.get("reply"), written.get("replied")), (None, None));
}

/// The outcome's variants decode as a caller's family, and the typed outcome as a flow's reply.
#[test]
fn the_outcome_variants_decode_as_a_callers_family() {
    let run = ActorAddress::parse("test.child/k").unwrap();
    for outcome in [
        FlowOutcome::FlowDone { run: run.clone(), output: json!({"n": 1}) },
        FlowOutcome::FlowCancelled { run: run.clone() },
        FlowOutcome::FlowFailed { run: run.clone(), reason: "why".into() },
    ] {
        let encoded = cicada::message::encode(&outcome).unwrap();
        let family: CallerMsg = serde_json::from_value(serde_json::to_value(&outcome).unwrap()).unwrap();
        let round = match family {
            CallerMsg::FlowDone { run, output } => FlowOutcome::FlowDone { run, output },
            CallerMsg::FlowCancelled { run } => FlowOutcome::FlowCancelled { run },
            CallerMsg::FlowFailed { run, reason } => FlowOutcome::FlowFailed { run, reason },
            CallerMsg::Ask { .. } | CallerMsg::Adopt { .. } => unreachable!(),
        };
        assert_eq!(round, outcome);
        assert_eq!(encoded.message_type, serde_json::to_value(&outcome).unwrap()["type"]);
    }
    let typed: FlowOutcome<u32> =
        serde_json::from_value(json!({"type": "FlowDone", "run": "test.child/k", "output": 7})).unwrap();
    assert_eq!(typed, FlowOutcome::FlowDone { run, output: 7 });
}

/// Scenario: Each end. A run's state gives the outcome its reply route got, done, failed and cancelled, and none while
/// the run is running or cancelling.
#[tokio::test(start_paused = true)]
async fn the_outcome_of_a_runs_state_is_what_its_reply_route_got() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    let ask = |key: &str, job: Job| CallerMsg::Ask { key: key.into(), job, correlation: None };
    test.send(&Caller("a".into()), ask("done", returning(json!({"n": 7})))).await;
    test.send(&Caller("a".into()), ask("failed", Job { fail: true, ..Job::default() })).await;
    test.send(&Caller("a".into()), ask("cancelled", Job { sleep: 60, ..Job::default() })).await;
    test.run_until_idle().await;

    let running = child_state(&test, "cancelled").await;
    assert_eq!((running.status, running.outcome(&addr(&child("cancelled")))), (FlowStatus::Running, None));
    test.send(&child("cancelled"), FlowMsg::Cancel).await;
    test.system().run_due_turns(1).await.unwrap();
    let cancelling = child_state(&test, "cancelled").await;
    assert_eq!((cancelling.status, cancelling.outcome(&addr(&child("cancelled")))), (FlowStatus::Cancelling, None));
    test.run_until_idle().await;

    let got = got(&test, "a").await;
    assert_eq!(got.len(), 3);
    for key in ["done", "failed", "cancelled"] {
        let state = child_state(&test, key).await;
        let outcome = state.outcome(&addr(&child(key))).expect("an ended run has an outcome");
        let sent = got.iter().find(|g| g.outcome["run"] == format!("test.child/{key}")).expect("an outcome was sent");
        assert_eq!(serde_json::to_value(&outcome).unwrap(), sent.outcome, "{key}");
    }
    let done = child_state(&test, "done").await;
    let run = addr(&child("done"));
    assert_eq!(done.outcome(&run), Some(FlowOutcome::FlowDone { run: run.clone(), output: &json!({"n": 7}) }));
}

/// Scenario: Started and answered (`start_child_in`). The run is the actor's child, and the actor gets `FlowDone`
/// without a correlation id, whose `run()` is the run's address.
#[tokio::test(start_paused = true)]
async fn an_actor_starts_a_child_run_with_itself_as_the_caller() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    test.send(&Caller("a".into()), CallerMsg::Adopt { key: "k".into(), job: returning(json!(4)) }).await;
    test.run_until_idle().await;

    let record = test.system().get_actor(&addr(&child("k"))).await.unwrap().unwrap();
    assert_eq!(record.parent, Some(addr(&Caller("a".into()))));
    assert_eq!(child_state(&test, "k").await.reply, Some(actor_route("a", None)));
    let outcomes = got(&test, "a").await;
    let [Got { outcome, correlation: None }] = outcomes.as_slice() else { panic!("one outcome: {outcomes:?}") };
    let outcome: FlowOutcome<Value> = serde_json::from_value(outcome.clone()).unwrap();
    assert_eq!(outcome.run(), &addr(&child("k")));
    assert_eq!(outcome, FlowOutcome::FlowDone { run: addr(&child("k")), output: json!(4) });
}

/// Scenario: Deleted with its parent (`start_child_in`).
#[tokio::test(start_paused = true)]
async fn a_child_run_started_by_an_actor_is_deleted_with_it() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    let job = Job { sleep: 60, ..returning(json!(1)) };
    test.send(&Caller("a".into()), CallerMsg::Adopt { key: "k".into(), job }).await;
    test.run_until_idle().await;
    assert_eq!(child_state(&test, "k").await.status, FlowStatus::Running);
    test.system().delete_actor(&addr(&Caller("a".into()))).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(test.state_json(&child("k")).await, None, "the run went with its parent");
}

/// A repeated `start_child_in` for one key with another input: the run keeps its first input, journal and route, and
/// the actor gets the first input's `FlowDone`, once.
#[tokio::test(start_paused = true)]
async fn a_repeated_start_child_in_keeps_the_runs_first_input_journal_and_route() {
    let test = node().await;
    test.create(&Caller("a".into()), &CallerState::default()).await;
    let job = Job { sleep: 60, ..returning(json!(4)) };
    test.send(&Caller("a".into()), CallerMsg::Adopt { key: "k".into(), job: job.clone() }).await;
    test.run_until_idle().await;
    let first = child_state(&test, "k").await;
    assert_eq!(first.status, FlowStatus::Running);

    test.send(&Caller("a".into()), CallerMsg::Adopt { key: "k".into(), job: returning(json!(5)) }).await;
    test.run_until_idle().await;
    let again = child_state(&test, "k").await;
    assert_eq!((&again.input, &again.journal, &again.reply), (&job, &first.journal, &first.reply));
    assert_eq!(again.reply, Some(actor_route("a", None)));

    test.advance_time_by(Duration::from_secs(60)).await;
    test.run_until_idle().await;
    let outcomes = got(&test, "a").await;
    let [Got { outcome, correlation: None }] = outcomes.as_slice() else { panic!("one outcome: {outcomes:?}") };
    assert_eq!(outcome, &json!({"type": "FlowDone", "run": "test.child/k", "output": 4}));
}

// A cleanup that cancels a child run: `Cleanup::cancel_flow`.

/// What `test.overseer` does: sleeps `before` seconds, asks the child run `key` doing `job` under `id` (`verify` when
/// empty), created with `Target::create` when `independent`, or found with `Target::existing` and started with
/// `FlowMsg::start` when `existing`, and waits for it, with a deadline of `timeout` seconds when not zero; with
/// `rival`, it also asks the child run `rival.0` doing `rival.1` under `rival`, sleeps `nap` seconds, and waits for the
/// first of the two. Then it holds for an hour. Its cleanup saves what `cancel_flow` with a timeout of 60 seconds
/// returned as the step `result`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
struct Oversee {
    id: String,
    key: String,
    job: Job,
    before: u64,
    independent: bool,
    existing: bool,
    timeout: u64,
    rival: Option<(String, Job)>,
    nap: u64,
}

impl Oversee {
    fn id(&self) -> &str {
        if self.id.is_empty() { "verify" } else { &self.id }
    }
}

struct Overseer;

impl Flow for Overseer {
    const TYPE: &'static str = "test.overseer";
    type Input = Oversee;
    type Output = ();

    async fn run(&self, step: &mut Step, plan: Oversee) -> HandlerResult {
        if plan.before > 0 {
            step.sleep("before", Duration::from_secs(plan.before)).await?;
        }
        let run = child(&plan.key);
        let initial = FlowState::new(plan.job.clone());
        let first = if plan.existing {
            let start = |reply: ReplyTo<FlowOutcome<Value>>| FlowMsg::start(reply);
            step.request(plan.id(), Target::existing(&run), start).await?
        } else {
            let target = if plan.independent { Target::create(&run, &initial) } else { Target::child(&run, &initial) };
            step.request_flow::<Child>(plan.id(), target).await?
        };
        match &plan.rival {
            Some((key, job)) => {
                let (run, initial) = (child(key), FlowState::new(job.clone()));
                let rival = step.request_flow::<Child>("rival", Target::child(&run, &initial)).await?;
                step.sleep("nap", Duration::from_secs(plan.nap)).await?;
                step.wait_first("first", &[first, rival]).await?;
            }
            None if plan.timeout > 0 => {
                let _ = step.wait_timeout("outcome", &first, Duration::from_secs(plan.timeout)).await?;
            }
            None => {
                step.wait("outcome", &first).await?;
            }
        }
        step.sleep("hold", Duration::from_secs(3600)).await
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, plan: Oversee) -> HandlerResult {
        let result = match cleanup.cancel_flow::<Value>(plan.id(), Duration::from_secs(60)).await? {
            None => json!("none"),
            Some(Waited::TimedOut) => json!("timedOut"),
            Some(Waited::Received(outcome)) => serde_json::to_value(outcome).unwrap(),
        };
        cleanup.run("result", |_key| async move { Ok::<_, HandlerError>(result) }).await.map(|_: Value| ())
    }
}

fn overseer(key: &str) -> FlowRun<Overseer> {
    FlowRun::named(key)
}

async fn overseer_state(test: &TestActors, key: &str) -> FlowState<Oversee, ()> {
    test.state(&overseer(key)).await
}

/// Starts `test.overseer/o` with `plan`, runs what is due, cancels it and runs what is due.
async fn oversee_and_cancel(test: &TestActors, plan: Oversee) {
    test.create(&overseer("o"), &FlowRun::<Overseer>::initial(plan)).await;
    test.send(&overseer("o"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    test.send(&overseer("o"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
}

/// The ids of the cleanup journal of `test.overseer/o`, and the result it saved, if any.
async fn cleanup_of(test: &TestActors) -> (Vec<String>, Option<Value>) {
    let state = overseer_state(test, "o").await;
    let ids = state.cleanup.iter().map(|e| e.id().to_owned()).collect();
    let result = state.cleanup.iter().find_map(|e| match e {
        cicada_actors::JournalEntry::Step { id, result, .. } if id == "result" => Some(result.clone()),
        _ => None,
    });
    (ids, result)
}

/// The `Cancel` messages the child run `key` handled or has pending.
async fn cancels_to(test: &TestActors, key: &str) -> usize {
    let handled = test
        .system()
        .outcomes(&OutcomesQuery::new().prefix(format!("test.child/{key}")).limit(500))
        .await
        .unwrap()
        .items;
    let pending = test.pending(&child(key)).await;
    let types = handled.into_iter().map(|o| o.envelope.message_type).chain(pending.into_iter().map(|m| m.message_type));
    types.filter(|t| t == "Cancel").count()
}

fn sleeping(seconds: u64) -> Job {
    Job { sleep: seconds, ..returning(json!(1)) }
}

/// Scenario: A running child. Its cleanup runs, and `cancel_flow` returns its `FlowCancelled`.
#[tokio::test(start_paused = true)]
async fn cancel_flow_cancels_a_running_child_and_returns_its_end() {
    let test = node().await;
    oversee_and_cancel(&test, Oversee { key: "c".into(), job: sleeping(3600), ..Oversee::default() }).await;
    let (ids, result) = cleanup_of(&test).await;
    assert_eq!(ids, ["verify:cancel", "verify:wait", "result"]);
    assert_eq!(result, Some(json!({"type": "FlowCancelled", "run": "test.child/c"})));
    let cancelled = child_state(&test, "c").await;
    assert_eq!((cancelled.status, cancelled.cleanup.len()), (FlowStatus::Cancelled, 1), "the child's cleanup ran");
    assert_eq!(overseer_state(&test, "o").await.status, FlowStatus::Cancelled);
}

/// Scenario: A slow child. Its cleanup outlasts the timeout: `TimedOut`, and the child goes on.
#[tokio::test(start_paused = true)]
async fn cancel_flow_times_out_on_a_slow_child_cleanup_and_the_child_goes_on() {
    let test = node().await;
    let job = Job { slow_undo: 3600, ..sleeping(3600) };
    oversee_and_cancel(&test, Oversee { key: "c".into(), job, ..Oversee::default() }).await;
    assert_eq!(child_state(&test, "c").await.status, FlowStatus::Cancelling);
    test.advance_time_by(Duration::from_secs(60)).await;
    test.run_until_idle().await;
    let (ids, result) = cleanup_of(&test).await;
    assert_eq!(ids, ["verify:cancel", "verify:wait", "result"]);
    assert_eq!(result, Some(json!("timedOut")));
    assert_eq!(overseer_state(&test, "o").await.status, FlowStatus::Cancelled);
    assert_eq!(child_state(&test, "c").await.status, FlowStatus::Cancelling, "the child goes on");
    test.advance_time_by(Duration::from_secs(3600)).await;
    test.run_until_idle().await;
    assert_eq!(child_state(&test, "c").await.status, FlowStatus::Cancelled, "its late outcome is dropped");
    assert!(test.failures().await.is_empty(), "nothing failed: {:?}", test.failures().await);
}

/// Scenario: The main code saw the end. `cancel_flow` returns that outcome and sends nothing.
#[tokio::test(start_paused = true)]
async fn cancel_flow_after_the_main_code_saw_the_end_returns_it_and_sends_nothing() {
    let test = node().await;
    oversee_and_cancel(&test, Oversee { key: "c".into(), job: returning(json!(7)), ..Oversee::default() }).await;
    let (ids, result) = cleanup_of(&test).await;
    assert_eq!(ids, ["result"]);
    assert_eq!(result, Some(json!({"type": "FlowDone", "run": "test.child/c", "output": 7})));
    assert_eq!(cancels_to(&test, "c").await, 0);
}

/// Scenario: A first wait's loser that ended early. Its outcome was kept before the first wait closed with the other
/// request: `cancel_flow` returns it and sends nothing.
#[tokio::test(start_paused = true)]
async fn cancel_flow_of_a_first_waits_loser_that_ended_early_returns_its_outcome() {
    let test = node().await;
    let plan = Oversee {
        key: "slow".into(),
        job: Job { sleep: 5, ..returning(json!("late")) },
        rival: Some(("fast".into(), returning(json!("early")))),
        nap: 10,
        ..Oversee::default()
    };
    test.create(&overseer("o"), &FlowRun::<Overseer>::initial(plan)).await;
    test.send(&overseer("o"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    test.advance_time_by(Duration::from_secs(10)).await;
    test.run_until_idle().await;
    let state = overseer_state(&test, "o").await;
    let first = state.journal.iter().find(|e| e.id() == "first").expect("the first wait");
    let cicada_actors::JournalEntry::Wait { requests, received, .. } = first else { panic!("{first:?}") };
    assert_eq!(received, &[requests[1].clone()], "the rival won; `verify` lost with its outcome kept");
    test.send(&overseer("o"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    let (ids, result) = cleanup_of(&test).await;
    assert_eq!(ids, ["result"]);
    assert_eq!(result, Some(json!({"type": "FlowDone", "run": "test.child/slow", "output": "late"})));
    assert_eq!(cancels_to(&test, "slow").await, 0);
}

/// Scenario: No child. Cancelled before its request: `None`, and nothing is sent.
#[tokio::test(start_paused = true)]
async fn cancel_flow_before_the_request_returns_none() {
    let test = node().await;
    oversee_and_cancel(&test, Oversee { key: "c".into(), job: sleeping(60), before: 3600, ..Oversee::default() }).await;
    assert_eq!(cleanup_of(&test).await, (vec!["result".to_owned()], Some(json!("none"))));
    assert_eq!(test.state_json(&child("c")).await, None);
}

/// Scenario: The main wait timed out. `Cancel` is sent, and `cancel_flow` returns `TimedOut` without a wait.
#[tokio::test(start_paused = true)]
async fn cancel_flow_after_a_timed_out_main_wait_sends_cancel_and_returns_timed_out() {
    let test = node().await;
    let plan = Oversee { key: "c".into(), job: sleeping(3600), timeout: 10, ..Oversee::default() };
    test.create(&overseer("o"), &FlowRun::<Overseer>::initial(plan)).await;
    test.send(&overseer("o"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    test.advance_time_by(Duration::from_secs(10)).await;
    test.run_until_idle().await;
    test.send(&overseer("o"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(
        cleanup_of(&test).await,
        (vec!["verify:cancel".to_owned(), "result".to_owned()], Some(json!("timedOut")))
    );
    assert_eq!(cancels_to(&test, "c").await, 1);
    assert_eq!(child_state(&test, "c").await.status, FlowStatus::Cancelled);
}

/// Scenario: Not a child. A request made with `Target::create`, and an id of 94 characters, fail the turn for good
/// with nothing sent.
#[tokio::test(start_paused = true)]
async fn cancel_flow_of_a_run_that_is_no_child_or_of_a_long_id_fails_for_good() {
    for (plan, why) in [
        (
            Oversee { key: "c".into(), job: sleeping(3600), independent: true, ..Oversee::default() },
            "may have another caller",
        ),
        (
            Oversee { id: "v".repeat(94), key: "c".into(), job: sleeping(3600), ..Oversee::default() },
            "at most 93 characters",
        ),
    ] {
        let test = node().await;
        oversee_and_cancel(&test, plan).await;
        let state = overseer_state(&test, "o").await;
        assert_eq!((state.status, state.cleanup.len()), (FlowStatus::Cancelling, 0), "{why}");
        let failures = test.failures().await;
        let failure = failures.iter().rfind(|f| f.envelope.to == addr(&overseer("o"))).expect("the cleanup failed");
        assert!(failure.error.as_deref().unwrap().contains(why), "{failure:?}");
        assert_eq!(failure.envelope.failures, 0, "for good");
        assert_eq!(cancels_to(&test, "c").await, 0);
        assert_eq!(child_state(&test, "c").await.status, FlowStatus::Running);
    }
}

/// Scenario: Not a child. A request that named an existing run (`Target::existing`) fails the turn for good with
/// nothing sent.
#[tokio::test(start_paused = true)]
async fn cancel_flow_of_a_run_found_existing_fails_for_good() {
    let test = node().await;
    test.create(&child("c"), &FlowState::<_>::new(sleeping(3600))).await;
    oversee_and_cancel(&test, Oversee { key: "c".into(), existing: true, ..Oversee::default() }).await;
    let state = overseer_state(&test, "o").await;
    assert_eq!(state.journal.first().map(|e| e.id()), Some("verify"), "the main request was sent");
    assert_eq!((state.status, state.cleanup.len()), (FlowStatus::Cancelling, 0));
    let failures = test.failures().await;
    let failure = failures.iter().rfind(|f| f.envelope.to == addr(&overseer("o"))).expect("the cleanup failed");
    assert!(failure.error.as_deref().unwrap().contains("may have another caller"), "{failure:?}");
    assert_eq!(failure.envelope.failures, 0, "for good");
    assert_eq!(cancels_to(&test, "c").await, 0);
    assert_eq!(child_state(&test, "c").await.status, FlowStatus::Running);
}
