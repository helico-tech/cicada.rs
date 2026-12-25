//! Example 13: the onboarding as a durable flow; and an upgraded binary that takes over the registrations of 0.17,
//! 0.34, 0.35 and 0.40 (ADR 0101, ADR 0106, ADR 0113).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::actor::contract_of;
use cicada::actors::JournalEntry;
use cicada::actors::{FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus};
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::runtime::{CreateActorResult, RegisterContractResult};
use cicada::test::{TestActors, TokioClock, default_start};
use cicada::{Store, time};
use cicada_examples::flow_onboarding::{COOL_OFF, OnboardingFlow, OnboardingInput, onboarding};
use cicada_examples::steps::{OnboardingServices, ServiceError};
use serde_json::json;

/// Notes each call as `<service> <idempotency key>`; the workspace service fails while it is down.
#[derive(Clone, Default)]
struct FakeServices {
    calls: Arc<Mutex<Vec<String>>>,
    workspace_down: Arc<AtomicBool>,
    /// How many welcome mails still fail.
    mail_failures: Arc<AtomicU32>,
}

impl FakeServices {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn note(&self, service: &str, key: &str) {
        self.calls.lock().unwrap().push(format!("{service} {key}"));
    }
}

impl OnboardingServices for FakeServices {
    async fn create_account(&self, _email: &str, idempotency_key: &str) -> Result<String, ServiceError> {
        self.note("account", idempotency_key);
        Ok("acc-1".into())
    }

    async fn send_welcome(&self, email: &str, idempotency_key: &str) -> Result<(), ServiceError> {
        assert_eq!(email, "bob@example.test");
        self.note("welcome", idempotency_key);
        let left = self.mail_failures.load(Ordering::SeqCst);
        if left > 0 {
            self.mail_failures.store(left - 1, Ordering::SeqCst);
            return Err(ServiceError("mail server unavailable".into()));
        }
        Ok(())
    }

    async fn provision_workspace(&self, account_id: &str, idempotency_key: &str) -> Result<String, ServiceError> {
        assert_eq!(account_id, "acc-1", "the saved account id");
        self.note("workspace", idempotency_key);
        if self.workspace_down.load(Ordering::SeqCst) {
            return Err(ServiceError("workspace service unavailable".into()));
        }
        Ok("ws-1".into())
    }
}

type Run = FlowRun<OnboardingFlow<FakeServices>>;
type State = FlowState<OnboardingInput, String>;

fn bob() -> Run {
    onboarding("bob")
}

async fn harness(services: &FakeServices) -> TestActors {
    let services = services.clone();
    TestActors::builder()
        .with(move |node| node.host(FlowActor::new(OnboardingFlow { services })))
        .build()
        .await
        .unwrap()
}

async fn start(test: &TestActors) {
    test.create(&bob(), &State::new(OnboardingInput { email: "bob@example.test".into() })).await;
    test.send(&bob(), FlowMsg::Continue).await;
}

#[tokio::test(start_paused = true)]
async fn each_step_commits_in_its_own_turn_until_the_run_is_done() {
    let services = FakeServices::default();
    let test = harness(&services).await;
    start(&test).await;
    let until = time::add(test.now(), COOL_OFF).unwrap();
    assert_eq!(test.run_until_idle().await, 4, "the start, two steps and the sleep");
    let state: State = test.state(&bob()).await;
    assert_eq!(state.journal[2], JournalEntry::Sleep { id: "cool-off".into(), until, at: Some(test.now()) });
    let timer = test.pending(&bob()).await.into_iter().find(|m| Some(&m.id) == state.armed.as_ref()).unwrap();
    assert_eq!(timer.deliver_at, until, "the next Continue is due at the wake time");
    assert_eq!(services.calls().len(), 2, "no workspace yet");
    assert_eq!(test.advance_time_by(COOL_OFF).await, 2, "the workspace at the wake time, and the completion");

    assert_eq!(
        services.calls(),
        [
            "account flows.onboarding/bob/create-account",
            "welcome flows.onboarding/bob/send-welcome",
            "workspace flows.onboarding/bob/provision-workspace",
        ]
    );
    let state: State = test.state(&bob()).await;
    assert_eq!((state.status, state.armed.clone()), (FlowStatus::Done, None));
    assert_eq!(state.output.as_deref(), Some("ws-1"), "the workspace id is the run's output");
    assert_eq!(state.result::<String>("create-account").unwrap().unwrap(), "acc-1");
    assert_eq!(state.result::<()>("send-welcome").map(|r| r.is_ok()), Some(true));
    assert_eq!(state.result::<String>("provision-workspace").unwrap().unwrap(), "ws-1");
    assert_eq!(test.version(&bob()).await, 6, "one commit per turn");
}

#[tokio::test(start_paused = true)]
async fn an_early_continue_does_not_shorten_the_sleep() {
    let services = FakeServices::default();
    let test = harness(&services).await;
    start(&test).await;
    test.run_until_idle().await;
    test.advance_time_by(Duration::from_secs(10)).await;
    test.send(&bob(), FlowMsg::Continue).await;
    assert_eq!(test.run_until_idle().await, 2, "the poke rearms, its continuation replays the sleep");
    assert_eq!(services.calls().len(), 2, "no workspace yet");
    assert_eq!(test.pending(&bob()).await.len(), 1, "one continuation");
    test.advance_time_by(COOL_OFF - Duration::from_secs(10)).await;
    let state: State = test.state(&bob()).await;
    assert_eq!(state.status, FlowStatus::Done, "at the wake time of the first sleep");
    assert_eq!(services.calls().len(), 3);
}

/// A step that fails on every attempt ends the run failed after its cleanup (ADR 0080), with the step's error as the
/// reason; its saved steps stay, and a `Continue` no longer resumes it, only a `FlowMsg::Retry` does.
#[tokio::test(start_paused = true)]
async fn a_step_that_fails_on_every_attempt_ends_the_run_failed_keeping_the_committed_ones() {
    let services = FakeServices::default();
    services.workspace_down.store(true, Ordering::SeqCst);
    let test = harness(&services).await;
    start(&test).await;
    test.run_until_idle().await;
    test.advance_time_by(COOL_OFF + Duration::from_secs(10)).await;

    let state: State = test.state(&bob()).await;
    assert_eq!((state.status, state.armed.clone(), state.output.clone()), (FlowStatus::Failed, None, None));
    assert_eq!(state.failure.as_deref(), Some("workspace service unavailable"));
    assert_eq!(state.journal.len(), 4, "the account, the welcome, the elapsed sleep and the failed step stay saved");
    assert!(test.failures().await.is_empty(), "no message failed");

    services.workspace_down.store(false, Ordering::SeqCst);
    test.send(&bob(), FlowMsg::Continue).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&bob()).await.status, FlowStatus::Failed, "a failed run ignores Continue");
    let calls = services.calls();
    assert_eq!(calls.iter().filter(|c| c.starts_with("account")).count(), 1, "{calls:?}");
    assert_eq!(calls.iter().filter(|c| c.starts_with("welcome")).count(), 1, "{calls:?}");
    let workspace: Vec<&String> = calls.iter().filter(|c| c.starts_with("workspace")).collect();
    assert_eq!(workspace.len(), 3, "the flow's three attempts");
    assert!(workspace.iter().all(|c| *c == "workspace flows.onboarding/bob/provision-workspace"), "one key: {calls:?}");
}

/// The welcome mail has a policy of its own: it is tried for longer than the flow's three attempts, and the run goes
/// on.
#[tokio::test(start_paused = true)]
async fn the_welcome_mail_is_tried_for_longer_than_the_other_steps() {
    let services = FakeServices::default();
    services.mail_failures.store(5, Ordering::SeqCst);
    let test = harness(&services).await;
    start(&test).await;
    // The pauses are 1, 2, 4, 8 and 10 minutes.
    test.advance_time_by(Duration::from_secs(25 * 60) + COOL_OFF).await;
    let welcomes = services.calls().iter().filter(|c| c.starts_with("welcome")).count();
    assert_eq!(welcomes, 6, "five failures and a success");
    assert_eq!(test.state::<_, State>(&bob()).await.status, FlowStatus::Done);
}

/// The contract of `flows.onboarding` as 0.17 registered it: the snapshot of the sample service at 0.17.4.
fn contract_of_0_17() -> Contract {
    let json = serde_json::from_str(include_str!("fixtures/flows.onboarding-0.17.json")).unwrap();
    Contract::from_json(&json).unwrap()
}

/// The contract of `flows.onboarding` as 0.34 registered it, at base version 0: the snapshot of the sample service at
/// 0.34.0.
fn contract_of_0_34() -> Contract {
    let json = serde_json::from_str(include_str!("fixtures/flows.onboarding-0.34.json")).unwrap();
    Contract::from_json(&json).unwrap()
}

/// The contract of `flows.onboarding` as 0.35 registered it, at base version 1: the snapshot of the sample service at
/// 0.35.0, unchanged through 0.36.
fn contract_of_0_35() -> Contract {
    let json = serde_json::from_str(include_str!("fixtures/flows.onboarding-0.35.json")).unwrap();
    Contract::from_json(&json).unwrap()
}

/// The contract of `flows.onboarding` as 0.40 registered it, at base version 2: the snapshot of the sample service at
/// 0.40.2, unchanged since 0.37.
fn contract_of_0_40() -> Contract {
    let json = serde_json::from_str(include_str!("fixtures/flows.onboarding-0.40.json")).unwrap();
    Contract::from_json(&json).unwrap()
}

/// A store where an earlier release registered `flows.onboarding` with `old`, at Cicada's base version `base`, and
/// saved bob's run as `saved`, after its first step at least: a binary of this release takes the registration over, as
/// Cicada's base version of flows went up (ADR 0101, ADR 0106, ADR 0113), and finishes the old run after a host
/// `Continue`, calling only `called`, and no saved step again. The old contract is refused from then on, so a node that
/// still has it claims no more turns of the type.
async fn an_upgraded_binary_takes_over(old: Contract, base: u32, saved: serde_json::Value, called: &[&str]) {
    assert_eq!((old.version(), old.base_version()), (1, base), "a registration before base versions went up");
    assert!(base < cicada::actors::flow::FLOW_VERSION);
    let store = Store::memory_on(Arc::new(TokioClock::new(default_start())));
    let manage = ActorSystem::builder(store.clone()).build();
    assert!(matches!(manage.register_contract(&old).await.unwrap(), RegisterContractResult::Registered(_)));
    let old_run = bob().address().unwrap();
    let created = manage.create_actor(&old_run, saved.clone()).await.unwrap();
    assert_eq!(created, CreateActorResult::Created);
    let decoded: State = serde_json::from_value(saved).unwrap();
    assert_eq!(decoded.result::<String>("create-account").unwrap().unwrap(), "acc-1", "the old state decodes");

    let services = FakeServices::default();
    let node =
        ActorSystem::builder(store.clone()).host(FlowActor::new(OnboardingFlow { services: services.clone() })).build();
    node.initialize().await.unwrap();
    let new = contract_of::<FlowActor<OnboardingFlow<FakeServices>>>().unwrap();
    assert_eq!((new.version(), new.base_version()), (1, cicada::actors::flow::FLOW_VERSION));
    let types = manage.types().await.unwrap();
    let registered = types.iter().find(|t| t.name().as_str() == "flows.onboarding").unwrap();
    assert_eq!(registered.contract.hash(), new.hash(), "the registration is replaced");
    assert!(
        matches!(manage.register_contract(&old).await.unwrap(), RegisterContractResult::Conflict { .. }),
        "the old contract is refused"
    );

    node.send(&bob(), FlowMsg::Continue).await.unwrap();
    for _ in 0..2 {
        while node.run_due_turns(10).await.unwrap() > 0 {}
        tokio::time::advance(COOL_OFF).await;
    }
    let done: State = serde_json::from_value(node.get_actor(&old_run).await.unwrap().unwrap().state).unwrap();
    assert_eq!((done.status, done.output.as_deref()), (FlowStatus::Done, Some("ws-1")));
    assert!(done.ended_at.is_some(), "it ended on this release, which saves the end time");
    assert_eq!(services.calls(), called, "the saved steps are not called again");
}

const WELCOME: &str = "welcome flows.onboarding/bob/send-welcome";
const WORKSPACE: &str = "workspace flows.onboarding/bob/provision-workspace";

/// The flow wire changed in 0.18.0, and the registration of 0.17 stayed in the way of an upgraded binary of the same
/// type name until Cicada's base version of flows went up in 0.35.0: since then a binary of this release takes it over
/// and finishes a run that 0.17 saved.
#[tokio::test(start_paused = true)]
async fn an_upgraded_binary_takes_over_a_registration_of_0_17_and_finishes_its_run() {
    let saved = json!({"input": {"email": "bob@example.test"}, "status": "running", "armed": null,
        "journal": [{"kind": "step", "id": "create-account", "result": "acc-1"}]});
    an_upgraded_binary_takes_over(contract_of_0_17(), 0, saved, &[WELCOME, WORKSPACE]).await;
}

/// Scenario: An upgrade. A registration of 0.34, at base version 0, is replaced by a binary of this release, and the
/// run that 0.34 saved runs on.
#[tokio::test(start_paused = true)]
async fn an_upgraded_binary_replaces_a_registration_at_base_version_0() {
    let saved = json!({"input": {"email": "bob@example.test"}, "status": "running", "armed": null, "replies": [],
        "cleanup": [], "journal": [{"kind": "step", "id": "create-account", "result": "acc-1",
        "at": "2026-12-12T10:00:00Z"}]});
    an_upgraded_binary_takes_over(contract_of_0_34(), 0, saved, &[WELCOME, WORKSPACE]).await;
}

/// Scenario: An upgrade from base version 1. A registration of 0.35, at base version 1, is replaced by a binary of this
/// release, and the run that 0.35 saved runs on.
#[tokio::test(start_paused = true)]
async fn an_upgraded_binary_replaces_a_registration_at_base_version_1() {
    let saved = json!({"input": {"email": "bob@example.test"}, "status": "running", "armed": null, "replies": [],
        "cleanup": [], "journal": [{"kind": "step", "id": "create-account", "result": "acc-1",
        "at": "2026-12-12T10:00:00Z"}]});
    an_upgraded_binary_takes_over(contract_of_0_35(), 1, saved, &[WELCOME, WORKSPACE]).await;
}

/// Scenario: An upgrade from base version 2 (ADR 0113). A registration of 0.40, at base version 2, is replaced by a
/// binary of this release. The run is a state sample that 0.40.2 wrote, in its cool-off after two steps: its journal
/// decodes, replays and goes on.
#[tokio::test(start_paused = true)]
async fn an_upgraded_binary_replays_a_journal_written_by_0_40_2() {
    let saved =
        serde_json::from_str(include_str!("../../sample-service/tests/states/flow-onboarding/written-by-0.40.2.json"));
    an_upgraded_binary_takes_over(contract_of_0_40(), 2, saved.unwrap(), &[WORKSPACE]).await;
}
