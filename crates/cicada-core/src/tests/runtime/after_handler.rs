//! Once a handler has returned or failed, the runtime never releases the lease for a re-run (G6). Every unexpected
//! failure after the handler ends in a failed outcome, or in abandoning the turn without release; a failure before the
//! handler fails the message instead of crash-looping it. Faults are injected at each point after the handler: the
//! typed-effects checks (store reads), encoding the state, the commit, the failure commit, and cancellation.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use super::common::*;
use crate::address::{ActorAddress, TypeName};
use crate::prelude::*;
use crate::runtime::{CreateActorResult, NodeConfig, OpError, SendReceipt};
use crate::store::{
    Backend, Claim, CommitRequest, CommitResult, MessageId, MessageStatus, NodeId, OutcomeStatus, OutgoingMessage,
    RenewResult, Store, StoreError, StoreResult, TurnOutcome, TypeDef,
};
use crate::{ActorSystem, ActorType};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Notify;
use tokio::time::{Instant, sleep};

/// `tally/{id}`; the id `cursed` is refused when a ref is decoded.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "RawTally")]
struct Tally {
    id: String,
}

#[derive(Deserialize)]
struct RawTally {
    id: String,
}

impl TryFrom<RawTally> for Tally {
    type Error = String;

    fn try_from(raw: RawTally) -> Result<Self, String> {
        if raw.id == "cursed" {
            return Err("the id 'cursed' is not allowed".into());
        }
        Ok(Tally { id: raw.id })
    }
}

impl ActorRef for Tally {
    const TYPE: &'static str = "tally";
    type Message = TallyMsg;
}

fn tally(id: &str) -> Tally {
    Tally { id: id.into() }
}

fn t() -> Tally {
    tally("t")
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum TallyMsg {
    /// Counts a run and changes state.
    Bump,
    /// Waits `secs` in a sleep that a cancellation ends, then counts a run.
    Linger { secs: u64 },
    /// Counts a run, creates `child` and sends it a `Bump`.
    Hatch { child: String },
    /// Buffers typed and raw creates, a send and a state change.
    Pair,
    /// Counts a run and sends `Bump` to `target`, which does not exist: the commit is rejected.
    Poke { target: String },
    /// Counts a run and stores a note containing a NUL character.
    Nul,
    /// Blocks its thread for `millis` (ignoring cancellation), then changes state.
    Stall { millis: u64 },
    /// Sends `Bump` to itself with `headers` (`<NUL>` stands for a NUL character); a refused send is noted in the state.
    Tag { headers: BTreeMap<String, String> },
    /// Counts a run and sends the failed message `original`, a `Nul` to itself, again.
    Repeat { original: MessageId },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
struct TallyState {
    #[serde(default)]
    runs: u32,
    #[serde(default)]
    note: String,
}

/// The tally type; its maximum turn is 5 minutes unless given.
struct TallyActor<const MAX_TURN_MILLIS: u64 = 300_000>(Arc<AtomicI32>);

impl<const MAX_TURN_MILLIS: u64> Actor for TallyActor<MAX_TURN_MILLIS> {
    type Ref = Tally;
    type State = TallyState;
    const MAX_TURN: Option<Duration> = Some(Duration::from_millis(MAX_TURN_MILLIS));

    async fn handle(&self, turn: &mut Turn<Self>, message: TallyMsg) -> HandlerResult {
        match message {
            TallyMsg::Bump => {
                self.0.fetch_add(1, Ordering::SeqCst);
                turn.state_mut().runs += 1;
            }
            TallyMsg::Linger { secs } => {
                tokio::time::sleep(Duration::from_secs(secs)).await;
                self.0.fetch_add(1, Ordering::SeqCst);
            }
            TallyMsg::Hatch { child } => {
                self.0.fetch_add(1, Ordering::SeqCst);
                turn.create(&tally(&child), &TallyState::default())?;
                turn.send(&tally(&child), TallyMsg::Bump)?;
            }
            TallyMsg::Pair => {
                self.0.fetch_add(1, Ordering::SeqCst);
                turn.state_mut().runs += 1;
                turn.create(&tally("typed"), &TallyState::default())?;
                turn.create_raw(&addr(&tally("raw")), json!({})).await?;
                turn.send_self(TallyMsg::Bump)?;
            }
            TallyMsg::Poke { target } => {
                self.0.fetch_add(1, Ordering::SeqCst);
                turn.send(&tally(&target), TallyMsg::Bump)?;
            }
            TallyMsg::Nul => {
                self.0.fetch_add(1, Ordering::SeqCst);
                turn.state_mut().note = "a\u{0}b".into();
            }
            TallyMsg::Stall { millis } => {
                self.0.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(millis));
                turn.state_mut().note = "blocked".into();
            }
            TallyMsg::Tag { headers } => {
                let mut options = SendOptions::new();
                for (k, v) in headers {
                    options = options.header(k, v.replace("<NUL>", "\u{0}"));
                }
                let note = match turn.send_self_with(TallyMsg::Bump, options) {
                    Ok(_) => "sent".to_owned(),
                    Err(e) => format!("refused: {e}"),
                };
                turn.state_mut().note = note;
            }
            TallyMsg::Repeat { original } => {
                self.0.fetch_add(1, Ordering::SeqCst);
                turn.send_retry_raw(&original, &addr(&t()), "Nul", json!({}), SendOptions::new()).await?;
            }
        }
        Ok(())
    }
}

struct Fixture {
    runs: Arc<AtomicI32>,
}

impl Fixture {
    fn new() -> Self {
        Self { runs: Arc::new(AtomicI32::new(0)) }
    }

    fn runs(&self) -> i32 {
        self.runs.load(Ordering::SeqCst)
    }

    fn tally_type(&self) -> ActorType<TallyActor> {
        ActorType::new(TallyActor(self.runs.clone()))
    }

    fn node(&self, store: impl IntoStore, name: &str) -> ActorSystem {
        node(store, name).host(self.tally_type()).build()
    }
}

async fn accepted_by(system: &ActorSystem, message: TallyMsg) -> SendReceipt {
    accepted(system.send(&t(), message).await.unwrap())
}

async fn tally_state(store: &dyn Backend, r: &Tally) -> TallyState {
    state_of(store, &addr(r)).await
}

/// Reading the TypeRegistry fails while `failures` is positive (counting down).
#[derive(Default)]
struct FlakyResolve {
    failures: AtomicI32,
}

#[async_trait]
impl Faults for FlakyResolve {
    async fn list_types(&self, inner: &dyn Backend) -> StoreResult<Vec<TypeDef>> {
        if self.failures.fetch_sub(1, Ordering::SeqCst) > 0 {
            return Err(StoreError::unavailable("registry unreachable"));
        }
        self.failures.store(0, Ordering::SeqCst);
        inner.list_types().await
    }
}

#[tokio::test(start_paused = true)]
async fn a_store_read_that_keeps_failing_after_the_handler_returned_fails_the_message_instead_of_re_running_it() {
    let f = Fixture::new();
    let memory = virtual_store();
    let flaky = Faulty::new(memory.clone(), FlakyResolve::default());
    let system = f.node(flaky.clone(), "n1");
    system.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&system, TallyMsg::Hatch { child: "child".into() }).await;
    // From now on the check of the handler's typed create cannot read the registry.
    flaky.faults.failures.store(i32::MAX, Ordering::SeqCst);
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);

    let outcome = outcome_of(&memory, &m.id).await.expect("the turn ends with an outcome, it is not released");
    assert_eq!(outcome.status, OutcomeStatus::Failed);
    let error = outcome.error.unwrap();
    assert!(error.contains("after its handler ended"), "{error}");
    assert!(error.contains("registry unreachable"), "{error}");
    assert_eq!(f.runs(), 1);
    flaky.faults.failures.store(0, Ordering::SeqCst);
    assert_eq!(system.run_due_turns(1).await.unwrap(), 0, "nothing is re-run");
    assert!(memory.get(&addr(&tally("child"))).await.unwrap().is_none(), "no effects");
}

#[tokio::test(start_paused = true)]
async fn a_store_read_that_fails_briefly_after_the_handler_returned_is_retried() {
    let f = Fixture::new();
    let memory = virtual_store();
    let flaky = Faulty::new(memory.clone(), FlakyResolve::default());
    let system = f.node(flaky.clone(), "n1");
    system.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&system, TallyMsg::Hatch { child: "child".into() }).await;
    flaky.faults.failures.store(2, Ordering::SeqCst);
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(outcome_of(&memory, &m.id).await.map(|o| o.status), Some(OutcomeStatus::Done));
    assert_eq!(f.runs(), 1);
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1, "the child's Bump");
    assert_eq!(tally_state(&memory, &tally("child")).await.runs, 1);
}

/// Reading the status of a message fails while `failures` is positive (counting down).
#[derive(Default)]
struct FlakyStatus {
    failures: AtomicI32,
}

#[async_trait]
impl Faults for FlakyStatus {
    async fn status(&self, inner: &dyn Backend, id: &MessageId) -> StoreResult<Option<MessageStatus>> {
        if self.failures.fetch_sub(1, Ordering::SeqCst) > 0 {
            return Err(StoreError::unavailable("status unreachable"));
        }
        self.failures.store(0, Ordering::SeqCst);
        inner.status(id).await
    }
}

#[tokio::test(start_paused = true)]
async fn the_read_of_a_kept_sender_is_retried_and_one_that_keeps_failing_fails_the_message_without_effects() {
    for (failures, sent) in [(2, true), (i32::MAX, false)] {
        let f = Fixture::new();
        let memory = virtual_store();
        let flaky = Faulty::new(memory.clone(), FlakyStatus::default());
        let system = f.node(flaky.clone(), "n1");
        system.create(&t(), &TallyState::default()).await.unwrap();
        let sender = addr(&tally("sender"));
        let mut nul = OutgoingMessage::new(addr(&t()), "Nul", json!({}));
        nul.from = Some(sender.clone());
        let original = enqueue(&memory, nul).await.id;
        assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
        assert_eq!(outcome_of(&memory, &original).await.map(|o| o.status), Some(OutcomeStatus::Failed));

        let m = accepted_by(&system, TallyMsg::Repeat { original: original.clone() }).await;
        flaky.faults.failures.store(failures, Ordering::SeqCst);
        assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
        flaky.faults.failures.store(0, Ordering::SeqCst);
        let outcome = outcome_of(&memory, &m.id).await.expect("the turn ends with an outcome, it is not released");
        assert_eq!(f.runs(), 2, "the failed message and one run of the redrive");
        let copies = memory.pending(&addr(&t()), None, 10).await.unwrap().items;
        if sent {
            assert_eq!(outcome.status, OutcomeStatus::Done);
            assert_eq!(copies.iter().map(|c| c.from.clone()).collect::<Vec<_>>(), [Some(sender)]);
        } else {
            assert_eq!(outcome.status, OutcomeStatus::Failed);
            let error = outcome.error.unwrap();
            assert!(error.contains("after its handler ended"), "{error}");
            assert!(error.contains("status unreachable"), "{error}");
            assert!(copies.is_empty(), "no effects");
        }
    }
}

/// Counts fresh reads once armed. The raw lookup in Pair runs under MAX_TURN. The two checks then
/// share one TTL, even as the keeper extends the lease.
struct SlowChecks {
    reads: AtomicI32,
    fail_near_deadline: bool,
}

#[async_trait]
impl Faults for SlowChecks {
    async fn list_types(&self, inner: &dyn Backend) -> StoreResult<Vec<TypeDef>> {
        if self.reads.load(Ordering::SeqCst) >= 0 {
            match self.reads.fetch_add(1, Ordering::SeqCst) {
                0 => sleep(Duration::from_secs(31)).await,
                1 => sleep(Duration::from_secs(20)).await,
                2 if self.fail_near_deadline => {
                    sleep(Duration::from_millis(9_975)).await;
                    return Err(StoreError::unavailable("registry disconnected"));
                }
                2 => sleep(Duration::from_secs(20)).await,
                _ => {}
            }
        }
        inner.list_types().await
    }

    async fn commit(&self, inner: &dyn Backend, commit: CommitRequest) -> StoreResult<CommitResult> {
        if matches!(commit.outcome, TurnOutcome::Failed(_)) {
            assert_eq!(commit.cause, crate::FailureCause::Node);
        }
        inner.commit(commit).await
    }
}

#[tokio::test(start_paused = true)]
async fn buffered_creates_share_one_read_budget_and_exhaustion_never_retries_the_handler() {
    for fail_near_deadline in [false, true] {
        let f = Fixture::new();
        let memory = virtual_store();
        let slow = Faulty::new(memory.clone(), SlowChecks { reads: AtomicI32::new(-1), fail_near_deadline });
        let system = f.node(slow.clone(), "n1");
        system.create(&t(), &TallyState::default()).await.unwrap();
        let policy = RetryPolicy::new(3, Backoff::fixed(Duration::from_secs(1)).unwrap()).unwrap();
        let m = accepted(system.send_with(&t(), TallyMsg::Pair, SendOptions::new().retry(policy)).await.unwrap());
        slow.faults.reads.store(0, Ordering::SeqCst);
        let started = Instant::now();
        assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
        assert_eq!(started.elapsed(), Duration::from_secs(61));
        assert_eq!(slow.faults.reads.load(Ordering::SeqCst), 3, "no retry at the deadline");
        let outcome = outcome_of(&memory, &m.id).await.unwrap();
        assert_eq!(outcome.status, OutcomeStatus::Failed);
        let error = outcome.error.unwrap();
        let expected =
            if fail_near_deadline { "registry disconnected" } else { "Timed out reading the type of tally/raw" };
        assert!(error.contains(expected), "{error}");
        assert_eq!(tally_state(&memory, &t()).await, TallyState::default());
        for id in ["typed", "raw"] {
            assert!(memory.get(&addr(&tally(id))).await.unwrap().is_none());
        }
        sleep(Duration::from_secs(2)).await;
        assert_eq!(system.run_due_turns(1).await.unwrap(), 0, "no send or retry");
        assert_eq!(f.runs(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn the_final_create_check_and_the_commit_can_each_answer_at_their_own_deadline() {
    struct SlowStore;

    #[async_trait]
    impl Faults for SlowStore {
        async fn list_types(&self, inner: &dyn Backend) -> StoreResult<Vec<TypeDef>> {
            sleep(Duration::from_secs(30)).await;
            inner.list_types().await
        }

        async fn commit(&self, inner: &dyn Backend, commit: CommitRequest) -> StoreResult<CommitResult> {
            sleep(Duration::from_secs(30)).await;
            inner.commit(commit).await
        }
    }

    let f = Fixture::new();
    let memory = virtual_store();
    let system = f.node(Faulty::new(memory.clone(), SlowStore), "n1");
    system.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&system, TallyMsg::Hatch { child: "child".into() }).await;
    let started = Instant::now();
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(started.elapsed(), Duration::from_secs(60));
    assert_eq!(outcome_of(&memory, &m.id).await.unwrap().status, OutcomeStatus::Done);
    assert_eq!(f.runs(), 1);
}

/// Reading the TypeRegistry takes 10 s while `stall` is set (a slow database).
#[derive(Default)]
struct StallingRegistry {
    stall: AtomicBool,
}

#[async_trait]
impl Faults for StallingRegistry {
    async fn list_types(&self, inner: &dyn Backend) -> StoreResult<Vec<TypeDef>> {
        if self.stall.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
        inner.list_types().await
    }
}

#[tokio::test(start_paused = true)]
async fn cancelling_a_turn_after_its_handler_returned_does_not_release_the_lease() {
    let f = Fixture::new();
    let memory = virtual_store();
    let stalling = Faulty::new(memory.clone(), StallingRegistry::default());
    let stale = f.node(stalling.clone(), "stale");
    let other = f.node(memory.clone(), "other");
    stale.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&stale, TallyMsg::Hatch { child: "child".into() }).await;
    // From now on the check of the handler's typed create waits for the registry.
    stalling.faults.stall.store(true, Ordering::SeqCst);
    let job = tokio::spawn({
        let stale = stale.clone();
        async move { stale.run_due_turns(1).await }
    });
    tokio::time::sleep(Duration::from_secs(5)).await; // the handler returned; the check of its effects is still running
    job.abort();
    let _ = job.await;
    settle().await;

    assert_eq!(f.runs(), 1);
    assert!(
        matches!(memory.status(&m.id).await.unwrap(), Some(MessageStatus::Running { .. })),
        "not released: only lease expiry hands it over"
    );
    assert_eq!(other.run_due_turns(1).await.unwrap(), 0);
}

#[tokio::test(start_paused = true)]
async fn cancelling_a_turn_before_its_handler_returned_releases_the_lease() {
    let f = Fixture::new();
    let memory = virtual_store();
    let system = f.node(memory.clone(), "n1");
    system.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&system, TallyMsg::Linger { secs: 10 }).await;
    let job = tokio::spawn({
        let system = system.clone();
        async move { system.run_due_turns(1).await }
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    job.abort();
    let _ = job.await;
    settle().await;
    assert_eq!(f.runs(), 0);
    assert!(
        matches!(memory.status(&m.id).await.unwrap(), Some(MessageStatus::Pending(_))),
        "released at once: the handler had not ended"
    );
}

#[tokio::test(start_paused = true)]
async fn an_error_from_decoding_the_ref_fails_the_message_instead_of_crash_looping_it() {
    let f = Fixture::new();
    let memory = virtual_store();
    let system = f.node(memory.clone(), "n1");
    let cursed = ActorAddress::parse("tally/cursed").unwrap();
    match system.create_actor(&cursed, json!({})).await.unwrap() {
        CreateActorResult::InvalidAddress(e) => assert!(e.contains("not allowed"), "{e}"),
        other => panic!("refused by a hosting node, was {other:?}"),
    }

    // Created where nothing checks the ref (a node that does not host the type).
    memory.create(&cursed, json!({}), None).await.unwrap();
    let m = enqueue(&memory, OutgoingMessage::new(cursed, "Bump", json!({}))).await;
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    let outcome = outcome_of(&memory, &m.id).await.unwrap();
    assert_eq!(outcome.status, OutcomeStatus::Failed);
    assert!(outcome.error.as_deref().unwrap().contains("not allowed"), "{:?}", outcome.error);
    assert_eq!(f.runs(), 0);
    assert_eq!(system.run_due_turns(1).await.unwrap(), 0);
}

/// The commit panics in the turn's own task; counts the renewals.
#[derive(Default)]
struct PanickingCommit {
    renewals: AtomicI32,
}

#[async_trait]
impl Faults for PanickingCommit {
    async fn renew(
        &self,
        inner: &dyn Backend,
        address: &ActorAddress,
        epoch: i64,
        ttl: Duration,
    ) -> StoreResult<RenewResult> {
        self.renewals.fetch_add(1, Ordering::SeqCst);
        inner.renew(address, epoch, ttl).await
    }

    async fn commit(&self, _inner: &dyn Backend, _commit: CommitRequest) -> StoreResult<CommitResult> {
        sleep(Duration::from_secs(15)).await; // one heartbeat of 10 s passes
        panic!("the commit panics");
    }
}

#[tokio::test(start_paused = true)]
async fn a_turn_whose_task_panics_after_the_handler_stops_renewing_and_another_node_takes_the_actor() {
    let f = Fixture::new();
    let memory = virtual_store();
    let store = Faulty::new(memory.clone(), PanickingCommit::default());
    let broken = f.node(store.clone(), "broken");
    let other = f.node(memory.clone(), "other");
    broken.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&broken, TallyMsg::Bump).await;
    assert_eq!(broken.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(store.faults.renewals.load(Ordering::SeqCst), 1, "renewed while the turn ran");
    assert!(outcome_of(&memory, &m.id).await.is_none());

    sleep(Duration::from_secs(31)).await; // more than the lease of 30 s
    assert_eq!(store.faults.renewals.load(Ordering::SeqCst), 1, "not renewed after the panic");
    assert_eq!(other.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(outcome_of(&memory, &m.id).await.map(|o| o.status), Some(OutcomeStatus::Done));
}

/// The commit of a failure keeps failing.
struct FailingFailureCommit;

#[async_trait]
impl Faults for FailingFailureCommit {
    async fn commit(&self, inner: &dyn Backend, commit: CommitRequest) -> StoreResult<CommitResult> {
        if let TurnOutcome::Failed(_) = commit.outcome {
            return Err(StoreError::unavailable("disk full"));
        }
        inner.commit(commit).await
    }
}

#[tokio::test(start_paused = true)]
async fn a_failure_commit_that_keeps_failing_abandons_the_turn_without_releasing_the_lease() {
    let f = Fixture::new();
    let memory = virtual_store();
    let stale = f.node(Faulty::new(memory.clone(), FailingFailureCommit), "stale");
    let other = f.node(memory.clone(), "other");
    stale.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&stale, TallyMsg::Poke { target: "nobody".into() }).await; // rejected at commit
    assert_eq!(stale.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(f.runs(), 1);
    assert!(matches!(memory.status(&m.id).await.unwrap(), Some(MessageStatus::Running { .. })), "not released");
    assert_eq!(other.run_due_turns(1).await.unwrap(), 0);
}

#[tokio::test(start_paused = true)]
async fn new_state_with_a_nul_character_fails_the_turn_on_every_backend() {
    let f = Fixture::new();
    let memory = virtual_store();
    let system = f.node(memory.clone(), "n1");
    system.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&system, TallyMsg::Nul).await;
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    let outcome = outcome_of(&memory, &m.id).await.unwrap();
    assert_eq!(outcome.status, OutcomeStatus::Failed);
    assert!(outcome.error.as_deref().unwrap().contains("NUL"), "{:?}", outcome.error);
    assert_eq!(tally_state(&memory, &t()).await, TallyState::default());
}

#[tokio::test(start_paused = true)]
async fn a_handler_cannot_send_nul_characters_in_headers_refused_at_the_call() {
    let f = Fixture::new();
    let memory = virtual_store();
    let system = f.node(memory.clone(), "n1");
    system.create(&t(), &TallyState::default()).await.unwrap();
    let tag = |k: &str, v: &str| TallyMsg::Tag { headers: [(k.to_owned(), v.to_owned())].into() };
    accepted_by(&system, tag("x", "a<NUL>b")).await;
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    let note = tally_state(&memory, &t()).await.note;
    assert!(note.contains("NUL"), "{note}");
    accepted_by(&system, tag("x", "fine")).await;
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(tally_state(&memory, &t()).await.note, "sent");
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1, "the one accepted Bump");
    assert_eq!(system.run_due_turns(1).await.unwrap(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_cicada_header_is_an_ordinary_header_accepted_and_delivered() {
    let f = Fixture::new();
    let memory = virtual_store();
    let system = f.node(memory.clone(), "n1");
    system.create(&t(), &TallyState::default()).await.unwrap();
    let headers = BTreeMap::from([("cicada-trace".to_owned(), "x".to_owned())]);
    // From outside ...
    let options = SendOptions::new().header("cicada-trace", "x");
    let tag = accepted(system.send_with(&t(), TallyMsg::Tag { headers: headers.clone() }, options).await.unwrap());
    let sent = system.status(&tag.id).await.unwrap().expect("the message is pending");
    assert_eq!(sent.envelope().headers, headers);
    // ... and from a handler.
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    assert_eq!(tally_state(&memory, &t()).await.note, "sent");
    let pending = memory.pending(&addr(&t()), None, 10).await.unwrap().items;
    assert_eq!(pending.iter().map(|m| &m.headers).collect::<Vec<_>>(), vec![&headers]);
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1, "the Bump is delivered");
    assert_eq!(outcome_of(&memory, &pending[0].id).await.map(|o| o.status), Some(OutcomeStatus::Done));
    assert_eq!(f.runs(), 1);
}

#[tokio::test(start_paused = true)]
async fn sends_and_creates_from_outside_refuse_nul_characters_in_payload_and_state() {
    let f = Fixture::new();
    let system = f.node(virtual_store(), "n1");
    system.create(&t(), &TallyState::default()).await.unwrap();
    let payload = json!({"headers": {"x": "a\u{0}b"}});
    let e = system.send_message(&addr(&t()), "Tag", payload, SendOptions::new()).await.unwrap_err();
    assert!(matches!(e, OpError::Invalid(_)), "{e:?}");
    let e = system.create_actor(&addr(&tally("u")), json!({"note": "a\u{0}b"})).await.unwrap_err();
    assert!(matches!(e, OpError::Invalid(_)), "{e:?}");
}

#[tokio::test]
async fn a_handler_that_blocks_past_its_max_turn_still_ends_failed_timeout_never_done() {
    // Cancellation is cooperative; a blocking handler is waited for, but its outcome stands. Real time: blocking code
    // does not advance tokio's paused clock.
    let f = Fixture::new();
    let memory = Store::memory();
    let system = ActorSystem::builder(memory.clone()).host(TallyActor::<200>(f.runs.clone())).build();
    system.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&system, TallyMsg::Stall { millis: 1_000 }).await;
    assert_eq!(system.run_due_turns(1).await.unwrap(), 1);
    let outcome = outcome_of(&memory, &m.id).await.unwrap();
    assert_eq!(outcome.status, OutcomeStatus::Failed);
    assert_eq!(outcome.error.as_deref(), Some("timeout"));
    assert_eq!(tally_state(&memory, &t()).await, TallyState::default());
}

/// A claim that hangs (a database socket that hangs) until the gate opens.
#[derive(Default)]
struct HangingClaim {
    claiming: Notify,
    gate: Notify,
}

#[async_trait]
impl Faults for HangingClaim {
    async fn claim_due(
        &self,
        inner: &dyn Backend,
        types: &BTreeMap<TypeName, String>,
        node: &NodeId,
        ttl: Duration,
        limit: usize,
    ) -> StoreResult<Vec<Claim>> {
        self.claiming.notify_one();
        self.gate.notified().await;
        inner.claim_due(types, node, ttl, limit).await
    }
}

#[tokio::test]
async fn stop_does_not_hang_on_a_claim_that_never_returns_and_releases_what_that_claim_gets_later() {
    let f = Fixture::new();
    let memory = Store::memory();
    let hanging = Faulty::new(memory.clone(), HangingClaim::default());
    let system = ActorSystem::builder(hanging.clone().into_store())
        .host(f.tally_type())
        .config(NodeConfig { shutdown_cancel_timeout: Duration::from_millis(200), ..NodeConfig::default() })
        .build();
    system.create(&t(), &TallyState::default()).await.unwrap();
    let m = accepted_by(&system, TallyMsg::Bump).await;
    system.start().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), hanging.faults.claiming.notified()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), system.stop_with_grace(Duration::ZERO)).await.unwrap();
    hanging.faults.gate.notify_one(); // the hanging claim returns after all
    // Claimed (attempt 1) by the late claim, then released.
    eventually(Duration::from_secs(5), || async {
        matches!(memory.status(&m.id).await.unwrap(), Some(MessageStatus::Pending(message)) if message.attempt == 1)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    match memory.status(&m.id).await.unwrap() {
        Some(MessageStatus::Pending(message)) => assert_eq!(message.attempt, 1, "released, never run"),
        other => panic!("not pending: {other:?}"),
    }
    assert_eq!(f.runs(), 0);
}
