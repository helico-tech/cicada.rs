//! Helpers shared by the cases: the per-case [`Env`], constants and assertions.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::io::Write;
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use crate::address::{ActorAddress, TypeName};
use crate::store::{
    Backend, Claim, CommitRequest, CommitResult, CreateResult, Delivery, EnqueueResult, Message, MessageId,
    MessageStatus, NodeId, OutcomeRecord, OutgoingMessage, Page, PageCursor, TurnOutcome, TypeDef,
};
use crate::time::{self, Timestamp};
use futures::FutureExt;
use serde_json::{Value, json};

use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};

/// The main type used by the cases.
pub static TYPE: LazyLock<TypeName> = LazyLock::new(|| type_name("conformance"));

/// A second type, for type filtering.
pub static OTHER: LazyLock<TypeName> = LazyLock::new(|| type_name("other"));

/// A node identity used by the cases.
pub static NODE_A: LazyLock<NodeId> = LazyLock::new(|| node("node-a"));

/// A second node identity used by the cases.
pub static NODE_B: LazyLock<NodeId> = LazyLock::new(|| node("node-b"));

/// How long a case may run unless it says otherwise. It ends a store that hangs. The longest case takes some seconds
/// alone, and more than two minutes on a machine that does not get to it.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);

/// A lease TTL that holds for a whole case on every fixture: for a claim (or a renewal) that a later assertion needs
/// held, as running or exclusive, where nothing waits for the lease to end. [`Env::ttl`] is four ticks, less than a
/// second of real time on PostgreSQL, which a slow machine can use up between two calls.
///
/// A case that races calls ([`Env::concurrently`]) claims only with it, or with [`Env::claim_one_expired`]: it must not
/// depend on the clock, as a rerun could hide a fault that shows only sometimes. [`store_test_with`] checks that.
pub const LONG_LEASE: Duration = Duration::from_secs(3600);

/// The most peers a case may hold; [`Env::concurrently`] panics above it, on every fixture. On PostgreSQL every peer
/// is a connection, and `PARALLEL_TESTS` in `tests/postgres/common.rs` is sized for this many per case.
pub const MAX_PEERS: usize = 16;

/// The ticks of the attempts at a case, as multiples of [`FixtureFactory::tick`]. A case gets another attempt only when
/// it fails on the real clock after running late ([`Env::is_late`]).
const STRETCHES: [u32; 3] = [1, 4, 16];

/// Runs `block` against a fresh fixture with the long retention and the default timeout, closing the fixture
/// afterwards. See [`store_test_with`].
pub async fn store_test<B: FixtureFactory>(backend: &B, block: impl AsyncFn(&mut Env<B::Fixture>)) {
    store_test_with(backend, backend.long_retention(), DEFAULT_TIMEOUT, block).await
}

/// Runs `block` against a fresh fixture that keeps outcomes for `retention`, a multiple of the tick or the long
/// retention, failing after `timeout`, and closes the fixture afterwards.
///
/// On the real clock a case that fails says that the store is wrong, or that the machine was too slow: a message that
/// must not be due yet is due when the calls before took too long. When the attempt ran late enough for the second,
/// `block` runs again on a fresh fixture with a longer tick. The last attempt decides, however late it ran, so a store
/// that is wrong every time never passes. A failure of a case that was not late, or that does not depend on the clock,
/// is final at once, and so is a timeout. A case that races calls and depends on the clock is refused, on every fixture.
pub async fn store_test_with<B: FixtureFactory>(
    backend: &B,
    retention: Duration,
    timeout: Duration,
    block: impl AsyncFn(&mut Env<B::Fixture>),
) {
    let short_retention = retention != backend.long_retention();
    let mut stretches = STRETCHES.into_iter().peekable();
    while let Some(stretch) = stretches.next() {
        let fixture = backend.create(if short_retention { retention * stretch } else { retention }).await;
        let mut env = Env::new(fixture, backend.tick() * stretch);
        if short_retention {
            env.relies_on(1);
        }
        let started = tokio::time::Instant::now();
        let ended = AssertUnwindSafe(tokio::time::timeout(timeout, block(&mut env))).catch_unwind().await;
        let late = started.elapsed().saturating_sub(env.waited());
        match ended {
            Ok(Ok(())) => {
                let raced = env.raced.load(Ordering::SeqCst);
                assert!(!raced || !env.notes_the_clock(), "a case that races calls must not depend on the clock");
                return env.fixture.close().await;
            }
            Ok(Err(_)) => panic!("the case did not finish within {timeout:?}"),
            Err(failure) if !env.is_late(late) => resume_unwind(failure),
            Err(failure) => match stretches.peek() {
                // Not `eprintln!`, which cargo shows only for a test that fails.
                Some(next) => {
                    let name = std::thread::current().name().unwrap_or("a case").to_owned();
                    let (tick, next) = (env.tick, backend.tick() * *next);
                    let line =
                        format!("{name}: failed {late:?} late, at a tick of {tick:?}: it runs again at {next:?}\n");
                    let _ = std::io::stderr().write_all(line.as_bytes());
                }
                None => {
                    eprintln!("the case failed {late:?} late, also at the longest tick, {:?}", env.tick);
                    resume_unwind(failure)
                }
            },
        }
    }
}

/// Skips the rest of a case unless `condition` holds: returns `false` after printing why.
pub fn assume(condition: bool, reason: &str) -> bool {
    if !condition {
        eprintln!("skipped: {reason}");
    }
    condition
}

/// Helpers available inside a case.
pub struct Env<F: StoreFixture> {
    /// The fixture under test.
    pub fixture: F,
    /// The suite's unit of time. The cases read it with [`Self::ticks`], which notes that they depend on it.
    tick: Duration,
    /// How many ticks late the case may run before that can fail it; `u32::MAX` while nothing depends on the clock.
    slack: AtomicU32,
    /// The waits the case asked for so far.
    waited: Mutex<Duration>,
    counter: AtomicU64,
    /// The peers of [`Self::concurrently`], opened once and reused by every later call of the case.
    peers: Mutex<Vec<Arc<dyn Backend>>>,
    /// True once the case raced calls with [`Self::concurrently`]; a reopen forgets the peers and keeps this.
    raced: AtomicBool,
}

impl<F: StoreFixture> Env<F> {
    /// An environment over `fixture`.
    pub fn new(fixture: F, tick: Duration) -> Self {
        Self {
            fixture,
            tick,
            slack: AtomicU32::new(u32::MAX),
            waited: Mutex::new(Duration::ZERO),
            counter: AtomicU64::new(0),
            peers: Mutex::new(Vec::new()),
            raced: AtomicBool::new(false),
        }
    }

    /// Closes every handle and opens the same backend again ([`StoreFixture::reopen`]), and forgets the peers of
    /// [`Self::concurrently`], which the reopen closed.
    pub async fn reopen(&mut self) {
        self.peers.get_mut().unwrap_or_else(|e| e.into_inner()).clear();
        self.fixture.reopen().await;
    }

    /// The store under test (a new handle after a reopen).
    pub fn store(&self) -> Arc<dyn Backend> {
        self.fixture.store()
    }

    /// Notes that the case can fail when it runs more than `ticks` late.
    fn relies_on(&self, ticks: u32) {
        self.slack.fetch_min(ticks, Ordering::SeqCst);
    }

    /// True when the time a case takes can fail it.
    fn notes_the_clock(&self) -> bool {
        self.slack.load(Ordering::SeqCst) != u32::MAX
    }

    /// The waits the case asked for so far; the rest of its time is what its calls took and what the waits overran.
    fn waited(&self) -> Duration {
        *self.waited.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// True when a case that took `late` more than its waits can have failed for that alone.
    fn is_late(&self, late: Duration) -> bool {
        !self.fixture.is_virtual_time() && late > self.tick * self.slack.load(Ordering::SeqCst)
    }

    /// The default lease TTL used by the cases.
    pub fn ttl(&self) -> Duration {
        self.relies_on(4);
        self.tick * 4
    }

    /// `n` ticks. Whatever `n` is, a case that uses it may be one tick away from failing: it waits 4 ticks and asserts
    /// that what ends after 5 is still there.
    pub fn ticks(&self, n: u32) -> Duration {
        self.relies_on(1);
        self.tick * n
    }

    /// False (after printing why) unless time is virtual (exact boundaries); the case then returns.
    pub fn require_virtual_time(&self) -> bool {
        assume(self.fixture.is_virtual_time(), "needs a virtual store clock")
    }

    /// Advances store time by `n` ticks.
    pub async fn advance_ticks(&self, n: u32) {
        self.advance(self.ticks(n)).await
    }

    /// Advances store time by `duration`.
    pub async fn advance(&self, duration: Duration) {
        self.fixture.advance(duration).await;
        *self.waited.lock().unwrap_or_else(|e| e.into_inner()) += duration;
    }

    /// Advances store time past the expiry of a lease taken with [`Self::ttl`].
    pub async fn expire_lease(&self) {
        self.advance(self.ttl() + self.ticks(1)).await
    }

    fn next(&self) -> u64 {
        self.counter.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Creates a new instance of `ty` with `state` and returns its address.
    pub async fn new_actor(&self, ty: &TypeName, state: Value) -> ActorAddress {
        let id = format!("a{}", self.next());
        self.new_actor_named(ty, &id, state).await
    }

    /// Registers `ty`, so that instances of it can be created; idempotent. Does nothing to a registration a case made.
    pub async fn register_type(&self, ty: &TypeName) {
        self.store().register(type_def(ty, "fixture")).await.unwrap();
    }

    /// Creates the instance of `ty` with the key `id` and `state`, and returns its address. Registers `ty` first.
    pub async fn new_actor_named(&self, ty: &TypeName, id: &str, state: Value) -> ActorAddress {
        self.register_type(ty).await;
        let address = ActorAddress::of(ty, id).expect("a valid address");
        assert_eq!(self.store().create(&address, state, None).await.unwrap(), CreateResult::Created);
        address
    }

    /// Enqueues a message of type `Msg` for `to`, due now, and asserts that it was accepted.
    pub async fn send(&self, to: &ActorAddress) -> Message {
        self.send_at(to, Delivery::Now).await
    }

    /// Enqueues a message for `to` with `delivery` and asserts that it was accepted.
    pub async fn send_at(&self, to: &ActorAddress, delivery: Delivery) -> Message {
        let payload = json!(self.next());
        enqueue_ok(&*self.store(), OutgoingMessage { delivery, ..OutgoingMessage::new(to.clone(), "Msg", payload) })
            .await
    }

    /// Enqueues a message with `payload` for `to` and asserts that it was accepted.
    pub async fn send_payload(&self, to: &ActorAddress, payload: Value) -> Message {
        enqueue_ok(&*self.store(), OutgoingMessage::new(to.clone(), "Msg", payload)).await
    }

    /// Enqueues a message with `id` for `to` and asserts that it was accepted.
    pub async fn send_id(&self, to: &ActorAddress, id: MessageId) -> Message {
        let payload = json!(self.next());
        enqueue_ok(&*self.store(), OutgoingMessage { id, ..OutgoingMessage::new(to.clone(), "Msg", payload) }).await
    }

    /// Claims due turns of [`TYPE`] for [`NODE_A`] with the default TTL, at most 10.
    pub async fn claim(&self) -> Vec<Claim> {
        self.claim_with(&[&TYPE], &NODE_A, self.ttl(), 10).await
    }

    /// Claims due turns of [`TYPE`] for `node`.
    pub async fn claim_node(&self, node: &NodeId) -> Vec<Claim> {
        self.claim_with(&[&TYPE], node, self.ttl(), 10).await
    }

    /// Claims due turns of `types` for [`NODE_A`].
    pub async fn claim_types(&self, types: &[&TypeName]) -> Vec<Claim> {
        self.claim_with(types, &NODE_A, self.ttl(), 10).await
    }

    /// Claims at most `limit` due turns of [`TYPE`] for [`NODE_A`].
    pub async fn claim_limit(&self, limit: usize) -> Vec<Claim> {
        self.claim_with(&[&TYPE], &NODE_A, self.ttl(), limit).await
    }

    /// Claims due turns.
    pub async fn claim_with(&self, types: &[&TypeName], node: &NodeId, ttl: Duration, limit: usize) -> Vec<Claim> {
        claim_on(&*self.store(), types, node, ttl, limit).await
    }

    /// Claims and asserts that exactly one turn is returned.
    pub async fn claim_one(&self) -> Claim {
        single(self.claim().await)
    }

    /// [`Self::claim_one`] for `node`.
    pub async fn claim_one_node(&self, node: &NodeId) -> Claim {
        single(self.claim_node(node).await)
    }

    /// [`Self::claim_one`] of `types`.
    pub async fn claim_one_types(&self, types: &[&TypeName]) -> Claim {
        single(self.claim_types(types).await)
    }

    /// [`Self::claim_one`] with lease `ttl`.
    pub async fn claim_one_ttl(&self, ttl: Duration) -> Claim {
        single(self.claim_with(&[&TYPE], &NODE_A, ttl, 10).await)
    }

    /// [`Self::claim_one`] with [`LONG_LEASE`], for a claim that a later assertion needs held.
    pub async fn claim_one_long(&self) -> Claim {
        self.claim_one_ttl(LONG_LEASE).await
    }

    /// [`Self::claim_one_node`] with [`LONG_LEASE`].
    pub async fn claim_one_long_node(&self, node: &NodeId) -> Claim {
        single(self.claim_with(&[&TYPE], node, LONG_LEASE, 10).await)
    }

    /// Claims one turn for `node` with the default TTL and waits until the lease has run out. The case does not depend on
    /// the clock for it: when it runs late, the lease ended longer ago.
    pub async fn claim_one_expired(&self, node: &NodeId) -> Claim {
        let ttl = self.tick * 4;
        let claim = single(self.claim_with(&[&TYPE], node, ttl, 10).await);
        self.advance(ttl + self.tick).await;
        claim
    }

    /// Advances a virtual store clock past the expiry of a lease taken with [`LONG_LEASE`]; a real one would wait.
    pub async fn expire_long_lease(&self) {
        assert!(self.fixture.is_virtual_time(), "only a virtual clock ends a long lease in a case");
        self.advance(LONG_LEASE + self.tick).await
    }

    /// Commits; a store error fails the case.
    pub async fn commit(&self, request: CommitRequest) -> CommitResult {
        self.store().commit(request).await.unwrap()
    }

    /// Commits and asserts that it was committed.
    pub async fn commit_ok(&self, request: CommitRequest) -> Committed {
        committed(self.commit(request).await)
    }

    /// The first page (default size) of the pending messages of `address`.
    pub async fn pending(&self, address: &ActorAddress) -> Vec<Message> {
        self.store().pending(address, None, Page::<Message>::DEFAULT_SIZE).await.unwrap().items
    }

    /// All pending messages of `address`, following every page of `page_size`.
    pub async fn all_pending(&self, address: &ActorAddress, page_size: usize) -> Vec<Message> {
        let store = self.store();
        let mut out = Vec::new();
        let mut cursor: Option<PageCursor> = None;
        loop {
            let page = store.pending(address, cursor.as_ref(), page_size).await.unwrap();
            out.extend(page.items);
            match page.next {
                Some(next) => cursor = Some(next),
                None => return out,
            }
        }
    }

    /// Runs `count` copies of `block` concurrently on the runtime's worker threads, each with its own peer handle,
    /// and returns their results in order. A panic in one copy fails the case.
    ///
    /// The peers are opened when a call first needs them and reused by every later call of the case, so a case holds
    /// as many peers as its largest call, however many rounds it runs. A `count` above [`MAX_PEERS`] panics: on
    /// PostgreSQL every peer is a store with a connection of its own.
    pub async fn concurrently<T, Fut>(&self, count: usize, block: impl Fn(usize, Arc<dyn Backend>) -> Fut) -> Vec<T>
    where
        Fut: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        assert!(count <= MAX_PEERS, "concurrently({count}) needs more than the {MAX_PEERS} peers a case may hold");
        self.raced.store(true, Ordering::SeqCst);
        let opened = self.peers.lock().unwrap_or_else(|e| e.into_inner()).len();
        let mut new = Vec::new();
        for _ in opened..count {
            new.push(self.fixture.peer().await);
        }
        let peers: Vec<Arc<dyn Backend>> = {
            let mut cached = self.peers.lock().unwrap_or_else(|e| e.into_inner());
            cached.extend(new);
            cached[..count].to_vec()
        };
        let handles: Vec<_> = peers.into_iter().enumerate().map(|(i, peer)| tokio::spawn(block(i, peer))).collect();
        let mut out = Vec::with_capacity(count);
        for handle in handles {
            match handle.await {
                Ok(value) => out.push(value),
                Err(e) => match e.try_into_panic() {
                    Ok(panic) => resume_unwind(panic),
                    Err(e) => panic!("concurrent task failed: {e}"),
                },
            }
        }
        out
    }
}

/// What a successful commit returned.
#[derive(Debug, Clone, PartialEq)]
pub struct Committed {
    /// The instance's version after the commit.
    pub version: i64,
    /// The commit's sends as enqueued.
    pub sent: Vec<Message>,
    /// The commit's cancels that took effect.
    pub cancelled: Vec<MessageId>,
}

/// Asserts that `result` is committed.
pub fn committed(result: CommitResult) -> Committed {
    match result {
        CommitResult::Committed { version, sent, cancelled } => Committed { version, sent, cancelled },
        other => panic!("expected Committed, got {other:?}"),
    }
}

/// A commit of `claim` with outcome `done` and no effects.
pub fn done(claim: &Claim) -> CommitRequest {
    ending(claim, TurnOutcome::Done)
}

/// A commit of `claim` with `outcome` and no effects.
pub fn ending(claim: &Claim, outcome: TurnOutcome) -> CommitRequest {
    CommitRequest::new(claim.actor.clone(), claim.epoch, claim.message.id.clone(), outcome)
}

/// Enqueues `message` on `store` and asserts that it was accepted.
pub async fn enqueue_ok(store: &dyn Backend, message: OutgoingMessage) -> Message {
    let to = message.to.clone();
    match store.enqueue(message).await.unwrap() {
        EnqueueResult::Enqueued(m) => m,
        other => panic!("enqueue to {to}: expected Enqueued, got {other:?}"),
    }
}

/// The retained, visible outcome of `id`: the record of a [`MessageStatus::Finished`] status; `None` while the message is
/// pending or running, and when it is unknown, hidden or past retention.
pub async fn outcome_record(store: &dyn Backend, id: &MessageId) -> Option<OutcomeRecord> {
    match store.status(id).await.unwrap() {
        Some(MessageStatus::Finished(outcome)) => Some(outcome),
        _ => None,
    }
}

/// Claims due turns on `store`.
pub async fn claim_on(
    store: &dyn Backend,
    types: &[&TypeName],
    node: &NodeId,
    ttl: Duration,
    limit: usize,
) -> Vec<Claim> {
    store.claim_due(&claim_types(types), node, ttl, limit).await.unwrap()
}

/// Asserts that `claims` holds exactly one claim and returns it.
pub fn single(mut claims: Vec<Claim>) -> Claim {
    assert_eq!(claims.len(), 1, "expected exactly one claim, got {claims:?}");
    claims.remove(0)
}

/// The set of `types`.
pub fn type_set(types: &[&TypeName]) -> BTreeSet<TypeName> {
    types.iter().map(|t| (*t).clone()).collect()
}

/// `types` with the contract hash [`Env::register_type`] registers, as a claimer of the registered contract gives them.
pub fn claim_types(types: &[&TypeName]) -> BTreeMap<TypeName, String> {
    types.iter().map(|t| ((*t).clone(), "fixture".to_owned())).collect()
}

/// A type definition for `name` with contract hash `hash`, at version 1 and base version 0.
pub fn type_def(name: &TypeName, hash: &str) -> TypeDef {
    versioned_def(name, hash, 1, 0)
}

/// A type definition for `name` with contract hash `hash` at `version` and `base_version`.
pub fn versioned_def(name: &TypeName, hash: &str, version: u32, base_version: u32) -> TypeDef {
    TypeDef {
        name: name.clone(),
        contract: json!({"type": name.as_str(), "hash": hash}),
        contract_hash: hash.to_owned(),
        version,
        base_version,
    }
}

/// Parses a type name.
pub fn type_name(text: &str) -> TypeName {
    TypeName::parse(text).expect("a valid type name")
}

/// Parses an address.
pub fn address(text: &str) -> ActorAddress {
    ActorAddress::parse(text).expect("a valid address")
}

/// A node id.
pub fn node(id: &str) -> NodeId {
    NodeId::new(id).expect("a valid node id")
}

/// `instant + duration`.
pub fn plus(instant: Timestamp, duration: Duration) -> Timestamp {
    time::add(instant, duration).expect("in range")
}

/// `instant - duration`.
pub fn minus(instant: Timestamp, duration: Duration) -> Timestamp {
    time::sub(instant, duration)
}

/// The ids of `messages`.
pub fn ids(messages: &[Message]) -> Vec<MessageId> {
    messages.iter().map(|m| m.id.clone()).collect()
}

/// Asserts that `list` is sorted by delivery order `(deliver_at, seq)`.
pub fn assert_delivery_order(list: &[Message]) {
    assert!(
        list.windows(2).all(|w| (w[0].deliver_at, w[0].seq) < (w[1].deliver_at, w[1].seq)),
        "not in (deliverAt, seq) order: {:?}",
        list.iter().map(|m| (m.deliver_at, m.seq)).collect::<Vec<_>>()
    );
}

/// When a case on the real clock gets another attempt. A slow machine is a sleep that the case did not ask for with
/// [`Env::advance`]; the time of tokio is paused, so nothing waits.
mod reruns {
    use std::sync::Mutex;

    use super::*;
    use crate::tests::conformance::in_memory::InMemory;
    use crate::tests::conformance::in_memory_real_time::InMemoryRealTime;

    const TICK: Duration = Duration::from_millis(50);

    /// Runs `block` as a case that keeps outcomes for `retention`; returns the tick of every attempt, and whether the
    /// case passed.
    async fn attempts<B: FixtureFactory>(
        backend: &B,
        retention: Duration,
        block: impl AsyncFn(&mut Env<B::Fixture>),
    ) -> (Vec<Duration>, bool) {
        let ticks = Mutex::new(Vec::new());
        let case = store_test_with(backend, retention, DEFAULT_TIMEOUT, async |t| {
            ticks.lock().unwrap().push(t.tick);
            block(t).await
        });
        let passed = AssertUnwindSafe(case).catch_unwind().await.is_ok();
        (ticks.into_inner().unwrap(), passed)
    }

    async fn slow(duration: Duration) {
        tokio::time::sleep(duration).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_case_that_ran_late_runs_again_with_a_longer_tick() {
        let long = InMemoryRealTime.long_retention();
        let case = async |t: &mut Env<_>| {
            let due = tokio::time::Instant::now() + t.ticks(2);
            slow(TICK * 3).await;
            assert!(tokio::time::Instant::now() < due, "due too early");
        };
        assert_eq!(attempts(&InMemoryRealTime, long, case).await, (vec![TICK, TICK * 4], true));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failure_in_time_is_final_and_waits_do_not_count_as_late() {
        let long = InMemoryRealTime.long_retention();
        let case = async |t: &mut Env<_>| {
            t.advance_ticks(100).await;
            slow(TICK / 2).await;
            panic!("the store is wrong");
        };
        assert_eq!(attempts(&InMemoryRealTime, long, case).await, (vec![TICK], false));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failure_that_is_late_every_time_fails_the_case() {
        let long = InMemoryRealTime.long_retention();
        let case = async |t: &mut Env<_>| {
            slow(t.ticks(2)).await;
            panic!("the store is wrong");
        };
        assert_eq!(attempts(&InMemoryRealTime, long, case).await, (vec![TICK, TICK * 4, TICK * 16], false));
    }

    #[tokio::test(start_paused = true)]
    async fn a_case_with_the_default_lease_may_run_four_ticks_late_and_one_without_a_clock_any_time() {
        let long = InMemoryRealTime.long_retention();
        let leased = async |t: &mut Env<_>, late: Duration| {
            t.ttl();
            slow(late).await;
            panic!("the store is wrong");
        };
        assert_eq!(attempts(&InMemoryRealTime, long, async |t| leased(t, TICK * 4).await).await.0.len(), 1);
        assert_eq!(attempts(&InMemoryRealTime, long, async |t| leased(t, TICK * 5).await).await.0.len(), 2);
        let timeless = async |_: &mut Env<_>| {
            slow(TICK * 1000).await;
            panic!("the store is wrong");
        };
        assert_eq!(attempts(&InMemoryRealTime, long, timeless).await, (vec![TICK], false));
    }

    #[tokio::test(start_paused = true)]
    async fn a_short_retention_depends_on_the_clock() {
        let case = async |_: &mut Env<_>| {
            slow(TICK * 2).await;
            panic!("the outcome is gone");
        };
        assert_eq!(attempts(&InMemoryRealTime, TICK * 10, case).await, (vec![TICK, TICK * 4], false));
    }

    #[tokio::test(start_paused = true)]
    async fn a_timeout_and_a_failure_on_virtual_time_are_final() {
        let hangs = async |t: &mut Env<_>| {
            t.ticks(1);
            slow(DEFAULT_TIMEOUT * 2).await;
        };
        let long = InMemoryRealTime.long_retention();
        assert_eq!(attempts(&InMemoryRealTime, long, hangs).await, (vec![TICK], false));
        let fails = async |t: &mut Env<_>| {
            slow(t.ticks(100)).await;
            panic!("the store is wrong");
        };
        assert_eq!(attempts(&InMemory, long, fails).await, (vec![InMemory.tick()], false));
    }

    #[tokio::test(start_paused = true)]
    async fn a_case_that_races_calls_and_depends_on_the_clock_is_refused() {
        let long = InMemoryRealTime.long_retention();
        let race = async |t: &mut Env<_>| {
            t.concurrently(2, |_, _| async {}).await;
        };
        assert_eq!(attempts(&InMemoryRealTime, long, race).await, (vec![TICK], true));
        let timed = async |t: &mut Env<_>| {
            t.ttl();
            race(t).await;
        };
        assert_eq!(attempts(&InMemoryRealTime, long, timed).await, (vec![TICK], false));
    }
}
