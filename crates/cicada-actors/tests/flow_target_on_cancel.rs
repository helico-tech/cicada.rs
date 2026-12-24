//! `Target::on_cancel` (ADR 0116) on virtual time with `TestActors`: the message that a flow saves with a request, and
//! that its run sends by itself when it is cancelled or fails, once for each request without a reply, before the
//! flow's own cleanup.

use std::time::Duration;

use cicada::prelude::*;
use cicada::{ActorSystem, Store};
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus, JournalEntry, ReplyTo, Step, Target,
};
use cicada_test::{TestActors, claim_and_abandon};
use serde::{Deserialize, Serialize};
use serde_json::json;

const SECOND: Duration = Duration::from_secs(1);
const LEASE: Duration = Duration::from_secs(30);

/// `jobs/<name>`: works until it is told to stop or to end.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Job(String);

impl ActorRef for Job {
    const TYPE: &'static str = "jobs";
    type Message = JobMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum JobMsg {
    /// Starts; the job answers through `reply` when it ends.
    Start { reply: ReplyTo<String> },
    /// Ends the job after five seconds.
    Stop { why: String },
    /// Ends the job now.
    End { how: String },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
struct JobState {
    reply: Option<ReplyTo<String>>,
    /// The `why` of each `Stop`.
    stops: Vec<String>,
    ended: bool,
}

struct JobActor;

impl Actor for JobActor {
    type Ref = Job;
    type State = JobState;

    async fn handle(&self, turn: &mut Turn<Self>, msg: JobMsg) -> HandlerResult {
        match msg {
            JobMsg::Start { reply } => turn.state_mut().reply = Some(reply),
            JobMsg::Stop { why } => {
                turn.state_mut().stops.push(why);
                let end = JobMsg::End { how: "stopped".into() };
                turn.send_self_with(end, SendOptions::new().delay(5 * SECOND))?;
            }
            JobMsg::End { how } if !turn.state().ended => {
                turn.state_mut().ended = true;
                if let Some(reply) = turn.state().reply.clone() {
                    reply.send(turn, &how).await?;
                }
            }
            JobMsg::End { .. } => {}
        }
        Ok(())
    }
}

/// What the main code does after it started its jobs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
enum Then {
    /// Waits for the first job, then sleeps.
    Wait,
    /// Waits for the first job for so many seconds, then sleeps.
    WaitFor(u64),
    /// Sleeps.
    Sleep,
    /// Fails for good.
    Fail,
}

/// The ids of the requests, which are the names of the jobs too, and what comes then.
type Plan = (Vec<String>, Then);

struct Work;

impl Flow for Work {
    const TYPE: &'static str = "test.work";
    type Input = Plan;
    type Output = ();

    async fn run(&self, step: &mut Step, (jobs, then): Plan) -> HandlerResult {
        let mut requests = Vec::new();
        for id in jobs {
            let job = Job(id.clone());
            let initial = JobState::default();
            let target = Target::child(&job, &initial).on_cancel(JobMsg::Stop { why: "cancelled".into() });
            requests.push(step.request(&id, target, |reply| JobMsg::Start { reply }).await?);
        }
        match then {
            Then::Wait => drop(step.wait("ended", &requests[0]).await?),
            Then::WaitFor(seconds) => {
                let _ = step.wait_timeout("ended", &requests[0], Duration::from_secs(seconds)).await?;
            }
            Then::Sleep => {}
            Then::Fail => return Err(HandlerError::permanent("no more")),
        }
        step.sleep("hold", 3600 * SECOND).await
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, _: Plan) -> HandlerResult {
        cleanup.run("own", |_key| async { Ok::<_, HandlerError>(()) }).await
    }
}

fn run() -> FlowRun<Work> {
    FlowRun::named("w")
}

fn job(name: &str) -> Job {
    Job(name.to_owned())
}

fn plan(jobs: &[&str], then: Then) -> Plan {
    (jobs.iter().map(|&job| job.to_owned()).collect(), then)
}

/// A node with the run `w` of `plan`, as far as it can go.
async fn started(plan: Plan) -> TestActors {
    let test = TestActors::builder().with(|n| n.host(JobActor).host(FlowActor::new(Work))).build().await.unwrap();
    run().start(test.system(), plan).await.unwrap();
    test.run_until_idle().await;
    test
}

async fn state(test: &TestActors) -> FlowState<Plan, ()> {
    test.state(&run()).await
}

/// The run's status, and the ids of its cleanup journal, separated by spaces.
async fn cleanup(test: &TestActors) -> (FlowStatus, String) {
    let state = state(test).await;
    let ids: Vec<&str> = state.cleanup.iter().map(JournalEntry::id).collect();
    (state.status, ids.join(" "))
}

/// How many `Stop` messages the job `name` handled.
async fn stops(test: &TestActors, name: &str) -> usize {
    test.state::<_, JobState>(&job(name)).await.stops.len()
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_run_stops_its_open_request_and_waits_for_its_end_before_the_flows_own_cleanup() {
    let test = started(plan(&["a"], Then::Wait)).await;
    let saved = serde_json::to_value(&state(&test).await.journal[0]).unwrap();
    assert_eq!(saved["onCancel"], json!({"type": "Stop", "payload": {"why": "cancelled"}}));

    test.send(&run(), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(cleanup(&test).await, (FlowStatus::Cancelling, "a:cancel a:wait".into()), "it waits for the end");
    test.advance_time_by(5 * SECOND).await;
    assert_eq!(cleanup(&test).await, (FlowStatus::Cancelled, "a:cancel a:wait own".into()));
    assert_eq!(stops(&test, "a").await, 1);
    assert!(test.failures().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_failed_run_stops_every_open_request_first_and_then_waits_for_each() {
    let test = started(plan(&["a", "b"], Then::Fail)).await;
    assert_eq!((stops(&test, "a").await, stops(&test, "b").await), (1, 1), "both, before the first wait ended");
    test.advance_time_by(5 * SECOND).await;
    assert_eq!(cleanup(&test).await, (FlowStatus::Failed, "a:cancel b:cancel a:wait b:wait own".into()));
    assert_eq!(state(&test).await.failure.as_deref(), Some("no more"));
}

/// The reply counts when the run has it, also when the main code never took it.
#[tokio::test(start_paused = true)]
async fn a_request_with_a_reply_gets_nothing() {
    for then in [Then::Wait, Then::Sleep] {
        let test = started(plan(&["a", "b"], then.clone())).await;
        test.send(&job("a"), JobMsg::End { how: "done".into() }).await;
        test.run_until_idle().await;
        test.send(&run(), FlowMsg::Cancel).await;
        test.advance_time_by(5 * SECOND).await;
        assert_eq!(cleanup(&test).await, (FlowStatus::Cancelled, "b:cancel b:wait own".into()), "{then:?}");
        assert_eq!((stops(&test, "a").await, stops(&test, "b").await), (0, 1), "{then:?}");
    }
}

/// `b` ends while the run is about to stop `a`: it gets no message, and later replays agree.
#[tokio::test(start_paused = true)]
async fn a_reply_that_comes_early_in_the_cleanup_spares_its_request() {
    let test = started(plan(&["a", "b"], Then::Sleep)).await;
    test.send(&job("b"), JobMsg::End { how: "done".into() }).await;
    test.send(&run(), FlowMsg::Cancel).await;
    test.advance_time_by(5 * SECOND).await;
    assert_eq!(cleanup(&test).await, (FlowStatus::Cancelled, "a:cancel a:wait own".into()));
    assert_eq!((stops(&test, "a").await, stops(&test, "b").await), (1, 0));
}

/// A main wait that timed out decided on the request: the message goes out, and no wait can name the request again.
#[tokio::test(start_paused = true)]
async fn a_request_whose_wait_timed_out_is_stopped_without_a_wait() {
    let test = started(plan(&["a"], Then::WaitFor(10))).await;
    test.advance_time_by(10 * SECOND).await;
    assert_eq!(stops(&test, "a").await, 0, "a timeout alone stops nothing");
    test.send(&run(), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(cleanup(&test).await, (FlowStatus::Cancelled, "a:cancel own".into()));
    assert_eq!(stops(&test, "a").await, 1);
    test.advance_time_by(5 * SECOND).await;
    assert!(test.failures().await.is_empty(), "the late reply is dropped");
}

async fn second_node(store: &Store) -> ActorSystem {
    let second = ActorSystem::builder(store.clone()).host(JobActor).host(FlowActor::new(Work)).build();
    second.start().await.unwrap();
    second
}

/// The node dies in the middle of the cleanup: once after each number of turns, with the run's next turn claimed if one
/// is due. Another node takes over.
#[tokio::test(start_paused = true)]
async fn a_restart_anywhere_in_the_cleanup_sends_the_message_once() {
    let flows = [run().address().unwrap().type_name().clone()].into();
    let mut died_after = Vec::new();
    for turns in 0.. {
        let test = started(plan(&["a", "b"], Then::Wait)).await;
        test.send(&run(), FlowMsg::Cancel).await;
        let mut ran = 0;
        while ran < turns && cleanup(&test).await.0 != FlowStatus::Cancelled {
            match test.system().run_due_turns(1).await.unwrap() {
                0 => tokio::time::sleep(SECOND).await,
                _ => ran += 1,
            }
        }
        let (status, ids) = cleanup(&test).await;
        if status == FlowStatus::Cancelled {
            break;
        }
        died_after.push(ids);
        claim_and_abandon(test.store(), &flows, LEASE, 1).await.unwrap();

        let second = second_node(test.store()).await;
        tokio::time::sleep(LEASE + 30 * SECOND).await;
        second.stop().await;
        let ended = (FlowStatus::Cancelled, "a:cancel b:cancel a:wait b:wait own".to_owned());
        assert_eq!(cleanup(&test).await, ended, "after {turns} turns");
        assert_eq!((stops(&test, "a").await, stops(&test, "b").await), (1, 1), "after {turns} turns");
    }
    died_after.dedup();
    let entries: Vec<usize> = died_after.iter().map(|ids| ids.split_whitespace().count()).collect();
    assert_eq!(entries, [0, 1, 2, 3, 4, 5], "before the cleanup, and after each of its entries: {died_after:?}");
}

/// A flow whose one send or request has a message for a cancel that is refused.
struct Refused;

impl Flow for Refused {
    const TYPE: &'static str = "test.refused";
    type Input = u32;
    type Output = ();

    async fn run(&self, step: &mut Step, case: u32) -> HandlerResult {
        let job = job("j");
        let initial = JobState::default();
        let target = Target::child(&job, &initial);
        let stop = |why: &str| JobMsg::Stop { why: why.into() };
        match case {
            0 => step.send("job", target.on_cancel(stop("x")), stop("now")).await,
            1 => {
                let long = "a".repeat(94);
                step.request(&long, target.on_cancel(stop("x")), |reply| JobMsg::Start { reply }).await.map(drop)
            }
            _ => step.request("job", target.on_cancel(stop("\0")), |reply| JobMsg::Start { reply }).await.map(drop),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_plain_send_a_long_id_and_a_message_that_cannot_be_saved_are_refused_with_nothing_sent() {
    for (case, why) in [
        (0, "send `job` has an `on_cancel` message, which only a request takes"),
        (1, "at most 93 characters, was 94"),
        (2, "the `on_cancel` message of request `job` cannot be saved: a string holds a NUL character"),
    ] {
        let test =
            TestActors::builder().with(|n| n.host(JobActor).host(FlowActor::new(Refused))).build().await.unwrap();
        FlowRun::<Refused>::named("r").start(test.system(), case).await.unwrap();
        test.run_until_idle().await;
        let failures = test.failures().await;
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].error.as_deref().unwrap().contains(why), "{failures:?}");
        assert!(!test.exists(&job("j")).await);
    }
}

#[test]
fn a_request_without_the_message_has_none_on_the_wire() {
    let old = json!({"kind": "send", "id": "a", "to": "jobs/a", "message": "m1", "create": null, "reply": true});
    let entry: JournalEntry = serde_json::from_value(old.clone()).unwrap();
    assert!(matches!(entry, JournalEntry::Send { on_cancel: None, .. }));
    assert_eq!(serde_json::to_value(&entry).unwrap(), old);
}

/// Runs a `Work` flow as its child, and cancels it when it is cancelled.
struct Outer;

impl Flow for Outer {
    const TYPE: &'static str = "test.outer";
    type Input = Plan;
    type Output = ();

    async fn run(&self, step: &mut Step, plan: Plan) -> HandlerResult {
        let (inner, initial) = (run(), FlowState::<Plan, ()>::new(plan));
        let target = Target::child(&inner, &initial).on_cancel(FlowMsg::Cancel);
        let work = step.request_flow::<Work>("work", target).await?;
        step.wait("worked", &work).await.map(drop)
    }
}

#[tokio::test(start_paused = true)]
async fn a_cancel_goes_down_a_tree_of_runs_and_each_waits_for_the_ones_below() {
    let test = TestActors::builder()
        .with(|n| n.host(JobActor).host(FlowActor::new(Work)).host(FlowActor::new(Outer)))
        .build()
        .await
        .unwrap();
    let outer = FlowRun::<Outer>::named("o");
    let handle = outer.start(test.system(), plan(&["a"], Then::Wait)).await.unwrap();
    test.run_until_idle().await;
    test.send(&outer, FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(
        (handle.status().await.unwrap(), state(&test).await.status),
        (FlowStatus::Cancelling, FlowStatus::Cancelling)
    );
    test.advance_time_by(5 * SECOND).await;
    assert_eq!(
        (handle.status().await.unwrap(), state(&test).await.status),
        (FlowStatus::Cancelled, FlowStatus::Cancelled)
    );
    assert_eq!(stops(&test, "a").await, 1);
}
