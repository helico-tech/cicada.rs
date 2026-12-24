//! Flow and actor callers of the same port, with replies sent in a later turn.

mod common;

use cicada::FailureCause;
use cicada::prelude::*;
use cicada::store::OutcomeStatus;
use cicada::turn::TurnError;
use cicada_actors::{Flow, FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus, JournalEntry, ReplyRoute, Step};
use cicada_test::TestActors;
use common::{WitnessActor, told, witness};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Serialize, Deserialize)]
struct Job;

impl ActorRef for Job {
    const TYPE: &'static str = "jobs";
    type Message = JobMsg;
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum JobMsg {
    Start { reply: ReplyRoute<JobReply> },
    Finish,
    Invalid { reply: ReplyRoute<u32> },
    Reject { reply: ReplyRoute<JobReply> },
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum JobReply {
    Finished { size: u32 },
}

#[derive(Default, Serialize, Deserialize, JsonSchema)]
struct JobState {
    reply: Option<ReplyRoute<JobReply>>,
}

struct JobActor;

impl Actor for JobActor {
    type Ref = Job;
    type State = JobState;

    async fn handle(&self, turn: &mut Turn<Self>, message: JobMsg) -> HandlerResult {
        match message {
            JobMsg::Start { reply } => turn.state_mut().reply = Some(reply),
            JobMsg::Finish => {
                let reply = turn.state_mut().reply.take().expect("the request was saved");
                reply.send(turn, &JobReply::Finished { size: 5 }).await?;
            }
            JobMsg::Invalid { reply } => {
                let future = reply.send(turn, &5);
                drop(reply);
                assert!(matches!(future.await, Err(TurnError::Invalid(_))));
            }
            JobMsg::Reject { reply } => {
                let error = reply.send(turn, &JobReply::Finished { size: 5 }).await.unwrap_err();
                assert!(matches!(error, TurnError::SendRejected { to, message_type, .. }
                    if to == Job.address().unwrap() && message_type == "Finished"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Caller;

impl ActorRef for Caller {
    const TYPE: &'static str = "caller";
    type Message = CallerMsg;
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CallerMsg {
    Ask { correlation: Option<String> },
    Finished { size: u32 },
}

#[derive(Default, Serialize, Deserialize, JsonSchema)]
struct CallerState {
    size: Option<u32>,
    correlation: Option<String>,
}

struct CallerActor;

impl Actor for CallerActor {
    type Ref = Caller;
    type State = CallerState;

    async fn handle(&self, turn: &mut Turn<Self>, message: CallerMsg) -> HandlerResult {
        match message {
            CallerMsg::Ask { correlation } => {
                let mut reply = ReplyRoute::actor(turn.self_address().clone());
                if let Some(id) = correlation {
                    reply = reply.correlation(id);
                }
                turn.send(&Job, JobMsg::Start { reply })?;
            }
            CallerMsg::Finished { size } => {
                let correlation = turn.message().correlation_id.clone();
                *turn.state_mut() = CallerState { size: Some(size), correlation };
            }
        }
        Ok(())
    }
}

struct Build;

impl Flow for Build {
    const TYPE: &'static str = "build";
    type Input = ();
    type Output = ();

    async fn run(&self, step: &mut Step, (): ()) -> HandlerResult {
        let request = step.request("start", &Job, |r| JobMsg::Start { reply: r.into() }).await?;
        let JobReply::Finished { size } = step.wait("finished", &request).await?;
        step.run("record", |_| async move { Ok::<_, HandlerError>(size) }).await?;
        Ok(())
    }
}

async fn node() -> TestActors {
    let test = TestActors::builder()
        .with(|node| node.host(JobActor).host(CallerActor).host(FlowActor::new(Build)))
        .build()
        .await
        .unwrap();
    test.create(&Job, &JobState::default()).await;
    test.create(&Caller, &CallerState::default()).await;
    test
}

#[tokio::test(start_paused = true)]
async fn an_actor_gets_a_later_reply_in_its_own_family_with_its_correlation_id() {
    let test = node().await;
    let caller = Caller.address().unwrap();
    for (correlation, expected) in [(Some("c1"), "c1"), (None, "finish")] {
        test.send(&Caller, CallerMsg::Ask { correlation: correlation.map(str::to_owned) }).await;
        test.run_until_idle().await;
        assert!(test.state::<_, JobState>(&Job).await.reply.is_some());

        test.system().pause_mailbox(&caller).await.unwrap();
        let finish = test.send_with(&Job, JobMsg::Finish, SendOptions::new().correlation_id("finish")).await;
        test.run_until_idle().await;
        let pending = test.pending(&Caller).await;
        let [reply] = pending.as_slice() else { panic!("expected one pending reply: {pending:?}") };
        assert_eq!(reply.message_type, "Finished");
        assert_eq!(reply.payload, json!({"size": 5}));
        assert_eq!(reply.correlation_id.as_deref(), Some(expected));
        assert_eq!(reply.caused_by.as_ref(), Some(&finish.id));
        assert_eq!(reply.deliver_at, test.now());
        assert!(reply.retry.is_none());
        assert!(reply.retention.is_none());

        test.system().resume_mailbox(&caller).await.unwrap();
        test.run_until_idle().await;
        let received: CallerState = test.state(&Caller).await;
        assert_eq!(received.size, Some(5));
        assert_eq!(received.correlation.as_deref(), Some(expected));
    }
    assert!(test.failures().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_flow_wait_receives_the_ports_reply() {
    let test = node().await;
    let run = FlowRun::<Build>::named("b1");
    test.create(&run, &FlowState::<_>::new(())).await;
    test.send(&run, FlowMsg::Continue).await;
    test.run_until_idle().await;
    let waiting: FlowState<()> = test.state(&run).await;
    assert_eq!(waiting.status, FlowStatus::Running);
    assert!(waiting.armed.is_none());
    assert!(matches!(waiting.journal.last(), Some(JournalEntry::Wait { outcome: None, .. })));

    test.send(&Job, JobMsg::Finish).await;
    test.run_until_idle().await;
    let done: FlowState<()> = test.state(&run).await;
    assert_eq!(done.status, FlowStatus::Done);
    assert!(
        matches!(done.journal.last(), Some(JournalEntry::Step { id, result, .. }) if id == "record" && *result == json!(5))
    );
    assert!(test.failures().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_scalar_reply_is_invalid_and_buffers_nothing() {
    let test = node().await;
    let reply = ReplyRoute::actor(Caller.address().unwrap());
    let invalid = test.send(&Job, JobMsg::Invalid { reply }).await;
    assert_eq!(test.run_until_idle().await, 1);
    assert_eq!(test.outcome(&invalid).await.unwrap().status, OutcomeStatus::Done);
    assert!(test.pending(&Caller).await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_reply_whose_type_name_the_caller_lacks_is_rejected() {
    let test = node().await;
    let reply = ReplyRoute::actor(Job.address().unwrap());
    let rejected = test.send(&Job, JobMsg::Reject { reply }).await;
    assert_eq!(test.run_until_idle().await, 1);
    assert_eq!(test.outcome(&rejected).await.unwrap().status, OutcomeStatus::Done);
    assert!(test.pending(&Job).await.is_empty());
}

// A reply to a caller that may be gone goes out from a self-message's turn.

#[derive(Clone, Serialize, Deserialize)]
struct Task;

impl ActorRef for Task {
    const TYPE: &'static str = "tasks";
    type Message = TaskMsg;
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum TaskMsg {
    /// Saves the caller's route.
    Begin { reply: ReplyRoute<JobReply> },
    /// Records the result; replies in this turn when `inline`, else from a `SendReply` to itself.
    Done { inline: bool },
    /// Sends the reply in a turn of its own.
    SendReply { reply: ReplyRoute<JobReply>, size: u32 },
    /// Any later work.
    Ping,
}

#[derive(Default, Serialize, Deserialize, JsonSchema)]
struct TaskState {
    reply: Option<ReplyRoute<JobReply>>,
    done: bool,
    pings: u32,
}

struct TaskActor;

impl Actor for TaskActor {
    type Ref = Task;
    type State = TaskState;

    async fn handle(&self, turn: &mut Turn<Self>, message: TaskMsg) -> HandlerResult {
        match message {
            TaskMsg::Begin { reply } => turn.state_mut().reply = Some(reply),
            TaskMsg::Done { inline } => {
                let reply = turn.state_mut().reply.take().expect("the request was saved");
                turn.state_mut().done = true;
                if inline {
                    reply.send(turn, &JobReply::Finished { size: 7 }).await?;
                } else {
                    turn.send_self(TaskMsg::SendReply { reply, size: 7 })?;
                }
            }
            TaskMsg::SendReply { reply, size } => {
                reply.send(turn, &JobReply::Finished { size }).await?;
            }
            TaskMsg::Ping => turn.state_mut().pings += 1,
        }
        Ok(())
    }
}

/// A node with `tasks/_`, which `caller/_` asked with the correlation id `c7`, and the witness, which watches the
/// tasks.
async fn asked() -> TestActors {
    let test = TestActors::builder()
        .with(|node| node.host(TaskActor).host(CallerActor).host(WitnessActor))
        .build()
        .await
        .unwrap();
    test.create(&Task, &TaskState::default()).await;
    test.create(&Caller, &CallerState::default()).await;
    witness(&test, Task::TYPE).await;
    let reply = ReplyRoute::actor(Caller.address().unwrap()).correlation("c7");
    test.send(&Task, TaskMsg::Begin { reply }).await;
    test.run_until_idle().await;
    test
}

#[tokio::test(start_paused = true)]
async fn a_reply_from_a_self_message_to_a_gone_caller_fails_only_that_message() {
    let test = asked().await;
    test.system().delete_actor(&Caller.address().unwrap()).await.unwrap();
    let done = test.send(&Task, TaskMsg::Done { inline: false }).await;
    test.run_until_idle().await;
    assert_eq!(test.outcome(&done).await.unwrap().status, OutcomeStatus::Done);
    let state: TaskState = test.state(&Task).await;
    assert!(state.done && state.reply.is_none());

    let failed = told(&test).await;
    let [failure] = failed.as_slice() else { panic!("expected one failure: {failed:?}") };
    assert_eq!((failure.message_type.as_str(), failure.cause), ("SendReply", FailureCause::Commit));
    assert_eq!(failure.from.as_ref(), Some(&Task.address().unwrap()));
    assert_eq!(failure.attempts, 1, "a rejected commit is not tried again");
    let outcomes = test.failures().await;
    assert_eq!(outcomes.iter().map(|o| &o.message_id).collect::<Vec<_>>(), [&failure.message_id]);
    assert_eq!(outcomes[0].status, OutcomeStatus::Failed);

    let ping = test.send(&Task, TaskMsg::Ping).await;
    test.run_until_idle().await;
    assert_eq!(test.outcome(&ping).await.unwrap().status, OutcomeStatus::Done);
    assert_eq!(test.state::<_, TaskState>(&Task).await.pings, 1);
}

#[tokio::test(start_paused = true)]
async fn a_reply_from_a_self_message_reaches_a_present_caller_with_the_routes_correlation_id() {
    let test = asked().await;
    test.send_with(&Task, TaskMsg::Done { inline: false }, SendOptions::new().correlation_id("done")).await;
    test.run_until_idle().await;
    let received: CallerState = test.state(&Caller).await;
    assert_eq!(received.size, Some(7));
    assert_eq!(received.correlation.as_deref(), Some("c7"));
    assert!(test.state::<_, TaskState>(&Task).await.done);
    assert!(told(&test).await.is_empty());
    assert!(test.failures().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_reply_in_the_working_turn_to_a_gone_caller_fails_that_turn_and_its_work() {
    let test = asked().await;
    test.system().delete_actor(&Caller.address().unwrap()).await.unwrap();
    let done = test.send(&Task, TaskMsg::Done { inline: true }).await;
    test.run_until_idle().await;
    assert_eq!(test.outcome(&done).await.unwrap().status, OutcomeStatus::Failed);
    let state: TaskState = test.state(&Task).await;
    assert!(!state.done && state.reply.is_some(), "nothing of the turn committed");

    let failed = told(&test).await;
    let [failure] = failed.as_slice() else { panic!("expected one failure: {failed:?}") };
    assert_eq!((failure.message_id.clone(), failure.cause), (done.id.clone(), FailureCause::Commit));
}
