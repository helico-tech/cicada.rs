//! A failed run that is retried (ADR 0113), on virtual time with `TestActors`: where the run goes on for each way its
//! main code can end, which steps are called again and with which key, what is refused, what the run keeps, and its
//! caller's second outcome.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::ActorApiError;
use cicada::store::OutcomeStatus;
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowHandle, FlowMsg, FlowOutcome, FlowRun, FlowState, FlowStatus, JournalEntry,
    PermitNotice, Permits, PermitsActor, PermitsMsg, PermitsState, ReplyTo, Request, Step, StepOptions, Target,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use serde_json::json;

const SECOND: Duration = Duration::from_secs(1);
const HOUR: Duration = Duration::from_secs(3600);

/// One thing the flow does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
enum Op {
    /// A step whose error is passed on with `?`.
    Step(String),
    /// A step with two attempts of its own, whose error is passed on with a context.
    Twice(String),
    /// A step whose error is kept, and the flow goes on.
    Catch(String),
    /// A parallel step of this many calls, whose error is passed on.
    All(String, usize),
    /// Returns the first kept error, if any.
    Rethrow,
    /// Returns a permanent error made from the text of the first kept one, if any.
    Reword,
    /// Fails with a permanent error of the flow's own code while the world is broken at `code`.
    Code,
    /// Asks the clerk.
    Ask(String),
    /// Asks the clerk, who gets an `Answer` when the run ends before it answered.
    AskStoppable(String),
    /// Waits for the clerk's answer.
    Answer(String),
    /// Asks the pool for a permit, without waiting.
    Permit(String),
    /// Waits for that permit.
    Permitted(String),
    /// Gives it back.
    Release(String),
    /// Runs `test.trip/undo`, with one step, as a child and waits for its end.
    Child(String),
    /// Waits for a signal.
    Signal(String),
}

/// What a run does, and the ids of the steps of its cleanup.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Script {
    ops: Vec<Op>,
    cleanup: Vec<String>,
}

/// The services the steps call: which ids fail, for good or as an outage, and every call with its key and what
/// `may_have_run` said.
#[derive(Debug, Clone, Default)]
struct World {
    broken: Arc<Mutex<BTreeSet<String>>>,
    down: Arc<Mutex<BTreeSet<String>>>,
    calls: Arc<Mutex<Vec<(String, bool)>>>,
    keep: Option<Duration>,
}

impl World {
    fn broken(ids: &[&str]) -> Self {
        let world = Self::default();
        world.breaks(ids);
        world
    }

    fn breaks(&self, ids: &[&str]) {
        self.broken.lock().unwrap().extend(ids.iter().map(|id| (*id).to_owned()));
    }

    fn fix(&self) {
        self.broken.lock().unwrap().clear();
        self.down.lock().unwrap().clear();
    }

    /// The last parts of the keys called since the last look, in order.
    fn called(&self) -> Vec<String> {
        let calls = std::mem::take(&mut *self.calls.lock().unwrap());
        calls.into_iter().map(|(key, _)| key.rsplit('/').next().unwrap().to_owned()).collect()
    }

    fn call(&self, id: &str, key: String, unsure: bool) -> Result<String, HandlerError> {
        self.calls.lock().unwrap().push((key, unsure));
        if self.broken.lock().unwrap().contains(id) {
            return Err(HandlerError::permanent(format!("{id} is broken")));
        }
        if self.down.lock().unwrap().contains(id) {
            return Err(HandlerError::msg(format!("{id} is\ndown")));
        }
        Ok(format!("r-{id}"))
    }
}

struct Trip(World);

impl Flow for Trip {
    const TYPE: &'static str = "test.trip";
    type Input = Script;
    type Output = String;

    fn keep(&self) -> Option<Duration> {
        self.0.keep
    }

    async fn run(&self, step: &mut Step, script: Script) -> Result<String, HandlerError> {
        let mut kept: Option<HandlerError> = None;
        let mut asked: HashMap<String, Request<u32>> = HashMap::new();
        let mut permits: HashMap<String, Request<PermitNotice>> = HashMap::new();
        let mut last = String::new();
        for op in script.ops {
            let unsure = step.may_have_run();
            match op {
                Op::Step(id) => {
                    last = step.run(&id, |key| async { self.0.call(&id, key, unsure) }).await?;
                }
                Op::Twice(id) => {
                    let twice = StepOptions::new().retry(RetryPolicy::fixed(2, SECOND));
                    let call = step.run_with(&id, twice, |key| async { self.0.call(&id, key, unsure) }).await;
                    last = call.map_err(|e| e.context("no luck"))?;
                }
                Op::Catch(id) => {
                    if let Err(e) = step.run(&id, |key| async { self.0.call(&id, key, unsure) }).await {
                        kept.get_or_insert(e);
                    }
                }
                Op::All(id, count) => {
                    let calls = (0..count).map(|i| {
                        let id = format!("{id}:{i}");
                        move |key| async move { self.0.call(&id, key, unsure) }
                    });
                    last = step.all(&id, calls).await?.join(",");
                }
                Op::Rethrow => {
                    if let Some(e) = kept.take() {
                        return Err(e);
                    }
                }
                Op::Reword => {
                    if let Some(e) = kept.take() {
                        return Err(HandlerError::permanent(format!("no way: {e}")));
                    }
                }
                Op::Code => {
                    if self.0.broken.lock().unwrap().contains("code") {
                        return Err(HandlerError::permanent("a bug"));
                    }
                }
                Op::Ask(id) => {
                    let ask = step.request(&id, &Clerk, |reply| ClerkMsg::Ask { reply }).await?;
                    asked.insert(id, ask);
                }
                Op::AskStoppable(id) => {
                    let clerk = Target::from(&Clerk).on_cancel(ClerkMsg::Answer { value: 0 });
                    let ask = step.request(&id, clerk, |reply| ClerkMsg::Ask { reply }).await?;
                    asked.insert(id, ask);
                }
                Op::Answer(id) => last = step.wait(&format!("{id}:wait"), &asked[&id]).await?.to_string(),
                Op::Permit(id) => {
                    let ask = |reply: ReplyTo<PermitNotice>| PermitsMsg::AcquireWithReply {
                        request: reply.request.to_string(),
                        reply,
                    };
                    let ask = step.request(&id, &pool(), ask).await?;
                    permits.insert(id, ask);
                }
                Op::Permitted(id) => {
                    step.wait(&format!("{id}:wait"), &permits[&id]).await?;
                }
                Op::Release(id) => step.release(&id).await?,
                Op::Child(id) => {
                    let initial = FlowRun::<Trip>::initial(self::script([Op::Step("a".into())]));
                    let child = step.request_flow::<Trip>(&id, Target::child(&trip(&id), &initial)).await?;
                    step.wait(&format!("{id}:wait"), &child).await?;
                }
                Op::Signal(name) => last = step.signal(&name).await?,
            }
        }
        Ok(last)
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, script: Script) -> HandlerResult {
        if self.0.broken.lock().unwrap().contains("cleanup") {
            return Err(HandlerError::permanent("a bug in the cleanup"));
        }
        for id in script.cleanup {
            let unsure = cleanup.may_have_run();
            cleanup.run(&id, |key| async { self.0.call(&id, key, unsure) }).await?;
        }
        Ok(())
    }
}

/// The actor a run asks: it keeps the routes and answers them when told.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Clerk;

impl ActorRef for Clerk {
    const TYPE: &'static str = "test.clerk";
    type Message = ClerkMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum ClerkMsg {
    Ask { reply: ReplyTo<u32> },
    Answer { value: u32 },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct ClerkState {
    asks: Vec<ReplyTo<u32>>,
}

struct ClerkActor;

impl Actor for ClerkActor {
    type Ref = Clerk;
    type State = ClerkState;

    async fn handle(&self, turn: &mut Turn<Self>, message: ClerkMsg) -> HandlerResult {
        match message {
            ClerkMsg::Ask { reply } => turn.state_mut().asks.push(reply),
            ClerkMsg::Answer { value } => {
                for reply in std::mem::take(&mut turn.state_mut().asks) {
                    reply.send(turn, &value).await?;
                }
            }
        }
        Ok(())
    }
}

/// An actor that starts runs as its children and keeps every outcome it gets.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ticket;

impl ActorRef for Ticket {
    const TYPE: &'static str = "test.ticket";
    type Message = TicketMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum TicketMsg {
    Begin { key: String, script: Script },
    FlowDone { run: ActorAddress, output: String },
    FlowCancelled { run: ActorAddress },
    FlowFailed { run: ActorAddress, reason: String },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct TicketState {
    got: Vec<String>,
}

struct TicketActor;

impl Actor for TicketActor {
    type Ref = Ticket;
    type State = TicketState;

    async fn handle(&self, turn: &mut Turn<Self>, message: TicketMsg) -> HandlerResult {
        let got = match message {
            TicketMsg::Begin { key, script } => {
                trip(&key).start_child_in(turn, script)?;
                return Ok(());
            }
            TicketMsg::FlowDone { output, .. } => format!("done {output}"),
            TicketMsg::FlowCancelled { .. } => "cancelled".to_owned(),
            TicketMsg::FlowFailed { reason, .. } => format!("failed {reason}"),
        };
        turn.state_mut().got.push(got);
        Ok(())
    }
}

/// `test.boss`: waits for its child run of `test.trip`, saves how it ended as the step `told`, and then waits for the
/// signal `go`.
struct Boss;

impl Flow for Boss {
    const TYPE: &'static str = "test.boss";
    type Input = Script;
    type Output = String;

    async fn run(&self, step: &mut Step, script: Script) -> Result<String, HandlerError> {
        let initial = FlowRun::<Trip>::initial(script);
        let child = step.request_flow::<Trip>("child", Target::child(&trip("child"), &initial)).await?;
        let outcome = step.wait("ended", &child).await?;
        let told: String =
            step.run("told", |_key| async move { Ok::<_, HandlerError>(format!("{outcome:?}")) }).await?;
        step.signal::<()>("go").await?;
        Ok(told)
    }
}

fn trip(key: &str) -> FlowRun<Trip> {
    FlowRun::named(key)
}

fn pool() -> Permits {
    Permits::named("pool")
}

fn step(id: &str) -> Op {
    Op::Step(id.to_owned())
}

fn catch(id: &str) -> Op {
    Op::Catch(id.to_owned())
}

fn script(ops: impl IntoIterator<Item = Op>) -> Script {
    Script { ops: ops.into_iter().collect(), cleanup: Vec::new() }
}

async fn node(world: &World) -> TestActors {
    let trips = FlowActor::new(Trip(world.clone()));
    let test = TestActors::builder()
        .with(|node| node.host(trips).host(FlowActor::new(Boss)).host(ClerkActor).host(TicketActor).host(PermitsActor))
        .build()
        .await
        .unwrap();
    test.create(&Clerk, &ClerkState::default()).await;
    test.create(&Ticket, &TicketState::default()).await;
    pool().ensure(test.system(), PermitsState::new(1, 5).unwrap()).await.unwrap();
    test.run_until_idle().await;
    test
}

async fn state(test: &TestActors, key: &str) -> FlowState<Script, String> {
    test.state(&trip(key)).await
}

fn ids(journal: &[JournalEntry]) -> Vec<&str> {
    journal.iter().map(JournalEntry::id).collect()
}

/// Starts the run `r` of `ops` and drives it to its end, which is a failure.
async fn failed<'a>(test: &'a TestActors, script: Script) -> FlowHandle<'a, Trip> {
    let run = trip("r").start(test.system(), script).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(run.status().await.unwrap(), FlowStatus::Failed);
    run
}

fn done(output: &str) -> FlowOutcome<String> {
    FlowOutcome::FlowDone { run: trip("r").address().unwrap(), output: output.to_owned() }
}

/// Retries the failed run, drives it, and gives its new end.
async fn retried(test: &TestActors, run: &FlowHandle<'_, Trip>) -> FlowOutcome<String> {
    run.retry().await.unwrap();
    test.run_until_idle().await;
    run.result(SECOND).await.unwrap()
}

/// The first row of the guide's table: the third step of three fails, and after the fix only it is called again, with
/// the key it had.
#[tokio::test(start_paused = true)]
async fn a_retry_calls_the_failed_step_again_and_keeps_what_worked() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let run = failed(&test, script([step("reserve"), step("charge"), step("ship")])).await;
    let before = state(&test, "r").await;
    assert_eq!((before.failed_step.as_deref(), before.main_failed, before.retries), (Some("ship"), true, 0));
    assert_eq!(before.failure.as_deref(), Some("ship is broken"));

    world.fix();
    test.advance_time_by(HOUR).await;
    assert_eq!(retried(&test, &run).await, done("r-ship"));
    let calls = world.calls.lock().unwrap().clone();
    let key = |id: &str| format!("test.trip/r/{id}");
    assert_eq!(calls, [(key("reserve"), false), (key("charge"), false), (key("ship"), false), (key("ship"), true)]);
    let after = state(&test, "r").await;
    assert_eq!(ids(&after.journal), ["reserve", "charge", "ship"]);
    assert_eq!((after.failure, after.failed_step, after.main_failed), (None, None, false));
    assert_eq!((after.retries, after.rerun, after.armed), (1, false, None));
    assert!(after.ended_at > before.ended_at, "the time of the new end");
}

/// A step that failed on its last attempt has all its attempts again, and a run may be retried more than once.
#[tokio::test(start_paused = true)]
async fn a_retried_step_has_all_its_attempts_again() {
    let world = World::default();
    world.down.lock().unwrap().insert("ship".into());
    let test = node(&world).await;
    let run = trip("r").start(test.system(), script([step("reserve"), step("ship")])).await.unwrap();
    test.advance_time_by(HOUR).await;
    assert_eq!(world.called().len(), 1 + 7);
    run.retry().await.unwrap();
    test.advance_time_by(HOUR).await;
    assert_eq!(world.called(), ["ship"; 7]);
    assert_eq!(state(&test, "r").await.retries, 1);
    world.fix();
    assert_eq!(retried(&test, &run).await, done("r-ship"));
    assert_eq!(world.called(), ["ship"]);
    assert_eq!(state(&test, "r").await.retries, 2);
}

/// A step with a retry policy of its own has all the attempts of that policy again, and its error is told from others
/// under a context.
#[tokio::test(start_paused = true)]
async fn a_retried_step_has_all_attempts_of_its_own_policy_again() {
    let world = World::default();
    world.down.lock().unwrap().insert("ship".into());
    let test = node(&world).await;
    let run = trip("r").start(test.system(), script([step("reserve"), Op::Twice("ship".into())])).await.unwrap();
    test.advance_time_by(HOUR).await;
    assert_eq!(world.called(), ["reserve", "ship", "ship"]);
    let before = state(&test, "r").await;
    assert_eq!((before.failed_step.as_deref(), before.tries), (Some("ship"), 0));
    run.retry().await.unwrap();
    test.advance_time_by(HOUR).await;
    assert_eq!(world.called(), ["ship", "ship"]);
    world.fix();
    assert_eq!(retried(&test, &run).await, done("r-ship"));
}

/// The first row again, for an error that the flow handled first: a step that failed after it is forgotten with it.
#[tokio::test(start_paused = true)]
async fn a_retry_forgets_the_steps_that_failed_after_the_one_whose_error_was_passed_on() {
    let world = World::broken(&["ship", "notify"]);
    let test = node(&world).await;
    let run = failed(&test, script([step("reserve"), catch("ship"), catch("notify"), Op::Rethrow])).await;
    assert_eq!(state(&test, "r").await.failed_step.as_deref(), Some("ship"));
    assert_eq!(world.called(), ["reserve", "ship", "notify"]);
    world.fix();
    run.retry().await.unwrap();
    test.run_until_idle().await;
    assert!(matches!(run.result(SECOND).await.unwrap(), FlowOutcome::FlowDone { .. }));
    assert_eq!(world.called(), ["ship", "notify"]);
}

/// A run that saved anything but a failed step after the one that ended it refuses a retry, whose reason names that
/// entry: the refund of a caught error is never forgotten.
#[tokio::test(start_paused = true)]
async fn a_run_that_went_on_after_the_failed_step_refuses_a_retry() {
    let ask = || Op::Ask("undo".into());
    for (after, entry) in [(vec![step("refund")], "refund"), (vec![catch("notify"), ask()], "undo")] {
        let world = World::broken(&["ship", "notify"]);
        let test = node(&world).await;
        let ops = [step("charge"), catch("ship")].into_iter().chain(after).chain([Op::Rethrow]);
        let run = failed(&test, script(ops)).await;
        assert_eq!(state(&test, "r").await.failed_step.as_deref(), Some("ship"));
        world.called();
        world.fix();
        let why = format!(
            "test.trip/r cannot be retried: it went on after `ship` failed (`{entry}`) and may have undone earlier \
             steps; start a new run under another key"
        );
        assert_eq!(run.retry().await.unwrap_err(), ActorApiError::Invalid(why.clone()));
        assert!(refused(&test, "r").await.contains(&why));
        assert_eq!(world.called(), [""; 0]);
    }
}

/// The undo in a child run, awaited: a second start of that child would be refused and hang the run for ever, so the
/// retry is refused.
#[tokio::test(start_paused = true)]
async fn a_run_that_undid_its_work_in_a_child_run_refuses_a_retry() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let run = failed(&test, script([catch("ship"), Op::Child("undo".into()), Op::Rethrow])).await;
    assert_eq!(ids(&state(&test, "r").await.journal), ["ship", "undo", "undo:wait"]);
    let Err(ActorApiError::Invalid(why)) = run.retry().await else { panic!("a refusal") };
    assert!(why.contains("it went on after `ship` failed (`undo`)"), "{why}");
    assert!(refused(&test, "r").await.contains(&why));
    assert_eq!(run.status().await.unwrap(), FlowStatus::Failed);
}

/// The second row: a parallel step keeps the results of the calls that worked, wherever the failed ones stand.
#[tokio::test(start_paused = true)]
async fn a_retry_of_a_parallel_step_calls_only_the_failed_calls() {
    let world = World::broken(&["fetch:0", "fetch:2"]);
    let test = node(&world).await;
    let run = failed(&test, script([step("plan"), Op::All("fetch".into(), 4)])).await;
    let before = state(&test, "r").await;
    assert_eq!(before.failed_step.as_deref(), Some("fetch:0"));
    assert_eq!(ids(&before.journal), ["plan", "fetch:1", "fetch:3", "fetch:0", "fetch:2"], "the results first");
    world.called();
    world.fix();
    assert_eq!(retried(&test, &run).await, done("r-fetch:0,r-fetch:1,r-fetch:2,r-fetch:3"));
    assert_eq!(world.called(), ["fetch:0", "fetch:2"]);
}

/// The third row: an error of the flow's own right after failed steps goes back to the first of them.
#[tokio::test(start_paused = true)]
async fn an_error_made_from_the_failed_steps_goes_back_to_the_first_of_them() {
    let world = World::broken(&["early", "card", "invoice"]);
    let test = node(&world).await;
    let ops = [catch("early"), step("reserve"), catch("card"), catch("invoice"), Op::Reword];
    let run = failed(&test, script(ops)).await;
    let before = state(&test, "r").await;
    assert_eq!(before.failure.as_deref(), Some("no way: early is broken"));
    assert_eq!(before.failed_step.as_deref(), Some("card"));
    world.called();
    world.fix();
    // `early` was handled and other work came after it: its saved failure stays, and with it the flow's answer.
    let FlowOutcome::FlowFailed { reason, .. } = retried(&test, &run).await else { panic!("the reword stays") };
    assert_eq!(reason, "no way: early is broken");
    assert_eq!(world.called(), ["card", "invoice"]);
}

/// The fourth row: an error of the flow's code after other work keeps the whole journal, a handled failure included.
#[tokio::test(start_paused = true)]
async fn an_error_of_the_flows_code_keeps_the_whole_journal() {
    let world = World::broken(&["card", "code"]);
    let test = node(&world).await;
    let run = failed(&test, script([catch("card"), step("invoice"), Op::Code, step("ship")])).await;
    let before = state(&test, "r").await;
    assert_eq!((before.failure.as_deref(), before.failed_step), (Some("a bug"), None));
    assert_eq!(world.called(), ["card", "invoice"]);
    world.fix();
    assert_eq!(retried(&test, &run).await, done("r-ship"));
    assert_eq!(world.called(), ["ship"]);
    let after = state(&test, "r").await;
    assert!(matches!(&after.journal[0], JournalEntry::StepFailed { id, .. } if id == "card"));
}

/// The fourth row, for code that was not wrong: it undid its work and then failed in its own words. The retry calls no
/// step, so the refund stays, and the run ends the same way.
#[tokio::test(start_paused = true)]
async fn an_error_in_the_flows_own_words_after_an_undo_ends_the_same_way_again() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let run = failed(&test, script([step("charge"), catch("ship"), step("refund"), Op::Reword])).await;
    let before = state(&test, "r").await;
    assert_eq!(before.failed_step, None);
    assert_eq!(world.called(), ["charge", "ship", "refund"]);
    world.fix();
    let FlowOutcome::FlowFailed { reason, .. } = retried(&test, &run).await else { panic!("it fails again") };
    assert_eq!(reason, "no way: ship is broken");
    assert_eq!(world.called(), [""; 0], "no step is called");
    let after = state(&test, "r").await;
    assert_eq!((after.journal, after.failure, after.retries), (before.journal, before.failure, 1));
}

/// Sends a `Retry` past the handle's check, and gives the reason it was refused with. The run is unchanged.
async fn refused(test: &TestActors, key: &str) -> String {
    let before = test.state_json(&trip(key)).await;
    let retry = test.send(&trip(key), FlowMsg::Retry).await;
    test.run_until_idle().await;
    let outcome = test.outcome(&retry).await.expect("an outcome");
    assert_eq!(outcome.status, OutcomeStatus::Failed);
    assert_eq!(test.state_json(&trip(key)).await, before, "nothing changed");
    outcome.error.unwrap()
}

/// A run that has not failed refuses a retry: the handle says so and sends nothing, and so does the message itself.
#[tokio::test(start_paused = true)]
async fn a_run_that_has_not_failed_refuses_a_retry() {
    let world = World::default();
    let test = node(&world).await;
    let waits = Script { ops: vec![Op::Signal("go".into())], cleanup: vec!["undo".into()] };
    let run = trip("r").start(test.system(), waits).await.unwrap();
    test.run_until_idle().await;
    let check = async |status: &str| {
        let why = format!("test.trip/r is {status}; only a failed run can be retried");
        let before = (test.state_json(run.run()).await, test.pending(run.run()).await);
        assert_eq!(run.retry().await.unwrap_err(), ActorApiError::Invalid(why.clone()));
        assert_eq!((test.state_json(run.run()).await, test.pending(run.run()).await), before, "nothing was sent");
        assert!(refused(&test, "r").await.contains(&why));
    };
    check("running").await;

    run.cancel().await.unwrap();
    test.system().run_due_turns(1).await.unwrap();
    assert_eq!(run.status().await.unwrap(), FlowStatus::Cancelling);
    let why = run.retry().await.unwrap_err();
    assert!(why.to_string().contains("is cancelling"), "{why}");
    test.run_until_idle().await;
    check("cancelled").await;

    test.system().delete_actor(&run.run().address().unwrap()).await.unwrap();
    let run = trip("r").start(test.system(), script([step("a")])).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(run.result(SECOND).await.unwrap(), done("r-a"));
    check("done").await;

    let gone = trip("nobody").handle(test.system()).retry().await.unwrap_err();
    assert_eq!(gone, ActorApiError::NoSuchInstance("test.trip/nobody does not exist".into()));
}

/// A cleanup that saved something may have undone earlier steps: the run refuses a retry, also when the cleanup failed.
#[tokio::test(start_paused = true)]
async fn a_run_whose_cleanup_saved_something_refuses_a_retry() {
    for undo in [&["ship"][..], &["ship", "undo"]] {
        let world = World::broken(undo);
        let test = node(&world).await;
        let run = failed(&test, Script { ops: vec![step("ship")], cleanup: vec!["undo".into()] }).await;
        assert!(state(&test, "r").await.main_failed);
        world.fix();
        let why = "test.trip/r cannot be retried: its cleanup ran (`undo`) and may have undone earlier steps; start a \
                   new run under another key";
        assert_eq!(run.retry().await.unwrap_err(), ActorApiError::Invalid(why.into()));
        assert!(refused(&test, "r").await.contains(why));
    }
}

/// The message that stops the work of a request is an entry of the cleanup: the run refuses a retry.
#[tokio::test(start_paused = true)]
async fn a_run_that_stopped_the_work_of_a_request_refuses_a_retry() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let run = failed(&test, script([Op::AskStoppable("ask".into()), step("ship")])).await;
    world.fix();
    let Err(ActorApiError::Invalid(why)) = run.retry().await else { panic!("a refusal") };
    assert!(why.contains("its cleanup ran (`ask:cancel`)"), "{why}");
    assert!(refused(&test, "r").await.contains(&why));
}

/// A cleanup that failed before it saved anything undid nothing: after a failure of the main code the run can be
/// retried, and after a cancel it cannot.
#[tokio::test(start_paused = true)]
async fn a_failed_cleanup_that_saved_nothing_blocks_only_a_cancelled_run() {
    let world = World::broken(&["ship", "cleanup"]);
    let test = node(&world).await;
    let run = failed(&test, script([step("ship")])).await;
    let ended = state(&test, "r").await;
    assert_eq!(ended.failure.as_deref(), Some("ship is broken; cleanup: a bug in the cleanup"));
    assert_eq!((ended.main_failed, ended.failed_step.as_deref()), (true, Some("ship")));
    world.fix();
    assert_eq!(retried(&test, &run).await, done("r-ship"));

    test.system().delete_actor(&run.run().address().unwrap()).await.unwrap();
    world.breaks(&["cleanup"]);
    let run = trip("r").start(test.system(), script([Op::Signal("go".into())])).await.unwrap();
    test.run_until_idle().await;
    run.cancel().await.unwrap();
    test.run_until_idle().await;
    let ended = state(&test, "r").await;
    assert_eq!(ended.failure.as_deref(), Some("cleanup: a bug in the cleanup"));
    assert!(!ended.main_failed);
    let why = "test.trip/r was cancelled, and its cleanup failed; a cancelled run does not go on: start a new run \
               under another key";
    assert_eq!(run.retry().await.unwrap_err(), ActorApiError::Invalid(why.into()));
    assert!(refused(&test, "r").await.contains(why));
}

/// A run that failed before the release with this message: its reason tells whether its main code failed. One whose
/// reason starts like that of a failed cleanup is refused, not guessed.
#[tokio::test(start_paused = true)]
async fn a_run_that_failed_on_an_older_release_is_retried_when_its_reason_tells_enough() {
    let world = World::default();
    let test = node(&world).await;
    let old = |failure: &str| -> FlowState<Script, String> {
        let input = script([step("reserve"), step("ship")]);
        serde_json::from_value(json!({"input": input, "status": "failed", "failure": failure,
            "journal": [{"kind": "step", "id": "reserve", "result": "r-reserve"}]}))
        .unwrap()
    };
    test.create(&trip("r"), &old("ship is broken")).await;
    let run = trip("r").handle(test.system());
    assert_eq!(retried(&test, &run).await, done("r-ship"));
    assert_eq!(world.called(), ["ship"], "it saved no failed step");

    test.create(&trip("odd"), &old("cleanup: the disk is full")).await;
    let why = trip("odd").handle(test.system()).retry().await.unwrap_err().to_string();
    assert!(why.contains("was cancelled, and its cleanup failed"), "{why}");
}

/// `result` after a retry never gives the failure from before it: on the same handle and on a clone, also when the run
/// fails again at the same instant.
#[tokio::test(start_paused = true)]
async fn the_result_after_a_retry_is_never_the_old_failure() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let run = failed(&test, script([step("ship")])).await;
    let clone = run.clone();
    assert!(matches!(run.result(SECOND).await.unwrap(), FlowOutcome::FlowFailed { .. }));

    run.retry().await.unwrap();
    let why = "test.trip/r had not ended after 1s: it is failed, and has not handled its retry yet";
    assert_eq!(run.result(SECOND).await.unwrap_err(), ActorApiError::TimedOut(why.into()));
    assert_eq!(clone.result(SECOND).await.unwrap_err(), ActorApiError::TimedOut(why.into()));
    test.run_until_idle().await;
    assert!(matches!(run.result(SECOND).await.unwrap(), FlowOutcome::FlowFailed { .. }), "it failed again");
    let ended = state(&test, "r").await.ended_at;

    // Another handle retries at that instant; its second message finds the run running.
    world.fix();
    let other = trip("r").handle(test.system());
    other.retry().await.unwrap();
    other.retry().await.unwrap();
    test.run_until_idle().await;
    assert_eq!(other.result(SECOND).await.unwrap(), done("r-ship"));
    assert_eq!(run.result(SECOND).await.unwrap(), done("r-ship"));
    assert_eq!(state(&test, "r").await.ended_at, ended);
    assert_eq!(state(&test, "r").await.retries, 2);
}

/// The handle that retried a run gives the failure of a new run under the same key.
#[tokio::test(start_paused = true)]
async fn the_result_after_a_retry_is_that_of_a_new_run_under_the_key() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let run = failed(&test, script([step("ship")])).await;
    run.retry().await.unwrap();
    test.system().delete_actor(&run.run().address().unwrap()).await.unwrap();
    test.advance_time_by(SECOND).await;
    failed(&test, script([step("ship")])).await;
    assert!(matches!(run.result(SECOND).await.unwrap(), FlowOutcome::FlowFailed { .. }));
}

/// A reply that comes while the run is failed is kept for the wait after the retry; a signal kept before the failure is
/// too.
#[tokio::test(start_paused = true)]
async fn replies_and_signals_from_before_the_retry_are_not_lost() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let ops = [Op::Ask("ask".into()), step("ship"), Op::Answer("ask".into()), Op::Signal("go".into())];
    let run = trip("r").start(test.system(), script(ops)).await.unwrap();
    run.signal("go", "now").await.unwrap();
    test.run_until_idle().await;
    assert_eq!(state(&test, "r").await.replies, []);
    test.send(&Clerk, ClerkMsg::Answer { value: 7 }).await;
    test.run_until_idle().await;
    let before = state(&test, "r").await;
    assert_eq!((before.status, before.replies.len(), before.armed), (FlowStatus::Failed, 1, None));

    world.fix();
    assert_eq!(retried(&test, &run).await, done("now"));
}

/// A retry that goes back over a wait for a signal keeps the signal: its sender does not send it again. The signals of
/// a name are taken in the order they came, those that no wait took included.
#[tokio::test(start_paused = true)]
async fn a_signal_that_a_dropped_wait_took_is_there_for_the_retry() {
    // The error in the flow's own words, and the error of the step passed on.
    for end in [Op::Reword, Op::Rethrow] {
        let world = World::broken(&["ship"]);
        let test = node(&world).await;
        let signal = |name: &str| Op::Signal(name.into());
        let ops = [step("charge"), catch("ship"), signal("go"), signal("ok"), signal("go"), end, signal("go")];
        let run = trip("r").start(test.system(), script(ops)).await.unwrap();
        for (name, value) in [("go", "first"), ("ok", "fine"), ("go", "second"), ("go", "third")] {
            run.signal(name, value).await.unwrap();
        }
        test.run_until_idle().await;
        let before = state(&test, "r").await;
        assert_eq!((before.status, before.failed_step.as_deref()), (FlowStatus::Failed, Some("ship")));
        assert_eq!(ids(&before.journal), ["charge", "ship", "go", "ok", "go"]);
        assert_eq!(before.signals.len(), 1, "the third");
        world.fix();
        world.called();
        assert_eq!(retried(&test, &run).await, done("third"));
        assert_eq!(world.called(), ["ship"]);
        let after = state(&test, "r").await;
        let taken = |entry: &JournalEntry| match entry {
            JournalEntry::Signal { value, .. } => value.as_str().map(str::to_owned),
            _ => None,
        };
        let taken: Vec<String> = after.journal.iter().filter_map(taken).collect();
        assert_eq!((taken, after.signals.len()), (["first", "fine", "second", "third"].map(str::to_owned).to_vec(), 0));
    }
}

/// A run keeps at most 100 signals, and a retry does not lose one: it is refused when it would have to.
#[tokio::test(start_paused = true)]
async fn a_retry_that_would_keep_too_many_signals_is_refused() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let ops = [catch("ship"), Op::Signal("go".into()), Op::Signal("last".into()), Op::Reword];
    let run = trip("r").start(test.system(), script(ops)).await.unwrap();
    run.signal("go", "now").await.unwrap();
    test.run_until_idle().await;
    for n in 0..99 {
        run.signal("spare", &n.to_string()).await.unwrap();
    }
    run.signal("last", "now").await.unwrap();
    test.run_until_idle().await;
    let ended = state(&test, "r").await;
    assert_eq!((ended.status, ended.signals.len()), (FlowStatus::Failed, 99));
    let why = "test.trip/r cannot be retried: it would keep 101 signals that no wait has taken, and the most is 100; \
               start a new run under another key";
    assert_eq!(run.retry().await.unwrap_err(), ActorApiError::Invalid(why.into()));
    assert!(refused(&test, "r").await.contains(why));
}

/// A retry that goes back over the wait for a permit keeps the grant: the pool hears nothing of it, and the run gives
/// the permit back once.
#[tokio::test(start_paused = true)]
async fn a_permit_that_a_dropped_wait_took_is_there_for_the_retry() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let id = || "permit".to_owned();
    let ops = [Op::Permit(id()), catch("ship"), Op::Permitted(id()), Op::Reword, Op::Release(id())];
    let run = failed(&test, script(ops)).await;
    assert_eq!(ids(&state(&test, "r").await.journal), ["permit", "ship", "permit:wait"]);
    let pool = async || test.state::<_, PermitsState>(&pool()).await;
    let held = pool().await;
    assert_eq!((held.holders.len(), held.waiting.len()), (1, 0));

    // It fails again: the grant goes through as many retries as it takes.
    run.retry().await.unwrap();
    test.run_until_idle().await;
    assert_eq!(pool().await, held, "the same grant, and nobody waits");
    world.fix();
    world.called();
    assert!(matches!(retried(&test, &run).await, FlowOutcome::FlowDone { .. }));
    assert_eq!(world.called(), ["ship"]);
    let after = pool().await;
    assert_eq!((after.holders.len(), after.waiting.len()), (0, 0), "given back");
}

/// A grant that comes to a failed run waits for the retry when there can be one, and goes back to the pool otherwise.
#[tokio::test(start_paused = true)]
async fn a_late_grant_is_kept_for_a_retry_or_goes_back() {
    for undo in [vec![], vec!["undo".to_owned()]] {
        let world = World::broken(&["ship"]);
        let test = node(&world).await;
        let id = || "permit".to_owned();
        let holder = [Op::Permit(id()), Op::Permitted(id()), Op::Signal("go".into()), Op::Release(id())];
        let holder = trip("holder").start(test.system(), script(holder)).await.unwrap();
        test.run_until_idle().await;
        let ops = vec![Op::Permit(id()), step("ship"), Op::Permitted(id()), Op::Release(id())];
        let run = failed(&test, Script { ops, cleanup: undo.clone() }).await;
        holder.signal("go", "now").await.unwrap();
        test.run_until_idle().await;
        let held = test.state::<_, PermitsState>(&pool()).await.holders.len();
        if undo.is_empty() {
            assert_eq!((held, state(&test, "r").await.replies.len()), (1, 1), "kept for the retry");
            world.fix();
            assert_eq!(retried(&test, &run).await, done("r-ship"));
            assert_eq!(test.state::<_, PermitsState>(&pool()).await.holders.len(), 0);
        } else {
            assert_eq!((held, state(&test, "r").await.replies.len()), (0, 0), "nobody will use it");
        }
    }
}

/// An actor that started the run gets its failure and then the end of the retry, as two messages; when the retry comes
/// before the first outcome went out, it gets only the new end.
#[tokio::test(start_paused = true)]
async fn an_actor_caller_gets_the_outcome_of_the_retry_too() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    test.send(&Ticket, TicketMsg::Begin { key: "r".into(), script: script([step("ship")]) }).await;
    test.run_until_idle().await;
    let got = async || test.state::<_, TicketState>(&Ticket).await.got;
    assert_eq!(got().await, ["failed ship is broken"]);
    let run = trip("r").handle(test.system());
    // The same failure again, at the same instant: neither message is taken for a copy of the other.
    run.retry().await.unwrap();
    test.run_until_idle().await;
    assert_eq!(got().await, ["failed ship is broken", "failed ship is broken"]);
    world.fix();
    assert_eq!(retried(&test, &run).await, done("r-ship"));
    assert_eq!(got().await, ["failed ship is broken", "failed ship is broken", "done r-ship"]);

    world.breaks(&["ship"]);
    test.send(&Ticket, TicketMsg::Begin { key: "second".into(), script: script([step("ship")]) }).await;
    test.system().run_due_turns(1).await.unwrap(); // the ticket creates the run
    while state(&test, "second").await.status != FlowStatus::Failed {
        test.system().run_due_turns(1).await.unwrap();
    }
    assert!(!state(&test, "second").await.replied, "the outcome is due");
    world.fix();
    trip("second").handle(test.system()).retry().await.unwrap();
    // Ahead of the armed `Continue` that would send the outcome.
    let pending = test.pending(&trip("second")).await;
    test.system().cancel(&pending[0].id).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(got().await[3..], ["done r-ship"]);
}

/// A flow that waited for the run got its failure once: its wait is decided, and it ignores the outcome of the retry.
#[tokio::test(start_paused = true)]
async fn a_flow_caller_keeps_the_failure_it_got() {
    let world = World::broken(&["ship"]);
    let test = node(&world).await;
    let boss = FlowRun::<Boss>::named("b").start(test.system(), script([step("ship")])).await.unwrap();
    test.run_until_idle().await;
    let before = test.state_json(boss.run()).await.unwrap();
    assert!(before["journal"][2]["result"].as_str().unwrap().contains("ship is broken"));
    world.fix();
    let child = trip("child").handle(test.system());
    child.retry().await.unwrap();
    test.run_until_idle().await;
    assert_eq!(child.status().await.unwrap(), FlowStatus::Done);
    assert!(state(&test, "child").await.replied, "the outcome was sent again");
    assert_eq!(test.state_json(boss.run()).await.unwrap(), before, "and changed nothing");
    boss.signal("go", &()).await.unwrap();
    test.run_until_idle().await;
    let FlowOutcome::FlowDone { output, .. } = boss.result(SECOND).await.unwrap() else { panic!("the boss ends") };
    assert!(output.contains("ship is broken"));
}

/// A retry drops the removal of the failed run: the message armed for it does nothing, and the new end arms its own.
#[tokio::test(start_paused = true)]
async fn a_retried_run_is_kept_from_its_new_end() {
    let world = World { keep: Some(HOUR), ..World::broken(&["ship"]) };
    let test = node(&world).await;
    let run = failed(&test, script([step("ship"), Op::Signal("go".into())])).await;
    assert!(state(&test, "r").await.removes_at.is_some());
    world.fix();
    run.retry().await.unwrap();
    test.advance_time_by(2 * HOUR).await;
    let waiting = state(&test, "r").await;
    assert_eq!((waiting.status, waiting.removes_at), (FlowStatus::Running, None));
    run.signal("go", "now").await.unwrap();
    test.run_until_idle().await;
    assert_eq!(run.result(SECOND).await.unwrap(), done("now"));
    test.advance_time_by(HOUR / 2).await;
    assert!(test.exists(run.run()).await);
    test.advance_time_by(HOUR).await;
    assert!(!test.exists(run.run()).await);
}
