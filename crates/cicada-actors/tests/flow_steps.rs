//! Steps with less ceremony (ADR 0113): any error type, and a retry policy per step.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::prelude::*;
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus, JournalEntry, Step, StepOptions,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

fn secs(secs: u64) -> Duration {
    Duration::from_secs(secs)
}

/// An error of a client: the cause says what went wrong.
#[derive(Debug, thiserror::Error)]
#[error("the request failed")]
struct RequestFailed(#[source] std::io::Error);

fn refused() -> std::io::Error {
    std::io::Error::other("connection refused")
}

/// What a planned call does; a call with no plan succeeds.
#[derive(Clone, Copy)]
enum Act {
    Ok,
    Fail,
    Refuse,
    Panic,
    /// Never answers, so the turn's maximum duration cuts it off.
    Hang,
}

/// A service that notes every call: its step id, the seconds since the start and what `may_have_run` said.
#[derive(Clone)]
struct Service {
    start: Instant,
    calls: Arc<Mutex<Vec<(String, u64, bool)>>>,
    plans: Arc<Mutex<HashMap<String, VecDeque<Act>>>>,
}

impl Service {
    fn planned(plans: &[(&str, &[Act])]) -> Self {
        let plans = plans.iter().map(|(id, acts)| ((*id).to_owned(), acts.iter().copied().collect())).collect();
        Self { start: Instant::now(), calls: Arc::default(), plans: Arc::new(Mutex::new(plans)) }
    }

    async fn call(&self, key: String, may_have_run: bool) -> Result<String, HandlerError> {
        let id = key.rsplit_once('/').expect("a step key").1.to_owned();
        self.calls.lock().unwrap().push((id.clone(), self.start.elapsed().as_secs(), may_have_run));
        let act = self.plans.lock().unwrap().get_mut(&id).and_then(VecDeque::pop_front);
        match act {
            None | Some(Act::Ok) => Ok(format!("r-{id}")),
            Some(Act::Fail) => Err(HandlerError::new(RequestFailed(refused()))),
            Some(Act::Refuse) => Err(HandlerError::permanent("card declined")),
            Some(Act::Panic) => panic!("the service panicked"),
            Some(Act::Hang) => std::future::pending().await,
        }
    }

    /// The seconds at which the step `id` was called.
    fn at(&self, id: &str) -> Vec<u64> {
        self.calls.lock().unwrap().iter().filter(|(call, ..)| call == id).map(|(_, at, _)| *at).collect()
    }

    /// What `may_have_run` said at each call of the step `id`.
    fn unsure(&self, id: &str) -> Vec<bool> {
        self.calls.lock().unwrap().iter().filter(|(call, ..)| call == id).map(|(.., may)| *may).collect()
    }
}

/// What a run of the test flow does.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
enum Case {
    /// A step whose closure fails with an error of this type, once.
    Error(String),
    /// The step `call`, with a policy of its own when given.
    One(Option<RetryPolicy>),
    /// The step `call` with one attempt, whose error gets a context.
    Context,
    /// The parallel step `many` of three calls with this policy.
    Many(RetryPolicy),
    /// The parallel step `pair` of two calls with this policy.
    Pair(RetryPolicy),
    /// Fails at once; the cleanup's step `undo` has this policy.
    Cleanup(RetryPolicy),
}

struct Steps(Service);

impl Flow for Steps {
    const TYPE: &'static str = "test.steps";
    type Input = Case;
    type Output = ();

    async fn run(&self, step: &mut Step, case: Case) -> HandlerResult {
        let unsure = step.may_have_run();
        let service = &self.0;
        let once = StepOptions::new().retry(RetryPolicy::none());
        match case {
            Case::Error(kind) => match kind.as_str() {
                "io" => step.run_with("call", once, |_key| async { Err::<(), _>(refused()) }).await,
                "own" => step.run_with("call", once, |_key| async { Err::<(), _>(RequestFailed(refused())) }).await,
                "anyhow" => {
                    let failed = || anyhow::Error::new(refused()).context("loading");
                    step.run_with("call", once, |_key| async move { Err::<(), _>(failed()) }).await
                }
                "boxed" => {
                    let failed = || -> Box<dyn std::error::Error + Send + Sync> { RequestFailed(refused()).into() };
                    step.run_with("call", once, |_key| async move { Err::<(), _>(failed()) }).await
                }
                "string" => step.run_with("call", once, |_key| async { Err::<(), _>("plain".to_owned()) }).await,
                "nul" => step.run_with("call", once, |_key| async { Err::<(), _>("bad\0input") }).await,
                "long" => step.run_with("call", once, |_key| async { Err::<(), _>("é".repeat(1_001)) }).await,
                "str" => step.run_with("call", once, |_key| async { Err::<(), _>("plain") }).await,
                _ => step.run_with("call", once, |_key| async { Err::<(), _>(HandlerError::msg("handler")) }).await,
            },
            Case::One(None) => step.run("call", |key| service.call(key, unsure)).await.map(|_: String| ()),
            Case::One(Some(policy)) => {
                let own = StepOptions::new().retry(policy);
                step.run_with("call", own, |key| service.call(key, unsure)).await.map(|_: String| ())
            }
            Case::Context => {
                let charged = step.run_with("call", once, |key| service.call(key, unsure)).await;
                charged.map(|_: String| ()).map_err(|e| e.context("charging order 7"))
            }
            Case::Many(policy) => {
                let calls = (0..3).map(|_| |key| service.call(key, unsure));
                let values = step.all_with("many", StepOptions::new().retry(policy), calls).await?;
                assert_eq!(values, ["r-many:0", "r-many:1", "r-many:2"]);
                Ok(())
            }
            Case::Pair(policy) => {
                let own = StepOptions::new().retry(policy);
                // The two calls fail with different error types.
                let second = |key| async move { service.call(key, unsure).await.map_err(|e| e.reason()) };
                let (_, _): (String, String) =
                    step.both_with("pair", own, |key| service.call(key, unsure), second).await?;
                Ok(())
            }
            Case::Cleanup(_) => Err(HandlerError::permanent("given up")),
        }
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, case: Case) -> HandlerResult {
        if let Case::Cleanup(policy) = case {
            let unsure = cleanup.may_have_run();
            let own = StepOptions::new().retry(policy);
            cleanup.run_with("undo", own, |key| self.0.call(key, unsure)).await.map(|_: String| ())?;
        }
        Ok(())
    }
}

fn run() -> FlowRun<Steps> {
    FlowRun::named("k")
}

async fn state(test: &TestActors) -> FlowState<Case> {
    test.state(&run()).await
}

/// Starts a run of `case` with `service` and runs what is due now.
async fn started(service: &Service, case: Case) -> TestActors {
    let service = service.clone();
    let node = TestActors::builder().with(move |node| node.host(FlowActor::new(Steps(service))));
    let test = node.build().await.unwrap();
    test.create(&run(), &FlowRun::<Steps>::initial(case)).await;
    test.send(&run(), FlowMsg::Continue).await;
    test.run_until_idle().await;
    test
}

/// Scenario: Any error type. A closure returns the error of its call as it is, and the reason holds its causes.
#[tokio::test(start_paused = true)]
async fn a_step_takes_any_error_type_and_its_text_is_the_reason() {
    let service = Service::planned(&[]);
    let cases = [
        ("io", "connection refused"),
        ("own", "the request failed: connection refused"),
        ("anyhow", "loading: connection refused"),
        ("boxed", "the request failed: connection refused"),
        ("string", "plain"),
        ("str", "plain"),
        ("handler", "handler"),
    ];
    for (kind, reason) in cases {
        let test = started(&service, Case::Error(kind.to_owned())).await;
        let state = state(&test).await;
        assert_eq!((state.status, state.failure.as_deref()), (FlowStatus::Failed, Some(reason)), "{kind}");
        assert!(
            matches!(&state.journal[..], [JournalEntry::StepFailed { permanent: false, .. }]),
            "{kind} is no permanent error: {:?}",
            state.journal
        );
    }
}

/// Scenario: An error text that the store does not take, or that is too long. The journal has it with NUL replaced by
/// U+FFFD, and cut at 1,000 characters.
#[tokio::test(start_paused = true)]
async fn the_error_of_a_step_is_saved_without_nul_and_cut_at_1000_characters() {
    let service = Service::planned(&[]);
    let cut = format!("{}…", "é".repeat(999));
    for (kind, saved) in [("nul", "bad\u{FFFD}input"), ("long", cut.as_str())] {
        let test = started(&service, Case::Error(kind.to_owned())).await;
        let state = state(&test).await;
        let [JournalEntry::StepFailed { error, .. }] = &state.journal[..] else { panic!("{kind}: {state:?}") };
        assert_eq!(error, saved, "{kind}");
        assert_eq!((state.status, state.failure.as_deref()), (FlowStatus::Failed, Some(saved)), "{kind}");
    }
}

/// Scenario: A policy of its own. Three attempts, five seconds apart, where the flow's policy would try seven times;
/// the error reaches the flow's code once they are used up.
#[tokio::test(start_paused = true)]
async fn a_step_with_its_own_policy_follows_it_in_place_of_the_flows() {
    let service = Service::planned(&[("call", &[Act::Fail; 9])]);
    let test = started(&service, Case::One(Some(RetryPolicy::fixed(3, secs(5))))).await;
    let waiting = state(&test).await;
    assert_eq!((waiting.status, waiting.tries, waiting.rerun), (FlowStatus::Running, 1, true));
    assert!(waiting.journal.is_empty(), "a failure with an attempt left is not saved");

    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0, 5, 10]);
    assert_eq!(service.unsure("call"), [false, true, true]);
    let ended = state(&test).await;
    assert_eq!((ended.status, ended.tries), (FlowStatus::Failed, 0));
    assert_eq!(ended.failure.as_deref(), Some("the request failed: connection refused"));
    assert!(test.failures().await.is_empty(), "no message failed");

    let service = Service::planned(&[("call", &[Act::Fail; 9])]);
    let test = started(&service, Case::One(None)).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0, 1, 3, 7, 15, 31, 63], "the flow's policy");
}

/// Scenario: More attempts than the flow's policy has, and then a success.
#[tokio::test(start_paused = true)]
async fn a_step_may_have_more_attempts_than_the_flow_has() {
    let service = Service::planned(&[("call", &[Act::Fail; 9])]);
    let test = started(&service, Case::One(Some(RetryPolicy::exponential(10, secs(1), secs(4))))).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0, 1, 3, 7, 11, 15, 19, 23, 27, 31]);
    let done = state(&test).await;
    assert_eq!((done.status, done.tries, done.rerun), (FlowStatus::Done, 0, false));
}

/// Scenario: No second attempt: of a permanent error, whatever attempts are left, and under `none()`.
#[tokio::test(start_paused = true)]
async fn a_permanent_error_and_a_policy_of_one_attempt_are_not_tried_again() {
    let service = Service::planned(&[("call", &[Act::Refuse; 9])]);
    let test = started(&service, Case::One(Some(RetryPolicy::fixed(3, secs(5))))).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0]);
    assert_eq!(state(&test).await.failure.as_deref(), Some("card declined"));

    let service = Service::planned(&[("call", &[Act::Fail; 9])]);
    let test = started(&service, Case::One(Some(RetryPolicy::none()))).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0]);
    assert_eq!(state(&test).await.status, FlowStatus::Failed);
}

/// Scenario: A panic is no error of the closure: the flow's policy tries the turn again, also under `none()`, and it
/// counts as an attempt.
#[tokio::test(start_paused = true)]
async fn a_panic_is_tried_again_by_the_flows_policy_and_counts_as_an_attempt() {
    let service = Service::planned(&[("call", &[Act::Panic, Act::Fail, Act::Fail])]);
    let test = started(&service, Case::One(Some(RetryPolicy::fixed(2, secs(5))))).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0, 1], "the panic and one error are the two attempts");
    assert_eq!(state(&test).await.status, FlowStatus::Failed);

    let service = Service::planned(&[("call", &[Act::Panic])]);
    let test = started(&service, Case::One(Some(RetryPolicy::none()))).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0, 1], "`none()` is not at most once");
    assert_eq!(state(&test).await.status, FlowStatus::Done);
}

/// Scenario: A turn past its maximum duration, cut off in an asynchronous closure, is tried again by the flow's policy,
/// also under `none()`, and counts as an attempt.
#[tokio::test(start_paused = true)]
async fn a_turn_past_its_maximum_is_tried_again_by_the_flows_policy_and_counts_as_an_attempt() {
    let service = Service::planned(&[("call", &[Act::Hang, Act::Fail, Act::Fail])]);
    let test = started(&service, Case::One(Some(RetryPolicy::fixed(2, secs(5))))).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0, 901], "cut off after 15 minutes, and one error: the two attempts");
    assert_eq!(state(&test).await.status, FlowStatus::Failed);

    let service = Service::planned(&[("call", &[Act::Hang])]);
    let test = started(&service, Case::One(Some(RetryPolicy::none()))).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0, 901], "`none()` is not at most once");
    assert_eq!(state(&test).await.status, FlowStatus::Done);
}

/// Scenario: A public `Continue` between two attempts tries at once and gives the step all its attempts again.
#[tokio::test(start_paused = true)]
async fn a_public_continue_resets_the_attempts_of_a_step() {
    let service = Service::planned(&[("call", &[Act::Fail; 9])]);
    let test = started(&service, Case::One(Some(RetryPolicy::fixed(3, secs(5))))).await;
    test.advance_time_by(secs(6)).await;
    test.send(&run(), FlowMsg::Continue).await;
    test.run_until_idle().await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("call"), [0, 5, 6, 11, 16]);
}

/// Scenario: A policy of a parallel step holds for each of its calls, also in a turn in which none ended.
#[tokio::test(start_paused = true)]
async fn each_call_of_a_parallel_step_has_the_steps_own_policy() {
    let policy = RetryPolicy::fixed(3, secs(5));
    let service = Service::planned(&[
        ("many:0", &[Act::Fail]),
        ("many:1", &[Act::Fail, Act::Fail]),
        ("many:2", &[Act::Fail, Act::Fail, Act::Ok]),
    ]);
    let test = started(&service, Case::Many(policy.clone())).await;
    assert_eq!(state(&test).await.tries, 1, "no call ended, and the attempt is kept");
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("many:0"), [0, 5]);
    assert_eq!(service.at("many:1"), [0, 5, 10]);
    assert_eq!(service.at("many:2"), [0, 5, 10]);
    assert_eq!(state(&test).await.status, FlowStatus::Done);

    let service = Service::planned(&[("pair:1", &[Act::Fail; 9])]);
    let test = started(&service, Case::Pair(policy)).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("pair:0"), [0]);
    assert_eq!(service.at("pair:1"), [0, 5, 10]);
    assert_eq!(state(&test).await.failure.as_deref(), Some("the request failed: connection refused"));
}

/// Scenario: A panic in one call of a parallel step fails the turn: nothing of that turn is saved, also not the call
/// that succeeded in it, and the next try makes every call again that no earlier turn saved.
#[tokio::test(start_paused = true)]
async fn a_panic_in_one_call_of_a_parallel_step_saves_nothing_of_its_turn() {
    let service = Service::planned(&[("many:1", &[Act::Fail]), ("many:2", &[Act::Fail, Act::Panic])]);
    let test = started(&service, Case::Many(RetryPolicy::fixed(5, secs(5)))).await;
    let first = state(&test).await.journal;
    assert!(matches!(&first[..], [JournalEntry::Step { id, .. }] if id == "many:0"), "{first:?}");

    // The turn of the panic, five seconds later, and before its next try.
    test.advance_time_by(secs(5)).await;
    assert_eq!((service.at("many:1"), service.at("many:2")), (vec![0, 5], vec![0, 5]));
    assert_eq!(state(&test).await.journal, first, "the turn of the panic saved nothing");

    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("many:0"), [0], "saved by the first turn");
    assert_eq!(service.at("many:1"), [0, 5, 6], "it succeeded beside the panic, and is called again");
    assert_eq!(service.at("many:2"), [0, 5, 6]);
    assert_eq!(state(&test).await.status, FlowStatus::Done);
}

/// Scenario: A step of a cleanup with its own policy.
#[tokio::test(start_paused = true)]
async fn a_step_of_a_cleanup_has_its_own_policy_too() {
    let service = Service::planned(&[("undo", &[Act::Fail; 9])]);
    let test = started(&service, Case::Cleanup(RetryPolicy::fixed(3, secs(5)))).await;
    test.advance_time_by(secs(300)).await;
    assert_eq!(service.at("undo"), [0, 5, 10]);
    let ended = state(&test).await;
    assert_eq!(ended.status, FlowStatus::Failed);
    assert_eq!(ended.failure.as_deref(), Some("given up; cleanup: the request failed: connection refused"));
}

/// Scenario: A step's error with a context still ends the run at once, permanent or not, and keeps its text.
#[tokio::test(start_paused = true)]
async fn a_step_error_with_a_context_ends_the_run_at_once() {
    let cases = [
        (Act::Fail, "charging order 7: the request failed: connection refused"),
        (Act::Refuse, "charging order 7: card declined"),
    ];
    for (act, reason) in cases {
        let service = Service::planned(&[("call", &[act])]);
        // Without time passing: an error of the flow's own code would wait for another attempt.
        let test = started(&service, Case::Context).await;
        let ended = state(&test).await;
        assert_eq!((ended.status, ended.failure.as_deref()), (FlowStatus::Failed, Some(reason)));
    }
}
