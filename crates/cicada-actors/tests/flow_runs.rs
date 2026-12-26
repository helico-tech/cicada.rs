//! The ready-made list of flow runs, `FlowRuns` (`flow-runs-projection`), on virtual time with `TestActors`: a failed
//! run with its failure and times, a run parked in a wait for a reply or for a signal, a run in a sleep, one whose next
//! step retries, one that was retried, the filters `type`, `status` and `phase`, the order newest first, a run that
//! ended before its end was recorded, a child's parent and labels, a flow without a Rust type, an actor that
//! is no flow, and the refusal of a second list. The routes over it, and a state that is not a flow run's, are
//! tested in `flow_list.rs`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use cicada::TypeName;
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::projection::{ProjectedRow, Projection, ProjectionState};
use cicada::runtime::{
    ActorApi, CompleteTurnResult, CreateActorResult, LeaseTurnsResult, RegisterContractResult, SendResult, StateReport,
    TurnEffects, TurnReport,
};
use cicada::store::NodeId;
use cicada::time::Timestamp;
use cicada_actors::{
    Flow, FlowActor, FlowOutcome, FlowRun, FlowRunPhase, FlowRunRow, FlowRunStatus, FlowRuns, FlowState, FlowStatus,
    Step, Target,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const DAY: Duration = Duration::from_secs(86_400);

/// What a run of `review` does: requests the child run `ask` of `chore` with the label `team=core` and waits for it as
/// `approval`, when given; waits for the signal `signal`, when given; sleeps `sleep` seconds as `nap`, when not zero;
/// runs its step `work`, which fails once when `flaky`; then fails for good when `fail`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
struct Job {
    ask: Option<String>,
    signal: Option<String>,
    sleep: u64,
    flaky: bool,
    fail: bool,
}

/// `review`, counting the attempts of its step `work`.
struct Review {
    tries: Arc<AtomicUsize>,
}

impl Flow for Review {
    const TYPE: &'static str = "review";
    type Input = Job;
    type Output = ();

    async fn run(&self, step: &mut Step, job: Job) -> HandlerResult {
        if let Some(key) = &job.ask {
            let initial = FlowRun::<Chore>::initial(10 * DAY.as_secs());
            let run = chore(key);
            let target = Target::child(&run, &initial).label("team", "core");
            let request = step.request_flow::<Chore>("ask", target).await?;
            let _: FlowOutcome<()> = step.wait("approval", &request).await?;
        }
        if let Some(name) = &job.signal {
            let _: Value = step.signal(name).await?;
        }
        if job.sleep > 0 {
            step.sleep("nap", Duration::from_secs(job.sleep)).await?;
        }
        let (flaky, tries) = (job.flaky, self.tries.clone());
        step.run("work", |_key| async move {
            if flaky && tries.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(HandlerError::msg("not yet"));
            }
            Ok(())
        })
        .await?;
        if job.fail {
            return Err(HandlerError::permanent("the review failed"));
        }
        Ok(())
    }
}

/// `chore`: sleeps the seconds it is given.
struct Chore;

impl Flow for Chore {
    const TYPE: &'static str = "chore";
    type Input = u64;
    type Output = ();

    async fn run(&self, step: &mut Step, seconds: u64) -> HandlerResult {
        step.sleep("rest", Duration::from_secs(seconds)).await
    }
}

/// `other`: a flow without an input.
struct Other;

impl Flow for Other {
    const TYPE: &'static str = "other";
    type Input = ();
    type Output = ();

    async fn run(&self, step: &mut Step, _: ()) -> HandlerResult {
        step.run("work", |_key| async { Ok::<_, HandlerError>(()) }).await
    }
}

fn review(key: &str) -> FlowRun<Review> {
    FlowRun::named(key)
}

fn chore(key: &str) -> FlowRun<Chore> {
    FlowRun::named(key)
}

/// A node hosting the three flows, with the list.
async fn node() -> TestActors {
    let review = Review { tries: Arc::default() };
    TestActors::builder()
        .with(move |node| {
            node.host(FlowActor::new(review)).host(FlowActor::new(Chore)).host(FlowActor::new(Other)).project(FlowRuns)
        })
        .build()
        .await
        .unwrap()
}

async fn start(test: &TestActors, key: &str, job: Job) {
    let api: &dyn ActorApi = test.system();
    assert!(review(key).start(api, job).await.unwrap().created(), "created");
    test.run_until_idle().await;
}

/// Every row, in the order of a read, ascending or `descending`, with `filters`.
async fn rows(test: &TestActors, filters: &[(&str, &str)], descending: bool) -> Vec<ProjectedRow<FlowRunRow>> {
    let mut query = test.system().rows::<FlowRuns>();
    for (name, value) in filters {
        query = query.filter(*name, *value);
    }
    if descending {
        query = query.descending();
    }
    query.page().await.unwrap().items
}

/// The row of the run at `address`.
async fn row(test: &TestActors, address: &str) -> FlowRunRow {
    let rows = rows(test, &[], false).await;
    let found = rows.into_iter().find(|item| item.source.as_str() == address);
    found.unwrap_or_else(|| panic!("no row of {address}")).row
}

fn sources(rows: &[ProjectedRow<FlowRunRow>]) -> Vec<&str> {
    rows.iter().map(|item| item.source.as_str()).collect()
}

/// Scenario: A failed run in the list.
#[tokio::test(start_paused = true)]
async fn a_failed_run_is_in_the_list_with_its_failure_its_start_and_its_end() {
    let test = node().await;
    let started = test.now();
    start(&test, "r1", Job::default()).await;
    start(&test, "r2", Job { fail: true, ..Job::default() }).await;
    let state: FlowState<Job> = test.state(&review("r2")).await;
    assert_eq!(state.status, FlowStatus::Failed);

    let failed = rows(&test, &[("status", "failed")], false).await;
    assert_eq!(sources(&failed), ["review/r2"]);
    let item = &failed[0];
    assert_eq!((item.key.as_str(), item.ord), ("run", started.timestamp_millis()));
    let row = &item.row;
    assert_eq!((row.flow_type.as_str(), row.status), ("review", FlowRunStatus::Failed));
    assert!(row.failure.as_deref().is_some_and(|f| f.contains("the review failed")), "{row:?}");
    assert_eq!((row.started_at, row.ended_at), (started, state.ended_at));
    assert!(row.ended_at.is_some(), "the end of a run that ended now");
    assert_eq!((row.waiting.as_deref(), row.parent.as_ref(), row.labels.len()), (None, None, 0));

    let done = rows(&test, &[("status", "done")], false).await;
    assert_eq!(sources(&done), ["review/r1"]);
    assert_eq!((done[0].row.failure.as_deref(), done[0].row.ended_at.is_some()), (None, true));
    let text = serde_json::to_value(&failed[0].row).unwrap();
    assert_eq!(text["type"], "review");
    assert_eq!(text["status"], "failed");
    assert_eq!(text["startedAt"], json!(started));
    assert_eq!(text["waiting"], json!(null), "written as null");
}

/// Scenario: A run waiting for a reply. Its child is in the list with its parent and labels.
#[tokio::test(start_paused = true)]
async fn a_run_parked_in_a_wait_names_the_wait_and_its_child_names_its_parent_and_labels() {
    let test = node().await;
    start(&test, "r1", Job { ask: Some("c1".into()), ..Job::default() }).await;

    let parked = row(&test, "review/r1").await;
    assert_eq!((parked.status, parked.waiting.as_deref()), (FlowRunStatus::Running, Some("approval")));
    assert_eq!((parked.failure.as_deref(), parked.ended_at), (None, None));

    let child = row(&test, "chore/c1").await;
    assert_eq!(
        (child.flow_type.as_str(), child.status, child.waiting.as_deref()),
        ("chore", FlowRunStatus::Running, None)
    );
    assert_eq!(child.parent.as_ref().map(ActorAddress::as_str), Some("review/r1"));
    assert_eq!(child.labels.get("team").map(String::as_str), Some("core"));
}

/// Scenario: A run waiting for a signal, before and after somebody sends it.
#[tokio::test(start_paused = true)]
async fn a_run_waiting_for_a_signal_names_the_signal_until_it_takes_it() {
    let test = node().await;
    start(&test, "r1", Job { signal: Some("sign-off".into()), ..Job::default() }).await;
    let parked = row(&test, "review/r1").await;
    assert_eq!((parked.status, parked.waiting.as_deref()), (FlowRunStatus::Running, Some("sign-off")));
    assert_eq!((parked.failure.as_deref(), parked.ended_at), (None, None));

    let api: &dyn ActorApi = test.system();
    review("r1").handle(api).signal("sign-off", &json!({"ok": true})).await.unwrap();
    test.run_until_idle().await;
    let done = row(&test, "review/r1").await;
    assert_eq!((done.status, done.waiting.as_deref()), (FlowRunStatus::Done, None));
}

/// Scenario: A run in a sleep, running and ended while the next step retries.
#[tokio::test(start_paused = true)]
async fn a_run_in_a_sleep_waits_for_nothing_also_after_the_sleep_while_its_next_step_retries() {
    let test = node().await;
    start(&test, "r1", Job { sleep: 60, flaky: true, ..Job::default() }).await;
    let sleeping = row(&test, "review/r1").await;
    assert_eq!((sleeping.status, sleeping.waiting.as_deref()), (FlowRunStatus::Running, None));

    test.advance_time_by(Duration::from_secs(60)).await;
    let state: FlowState<Job> = test.state(&review("r1")).await;
    let last = state.journal.last().expect("the sleep");
    assert_eq!((last.id(), state.status), ("nap", FlowStatus::Running), "the step `work` waits for its retry");
    let retrying = row(&test, "review/r1").await;
    assert_eq!((retrying.status, retrying.waiting.as_deref()), (FlowRunStatus::Running, None));

    test.advance_time_by(Duration::from_secs(1)).await;
    let done = row(&test, "review/r1").await;
    assert_eq!((done.status, done.waiting.as_deref()), (FlowRunStatus::Done, None));
}

/// Scenario: Filtered by type. The host names no flow: each is in the list.
#[tokio::test(start_paused = true)]
async fn a_read_filtered_by_type_returns_only_that_flows_runs_and_a_read_of_all_every_flow() {
    let test = node().await;
    start(&test, "r1", Job { ask: Some("c1".into()), ..Job::default() }).await;
    let api: &dyn ActorApi = test.system();
    assert!(FlowRun::<Other>::named("o1").start(api, ()).await.unwrap().created());
    test.run_until_idle().await;

    assert_eq!(sources(&rows(&test, &[("type", "review")], false).await), ["review/r1"]);
    assert_eq!(sources(&rows(&test, &[("type", "chore")], false).await), ["chore/c1"]);
    assert_eq!(sources(&rows(&test, &[("type", "other")], false).await), ["other/o1"]);
    let all = rows(&test, &[], false).await;
    assert_eq!(all.len(), 3, "{:?}", sources(&all));
    let page = test.system().rows::<FlowRuns>().page().await.unwrap();
    assert!(page.complete);
}

/// Scenario: Newest first.
#[tokio::test(start_paused = true)]
async fn a_descending_read_returns_the_newest_run_first() {
    let test = node().await;
    for key in ["r1", "r2", "r3"] {
        start(&test, key, Job::default()).await;
        test.advance_time_by(Duration::from_secs(1)).await;
    }
    assert_eq!(sources(&rows(&test, &[], true).await), ["review/r3", "review/r2", "review/r1"]);
    assert_eq!(sources(&rows(&test, &[], false).await), ["review/r1", "review/r2", "review/r3"]);
}

/// Scenario: A run that ended before the end was recorded.
#[tokio::test(start_paused = true)]
async fn a_run_that_ended_before_0_37_0_has_no_end() {
    let test = node().await;
    let old = json!({"input": {}, "status": "failed", "failure": "lost the lease"});
    test.create(&review("old"), &old).await;
    test.run_until_idle().await;
    let row = row(&test, "review/old").await;
    assert_eq!(
        (row.status, row.failure.as_deref(), row.ended_at),
        (FlowRunStatus::Failed, Some("lost the lease"), None)
    );
    assert_eq!(serde_json::to_value(&row).unwrap()["endedAt"], json!(null));
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Note(String);

impl ActorRef for Note {
    const TYPE: &'static str = "note";
    type Message = NoteMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum NoteMsg {
    Write { text: String },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct NoteState {
    text: String,
}

struct NoteActor;

impl Actor for NoteActor {
    type Ref = Note;
    type State = NoteState;

    async fn handle(&self, turn: &mut Turn<Self>, message: NoteMsg) -> HandlerResult {
        let NoteMsg::Write { text } = message;
        turn.state_mut().text = text;
        Ok(())
    }
}

/// A type is a flow by its whole contract: a plain actor is none.
#[tokio::test(start_paused = true)]
async fn an_actor_that_is_no_flow_is_not_in_the_list() {
    let test = TestActors::builder().with(|node| node.host(NoteActor).project(FlowRuns)).build().await.unwrap();
    test.create(&Note("n1".into()), &NoteState { text: "hello".into() }).await;
    test.run_until_idle().await;
    let status = test.system().projections().await.unwrap().remove(0);
    assert_eq!((status.state, status.failing), (ProjectionState::Complete, 0));
    assert!(rows(&test, &[], false).await.is_empty());
}

/// Scenario: The fields that say how a run goes on: the message that is armed, the tries of its step, its phase.
#[tokio::test(start_paused = true)]
async fn a_row_has_the_phase_the_armed_message_and_the_tries_of_the_step() {
    let test = node().await;
    start(&test, "r1", Job { flaky: true, ..Job::default() }).await;
    let state: FlowState<Job> = test.state(&review("r1")).await;
    let active = row(&test, "review/r1").await;
    assert_eq!((active.phase, &active.armed), (Some(FlowRunPhase::Active), &state.armed));
    assert_eq!((active.tries, active.retries), (state.tries, 0));

    test.advance_time_by(Duration::from_secs(1)).await;
    let ended = rows(&test, &[("phase", "ended")], false).await;
    assert_eq!(sources(&ended), ["review/r1"]);
    assert_eq!((ended[0].row.phase, &ended[0].row.armed), (Some(FlowRunPhase::Ended), &None));
    assert!(rows(&test, &[("phase", "active")], false).await.is_empty());
}

/// Scenario: A failed run that can be retried, the same after its retry, and one that cannot.
#[tokio::test(start_paused = true)]
async fn a_row_counts_the_retries_and_says_why_a_failed_run_cannot_be_retried() {
    let test = node().await;
    start(&test, "r1", Job { fail: true, ..Job::default() }).await;
    let failed = row(&test, "review/r1").await;
    assert_eq!((failed.retries, failed.not_retryable), (0, None));

    let api: &dyn ActorApi = test.system();
    review("r1").handle(api).retry().await.unwrap();
    test.run_until_idle().await;
    let again = row(&test, "review/r1").await;
    assert_eq!((again.status, again.retries, again.not_retryable), (FlowRunStatus::Failed, 1, None));

    // A cancelled run whose cleanup failed.
    let lost = json!({"input": {}, "status": "failed", "failure": "cleanup: no route"});
    test.create(&review("lost"), &lost).await;
    test.run_until_idle().await;
    let why = row(&test, "review/lost").await.not_retryable;
    assert!(why.as_deref().is_some_and(|why| why.starts_with("review/lost was cancelled")), "{why:?}");
}

/// A flow that no Rust type stands for, as a worker in another language registers it: its contract alone.
fn onboarding() -> Contract {
    let messages = BTreeMap::from([("Continue".to_owned(), json!({"type": "object"}))]);
    let state = json!({"type": "object", "properties": {"input": {}, "journal": {"type": "array"}}});
    Contract::new(TypeName::parse("flows.onboarding").unwrap(), state, messages)
}

/// Registers [`onboarding`] and creates its run `key`, running.
async fn start_onboarding(test: &TestActors, key: &str) -> ActorAddress {
    let registered = test.system().register_contract(&onboarding()).await.unwrap();
    assert!(!matches!(registered, RegisterContractResult::InvalidContract { .. }), "{registered:?}");
    let run = ActorAddress::of(onboarding().type_name(), key).unwrap();
    let created = test.system().create_actor(&run, json!({"input": {"user": "ada"}, "status": "running"})).await;
    assert!(matches!(created, Ok(CreateActorResult::Created)), "{created:?}");
    run
}

/// Runs the next turn of `run` as its worker does, over a lease: it saves `state`.
async fn worker_turn(test: &TestActors, run: &ActorAddress, state: Value) {
    let sent = test.send_raw(run, "Continue", json!({}), SendOptions::default()).await;
    assert!(matches!(sent, SendResult::Accepted(_)), "{sent:?}");
    let types = BTreeMap::from([(run.type_name().clone(), onboarding().hash().to_owned())]);
    let worker = NodeId::new("worker").unwrap();
    let lease = match test.system().lease_turns(&worker, &types, 1).await.unwrap() {
        LeaseTurnsResult::Leased(mut leases) if leases.len() == 1 => leases.remove(0),
        other => panic!("expected one lease, got {other:?}"),
    };
    let report = TurnReport::Returned { state: StateReport::Set(state), effects: TurnEffects::default() };
    let done = test.system().complete_turn(run, lease.epoch, &lease.message.id, report).await.unwrap();
    assert!(matches!(done, CompleteTurnResult::Completed(_)), "{done:?}");
}

/// The list holds the runs of a flow that the node knows only by its contract, registered after the node's start.
#[tokio::test(start_paused = true)]
async fn the_list_holds_the_runs_of_a_flow_registered_only_as_a_contract() {
    let test = TestActors::builder().with(|node| node.project(FlowRuns)).build().await.unwrap();
    test.run_until_idle().await;
    assert!(rows(&test, &[], false).await.is_empty(), "not registered yet");

    let started = test.now();
    let run = start_onboarding(&test, "u1").await;
    test.run_until_idle().await;
    let running = row(&test, "flows.onboarding/u1").await;
    assert_eq!((running.flow_type.as_str(), running.status), ("flows.onboarding", FlowRunStatus::Running));
    assert_eq!((running.started_at, running.ended_at), (started, None));

    test.advance_time_by(Duration::from_secs(60)).await;
    let ended = test.now();
    let state = json!({"input": {"user": "ada"}, "status": "failed", "failure": "no such user", "endedAt": ended});
    worker_turn(&test, &run, state).await;
    test.run_until_idle().await;
    let failed = rows(&test, &[("type", "flows.onboarding"), ("status", "failed")], false).await;
    assert_eq!(sources(&failed), ["flows.onboarding/u1"]);
    let row = &failed[0].row;
    assert_eq!((row.started_at, row.ended_at, row.failure.as_deref()), (started, Some(ended), Some("no such user")));
}

/// The refusal at start of a second list.
#[tokio::test(start_paused = true)]
async fn a_second_list_is_refused_at_start() {
    let twice = TestActors::builder().with(|node| node.project(FlowRuns).project(FlowRuns));
    let error = twice.build().await.err().expect("refused");
    let problems: Vec<String> = error.problems.iter().map(ToString::to_string).collect();
    assert_eq!(problems, ["Projection cicada.flow-runs: declared twice"]);
}

/// Nodes of two releases with one `VERSION` write over each other's rows, and the older one gives a run that it cannot
/// decode no row: so a new version of the flow engine needs a new version of the list.
#[test]
fn the_version_of_the_list_rises_with_the_version_of_the_flow_engine() {
    assert_eq!(
        (cicada_actors::flow::FLOW_VERSION, FlowRuns::VERSION),
        (3, 2),
        "FLOW_VERSION changed: raise FlowRuns::VERSION too, then write both numbers here. FlowRuns::VERSION alone may \
         rise, for a change of the row"
    );
}

#[test]
fn the_list_names_no_flow_and_its_version_is_cicadas() {
    assert!(FlowRuns.sources().is_empty() && FlowRuns.external_sources().is_empty());
    assert_eq!(
        (FlowRuns::NAME, FlowRuns::VERSION, FlowRuns::FILTERS),
        ("cicada.flow-runs", 2, &["type", "status", "phase"][..])
    );
}

/// The row decodes from its JSON, every field but the type, the status and the start nullable or absent: a read serves
/// rows of version 1 until version 2 is built.
#[test]
fn a_row_decodes_from_its_json() {
    let at: Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();
    let row: FlowRunRow = serde_json::from_value(json!({"type": "review", "status": "cancelling",
        "startedAt": "2026-12-12T10:00:00Z"}))
    .unwrap();
    assert_eq!((row.status, row.started_at, row.failure, row.labels.len()), (FlowRunStatus::Cancelling, at, None, 0));
    assert_eq!((row.phase, row.armed, row.retries, row.tries, row.not_retryable), (None, None, 0, 0, None));
}
