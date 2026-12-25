//! `FlowHandle` on virtual time with `TestActors`: a run's result for each end, a timeout that leaves the run alone, a
//! handle for a run somebody else started, and what the wait does with a read that fails.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::{ActorApi, ActorApiError, ActorCalls, SendReceipt};
use cicada_actors::{Cleanup, Flow, FlowActor, FlowHandle, FlowOutcome, FlowRun, FlowState, FlowStatus, Step};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const SECOND: Duration = Duration::from_secs(1);
const HOUR: Duration = Duration::from_secs(3600);

/// Sleeps `sleep` seconds when not zero, then fails with `fail` when given, or returns `done`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Job {
    sleep: u64,
    fail: Option<String>,
}

struct Work;

impl Flow for Work {
    const TYPE: &'static str = "test.work";
    type Input = Job;
    type Output = String;

    async fn run(&self, step: &mut Step, job: Job) -> Result<String, HandlerError> {
        if job.sleep > 0 {
            step.sleep("nap", Duration::from_secs(job.sleep)).await?;
        }
        match job.fail {
            Some(reason) => Err(HandlerError::permanent(reason)),
            None => Ok("done".to_owned()),
        }
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, _job: Job) -> HandlerResult {
        cleanup.run("undo", |_key| async { Ok::<_, HandlerError>(()) }).await
    }
}

async fn node() -> TestActors {
    TestActors::builder().with(|node| node.host(FlowActor::new(Work))).build().await.unwrap()
}

fn work(key: &str) -> FlowRun<Work> {
    FlowRun::named(key)
}

fn sleeping(sleep: u64) -> Job {
    Job { sleep, fail: None }
}

fn done(key: &str) -> FlowOutcome<String> {
    FlowOutcome::FlowDone { run: work(key).address().unwrap(), output: "done".into() }
}

#[tokio::test(start_paused = true)]
async fn a_started_run_gives_its_output_and_a_second_start_attaches_to_it() {
    let test = node().await;
    let run = work("w1").start(test.system(), Job::default()).await.unwrap();
    assert!(run.created());
    assert_eq!(run.status().await.unwrap(), FlowStatus::Running);
    test.run_until_idle().await;
    assert_eq!(run.result(SECOND).await.unwrap(), done("w1"));
    assert_eq!(run.status().await.unwrap(), FlowStatus::Done);

    // Through the API an `App` hook gets.
    let api: &dyn ActorApi = test.system();
    let again = work("w1").start(api, Job { sleep: 0, fail: Some("other input".into()) }).await.unwrap();
    assert!(!again.created());
    assert_eq!(again.result(SECOND).await.unwrap(), done("w1"), "the first input's end");
}

#[tokio::test(start_paused = true)]
async fn a_failing_flow_gives_its_reason() {
    let test = node().await;
    let run = work("w1").start(test.system(), Job { sleep: 0, fail: Some("no stock".into()) }).await.unwrap();
    test.run_until_idle().await;
    let failed = FlowOutcome::FlowFailed { run: work("w1").address().unwrap(), reason: "no stock".into() };
    assert_eq!(run.result(SECOND).await.unwrap(), failed);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_run_gives_cancelled_once_its_cleanup_ran() {
    let test = node().await;
    let run = work("w1").start(test.system(), sleeping(3600)).await.unwrap();
    test.run_until_idle().await;
    run.cancel().await.unwrap();
    assert_eq!(run.status().await.unwrap(), FlowStatus::Running, "the cancel is only queued");
    test.run_until_idle().await;
    let cancelled = FlowOutcome::FlowCancelled { run: work("w1").address().unwrap() };
    assert_eq!(run.result(SECOND).await.unwrap(), cancelled);
    let state: FlowState<Job, String> = test.state(run.run()).await;
    assert_eq!(state.cleanup.len(), 1, "the cleanup ran");

    run.cancel().await.unwrap();
    test.run_until_idle().await;
    assert_eq!(run.result(SECOND).await.unwrap(), cancelled, "an ended run ignores a cancel");
}

#[tokio::test(start_paused = true)]
async fn a_timeout_says_what_the_run_does_and_leaves_it_alone() {
    let test = node().await;
    let run = work("w1").start(test.system(), sleeping(3600)).await.unwrap();
    test.run_until_idle().await;
    let before = (test.version(run.run()).await, test.pending(run.run()).await);

    let started = test.now();
    let error = run.result(5 * SECOND).await.unwrap_err();
    assert_eq!(error, ActorApiError::TimedOut("test.work/w1 had not ended after 5s: it is running".into()));
    assert_eq!(test.now(), started + 5 * SECOND);
    assert_eq!((test.version(run.run()).await, test.pending(run.run()).await), before, "nothing changed");

    test.advance_time_by(HOUR).await;
    assert_eq!(run.result(SECOND).await.unwrap(), done("w1"), "a later wait gets the end");
}

#[tokio::test(start_paused = true)]
async fn a_wait_beside_the_run_sees_its_end() {
    let test = node().await;
    let run = work("w1").start(test.system(), sleeping(60)).await.unwrap();
    let (outcome, _) = tokio::join!(run.result(HOUR), test.advance_time_by(2 * 60 * SECOND));
    assert_eq!(outcome.unwrap(), done("w1"));
}

/// The reads are at 0, 50, 150, 350 and 750 ms, and the next pause would go past the deadline.
#[tokio::test(start_paused = true)]
async fn a_run_that_ends_between_the_last_pause_and_the_deadline_is_seen() {
    let test = node().await;
    let run = work("w1").start(test.system(), sleeping(1)).await.unwrap();
    let started = test.now();
    let wait = async { (run.result(Duration::from_millis(1500)).await, test.now()) };
    let ((outcome, at), _) = tokio::join!(wait, test.advance_time_by(2 * SECOND));
    assert_eq!(outcome.unwrap(), done("w1"));
    assert_eq!(at, started + Duration::from_millis(1500), "read once more at the deadline");
}

#[tokio::test(start_paused = true)]
async fn a_handle_reaches_a_run_somebody_else_started() {
    let test = node().await;
    work("w1").start(test.system(), Job::default()).await.unwrap();
    test.run_until_idle().await;
    let run = work("w1").handle(test.system());
    assert!(!run.created());
    assert_eq!(run.result(SECOND).await.unwrap(), done("w1"));
    assert_eq!(format!("{run:?}"), r#"FlowHandle { run: FlowRun("test.work/w1"), created: false, .. }"#);
}

#[tokio::test(start_paused = true)]
async fn a_result_is_awaited_in_a_spawned_task() {
    let test = node().await;
    let system = test.system().clone();
    let task = tokio::spawn(async move {
        work("w1").start(&system, Job::default()).await?;
        work("w1").handle(&system).result(HOUR).await
    });
    test.advance_time_by(5 * SECOND).await;
    assert_eq!(task.await.unwrap().unwrap(), done("w1"));
}

#[tokio::test(start_paused = true)]
async fn a_missing_run_is_no_such_instance_at_once() {
    let test = node().await;
    let run = work("nobody").handle(test.system());
    let started = test.now();
    let missing = ActorApiError::NoSuchInstance("test.work/nobody does not exist".into());
    assert_eq!(run.result(HOUR).await.unwrap_err(), missing);
    assert_eq!(run.status().await.unwrap_err(), missing);
    assert_eq!(run.cancel().await.unwrap_err(), missing);
    assert_eq!(test.now(), started, "no wait");
}

/// Reads give `answers` in turn, then the last one for ever; an empty list never answers. Each read takes `pause`.
struct Reads {
    answers: Mutex<VecDeque<Result<Option<Value>, ActorApiError>>>,
    pause: Duration,
}

#[async_trait::async_trait]
impl ActorCalls for Reads {
    async fn create_actor_with(&self, _: &ActorAddress, _: Value, _: CreateOptions) -> Result<bool, ActorApiError> {
        unreachable!()
    }

    async fn send_message(
        &self,
        _: &ActorAddress,
        _: &str,
        _: Value,
        _: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        unreachable!()
    }

    async fn watch(&self, _: &cicada::WatchTarget, _: &ActorAddress) -> Result<bool, ActorApiError> {
        unreachable!()
    }

    async fn delete_actor(&self, _: &ActorAddress) -> Result<bool, ActorApiError> {
        unreachable!()
    }

    async fn read_state(&self, _: &ActorAddress) -> Result<Option<Value>, ActorApiError> {
        tokio::time::sleep(self.pause).await;
        let answer = {
            let mut answers = self.answers.lock().unwrap();
            if answers.len() > 1 { answers.pop_front() } else { answers.front().cloned() }
        };
        match answer {
            Some(answer) => answer,
            None => std::future::pending().await,
        }
    }
}

fn reads<const N: usize>(answers: [Result<Option<Value>, ActorApiError>; N]) -> Reads {
    Reads { answers: Mutex::new(answers.into()), pause: Duration::ZERO }
}

fn state(change: impl FnOnce(&mut FlowState<Job, String>)) -> Result<Option<Value>, ActorApiError> {
    let mut state = FlowRun::<Work>::initial(Job::default());
    change(&mut state);
    Ok(Some(serde_json::to_value(state).unwrap()))
}

#[tokio::test(start_paused = true)]
async fn an_unavailable_read_is_asked_again_and_named_when_time_runs_out() {
    let down = || Err(ActorApiError::Unavailable("connection refused".into()));
    let ended = state(|s| (s.status, s.output) = (FlowStatus::Done, Some("done".into())));
    let api = reads([down(), state(|_| {}), down(), ended]);
    assert_eq!(work("w1").handle(&api).result(HOUR).await.unwrap(), done("w1"));

    let api = reads([down()]);
    let run: FlowHandle<'_, Work> = work("w1").handle(&api);
    let error = run.result(5 * SECOND).await.unwrap_err();
    let why = "test.work/w1 had not ended after 5s: the last read failed: unavailable: connection refused";
    assert_eq!(error, ActorApiError::TimedOut(why.into()));
}

#[tokio::test(start_paused = true)]
async fn the_timeout_covers_a_read_that_hangs() {
    let api = reads([]);
    let started = tokio::time::Instant::now();
    let error = work("w1").handle(&api).result(5 * SECOND).await.unwrap_err();
    assert_eq!(error, ActorApiError::TimedOut("test.work/w1 had not ended after 5s: no answer yet".into()));
    assert_eq!(started.elapsed(), 6 * SECOND, "a second after the deadline");
}

/// Reads of 400 ms, at 0, 450 and 950 ms, and the last one at the deadline.
#[tokio::test(start_paused = true)]
async fn a_read_has_a_second_after_the_deadline_to_answer() {
    let running = || state(|_| {});
    let ended = state(|s| (s.status, s.output) = (FlowStatus::Done, Some("done".into())));
    let mut api = reads([running(), running(), running(), ended]);
    api.pause = Duration::from_millis(400);
    let started = tokio::time::Instant::now();
    assert_eq!(work("w1").handle(&api).result(Duration::from_millis(1500)).await.unwrap(), done("w1"));
    assert_eq!(started.elapsed(), Duration::from_millis(1900));

    // A read that is open at the deadline and the one after it share that second.
    let mut api = reads([running()]);
    api.pause = Duration::from_millis(900);
    let started = tokio::time::Instant::now();
    work("w1").handle(&api).result(SECOND).await.unwrap_err();
    assert_eq!(started.elapsed(), 2 * SECOND);

    // A read that takes longer than that ends the wait, with what the read before it said.
    let mut api = reads([running()]);
    api.pause = 3 * SECOND;
    let started = tokio::time::Instant::now();
    let error = work("w1").handle(&api).result(Duration::from_millis(3500)).await.unwrap_err();
    assert_eq!(error, ActorApiError::TimedOut("test.work/w1 had not ended after 3.5s: it is running".into()));
    assert_eq!(started.elapsed(), Duration::from_millis(4500));
}

#[tokio::test(start_paused = true)]
async fn any_other_failed_read_ends_the_wait() {
    let refused = ActorApiError::Fatal("HTTP 403".into());
    let api = reads([Err(refused.clone())]);
    assert_eq!(work("w1").handle(&api).result(HOUR).await.unwrap_err(), refused);

    let api = reads([Ok(Some(serde_json::json!({"input": 5})))]);
    let error = work("w1").handle(&api).result(HOUR).await.unwrap_err();
    assert!(matches!(&error, ActorApiError::Fatal(why) if why.contains("test.work/w1 cannot be read")), "{error}");
}
