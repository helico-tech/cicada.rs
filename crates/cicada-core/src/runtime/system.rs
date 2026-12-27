use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::time::Duration;

use futures::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{Mutex, Notify, OnceCell};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::actor_api::{ActorApiError, ActorCalls, SendReceipt, refused_message};
use super::completion::{self, CompleteTurnResult, Refusal, TurnCompletion, TurnFailure, TurnReport};
use super::executor::{
    Holder, HostedType, LeaseSettings, LeaseTiming, TurnExecutor, at_claim_limit, checker, claim_limit_commit,
    claim_limit_committed, safety_margin,
};
use super::limits;
use super::resolver::{RegisteredType, Registry, TypeResolver};
use super::results::{
    ActorSnapshot, BulkResult, BulkSelection, CreateActorResult, FailureSelection, LeaseTurnsResult, MailboxEntry,
    NodeHealth, NodeInfo, NodeSettings, OpError, RegisterContractResult, RenewTurnResult, ReplaceActorStateResult,
    RetryResult, SendResult, StateRefusal, TurnLease, WatchResult, WorkerAbout, WorkerDetail, WorkerInfo,
};
use super::wait::{self, Wait};
use crate::actor::{Actor, ActorType, HostedActor};
use crate::address::{ActorAddress, ActorRef, TypeName};
use crate::change::ActorChanges;
use crate::contract::Contract;
use crate::message::{self, MessageFamily};
use crate::observer::{Observers, TurnObserver};
use crate::projection::{
    self, Declared, DeclaredProjection, Hub, Projection, ProjectionStatus, RemoveProjectionResult, RowsQuery, Runner,
    StoredProjection, Work,
};
use crate::schema::SchemaCheck;
use crate::store::projection::RemoveResult;
use crate::store::{
    ActorFilter, ActorRecord, ActorSelection, Backend, CancelResult, Claim, CommitResult, CreateResult, DeleteResult,
    DeliverNowResult, EnqueueResult, Message, MessageFilter, MessageId, MessageStatus, NextTurn, NextTurnOf,
    NodeDetails, NodeId, OutcomeRecord, OutcomeStatus, OutcomesQuery, OutgoingMessage, Page, PageCursor,
    RegisterResult, RemoveTypeResult, RenewResult, ReplaceStateResult, RetryUnless, RunningTurn, SetWatchResult, Store,
    StoreError, StoreStats, TurnOutcome, TypeDef, WorkerRecord, support as store_support,
};
use crate::time::{self, Timestamp};
use crate::turn::{CreateOptions, SendOptions};
use crate::watch::{self, FailureCause, Watch, WatchTarget};

const MIN_SLEEP: Duration = Duration::from_millis(1);
/// How often a node refreshes its row in the node table.
const NODE_HEARTBEAT: Duration = Duration::from_secs(10);
/// A node last seen less than this long ago is alive.
const NODE_ALIVE_FOR: Duration = Duration::from_secs(30);
/// A node last seen less than this long ago (and not alive) is suspect; older ones are dead.
const NODE_SUSPECT_FOR: Duration = Duration::from_secs(120);
/// The status of a row last seen at `last_seen`, at store time `now`.
fn health(last_seen: Timestamp, now: Timestamp) -> NodeHealth {
    let age = time::between(last_seen, now);
    if age < NODE_ALIVE_FOR {
        NodeHealth::Alive
    } else if age < NODE_SUSPECT_FOR {
        NodeHealth::Suspect
    } else {
        NodeHealth::Dead
    }
}

/// The shortest time between two writes of one worker's row by one serving system (ADR 0084): the node heartbeat, so
/// the node thresholds mean the same for workers.
const WORKER_RECORD_EVERY: Duration = NODE_HEARTBEAT;
/// Most running turns read per page when the node view counts them.
const PAGE_OF_TURNS: usize = 1000;

/// The host name a lookup gave, when it is usable for the node table (ADR 0048): else why not, without the value. Not
/// truncated or trimmed: a value that does not fit is dropped.
fn usable_hostname<E>(lookup: Result<String, E>) -> Result<String, &'static str> {
    let name = lookup.map_err(|_| "the lookup failed or gave no UTF-8 text")?;
    if name.trim().is_empty() {
        Err("it is blank")
    } else if name.contains('\0') {
        Err("it contains NUL")
    } else if name.chars().count() > limits::MAX_ID_LENGTH {
        Err("it is longer than 200 characters")
    } else {
        Ok(name)
    }
}

/// The host name a node writes to its row, and a worker sends: `configured` when set, else the OS host name, looked up once.
pub(super) fn node_hostname(configured: Option<&str>) -> Option<String> {
    if let Some(name) = configured {
        return Some(name.to_owned());
    }
    usable_hostname(whoami::hostname())
        .inspect_err(|why| tracing::debug!("The node table gets no host name: {why}"))
        .ok()
}

/// The details of this node's row: `hostname`, the core crate's version, `label` and `settings`.
fn node_details(hostname: Option<String>, label: Option<String>, settings: NodeSettings) -> NodeDetails {
    let cicada_version = Some(env!("CARGO_PKG_VERSION").to_owned());
    NodeDetails { hostname, cicada_version, label, settings: Some(settings) }
}

/// The connections that the turns, renewals, background calls and projection runners of a node need at once: its
/// `concurrency` plus 4 plus one per declared projection. A node that hosts no type runs no turns, so its concurrency
/// does not count. For the crates of Cicada, and no part of the API.
#[doc(hidden)]
pub fn connections_needed(concurrency: usize, hosts_types: bool, projections: usize) -> usize {
    let turns = if hosts_types { concurrency } else { 0 };
    turns.saturating_add(4).saturating_add(projections)
}

/// The warning for a store pool smaller than the [`connections_needed`]. `None` when the store has no pool or the pool
/// is large enough.
fn pool_warning(pool: Option<u32>, concurrency: usize, hosts_types: bool, projections: usize) -> Option<String> {
    let pool = pool?;
    let needed = connections_needed(concurrency, hosts_types, projections);
    if usize::try_from(pool).is_ok_and(|pool| pool >= needed) {
        return None;
    }
    let mut parts =
        if hosts_types { format!("concurrency {concurrency} + 4") } else { "no hosted types: 4".to_owned() };
    if projections > 0 {
        let noun = if projections == 1 { "projection" } else { "projections" };
        parts.push_str(&format!(" + {projections} {noun}"));
    }
    Some(format!(
        "The PostgreSQL pool has {pool} connections, fewer than the {needed} this node needs ({parts}): lease renewals \
         can wait for a connection and turns can be lost. Raise the pool \
         (PostgresOptions::max_pool_size, or --store-pool-size / CICADA_STORE_POOL_SIZE in cicada-app) or lower the \
         concurrency (NodeConfig::concurrency, or --concurrency / CICADA_CONCURRENCY in cicada-app)."
    ))
}

#[cfg(test)]
thread_local! {
    /// The pool warnings `start` logged on this thread, for the tests of this crate. A test subscriber can miss the
    /// event: `tracing` caches for the whole process whether a call site is heard, and other tests log this warning
    /// from threads without a subscriber.
    static POOL_WARNINGS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Takes the pool warnings that [`ActorSystem::start`] logged on this thread so far.
#[cfg(test)]
pub(crate) fn take_pool_warnings() -> Vec<String> {
    POOL_WARNINGS.with(std::cell::RefCell::take)
}

/// The most messages or actors one bulk call acts on, and the most ids or addresses it takes.
pub const BULK_LIMIT: usize = 1000;

/// How long a bulk retry by filter works before it stops at the next match and answers that more is left: well within
/// the 10 seconds that clients wait for an answer.
pub const BULK_TIME: Duration = Duration::from_secs(5);

/// The most turns one [`ActorSystem::lease_turns`] call leases.
pub const MAX_LEASE_BATCH: usize = 100;

/// The most types one [`ActorSystem::lease_turns`] call selects.
pub const MAX_LEASE_TYPES: usize = 100;

/// The most characters of the detail of a refused payload or state, by a [`SchemaCheck`] or by the decoder of a node that
/// hosts the type: a longer one is cut and ends with " … (cut)".
pub const MAX_REFUSAL_DETAIL: usize = 2_000;

/// `detail`, cut at [`MAX_REFUSAL_DETAIL`] characters with a mark when it is longer: a reason may quote a whole value.
fn refusal(detail: String) -> String {
    const MARK: &str = " … (cut)";
    if detail.chars().count() <= MAX_REFUSAL_DETAIL {
        return detail;
    }
    let mut cut: String = detail.chars().take(MAX_REFUSAL_DETAIL - MARK.chars().count()).collect();
    cut.push_str(MARK);
    cut
}

/// `filter` when its labels are within the bounds of a label, [`OpError::Invalid`] otherwise.
fn checked(filter: ActorFilter) -> Result<ActorFilter, OpError> {
    filter.check().map_err(|e| OpError::Invalid(format!("Invalid label filter: {e}")))?;
    Ok(filter)
}

/// The snapshot of a stored instance, as [`ActorSystem::get_actor`] and [`ActorSystem::list_actors_with_state`]
/// return it.
fn snapshot(record: ActorRecord) -> ActorSnapshot {
    ActorSnapshot {
        address: record.address,
        state: record.state,
        version: record.version,
        created_at: record.created_at,
        paused: record.paused,
        parent: record.parent,
        pinned_to: record.pinned_to,
        labels: record.labels,
        last_turn_at: record.last_turn_at,
    }
}

/// A node could not start: an invalid actor type, an invalid configuration, or a contract conflict in the
/// TypeRegistry. It prints one line per problem.
#[derive(Debug, Clone, thiserror::Error)]
#[error("Actor system cannot start:\n{}", .problems.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n"))]
pub struct StartError {
    /// Every problem found, one per cause.
    pub problems: Vec<StartProblem>,
}

/// One problem that stopped a node from starting. A contract conflict is a case of its own, so that a host can
/// recognise it; every other problem holds its sentence. New cases may be added: match with a `_` arm.
///
/// Printed, a problem is the sentence a node reports: a conflict as "`actor`: `reason` (registered `type_name`
/// `registered_hash`, this node `node_hash`)".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StartProblem {
    /// A hosted type's contract differs from the one registered under its type name.
    #[error("{actor}: {reason} (registered {type_name} {registered_hash}, this node {node_hash})")]
    ContractConflict {
        /// The Rust type name of the actor.
        actor: String,
        /// The type name.
        type_name: TypeName,
        /// The hash of the registered contract.
        registered_hash: String,
        /// The hash of the contract of this node.
        node_hash: String,
        /// Why the contracts conflict.
        reason: String,
    },
    /// Any other problem: a setting out of range, a malformed actor definition (one problem per reason), a type hosted
    /// twice, a store failure while registering, or a node that is not new. The sentence names what is wrong, and the
    /// actor when there is one.
    #[error("{0}")]
    Other(String),
}

/// Registers `contract` of the Rust type `actor` on `store` for a start; the problem that stops the start, when there
/// is one. A replace (ADR 0100) is logged. With `over` a contract that would conflict replaces the registered one, with
/// a warning (ADR 0114). Used by the node's start-up and by `TestActorsBuilder::register`, which checks the contract
/// first.
pub(crate) async fn register_for_start(
    store: &Store,
    actor: &str,
    contract: &Contract,
    over: bool,
) -> Option<StartProblem> {
    let def = contract.to_type_def();
    let result = if over { store.register_over(def.clone()).await } else { store.register(def.clone()).await };
    match result {
        Ok(RegisterResult::Registered(_)) => None,
        Ok(RegisterResult::Replaced { previous, registered }) => {
            log_registered_over(&previous, &registered);
            None
        }
        Ok(RegisterResult::Conflict { existing, reason }) => Some(start_conflict(actor, existing, &def, reason)),
        Err(e) => Some(StartProblem::Other(format!("{actor}: registering the contract failed: {e}"))),
    }
}

/// The conflicts of a start (ADR 0100): each hosted pair of a Rust type name and its contract that `registered`, the
/// registry read before any write, holds with another hash that the contract does not replace by the version rule. A
/// start with any registers nothing, so that it cannot leave one type replaced and another refused.
pub(crate) fn start_conflicts<'a>(
    registered: &[TypeDef],
    hosted: impl IntoIterator<Item = (&'a str, &'a Contract)>,
) -> Vec<StartProblem> {
    hosted
        .into_iter()
        .filter_map(|(actor, contract)| {
            let def = contract.to_type_def();
            let existing = registered.iter().find(|d| d.name == def.name)?.clone();
            match store_support::register_again(existing, &def) {
                RegisterResult::Conflict { existing, reason } => Some(start_conflict(actor, existing, &def, reason)),
                RegisterResult::Registered(_) | RegisterResult::Replaced { .. } => None,
            }
        })
        .collect()
}

fn start_conflict(actor: &str, existing: TypeDef, def: &TypeDef, reason: String) -> StartProblem {
    StartProblem::ContractConflict {
        actor: actor.to_owned(),
        type_name: existing.name,
        registered_hash: existing.contract_hash,
        node_hash: def.contract_hash.clone(),
        reason,
    }
}

/// Logs that a start or a registration replaced `previous` with `registered`: with a warning when the version rule
/// refuses that (ADR 0114).
fn log_registered_over(previous: &TypeDef, registered: &TypeDef) {
    match store_support::register_again(previous.clone(), registered) {
        RegisterResult::Conflict { .. } => log_replace_over(previous, registered),
        RegisterResult::Registered(_) | RegisterResult::Replaced { .. } => log_replace(previous, registered),
    }
}

/// Logs that a start or a registration replaced `previous` with `registered` (ADR 0100).
pub(crate) fn log_replace(previous: &TypeDef, registered: &TypeDef) {
    tracing::info!(
        "Type {} is replaced: version {} base {} ({}) by version {} base {} ({}); older executors claim none of its \
         turns any more, and check creates and sends of it like a node without it",
        registered.name,
        previous.version,
        previous.base_version,
        previous.contract_hash,
        registered.version,
        registered.base_version,
        registered.contract_hash,
    );
}

/// Warns that a node with [`ActorSystemBuilder::replace_contracts`] replaced `previous` with `registered`, which the
/// version rule refuses (ADR 0114).
fn log_replace_over(previous: &TypeDef, registered: &TypeDef) {
    let name = &registered.name;
    let hashes = format!("({} by {})", previous.contract_hash, registered.contract_hash);
    let change = if (previous.version, previous.base_version) == (registered.version, registered.base_version) {
        format!("the contract changed at version {} and replaces the registered one {hashes}", registered.version)
    } else {
        format!(
            "version {} base {} replaces the registered version {} base {} {hashes}",
            registered.version, registered.base_version, previous.version, previous.base_version
        )
    };
    tracing::warn!(
        "Type {name}: {change}. A stored state or message that no longer fits it fails its turn; raise VERSION before a \
         node with real data runs it"
    );
}

/// Life-cycle states of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum NodeState {
    /// Built, not started.
    New = 0,
    /// Running its dispatch loop.
    Started = 1,
    /// Stopping.
    Stopping = 2,
    /// Stopped.
    Stopped = 3,
}

impl NodeState {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => NodeState::New,
            1 => NodeState::Started,
            2 => NodeState::Stopping,
            _ => NodeState::Stopped,
        }
    }

    /// The upper-case name, as served by `GET /health`.
    pub fn name(self) -> &'static str {
        match self {
            NodeState::New => "NEW",
            NodeState::Started => "STARTED",
            NodeState::Stopping => "STOPPING",
            NodeState::Stopped => "STOPPED",
        }
    }
}

impl fmt::Display for NodeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Configuration of one node, passed to [`ActorSystemBuilder::config`]. Every value has a default; outcome retention
/// is the store's.
///
/// ```
/// use std::time::Duration;
/// use cicada::runtime::NodeConfig;
///
/// let config = NodeConfig { lease_ttl: Duration::from_secs(60), concurrency: 4, ..NodeConfig::default() };
/// ```
#[derive(Debug, Clone)]
pub struct NodeConfig {
    /// This node's identity, recorded as lease owner. Random by default.
    pub node_id: NodeId,
    /// Lease TTL; a turn whose node dies is claimed again after at most this long. Default 30 s.
    pub lease_ttl: Duration,
    /// Heartbeat interval; `None` means `lease_ttl / 3`. At most `lease_ttl / 2`.
    pub heartbeat_interval: Option<Duration>,
    /// Longest sleep of the dispatch loop between claims when nothing wakes it earlier. Default 500 ms.
    pub poll_interval: Duration,
    /// Maximum turn duration for types that do not set one. Default 15 min.
    pub default_max_turn: Duration,
    /// Maximum number of turns running concurrently on this node. Default 16.
    pub concurrency: usize,
    /// On stop, how long running turns may take to finish before they are cancelled. Default 30 s.
    pub shutdown_grace_period: Duration,
    /// On stop, how long cancelled turns may take to end after the grace period. Default 5 s.
    pub shutdown_cancel_timeout: Duration,
    /// How often expired outcomes are swept from the store, the first time when the node starts. Default 1 h.
    pub sweep_interval: Duration,
    /// The claim limit (ADR 0025): a message with this many lost claims ends `failed` with the error
    /// `claim limit: <n> lost claims` when this node claims it, without running its handler, and its watchers are told.
    /// A claim is lost when another claim takes its place although its turn neither committed nor gave the lease back:
    /// its node died, its lease ran out, or its commit could not get through. A node that stops in good order and
    /// gives its claims back loses none. `None` turns the limit off; `Some(0)` is a start problem. Default `Some(5)`.
    /// Every node of a system should have the same; each applies its own.
    pub max_lost_claims: Option<u32>,
    /// A free text shown with this node in the node table (ADR 0048), such as the application and its version; display
    /// only, not an identity. When present it is not blank, has no NUL and at most
    /// [`MAX_ID_LENGTH`](super::limits::MAX_ID_LENGTH) characters, and is kept as given. Default `None`.
    pub label: Option<String>,
    /// The host name this node writes to its row in the node table, such as a container's stable name; `None` for the
    /// machine's own, looked up once when the node is built. When present it is not blank, has no NUL and at most
    /// [`MAX_ID_LENGTH`](super::limits::MAX_ID_LENGTH) characters. [`ActorSystem::hostname`] returns the value written.
    /// Default `None`.
    pub hostname: Option<String>,
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            node_id: NodeId::random(),
            lease_ttl: Duration::from_secs(30),
            heartbeat_interval: None,
            poll_interval: Duration::from_millis(500),
            default_max_turn: Duration::from_secs(15 * 60),
            concurrency: 16,
            shutdown_grace_period: Duration::from_secs(30),
            shutdown_cancel_timeout: Duration::from_secs(5),
            sweep_interval: Duration::from_secs(3600),
            max_lost_claims: Some(5),
            label: None,
            hostname: None,
        }
    }
}

impl NodeConfig {
    fn heartbeat(&self) -> Duration {
        self.heartbeat_interval.unwrap_or(self.lease_ttl / 3)
    }

    /// The problems of [`Self::validate`] as the error of an operation that needs a valid configuration.
    fn check(&self) -> Result<(), OpError> {
        let problems = self.validate();
        if problems.is_empty() {
            return Ok(());
        }
        Err(OpError::Start(StartError { problems: problems.into_iter().map(StartProblem::Other).collect() }))
    }

    fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.lease_ttl.is_zero() {
            problems.push("lease_ttl must be positive".to_owned());
        }
        let heartbeat = self.heartbeat();
        if heartbeat.is_zero() || heartbeat > self.lease_ttl / 2 {
            problems.push("heartbeat_interval must be in (0, lease_ttl / 2]".to_owned());
        }
        if self.poll_interval.is_zero() {
            problems.push("poll_interval must be positive".to_owned());
        }
        if self.default_max_turn.is_zero() {
            problems.push("default_max_turn must be positive".to_owned());
        }
        if self.concurrency < 1 {
            problems.push("concurrency must be at least 1".to_owned());
        }
        if self.sweep_interval.is_zero() {
            problems.push("sweep_interval must be positive".to_owned());
        }
        if self.max_lost_claims == Some(0) {
            problems.push("max_lost_claims must be at least 1, or None for no limit".to_owned());
        }
        for (name, value) in [("label", &self.label), ("hostname", &self.hostname)] {
            let Some(value) = value else { continue };
            if value.trim().is_empty() {
                problems.push(format!("{name} must not be blank"));
            } else if value.contains('\0') {
                problems.push(format!("{name} must not contain NUL"));
            } else if value.chars().count() > limits::MAX_ID_LENGTH {
                problems.push(format!("{name} must be at most {} characters long", limits::MAX_ID_LENGTH));
            }
        }
        problems
    }
}

/// Builds an [`ActorSystem`].
pub struct ActorSystemBuilder {
    store: Store,
    config: NodeConfig,
    hosted: Vec<Arc<dyn HostedActor>>,
    observers: Observers,
    projections: Vec<Arc<dyn Declared>>,
    replace_contracts: bool,
}

impl ActorSystemBuilder {
    /// Hosts an actor type on this node: it registers its contract and runs its turns.
    pub fn host<A: Actor>(mut self, actor_type: impl Into<ActorType<A>>) -> Self {
        self.hosted.push(actor_type.into().into_hosted());
        self
    }

    /// Adds `observer` to this node: it is told when each turn of every type the node hosts starts and ends, and has no
    /// say in them (see [`crate::observer`]). Each call adds one; they are called in the order they were added. Pass
    /// an `Arc` to keep a handle.
    pub fn observe(mut self, observer: impl TurnObserver) -> Self {
        self.observers.push(Arc::new(observer));
        self
    }

    /// Declares `projection` on this node (ADR 0102; see [`crate::projection`]): once started, the node keeps its rows
    /// current, whether or not it hosts the source types. [`ActorSystem::initialize`] refuses a name or a filter the
    /// store's bounds refuse, a `VERSION` of 0, a source that is no type name, an external source that is not one of
    /// the sources and a name declared twice.
    pub fn project<P: Projection>(mut self, projection: P) -> Self {
        self.projections.push(projection::declare(projection));
        self
    }

    /// Sets the node's configuration.
    pub fn config(mut self, config: NodeConfig) -> Self {
        self.config = config;
        self
    }

    /// Lets the start replace every registered contract that conflicts with one of a hosted type, where it otherwise
    /// fails with [`StartProblem::ContractConflict`]: another contract at the same version, and one with a lower
    /// version (ADR 0114). Each replace logs a warning that names the type.
    ///
    /// For a developer alone on a store without data to keep, as the `dev` command of `cicada-app` uses it. Never set
    /// it on a store that other nodes or real data use: nodes with the replaced contract claim no more turns of the
    /// type, and a stored state or message that does not decode into the new types fails its turn.
    ///
    /// [`ActorSystem::register_contract`], and with it `PUT /types/{name}`, replaces on this node too, so a worker with a
    /// changed contract starts as well. Only a type that this node hosts with another contract keeps the version rule
    /// there: its own handler would get no more turns.
    ///
    /// ```no_run
    /// # fn node<A: cicada::Actor>(store: cicada::Store, actor: A) -> cicada::ActorSystem {
    /// cicada::ActorSystem::builder(store).host(actor).replace_contracts().build()
    /// # }
    /// ```
    pub fn replace_contracts(mut self) -> Self {
        self.replace_contracts = true;
        self
    }

    /// Builds the node. It does nothing until [`ActorSystem::start`] (or [`ActorSystem::initialize`]).
    pub fn build(self) -> ActorSystem {
        let resolver = Arc::new(TypeResolver::new(Registry::Store(self.store.clone())));
        let hostname = node_hostname(self.config.hostname.as_deref());
        ActorSystem {
            inner: Arc::new(Inner {
                store: self.store,
                config: self.config,
                hostname,
                hosted: self.hosted,
                observers: self.observers,
                hubs: self.projections.iter().map(|_| Arc::default()).collect(),
                projections: self.projections,
                replace_contracts: self.replace_contracts,
                resolver,
                initialized: OnceCell::new(),
                lifecycle: Mutex::new(Lifecycle::default()),
                state: AtomicU8::new(NodeState::New as u8),
                wake: Arc::new(Notify::new()),
                running: Arc::new(AtomicUsize::new(0)),
                stopping: Arc::new(AtomicBool::new(false)),
                stopped: CancellationToken::new(),
                workers_recorded: std::sync::Mutex::new(HashMap::new()),
            }),
        }
    }
}

struct Initialized {
    executor: Arc<TurnExecutor>,
    types: BTreeSet<TypeName>,
    /// Each hosted type with the hash of this node's contract: a claim admits only that registration (ADR 0100).
    hashes: BTreeMap<TypeName, String>,
    /// Each declared projection's work.
    projections: Vec<Arc<Work>>,
}

#[derive(Default)]
struct Lifecycle {
    tracker: TaskTracker,
    cancel_turns: CancellationToken,
    dispatch: Option<JoinHandle<()>>,
    background: Vec<JoinHandle<()>>,
    /// Stops the heartbeat of this node's row; awaited on stop so that no heartbeat follows the row's removal.
    node_stop: CancellationToken,
    node_heartbeat: Option<JoinHandle<()>>,
    /// Stops the projection runners, and aborts the call of `rows` under way.
    projections_stop: CancellationToken,
    projections: Vec<JoinHandle<()>>,
}

struct Inner {
    store: Store,
    config: NodeConfig,
    /// The host name this node writes to its row.
    hostname: Option<String>,
    hosted: Vec<Arc<dyn HostedActor>>,
    observers: Observers,
    projections: Vec<Arc<dyn Declared>>,
    /// The hints of each declared projection, in the same order.
    hubs: Vec<Arc<Hub>>,
    /// Whether the start replaces a registered contract that conflicts (ADR 0114).
    replace_contracts: bool,
    resolver: Arc<TypeResolver>,
    initialized: OnceCell<Arc<Initialized>>,
    lifecycle: Mutex<Lifecycle>,
    state: AtomicU8,
    wake: Arc<Notify>,
    running: Arc<AtomicUsize>,
    stopping: Arc<AtomicBool>,
    /// Signalled once cleanup is complete, including for callers that start waiting later.
    stopped: CancellationToken,
    /// When this system last reserved the write of each worker's row (ADR 0084); entries older than
    /// [`WORKER_RECORD_EVERY`] are dropped at each reservation.
    workers_recorded: std::sync::Mutex<HashMap<NodeId, Instant>>,
}

/// A node: hosts actor types (registers their contracts and runs their turns through a dispatch loop), keeps the rows of
/// the projections it declares current, and offers every HTTP operation in-process. A node that hosts no types runs no
/// turns. Cheap to clone: clones share the node.
///
/// ```no_run
/// # async fn example(store: cicada::Store) -> Result<(), Box<dyn std::error::Error>> {
/// use cicada::ActorSystem;
///
/// let system = ActorSystem::builder(store)
///     // .host(SyncActor { .. })
///     .build();
/// system.start().await?;
/// // system.send(&Sync { tenant: "acme".into() }, SyncMsg::Run).await?;
/// system.stop().await;
/// # Ok(())
/// # }
/// ```
///
/// Life cycle: [`Self::start`] validates the hosted types, registers their contracts (a conflicting contract fails the
/// start, unless [`ActorSystemBuilder::replace_contracts`] is set) and starts the dispatch loop; [`Self::stop`] stops
/// claiming, lets running turns finish within the grace period, then cancels the rest, releases their leases and
/// removes the node's row. The store is owned by the caller and is not closed.
///
/// Without `start`, [`Self::initialize`] plus [`Self::run_due_turns`] drive turns manually, as the test harness does.
#[derive(Clone)]
pub struct ActorSystem {
    inner: Arc<Inner>,
}

impl fmt::Debug for ActorSystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActorSystem")
            .field("node", &self.inner.config.node_id)
            .field("state", &self.state())
            .field("hosts", &self.inner.hosted.iter().map(|h| h.name()).collect::<Vec<_>>())
            .finish()
    }
}

impl ActorSystem {
    /// A builder for a node on `store`.
    pub fn builder(store: Store) -> ActorSystemBuilder {
        ActorSystemBuilder {
            store,
            config: NodeConfig::default(),
            hosted: Vec::new(),
            observers: Observers::default(),
            projections: Vec::new(),
            replace_contracts: false,
        }
    }

    /// The store, for the tests of this crate.
    #[cfg(test)]
    pub(crate) fn store(&self) -> &Store {
        &self.inner.store
    }

    /// This node's identity.
    pub fn node_id(&self) -> &NodeId {
        &self.inner.config.node_id
    }

    /// The node's configuration.
    pub fn config(&self) -> &NodeConfig {
        &self.inner.config
    }

    /// The settings this node runs with, as it writes them to its row in the node table and as `GET /node` shows them:
    /// those of [`Self::config`] that explain what an operator sees, with the store's kind and retention. It reads no
    /// store.
    pub fn settings(&self) -> NodeSettings {
        let Inner { config, store, .. } = &*self.inner;
        NodeSettings {
            store: store.kind().to_owned(),
            concurrency: config.concurrency,
            lease_ttl: config.lease_ttl,
            heartbeat_interval: config.heartbeat(),
            default_max_turn: config.default_max_turn,
            max_lost_claims: config.max_lost_claims,
            outcome_retention: store.retention(),
            shutdown_grace_period: config.shutdown_grace_period,
        }
    }

    /// The host name this node writes to its row in the node table: [`NodeConfig::hostname`], or else the machine's
    /// own as looked up once when the node was built; `None` when that lookup gave no usable name. A machine renamed
    /// while the node runs keeps writing the old name.
    pub fn hostname(&self) -> Option<&str> {
        self.inner.hostname.as_deref()
    }

    /// Current life-cycle state.
    pub fn state(&self) -> NodeState {
        NodeState::from_u8(self.inner.state.load(Ordering::SeqCst))
    }

    /// Number of turns this node is running right now.
    pub fn running_turns(&self) -> usize {
        self.inner.running.load(Ordering::SeqCst)
    }

    /// The names of the hosted types (valid types only).
    pub fn hosted_types(&self) -> BTreeSet<TypeName> {
        self.inner.hosted.iter().filter_map(|h| h.type_name().cloned()).collect()
    }

    // ---- life cycle ----

    /// Validates the hosted types, the declared projections and the configuration and registers every hosted type's
    /// contract. Idempotent.
    pub async fn initialize(&self) -> Result<(), StartError> {
        self.initialized().await.map(|_| ())
    }

    async fn initialized(&self) -> Result<&Arc<Initialized>, StartError> {
        self.inner.initialized.get_or_try_init(|| self.do_initialize()).await
    }

    async fn do_initialize(&self) -> Result<Arc<Initialized>, StartError> {
        let inner = &self.inner;
        let mut problems: Vec<StartProblem> = inner.config.validate().into_iter().map(StartProblem::Other).collect();
        for hosted in &inner.hosted {
            problems
                .extend(hosted.problems().into_iter().map(|p| StartProblem::Other(format!("{}: {p}", hosted.name()))));
        }
        problems.extend(projection::problems(&inner.projections).into_iter().map(StartProblem::Other));
        if !problems.is_empty() {
            return Err(StartError { problems });
        }
        let mut types: HashMap<TypeName, HostedType> = HashMap::new();
        for hosted in &inner.hosted {
            let name = hosted.type_name().expect("a valid type has a name").clone();
            if types.contains_key(&name) {
                problems.push(StartProblem::Other(format!("{}: type {name} is hosted twice", hosted.name())));
                continue;
            }
            let max_turn = hosted.max_turn().unwrap_or(inner.config.default_max_turn);
            types.insert(name, HostedType::new(hosted.clone(), max_turn));
        }
        if !problems.is_empty() {
            return Err(StartError { problems });
        }
        let contracts = || {
            types.values().map(|h| (h.actor.name(), h.actor.contract().expect("a valid type has a contract").as_ref()))
        };
        let mut unknown_sources = Vec::new();
        if !types.is_empty() {
            // Every type is checked before any is registered (ADR 0100).
            match inner.store.list_types().await {
                Ok(registered) => {
                    if !inner.replace_contracts {
                        problems.extend(start_conflicts(&registered, contracts()));
                    }
                    unknown_sources = projection::unknown_sources(&inner.projections, |source| {
                        types.keys().chain(registered.iter().map(|def| &def.name)).any(|name| name.as_str() == source)
                    });
                }
                Err(e) => {
                    problems.extend(contracts().map(|(actor, _)| {
                        StartProblem::Other(format!("{actor}: registering the contract failed: {e}"))
                    }))
                }
            }
            if !problems.is_empty() {
                return Err(StartError { problems });
            }
        }
        for (actor, contract) in contracts() {
            problems.extend(register_for_start(&inner.store, actor, contract, inner.replace_contracts).await);
        }
        if !problems.is_empty() {
            return Err(StartError { problems });
        }
        for line in unknown_sources {
            tracing::info!("{line}");
        }
        let names: BTreeSet<TypeName> = types.keys().cloned().collect();
        let hashes = contracts().map(|(_, c)| (c.type_name().clone(), c.hash().to_owned())).collect();
        let lease = LeaseSettings { ttl: inner.config.lease_ttl, heartbeat: inner.config.heartbeat() };
        let executor = Arc::new(TurnExecutor {
            holder: Holder::Store { store: inner.store.clone(), lease },
            resolver: inner.resolver.clone(),
            hosted: Arc::new(types),
            observers: inner.observers.clone(),
            max_lost_claims: inner.config.max_lost_claims,
            renew_while_stopping: None,
            wake: inner.wake.clone(),
            owner: inner.config.node_id.clone(),
        });
        let projections = (inner.projections.iter().zip(&inner.hubs))
            .map(|(p, hub)| Arc::new(Work::new(p.clone(), inner.store.clone(), hub.clone())))
            .collect();
        Ok(Arc::new(Initialized { executor, types: names, hashes, projections }))
    }

    /// Initializes (see [`Self::initialize`]) and starts the dispatch loop, the heartbeat of its node-table row, the
    /// retention sweep, one runner per declared projection and, when the store offers them, the collection of its
    /// wake-ups. Fails when the node was already started or stopped.
    pub async fn start(&self) -> Result<(), StartError> {
        let mut lifecycle = self.inner.lifecycle.lock().await;
        if self.state() != NodeState::New {
            return Err(StartError {
                problems: vec![StartProblem::Other(format!("Actor system is {}", self.state()))],
            });
        }
        let init = self.initialized().await?.clone();
        let details = node_details(self.inner.hostname.clone(), self.inner.config.label.clone(), self.settings());
        self.inner.stopping.store(false, Ordering::SeqCst);
        let hosts_types = !init.types.is_empty();
        if hosts_types || !init.projections.is_empty() {
            let pool = self.inner.store.pool_size();
            if let Some(warning) =
                pool_warning(pool, self.inner.config.concurrency, hosts_types, init.projections.len())
            {
                tracing::warn!("{warning}");
                #[cfg(test)]
                POOL_WARNINGS.with(|warnings| warnings.borrow_mut().push(warning));
            }
        }
        for hub in &self.inner.hubs {
            hub.open();
        }
        for work in &init.projections {
            let runner = Runner::new(work.clone(), Some(self.changes("")));
            let stop = lifecycle.projections_stop.clone();
            lifecycle.projections.push(tokio::spawn(runner.run(stop)));
        }
        if hosts_types {
            let this = self.clone();
            let tracker = lifecycle.tracker.clone();
            let cancel = lifecycle.cancel_turns.clone();
            let loop_init = init.clone();
            lifecycle.dispatch =
                Some(tokio::spawn(async move { this.dispatch_loop(loop_init, tracker, cancel).await }));
            if let Some(mut wake_ups) = self.inner.store.wake_ups(&init.types) {
                let wake = self.inner.wake.clone();
                lifecycle.background.push(tokio::spawn(async move {
                    while wake_ups.next().await.is_some() {
                        wake.notify_one();
                    }
                    tracing::warn!("Store wake-ups ended; falling back to polling");
                }));
            }
        }
        lifecycle.node_heartbeat = Some(tokio::spawn({
            let store = self.inner.store.clone();
            let node = self.inner.config.node_id.clone();
            let hosted = init.types.clone();
            let stop = lifecycle.node_stop.clone();
            async move {
                loop {
                    if let Err(e) = store.heartbeat_node(&node, &hosted, &details).await {
                        tracing::warn!("The heartbeat of node {node} failed; retrying after {NODE_HEARTBEAT:?}: {e}");
                    }
                    tokio::select! {
                        biased;
                        _ = stop.cancelled() => return,
                        _ = sleep(NODE_HEARTBEAT) => {}
                    }
                }
            }
        }));
        let store = self.inner.store.clone();
        let interval = self.inner.config.sweep_interval;
        lifecycle.background.push(tokio::spawn(async move {
            loop {
                match store.sweep_expired().await {
                    Ok(removed) if removed > 0 => tracing::debug!("Swept {removed} expired outcomes"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!("Retention sweep failed: {e}"),
                }
                sleep(interval).await;
            }
        }));
        self.inner.state.store(NodeState::Started as u8, Ordering::SeqCst);
        tracing::info!(
            "Actors node {} started; hosting {:?}",
            self.inner.config.node_id,
            init.types.iter().map(|t| t.as_str()).collect::<Vec<_>>()
        );
        Ok(())
    }

    /// Stops the node with the configured grace period; see [`Self::stop_with_grace`].
    pub async fn stop(&self) {
        self.stop_with_grace(self.inner.config.shutdown_grace_period).await
    }

    /// Stops new claims and gives running turns `grace` to finish and commit. Then the node cancels the rest,
    /// releasing a lease only if the handler had not ended and its work has stopped. A turn that outlasts the
    /// cancel timeout is left behind with its lease to expire.
    ///
    /// The first call to begin shutdown sets the grace period. All callers wait for the same cleanup. Once the
    /// node is stopping, cleanup continues on the Tokio runtime even if every caller stops waiting.
    pub async fn stop_with_grace(&self, grace: Duration) {
        {
            let mut lifecycle = self.inner.lifecycle.lock().await;
            let state = self.state();
            if matches!(state, NodeState::New | NodeState::Started) {
                for hub in &self.inner.hubs {
                    hub.close();
                }
                if state == NodeState::New {
                    self.inner.state.store(NodeState::Stopped as u8, Ordering::SeqCst);
                    self.inner.stopped.cancel();
                } else {
                    self.inner.state.store(NodeState::Stopping as u8, Ordering::SeqCst);
                    self.inner.stopping.store(true, Ordering::SeqCst);
                    self.inner.wake.notify_one();
                    tokio::spawn(self.clone().finish_stop(std::mem::take(&mut *lifecycle), grace));
                }
            }
        }
        self.inner.stopped.cancelled().await;
    }

    async fn finish_stop(self, mut lifecycle: Lifecycle, grace: Duration) {
        let cancel_timeout = self.inner.config.shutdown_cancel_timeout;
        if let Some(dispatch) = lifecycle.dispatch.take() {
            let abort = dispatch.abort_handle();
            if timeout(cancel_timeout, dispatch).await.is_err() {
                tracing::warn!("The dispatch loop did not stop within {cancel_timeout:?}; leaving it behind");
                abort.abort();
            }
        }
        lifecycle.tracker.close();
        if timeout(grace, lifecycle.tracker.wait()).await.is_err() {
            tracing::info!("Cancelling {} turns after the grace period of {grace:?}", self.running_turns());
            lifecycle.cancel_turns.cancel();
            if timeout(cancel_timeout, lifecycle.tracker.wait()).await.is_err() {
                tracing::warn!(
                    "{} turns ignored cancellation for {cancel_timeout:?}; leaving them behind, their leases expire on \
                     their own",
                    self.running_turns()
                );
            }
        }
        for task in lifecycle.background.drain(..) {
            task.abort();
        }
        lifecycle.projections_stop.cancel();
        for runner in lifecycle.projections.drain(..) {
            let abort = runner.abort_handle();
            if timeout(cancel_timeout, runner).await.is_err() {
                abort.abort();
            }
        }
        lifecycle.node_stop.cancel();
        if let Some(heartbeat) = lifecycle.node_heartbeat.take() {
            let abort = heartbeat.abort_handle();
            if timeout(cancel_timeout, heartbeat).await.is_err() {
                abort.abort();
            }
        }
        if let Err(e) = self.inner.store.remove_node(&self.inner.config.node_id).await {
            tracing::warn!("Removing the row of node {} failed: {e}", self.inner.config.node_id);
        }
        self.inner.state.store(NodeState::Stopped as u8, Ordering::SeqCst);
        self.inner.stopped.cancel();
        tracing::info!("Actors node {} stopped", self.inner.config.node_id);
    }

    /// Wakes the dispatch loop so it claims now instead of after its sleep. Spurious calls are harmless.
    fn wake_up(&self) {
        self.inner.wake.notify_one();
    }

    /// Claims up to `limit` due turns of the hosted types and runs them concurrently, returning when they ended. For
    /// tests and manual scheduling; a started node does this in its dispatch loop. Returns the number of turns run.
    ///
    /// Dropping the returned future cancels the turns, like a node stopping after its grace period: a turn whose
    /// handler has not ended releases its lease (in the background, once the handler stopped), one whose handler
    /// ended leaves it to expire (G6); claims still in flight are released when they arrive.
    pub async fn run_due_turns(&self, limit: usize) -> Result<usize, OpError> {
        let init = self.initialized().await?.clone();
        if init.types.is_empty() {
            return Ok(0);
        }
        let claims = self.claim(&init, limit).await?;
        let count = claims.len();
        let cancel = CancellationToken::new();
        let _cancel_on_drop = cancel.clone().drop_guard();
        // Every turn is a task of its own, started at once, so a turn cancelled right away still releases its lease.
        let turns: Vec<JoinHandle<()>> = claims
            .into_iter()
            .map(|(claim, sent)| {
                let executor = init.executor.clone();
                let cancel = cancel.clone();
                let guard = RunningGuard::new(self.inner.running.clone());
                tokio::spawn(async move {
                    executor.execute(claim, sent, cancel).await;
                    drop(guard);
                })
            })
            .collect();
        for turn in turns {
            if let Err(e) = turn.await {
                tracing::error!("A turn task failed: {e}");
            }
        }
        Ok(count)
    }

    /// Claims up to `limit` turns, paired with the local time the claim was sent (the start of their local lease
    /// deadline) and the TTL.
    ///
    /// The store call itself is not cancellable: it runs in a task of its own, and claims the store granted are never
    /// dropped on the floor. When the caller is gone by the time they arrive (cancelled, or the node stopped and left
    /// its dispatch loop behind), they are released.
    async fn claim(&self, init: &Initialized, limit: usize) -> Result<Vec<(Claim, LeaseTiming)>, StoreError> {
        let timing = LeaseTiming { sent: Instant::now(), ttl: self.inner.config.lease_ttl };
        let mut batch = self.claim_batch(init.hashes.clone(), self.inner.config.node_id.clone(), limit).await?;
        Ok(batch.take().into_iter().map(|c| (c, timing)).collect())
    }

    /// Claims up to `limit` turns of `types`, each with the claimer's contract hash, for `owner` with this system's TTL,
    /// guarded: claims left in the returned batch are released when it is dropped. The store call runs in a task of
    /// its own; when the caller is gone by the time its claims arrive, the batch nobody receives releases them.
    async fn claim_batch(
        &self,
        types: BTreeMap<TypeName, String>,
        owner: NodeId,
        limit: usize,
    ) -> Result<ClaimBatch, StoreError> {
        let store = self.inner.store.clone();
        let ttl = self.inner.config.lease_ttl;
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let result = store.claim_due(&types, &owner, ttl, limit).await;
            // Unsent or never received, the batch releases its claims when dropped.
            let _ = tx.send(result.map(|claims| ClaimBatch { store, claims }));
        });
        rx.await.map_err(|_| StoreError::unavailable("claiming failed: the claim task ended"))?
    }

    async fn dispatch_loop(&self, init: Arc<Initialized>, tracker: TaskTracker, cancel: CancellationToken) {
        let config = &self.inner.config;
        while !self.inner.stopping.load(Ordering::SeqCst) {
            let free = config.concurrency.saturating_sub(self.running_turns());
            let mut claimed = 0;
            let mut failed = false;
            if free > 0 {
                match self.claim(&init, free).await {
                    Ok(claims) => {
                        claimed = claims.len();
                        if self.inner.stopping.load(Ordering::SeqCst) {
                            // stop() began while claiming: hand the claims straight back, nothing is run any more.
                            for (c, _) in claims {
                                let _ = self.inner.store.release(&c.actor, c.epoch).await;
                            }
                            break;
                        }
                        for (claim, sent) in claims {
                            let executor = init.executor.clone();
                            let cancel = cancel.clone();
                            let guard = RunningGuard::new(self.inner.running.clone());
                            let wake = self.inner.wake.clone();
                            tracker.spawn(async move {
                                executor.execute(claim, sent, cancel).await;
                                drop(guard);
                                wake.notify_one();
                            });
                        }
                    }
                    Err(e) => {
                        failed = true;
                        tracing::warn!("Claiming failed; retrying after {:?}: {e}", config.poll_interval);
                    }
                }
            }
            if claimed > 0 && claimed == free {
                continue; // every free slot filled: more may be due
            }
            let pause = if free > 0 && !failed { self.sleep_time(&init).await } else { config.poll_interval };
            if !pause.is_zero() {
                tokio::select! {
                    biased;
                    _ = self.inner.wake.notified() => {}
                    _ = sleep(pause) => {}
                }
            }
        }
    }

    /// Time until the next known due message, bounded by the poll interval (with a small floor against spinning).
    async fn sleep_time(&self, init: &Initialized) -> Duration {
        let poll = self.inner.config.poll_interval;
        let store = &self.inner.store;
        match store.next_due_at(&init.hashes, &self.inner.config.node_id).await {
            Ok(None) => poll,
            Ok(Some(next)) => match store.now().await {
                Ok(now) => time::between(now, next).clamp(MIN_SLEEP, poll),
                Err(_) => poll,
            },
            Err(e) => {
                tracing::warn!("Reading the next due time failed: {e}");
                poll
            }
        }
    }

    // ---- leases for executors outside the system (ADR 0037) ----

    /// Leases up to `limit` due turns of `types` for `owner`, an executor outside this system, which runs them and
    /// renews, releases (and later completes) their leases itself (ADR 0037). `types` maps each selected type name to
    /// the contract hash the executor was built with. The system needs no handler for them: it can be unstarted and
    /// host nothing. A trusted operation for executors with write access, not an authorization boundary.
    ///
    /// In order: `limit` in 1..=[`MAX_LEASE_BATCH`], 1..=[`MAX_LEASE_TYPES`] types and an `owner` of at most
    /// [`MAX_ID_LENGTH`](super::limits::MAX_ID_LENGTH) characters with no NUL, else [`OpError::Invalid`]; a valid
    /// [`NodeConfig`], else [`OpError::Start`] (without validating or registering hosted types); a system that is not
    /// stopping or stopped, else [`StoreError::Unavailable`]; a TTL the local monotonic clock can add, else `Invalid`.
    /// Then one read of the registry compares every hash exactly: the first type in name order that is absent or
    /// registered with another hash answers [`LeaseTurnsResult::ContractMismatch`] and nothing is claimed. The claim
    /// checks the registered hash again itself (ADR 0100), so a claim that starts after a newer version replaced a
    /// type admits none of its actors for the old hash.
    ///
    /// The claim uses this system's `lease_ttl`, records `owner` as the lease owner (shown by
    /// [`Self::list_running_turns`], with no node row and no count in [`Self::running_turns`]), and shares the store's
    /// lease exclusivity with every node. After the claim, also when it hands out nothing, a task of its own records
    /// `owner` and the names of `types` for [`Self::workers`], at most once per 10 s per serving system; the answer
    /// does not wait for it, and a failed record is logged (ADR 0084). A message at this system's claim limit is not
    /// handed out: one fenced commit fails it as a local node would, without loading a handler or asking its retry
    /// policy. Its watchers' notifications are stored atomically with that commit, also when its acknowledgement is
    /// lost; only this system's observers wait until the commit is confirmed. Without a confirmed commit its lease is
    /// released.
    ///
    /// Claims are guarded until they are returned: when the future is dropped, when the system is seen stopping after
    /// the claim, or when the conservative deadline (the time this call sent the claim plus the TTL less
    /// `min(ttl / 10, 1 s)`) passed after the claim or after the claim limit's commits, every claim not handed out gets
    /// one release attempt in the background, best effort. Late claims answer `Leased` with fewer or no turns. Once
    /// returned, the caller owns each lease: it keeps its own deadline the same way, from its own request time.
    pub async fn lease_turns(
        &self,
        owner: &NodeId,
        types: &BTreeMap<TypeName, String>,
        limit: usize,
    ) -> Result<LeaseTurnsResult, OpError> {
        self.lease_turns_about(owner, types, limit, None).await
    }

    /// Leases as [`Self::lease_turns`] does, and records what the worker says `about` itself with the worker's row, for
    /// [`Self::workers`] (ADR 0139). It is for display: no decision reads it. An `about` that breaks the bounds of
    /// [`WorkerAbout`] is [`OpError::Invalid`]. The row holds the `about` of the latest record, `None` when that request
    /// had none.
    pub async fn lease_turns_about(
        &self,
        owner: &NodeId,
        types: &BTreeMap<TypeName, String>,
        limit: usize,
        about: Option<&WorkerAbout>,
    ) -> Result<LeaseTurnsResult, OpError> {
        check_lease_request(owner, types, limit)?;
        if let Some(why) = about.and_then(WorkerAbout::problem) {
            return Err(OpError::Invalid(why));
        }
        self.inner.config.check()?;
        self.check_admitting()?;
        let ttl = self.inner.config.lease_ttl;
        let sent = Instant::now();
        let deadline = sent.checked_add(ttl).map(|end| end - safety_margin(ttl)).ok_or_else(|| {
            OpError::Invalid(format!("A lease of {ttl:?} cannot be represented on the local monotonic clock"))
        })?;
        let registered = self.inner.store.list_types().await?;
        for (name, requested) in types {
            let hash = registered.iter().find(|d| &d.name == name).map(|d| d.contract_hash.clone());
            if hash.as_deref() != Some(requested.as_str()) {
                return Ok(LeaseTurnsResult::ContractMismatch {
                    type_name: name.clone(),
                    registered: hash,
                    requested: requested.clone(),
                });
            }
        }
        let leases = self.lease_batch(owner, types, limit, ttl, deadline).await?;
        let hosted: BTreeSet<TypeName> = types.keys().cloned().collect();
        self.record_worker(owner, hosted, about.cloned());
        Ok(LeaseTurnsResult::Leased(leases))
    }

    /// The claim of [`Self::lease_turns`] after its checks: the turns it hands out, none when the deadline passed.
    async fn lease_batch(
        &self,
        owner: &NodeId,
        types: &BTreeMap<TypeName, String>,
        limit: usize,
        ttl: Duration,
        deadline: Instant,
    ) -> Result<Vec<TurnLease>, OpError> {
        let mut batch = self.claim_batch(types.clone(), owner.clone(), limit).await?;
        if !self.admissible(&batch, deadline)? {
            return Ok(Vec::new());
        }
        self.fail_at_claim_limit(&mut batch).await;
        if !self.admissible(&batch, deadline)? {
            return Ok(Vec::new());
        }
        Ok(batch
            .take()
            .into_iter()
            .map(|c| TurnLease {
                actor: c.actor,
                epoch: c.epoch,
                message: c.message,
                state: c.state,
                version: c.version,
                claimed_at: c.claimed_at,
                lease_until: c.lease_until,
                ttl,
            })
            .collect())
    }

    /// Starts the write of the worker row of `owner` with `hosted` and `about` in a task of its own (ADR 0084), unless this system
    /// reserved that write less than [`WORKER_RECORD_EVERY`] ago. Nothing is awaited, so a lease request dropped after
    /// its claims were handed out cannot strand them. The reservation is taken under the lock before the write starts,
    /// so concurrent requests of one worker write once. A failed write is logged and gives the slot back, if it is
    /// still this write's, so the next request writes; the slot it replaced was older than the interval, so dropping
    /// it is the same as restoring it.
    fn record_worker(&self, owner: &NodeId, hosted: BTreeSet<TypeName>, about: Option<WorkerAbout>) {
        let now = Instant::now();
        {
            let mut recorded = self.inner.workers_recorded.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if recorded.get(owner).is_some_and(|at| now.duration_since(*at) < WORKER_RECORD_EVERY) {
                return;
            }
            recorded.retain(|_, at| now.duration_since(*at) < WORKER_RECORD_EVERY);
            recorded.insert(owner.clone(), now);
        }
        let inner = self.inner.clone();
        let owner = owner.clone();
        tokio::spawn(async move {
            if let Err(e) = inner.store.record_worker(&owner, &hosted, about.as_ref()).await {
                tracing::warn!("Recording worker {owner} failed; the next lease request tries again: {e}");
                let mut recorded = inner.workers_recorded.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if recorded.get(&owner) == Some(&now) {
                    recorded.remove(&owner);
                }
            }
        });
    }

    /// Renews the lease of `actor` held under `epoch` with this system's `lease_ttl` (ADR 0037): any system on the same
    /// store can renew a lease another one granted. The lease then runs to the later of its expiry and store now plus
    /// the TTL. [`RenewTurnResult::LeaseLost`] once the epoch was replaced, released or completed, or the actor was
    /// deleted; an expired lease that no claim replaced still renews, which does not let an executor run past its own
    /// deadline. Renewal reports an operator's cancel request and ends nothing. No owner is checked. Validates the
    /// [`NodeConfig`] ([`OpError::Start`]) and works in every life-cycle state.
    pub async fn renew_turn(&self, actor: &ActorAddress, epoch: i64) -> Result<RenewTurnResult, OpError> {
        self.inner.config.check()?;
        let ttl = self.inner.config.lease_ttl;
        Ok(match self.inner.store.renew(actor, epoch, ttl).await? {
            RenewResult::Renewed(lease_until) => RenewTurnResult::Renewed { lease_until, ttl, cancel_requested: false },
            RenewResult::CancelRequested(lease_until) => {
                RenewTurnResult::Renewed { lease_until, ttl, cancel_requested: true }
            }
            RenewResult::LeaseLost => RenewTurnResult::LeaseLost,
        })
    }

    /// Gives up the lease of `actor` held under `epoch` without an outcome (ADR 0037): its message stays pending with
    /// its attempt counted and no lost claim, and is claimable at once. Nothing happens when the epoch is not current
    /// and held, so repeating it is harmless and it cannot touch a later lease. The holder stops its work first and
    /// never releases a turn whose handler ended (G6). No owner is checked; works in every life-cycle state.
    pub async fn release_turn(&self, actor: &ActorAddress, epoch: i64) -> Result<(), OpError> {
        self.inner.store.release(actor, epoch).await?;
        self.wake_up();
        Ok(())
    }

    /// Completes the leased turn of `actor` under `epoch` on `message_id` with the report of its handler (ADR 0038): one
    /// fenced commit applies the outcome this system derives from `report`, with its state and effects, atomically. Any
    /// system on the same store can complete a lease another one granted. A trusted operation for executors with write
    /// access: the report is the finished effect buffer of a handler the executor ran, and no handler runs here.
    ///
    /// In order, before the store: a [`TurnFailure`] that is retryable with a cause other than `handler`, `node` or
    /// `timeout`, or has the cause `claim-limit`, is [`OpError::Invalid`], and so is a create whose pin is beyond its
    /// bounds (ADR 0052). A returned report whose send breaks the send limits or delivery bounds, whose create has a
    /// `null`, NUL-containing or too deep state, or that sets a watch while the registered type of `actor` takes no
    /// `Failed` or no `Stopped`, fails the message instead, without effects and without retry: cause `commit`, `Commit
    /// refused: …`. So does a new own state that cannot be stored, with cause `handler` and `State cannot be stored:
    /// …`. These derived failures are committed in this call. A retryable failure reads the message once: when it is
    /// pending or running for `actor`, its retry policy, or without one the failure's `default_retry`, and its failures
    /// decide between a reschedule and `failed`, as for a local turn; a failed read is the store's error, with nothing
    /// committed. Every send gets `actor` as sender and `message_id` as cause, and keeps its id. Only a send that is a
    /// failed message sent again ([`TurnSend::retry_of`]) keeps the sender of that message, which is read here too, and
    /// the commit marks that message as retried.
    ///
    /// Then exactly one commit attempt. [`CompleteTurnResult::Completed`] when it applied;
    /// [`CompleteTurnResult::LeaseLost`] when the epoch is no longer held, also for a report repeated after its commit
    /// applied. A commit the store rejects or refuses returns [`CompleteTurnResult::Rejected`] with the failure, without
    /// retry, to submit next, and commits nothing: the caller replaces its report with `Failed(failure)` for good. A
    /// failure report that the store turns down is [`OpError::Invalid`] (no further fallback): the caller abandons the
    /// turn. Any other store error may hide an applied commit: the caller repeats its current report, never runs the
    /// handler again, and never releases the lease. Neither a configuration nor initialization is needed; it works after
    /// [`Self::stop`] while the store is open, never releases a lease, and tells this system's observers nothing.
    pub async fn complete_turn(
        &self,
        actor: &ActorAddress,
        epoch: i64,
        message_id: &MessageId,
        report: TurnReport,
    ) -> Result<CompleteTurnResult, OpError> {
        if let TurnReport::Failed(failure) = &report {
            completion::check_failure(failure).map_err(OpError::Invalid)?;
        }
        completion::check_pins(&report).map_err(OpError::Invalid)?;
        let refused = match completion::check_effect_limits(&report) {
            Ok(()) => self.watch_refusal(actor, &report).await?,
            Err(e) => Some(e),
        };
        let report = match refused {
            None => report,
            Some(e) => TurnReport::Failed(TurnFailure {
                cause: FailureCause::Commit,
                retryable: false,
                reason: format!("Commit refused: {e}"),
                default_retry: None,
            }),
        };
        let snapshot = match &report {
            TurnReport::Failed(failure) if failure.retryable => match self.inner.store.status(message_id).await? {
                Some(MessageStatus::Pending(m) | MessageStatus::Running { message: m, .. }) if &m.to == actor => {
                    Some((m.retry, m.failures))
                }
                _ => None,
            },
            _ => None,
        };
        let retry = snapshot.as_ref().map(|(own, failures)| (own.as_ref(), *failures));
        let repeats = completion::repeats(&self.inner.store, &report).await?;
        let decision = completion::report_decision(report, actor, message_id, retry, repeats);
        let terminal_failure = matches!(decision.outcome, TurnOutcome::Failed(_));
        let (request, prepared) = completion::prepare(actor, epoch, message_id, decision);
        let refused = |refusal: Refusal<'_>| {
            if terminal_failure {
                let (Refusal::Rejected(reason) | Refusal::Invalid(reason)) = refusal;
                tracing::warn!("Failure commit of {actor} for {message_id} refused: {reason}");
                return Err(OpError::Invalid(format!("The failure of {actor} for {message_id} was refused: {reason}")));
            }
            Ok(CompleteTurnResult::Rejected(completion::fallback(&prepared, refusal)))
        };
        match self.inner.store.commit(request).await {
            Ok(CommitResult::Committed { version, sent, cancelled }) => {
                completion::log_controls(actor, message_id, &prepared.controls);
                if completion::wakes(&prepared.outcome, &sent, prepared.notifies) {
                    self.wake_up();
                }
                let cause = matches!(prepared.outcome, TurnOutcome::Failed(_)).then_some(prepared.cause);
                let outcome = prepared.outcome.clone();
                Ok(CompleteTurnResult::Completed(TurnCompletion { outcome, cause, version, sent, cancelled }))
            }
            Ok(CommitResult::LeaseLost) => Ok(CompleteTurnResult::LeaseLost),
            Ok(CommitResult::Rejected(reason)) => refused(Refusal::Rejected(&reason)),
            Err(StoreError::Invalid(reason)) => refused(Refusal::Invalid(&reason)),
            Err(e) => {
                // It may have applied: wake the loop for what it sent or made due.
                self.wake_up();
                Err(OpError::Store(e))
            }
        }
    }

    /// Why the watches a returned `report` sets are refused: the registered type of `actor` takes no `Failed` or no
    /// `Stopped`, so `actor` would fail at its first notification. A `Failed` or `Stopped` of another schema passes, as
    /// a worker of another release may have one, and so does a type that is gone or whose contract cannot be read:
    /// neither may keep a turn from ending.
    async fn watch_refusal(&self, actor: &ActorAddress, report: &TurnReport) -> Result<Option<String>, OpError> {
        let TurnReport::Returned { effects, .. } = report else {
            return Ok(None);
        };
        if !effects.watches.iter().any(|w| w.set) {
            return Ok(None);
        }
        let contract = match self.inner.resolver.resolve(actor).await {
            Ok(Some(registered)) => registered.contract,
            Ok(None) | Err(StoreError::Corrupt(_)) => return Ok(None),
            Err(e) => return Err(OpError::Store(e)),
        };
        let missing = [watch::FAILED, watch::STOPPED].into_iter().find(|name| !contract.accepts(name));
        Ok(missing.map(|name| {
            let ty = contract.type_name();
            format!("{ty} cannot watch: it takes no message {name}; an actor that watches takes Failed and Stopped")
        }))
    }

    /// [`StoreError::Unavailable`] when the system is stopping or stopped: it leases nothing more.
    fn check_admitting(&self) -> Result<(), StoreError> {
        match self.state() {
            NodeState::Stopping | NodeState::Stopped => {
                Err(StoreError::unavailable(format!("the actor system is {}", self.state())))
            }
            NodeState::New | NodeState::Started => Ok(()),
        }
    }

    /// Whether `batch` may still be handed out: an error when the system is stopping, false when `deadline` passed.
    /// Either way the caller then drops the batch, which releases its claims.
    fn admissible(&self, batch: &ClaimBatch, deadline: Instant) -> Result<bool, StoreError> {
        self.check_admitting()?;
        if Instant::now() >= deadline {
            if !batch.claims.is_empty() {
                tracing::warn!(
                    "{} leased claims came after their lease deadline; they are given back",
                    batch.claims.len()
                );
            }
            return Ok(false);
        }
        Ok(true)
    }

    /// Takes every claim at this system's claim limit out of `batch`: one fenced commit fails each, concurrently. A
    /// confirmed one wakes the dispatch loop and is told to the observers; every other one is released in the
    /// background (an uncertain commit also wakes the loop). Until then they stay in `batch`, which releases them when
    /// the caller is dropped.
    async fn fail_at_claim_limit(&self, batch: &mut ClaimBatch) {
        let max = self.inner.config.max_lost_claims;
        let (store, observers, wake) = (&self.inner.store, &self.inner.observers, &self.inner.wake);
        let commits =
            batch.claims.iter().enumerate().filter(|(_, c)| at_claim_limit(max, c)).map(|(i, claim)| async move {
                let (outcome, request) = claim_limit_commit(claim);
                let confirmed = match store.commit(request).await {
                    Ok(CommitResult::Committed { sent, .. }) => {
                        claim_limit_committed(observers, wake, claim, &outcome, &sent);
                        true
                    }
                    Ok(other) => {
                        tracing::info!("Claim-limit commit of {} for {}: {other:?}", claim.actor, claim.message.id);
                        false
                    }
                    Err(StoreError::Invalid(reason)) => {
                        tracing::error!(
                            "Claim-limit commit of {} for {} refused: {reason}",
                            claim.actor,
                            claim.message.id
                        );
                        false
                    }
                    Err(e) => {
                        // It may have applied: wake the loop for its notifications.
                        wake.notify_one();
                        tracing::warn!(
                            "Claim-limit commit of {} for {} failed; it is given back: {e}",
                            claim.actor,
                            claim.message.id
                        );
                        false
                    }
                };
                (i, confirmed)
            });
        let results = futures::future::join_all(commits).await;
        if results.is_empty() {
            return;
        }
        let confirmed: HashSet<usize> = results.iter().filter(|(_, ok)| *ok).map(|(i, _)| *i).collect();
        let limited: HashSet<usize> = results.iter().map(|(i, _)| *i).collect();
        let mut given_back = ClaimBatch { store: store.clone(), claims: Vec::new() };
        for (i, claim) in batch.take().into_iter().enumerate() {
            if confirmed.contains(&i) {
                continue;
            }
            if limited.contains(&i) {
                given_back.claims.push(claim);
            } else {
                batch.claims.push(claim);
            }
        }
    }

    // ---- operations ----

    /// Creates an instance with its initial `state` (`PUT /actors/{type}/{key}`). Idempotent: an existing instance is
    /// left untouched.
    ///
    /// The type is resolved through the TypeRegistry. Any node refuses a state that is `null`; a node that hosts the
    /// type with the registered contract also refuses an address the ref does not accept, and a `state` that the state
    /// type does not decode. A node whose contract was replaced checks like one without the type (ADR 0121). A state
    /// with a NUL character or nested deeper than [`MAX_DEPTH`](super::limits::MAX_DEPTH) is [`OpError::Invalid`]. The
    /// state is not checked against its schema; [`Self::create_actor_checked`] is this call with that check.
    pub async fn create_actor(&self, address: &ActorAddress, state: Value) -> Result<CreateActorResult, OpError> {
        self.create_actor_checked_with(address, state, CreateOptions::default(), &|_, _| true).await
    }

    /// [`Self::create_actor`] with `options`, such as a pin (ADR 0052) or labels (ADR 0098). A pin or labels beyond
    /// their bounds are [`OpError::Invalid`], before anything else. An instance that exists already is left untouched,
    /// its pin and labels included: [`CreateActorResult::Exists`] holds its snapshot, with the pin and labels it has. An
    /// actor created here has no parent, so it inherits no labels.
    pub async fn create_actor_with(
        &self,
        address: &ActorAddress,
        state: Value,
        options: CreateOptions,
    ) -> Result<CreateActorResult, OpError> {
        self.create_actor_checked_with(address, state, options, &|_, _| true).await
    }

    /// [`Self::create_actor`] with `check`, which gets the state schema of the registered contract and `state`. It runs
    /// on every node, after the registered type and the `null` check, and before what only a node that hosts the type
    /// checks (the address, then the decoder), so a state that does not match gets the same answer on every node. Its
    /// refusal is [`CreateActorResult::InvalidState`], "State does not match the registered schema; GET /types/`type`
    /// has it", on every node, and nothing else runs: no decoder, and nothing is created. The HTTP door of `cicada-axum`
    /// calls this (ADR 0026).
    pub async fn create_actor_checked(
        &self,
        address: &ActorAddress,
        state: Value,
        check: SchemaCheck<'_>,
    ) -> Result<CreateActorResult, OpError> {
        self.create_actor_checked_with(address, state, CreateOptions::default(), check).await
    }

    /// [`Self::create_actor_checked`] with `options`, checked first as [`Self::create_actor_with`] checks them.
    pub async fn create_actor_checked_with(
        &self,
        address: &ActorAddress,
        state: Value,
        options: CreateOptions,
        check: SchemaCheck<'_>,
    ) -> Result<CreateActorResult, OpError> {
        options.check().map_err(OpError::Invalid)?;
        match self.check_state(address, &state, check).await? {
            Ok(()) => {}
            Err(StateRefusal::NoSuchType) => return Ok(CreateActorResult::NoSuchType),
            Err(StateRefusal::InvalidState(why)) => return Ok(CreateActorResult::InvalidState(why)),
            Err(StateRefusal::InvalidAddress(why)) => return Ok(CreateActorResult::InvalidAddress(why)),
        }
        Ok(match self.inner.store.create_with(address, state, options.pinned_to.as_ref(), &options.labels).await? {
            CreateResult::Created => CreateActorResult::Created,
            CreateResult::Exists(existing) => CreateActorResult::Exists(existing),
            // The type was removed between the lookup and the insert; the store refused atomically.
            CreateResult::NoSuchType => CreateActorResult::NoSuchType,
        })
    }

    /// What a create and a replace of a state check before the store is asked, in the order that
    /// [`Self::create_actor_checked`] describes.
    async fn check_state(
        &self,
        address: &ActorAddress,
        state: &Value,
        check: SchemaCheck<'_>,
    ) -> Result<Result<(), StateRefusal>, OpError> {
        let init = self.initialized().await?.clone();
        let Some(resolved) = self.inner.resolver.resolve(address).await? else {
            return Ok(Err(StateRefusal::NoSuchType));
        };
        limits::check_json("state", Some(state)).map_err(OpError::Invalid)?;
        if let Err(e) = message::check_not_null("state", state) {
            return Ok(Err(StateRefusal::InvalidState(e)));
        }
        if !check(resolved.contract.state_schema(), state) {
            let error =
                format!("State does not match the registered schema; GET /types/{} has it", address.type_name());
            return Ok(Err(StateRefusal::InvalidState(refusal(error))));
        }
        if let Some(own) = checker(&init.executor.hosted, &resolved) {
            if let Some(problem) = own.actor.address_problem(address) {
                return Ok(Err(StateRefusal::InvalidAddress(problem)));
            }
            if let Err(e) = own.actor.check_state(state) {
                return Ok(Err(StateRefusal::InvalidState(refusal(format!("State cannot be decoded: {e}")))));
            }
        }
        Ok(Ok(()))
    }

    /// Replaces the state of an existing instance (`PUT /actors/{type}/{key}/state`), to repair one that its type no
    /// longer decodes (ADR 0143). The version goes up by 1; the mailbox, children, parent, labels, pin, pause and the
    /// time of the last turn stay.
    ///
    /// `state` is checked as [`Self::create_actor`] checks it, so not against the schema;
    /// [`Self::replace_state_checked`] is this call with that check. Neither knows what a state means: a changed
    /// journal of a flow can pass and still break the run.
    ///
    /// `expected_version` is the [`version`](ActorSnapshot::version) of the instance as you read it. An instance that
    /// went on since is left as it is ([`ReplaceActorStateResult::VersionChanged`]), and so is one that runs a turn
    /// ([`ReplaceActorStateResult::TurnRunning`]). So pause a busy actor first, and wait until no turn runs:
    ///
    /// ```no_run
    /// # async fn example(system: cicada::ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
    /// use std::time::Duration;
    ///
    /// use cicada::ActorAddress;
    /// use cicada::runtime::ReplaceActorStateResult;
    ///
    /// let order = ActorAddress::parse("order/7")?;
    /// system.pause_mailbox(&order).await?;
    /// while system.running_turn(&order).await?.is_some() {
    ///     tokio::time::sleep(Duration::from_millis(100)).await;
    /// }
    /// let broken = system.get_actor(&order).await?.ok_or("no such order")?;
    /// let mut state = broken.state;
    /// state["lines"] = serde_json::json!([]);
    /// match system.replace_state(&order, state, broken.version).await? {
    ///     ReplaceActorStateResult::Replaced(now) => println!("{order} has version {}", now.version),
    ///     refused => println!("{order} is as it was: {refused:?}"),
    /// }
    /// system.resume_mailbox(&order).await?;
    /// # Ok(()) }
    /// ```
    pub async fn replace_state(
        &self,
        address: &ActorAddress,
        state: Value,
        expected_version: i64,
    ) -> Result<ReplaceActorStateResult, OpError> {
        self.replace_state_checked(address, state, expected_version, &|_, _| true).await
    }

    /// [`Self::replace_state`] with `check`, which gets the state schema of the registered contract and `state`, as
    /// that of [`Self::create_actor_checked`] does.
    pub async fn replace_state_checked(
        &self,
        address: &ActorAddress,
        state: Value,
        expected_version: i64,
        check: SchemaCheck<'_>,
    ) -> Result<ReplaceActorStateResult, OpError> {
        match self.check_state(address, &state, check).await? {
            Ok(()) => {}
            Err(StateRefusal::NoSuchType) => return Ok(ReplaceActorStateResult::NoSuchType),
            Err(StateRefusal::InvalidState(why)) => return Ok(ReplaceActorStateResult::InvalidState(why)),
            Err(StateRefusal::InvalidAddress(why)) => return Ok(ReplaceActorStateResult::InvalidAddress(why)),
        }
        Ok(match self.inner.store.replace_state(address, state, expected_version).await? {
            ReplaceStateResult::Replaced(record) => ReplaceActorStateResult::Replaced(snapshot(record)),
            ReplaceStateResult::NoSuchInstance => ReplaceActorStateResult::NoSuchInstance,
            ReplaceStateResult::TurnRunning => ReplaceActorStateResult::TurnRunning,
            ReplaceStateResult::VersionChanged(version) => ReplaceActorStateResult::VersionChanged { version },
        })
    }

    /// A snapshot of an instance (`GET /actors/{type}/{key}`): its address, state, version, parent, pin, labels and the
    /// time of its last turn, among the fields of [`ActorSnapshot`]; `None` when the instance is absent.
    pub async fn get_actor(&self, address: &ActorAddress) -> Result<Option<ActorSnapshot>, OpError> {
        Ok(self.inner.store.get(address).await?.map(snapshot))
    }

    /// The snapshots of those `addresses` that exist, in any order, in one read. For the crates of Cicada, and no part
    /// of the API.
    #[doc(hidden)]
    pub async fn get_actors(&self, addresses: &[ActorAddress]) -> Result<Vec<ActorSnapshot>, OpError> {
        Ok(self.inner.store.get_many(addresses).await?.into_iter().map(snapshot).collect())
    }

    /// Whether each of the actors `asked` that exists has a turn before it, and without one how the last message that
    /// starts a turn of it ended, all of one moment. For the crates of Cicada, and no part of the API.
    #[doc(hidden)]
    pub async fn next_turns(&self, asked: &[NextTurnOf]) -> Result<BTreeMap<ActorAddress, NextTurn>, OpError> {
        Ok(self.inner.store.next_turns(asked).await?)
    }

    /// Admin delete (`DELETE /actors/{type}/{key}`): removes the instance and every descendant (the actors its turns
    /// created with [`Turn::create_child`](crate::Turn::create_child), theirs, and so on) in one transaction, and purges
    /// their mailboxes. [`DeleteResult::Deleted`] counts the purged messages of the whole tree. The watchers of each
    /// removed actor get a [`Stopped`](crate::Stopped) in the same transaction, and the dispatch loop is woken for
    /// them.
    pub async fn delete_actor(&self, address: &ActorAddress) -> Result<DeleteResult, OpError> {
        let result = self.inner.store.delete(address, &MessageId::random()).await?;
        if matches!(result, DeleteResult::Deleted { .. }) {
            self.wake_up();
        }
        Ok(result)
    }

    /// Sets the watch of `watcher` on `target` from outside a turn (ADR 0023): `true` when the watch is new, `false` when
    /// it was stored already. The target need not exist. The watcher must: [`ActorApiError::NoSuchType`] when no
    /// registered type matches it, [`ActorApiError::NoSuchInstance`] when it does not exist, and
    /// [`ActorApiError::Invalid`] when its type's message family does not declare `Failed(cicada::Failed)` and
    /// `Stopped(cicada::Stopped)`. [`Self::set_watch`] is this call with a variant for each refusal.
    pub async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> Result<bool, ActorApiError> {
        ActorCalls::watch(self, target, watcher).await
    }

    /// [`Self::watch`] with every refusal as a value, as the HTTP layer needs it (`PUT /watches`). Refused when
    /// no registered type matches the watcher ([`WatchResult::NoSuchType`]), when the watcher does not exist
    /// ([`WatchResult::NoSuchInstance`]), and when its type's message family does not declare `Failed(cicada::Failed)`
    /// and `Stopped(cicada::Stopped)` ([`WatchResult::NotAWatcher`]). The target is not checked: it need not exist.
    pub async fn set_watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> Result<WatchResult, OpError> {
        let Some(registered) = self.inner.resolver.resolve(watcher).await? else {
            return Ok(WatchResult::NoSuchType);
        };
        if self.inner.store.get(watcher).await?.is_none() {
            return Ok(WatchResult::NoSuchInstance);
        }
        if let Some(problem) = watch::watcher_problem(&registered.contract) {
            return Ok(WatchResult::NotAWatcher(problem));
        }
        Ok(match self.inner.store.watch(target, watcher).await? {
            SetWatchResult::Created => WatchResult::Created,
            SetWatchResult::Exists => WatchResult::Exists,
            SetWatchResult::NoSuchWatcher => WatchResult::NoSuchInstance,
        })
    }

    /// Removes the watch of `watcher` on `target` (`DELETE /watches`); false when it was not stored.
    pub async fn unwatch(&self, target: &WatchTarget, watcher: &ActorAddress) -> Result<bool, OpError> {
        Ok(self.inner.store.unwatch(target, watcher).await?)
    }

    /// The stored watches in the order of target and watcher, paged (`GET /watches`): of one `watcher`, of exactly one
    /// stored `target` (not every target that would match an actor), of both, or all.
    pub async fn watches(
        &self,
        watcher: Option<&ActorAddress>,
        target: Option<&WatchTarget>,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> Result<Page<Watch>, OpError> {
        Ok(self.inner.store.watches(watcher, target, cursor, limit).await?)
    }

    /// The direct children of `address` in address order, paged (`GET /actors/{type}/{key}/children`); `None` when
    /// the instance is absent. A client walks a tree level by level.
    pub async fn list_children(
        &self,
        address: &ActorAddress,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> Result<Option<Page<ActorAddress>>, OpError> {
        if self.inner.store.get(address).await?.is_none() {
            return Ok(None);
        }
        Ok(Some(self.inner.store.children(address, cursor, limit).await?))
    }

    /// Instance URIs that pass `filter`, paged (`GET /actors?prefix=&label=&paused=`): they start with its prefix and
    /// the instance has every label of it with that value. A prefix converts into a filter without labels, so
    /// `list_actors("runs.", None, 100)` lists by prefix alone; [`ActorFilter::label`] adds labels, and
    /// [`ActorFilter::paused`] asks for the paused actors alone. A label beyond the bounds of a label, or more than 16,
    /// is refused with [`OpError::Invalid`].
    pub async fn list_actors(
        &self,
        filter: impl Into<ActorFilter>,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> Result<Page<ActorAddress>, OpError> {
        let filter = checked(filter.into())?;
        Ok(self.inner.store.list(&filter, cursor, limit).await?)
    }

    /// The instances [`Self::list_actors`] pages, each with the snapshot [`Self::get_actor`] returns
    /// (`GET /actors/states?prefix=&label=&paused=`; ADR 0033): the same order, filter, cursors and limit rule (zero is
    /// refused). The stored state is returned as it is, without an actor or a schema, so the node need not host the
    /// types. A page is one read of the store: its rows share one committed snapshot, each state with its version. There
    /// is no snapshot across pages: a later page shows later commits, misses an actor created before its cursor and
    /// leaves out a deleted one. Large states make large pages; pick a smaller `limit` for them.
    pub async fn list_actors_with_state(
        &self,
        filter: impl Into<ActorFilter>,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> Result<Page<ActorSnapshot>, OpError> {
        let filter = checked(filter.into())?;
        let page = self.inner.store.list_records(&filter, cursor, limit).await?;
        Ok(Page { items: page.items.into_iter().map(snapshot).collect(), next: page.next })
    }

    /// Hints that actors under the literal `prefix` (as [`Self::list_actors`] takes it) may have changed (ADR 0034; see
    /// [`crate::change`]). The first item is [`ActorChange::Resync`](crate::ActorChange::Resync), once the store's
    /// source is live: read the prefix with [`Self::list_actors_with_state`], then reread each
    /// [`Changed`](crate::ActorChange::Changed) address with [`Self::get_actor`] and relist after every later
    /// `Resync`. Best effort: no history, replay or order across transactions.
    ///
    /// Call it inside a tokio runtime. It needs neither [`Self::start`] nor hosted types, and [`Self::stop`] does not
    /// end the stream: the store owns the feed, and [`Store::close`] ends it. On PostgreSQL the first `Resync` waits
    /// until the store's listener has its `LISTEN`; while the database cannot be reached no item arrives, so a host
    /// that cares sets its own timeout.
    pub fn changes(&self, prefix: &str) -> ActorChanges {
        ActorChanges::new(self.inner.store.changes(), prefix)
    }

    /// A read of the rows of the projection `P` (ADR 0102; see [`crate::projection`]): set its filters and page, then
    /// call [`RowsQuery::page`]. It reads the highest complete version, any node's, or `P::VERSION` as far as it is
    /// built while none is complete, so it needs no declared projection.
    pub fn rows<P: Projection>(&self) -> RowsQuery<P> {
        RowsQuery::new(self.inner.store.clone())
    }

    /// The names of the projections this node declares, in the order declared. It reads no store.
    pub fn projection_names(&self) -> Vec<&str> {
        self.inner.projections.iter().map(|p| p.name()).collect()
    }

    /// The status of each projection this node declares, in the order declared: its version, the version reads serve,
    /// whether it is building, complete or stopped, the actors its last scan found behind, and those failing.
    pub async fn projections(&self) -> Result<Vec<ProjectionStatus>, OpError> {
        let init = self.initialized().await?;
        let mut statuses = Vec::with_capacity(init.projections.len());
        for work in &init.projections {
            statuses.push(work.status().await?);
        }
        Ok(statuses)
    }

    /// The projection named `name` that this node declares, read without its types, as the HTTP API serves it; `None`
    /// when this node declares none of that name.
    pub fn projection(&self, name: &str) -> Option<DeclaredProjection> {
        let index = self.inner.projections.iter().position(|p| p.name() == name)?;
        let (declared, hub) = (self.inner.projections[index].clone(), self.inner.hubs[index].clone());
        Some(DeclaredProjection::new(self.clone(), self.inner.store.clone(), declared, hub))
    }

    /// Every stored projection that this node does not declare, by name, with its stored versions: what a removed or
    /// renamed projection left behind. [`Self::remove_projection`] removes one. The store does not know what other
    /// nodes declare, so another node may still build it.
    pub async fn undeclared_projections(&self) -> Result<Vec<StoredProjection>, OpError> {
        let mut stored = self.inner.store.stored_projections().await?;
        stored.retain(|p| self.inner.projections.iter().all(|declared| declared.name() != p.name));
        Ok(stored)
    }

    /// Removes every version of the projection `name` from the store (`DELETE /projections/{name}`): its rows, the
    /// snapshots each version handled and its versions, in one transaction. [`RemoveProjectionResult::Declared`],
    /// removing nothing, while this node declares it; [`RemoveProjectionResult::Absent`] when no version is stored, or
    /// the name breaks the rule of [`Projection::NAME`]. The store does not know which other nodes declare it: one that
    /// still runs it builds it again at its next scan, within 60 seconds, so remove a projection once every node runs
    /// without it.
    pub async fn remove_projection(&self, name: &str) -> Result<RemoveProjectionResult, OpError> {
        if self.inner.projections.iter().any(|p| p.name() == name) {
            return Ok(RemoveProjectionResult::Declared);
        }
        // No projection can have a name the store refuses.
        if crate::store::projection::check_name(name).is_err() {
            return Ok(RemoveProjectionResult::Absent);
        }
        Ok(match self.inner.store.remove_projection(name).await? {
            RemoveResult::Removed { versions } => RemoveProjectionResult::Removed { versions },
            RemoveResult::Absent => RemoveProjectionResult::Absent,
        })
    }

    /// The status of the declared projection `name`.
    pub(crate) async fn projection_status(&self, name: &str) -> Result<ProjectionStatus, OpError> {
        let init = self.initialized().await?;
        let work = init.projections.iter().find(|work| work.name() == name);
        let work = work.ok_or_else(|| OpError::Invalid(format!("This node declares no projection {name}")))?;
        Ok(work.status().await?)
    }

    /// Opens the hints of each declared projection while no runner runs, as `TestActors` drives them; the node's stop
    /// closes them.
    #[cfg(feature = "testing")]
    pub(crate) fn open_projection_hints(&self) {
        if self.state() == NodeState::New {
            for hub in &self.inner.hubs {
                hub.open();
            }
        }
    }

    /// Runs one scan of each declared projection that is not stopped, in the caller's task and without the actor change
    /// feed, as `TestActors` drives them (the scans still send the projection's own hints); true when one wrote rows or
    /// completed its version.
    #[cfg(feature = "testing")]
    pub(crate) async fn scan_projections(&self) -> Result<bool, OpError> {
        let init = self.initialized().await?.clone();
        let never = CancellationToken::new();
        let mut worked = false;
        for work in &init.projections {
            if work.stopped() {
                continue;
            }
            match Runner::new(work.clone(), None).scan(&never).await {
                Ok(wrote) => worked |= wrote,
                Err(projection::Halt::Superseded) => work.stop(),
                Err(projection::Halt::Store(e)) => return Err(e.into()),
                Err(projection::Halt::Cancelled) => {}
            }
        }
        Ok(worked)
    }

    /// Sends a message (`POST /actors/{type}/{key}/messages`). Idempotent on the id within the retention window.
    ///
    /// Checks, in order: the id was not already accepted (then [`SendResult::Duplicate`] for the same target and type,
    /// whatever else changed, and [`SendResult::IdConflict`] for a different message); a registered type matches `to`
    /// (else [`SendResult::NoSuchType`], whether or not the instance exists); it accepts `message_type`; when this node
    /// hosts the type with the registered contract, `payload` decodes (ADR 0121). Then the store enqueues it. An absent
    /// instance is created first, in the same transaction, when its type has a first state ([`Actor::create_on_send`],
    /// ADR 0118; a node that hosts such a type with the registered contract refuses an address the ref cannot read with
    /// [`OpError::Invalid`]), and refused otherwise ([`SendResult::NoSuchInstance`]). Fields beyond the send limits, a
    /// payload with a NUL character or nested deeper than [`MAX_DEPTH`](super::limits::MAX_DEPTH), and delivery times
    /// out of range are [`OpError::Invalid`], before the repeated id. The payload is not checked against its schema;
    /// [`Self::send_message_checked`] is this call with that check.
    pub async fn send_message(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
    ) -> Result<SendResult, OpError> {
        self.send_message_checked(to, message_type, payload, options, &|_, _| true).await
    }

    /// [`Self::send_message`] with `check`, which gets the registered schema of `message_type` and `payload`. It runs on
    /// every node, after the repeated id, the registered type and the message type, and on a node that hosts the type
    /// before the decoder. Its refusal is [`SendResult::InvalidPayload`], "Payload of '`message_type`' does not match
    /// the registered schema; GET /types/`type` has it", on every node, and nothing else runs: no decoder, and nothing is
    /// stored. The HTTP door of `cicada-axum` calls this (ADR 0026).
    pub async fn send_message_checked(
        &self,
        to: &ActorAddress,
        message_type: &str,
        payload: Value,
        options: SendOptions,
        check: SchemaCheck<'_>,
    ) -> Result<SendResult, OpError> {
        let init = self.initialized().await?.clone();
        let id = options.id.clone().unwrap_or_else(MessageId::random);
        limits::check(&id, message_type, options.correlation_id.as_deref(), &options.headers)
            .map_err(OpError::Invalid)?;
        limits::check_json("payload", Some(&payload)).map_err(OpError::Invalid)?;
        crate::turn::check_delivery(&options.delivery).map_err(|e| OpError::Invalid(e.to_string()))?;
        // Idempotency first: a send repeating an accepted id gets the same answer even when it would be refused now.
        if let Some(existing) = self.existing_envelope(&id).await? {
            return Ok(duplicate_of(Some(existing), to, message_type));
        }
        let Some(resolved) = self.inner.resolver.resolve(to).await? else {
            return Ok(SendResult::NoSuchType);
        };
        let name = to.type_name();
        let Some(schema) = resolved.contract.message_schemas().get(message_type) else {
            return Ok(SendResult::UnknownType { message_type: message_type.to_owned(), type_name: name.clone() });
        };
        if !check(schema, &payload) {
            let error =
                format!("Payload of '{message_type}' does not match the registered schema; GET /types/{name} has it");
            return Ok(SendResult::InvalidPayload { message_type: message_type.to_owned(), error: refusal(error) });
        }
        let own = checker(&init.executor.hosted, &resolved);
        if let Some(own) = own
            && let Err(e) = own.actor.check_payload(message_type, &payload)
        {
            return Ok(SendResult::InvalidPayload { message_type: message_type.to_owned(), error: refusal(e) });
        }
        // The message may create the actor, so its address is checked as a create checks it.
        if resolved.contract.create_on_send().is_some()
            && let Some(problem) = own.and_then(|own| own.actor.address_problem(to))
        {
            return Err(OpError::Invalid(problem));
        }
        let outgoing = OutgoingMessage {
            to: to.clone(),
            message_type: message_type.to_owned(),
            payload,
            id: id.clone(),
            from: None,
            delivery: options.delivery,
            correlation_id: options.correlation_id,
            headers: options.headers,
            retry: options.retry,
            caused_by: None,
            retention: options.retention,
        };
        Ok(match self.inner.store.enqueue(outgoing).await? {
            EnqueueResult::Enqueued(message) => {
                if own.is_some() {
                    self.wake_up();
                }
                SendResult::Accepted(message)
            }
            EnqueueResult::Duplicate(id) => duplicate_of(self.existing_envelope(&id).await?, to, message_type),
            EnqueueResult::NoSuchInstance => SendResult::NoSuchInstance,
        })
    }

    async fn existing_envelope(&self, id: &MessageId) -> Result<Option<Message>, StoreError> {
        Ok(self.inner.store.status(id).await?.map(|s| s.envelope().clone()))
    }

    /// The pending mailbox in delivery order, or `None` when the instance is absent. [`Self::mailbox`] adds which message
    /// is running.
    pub async fn pending(
        &self,
        address: &ActorAddress,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> Result<Option<Page<Message>>, OpError> {
        if self.inner.store.get(address).await?.is_none() {
            return Ok(None);
        }
        Ok(Some(self.inner.store.pending(address, cursor, limit).await?))
    }

    /// The mailbox of `address` in delivery order, each message marked running or pending (`GET
    /// /actors/{type}/{key}/mailbox`); `None` when the instance is absent. Marking is approximate: the turn is read
    /// separately from the page.
    pub async fn mailbox(
        &self,
        address: &ActorAddress,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> Result<Option<Page<MailboxEntry>>, OpError> {
        let Some(page) = self.pending(address, cursor, limit).await? else {
            return Ok(None);
        };
        let running = self.inner.store.running_turn(address).await?.map(|t| t.message_id);
        let items = page
            .items
            .into_iter()
            .map(|message| MailboxEntry { running: running.as_ref() == Some(&message.id), message })
            .collect();
        Ok(Some(Page::new(items, page.next)))
    }

    /// Pauses the mailbox of `address` (`POST /actors/{type}/{key}/mailbox/pause`): messages still queue up, no new turn
    /// is claimed, a running turn finishes. False when the instance is absent.
    pub async fn pause_mailbox(&self, address: &ActorAddress) -> Result<bool, OpError> {
        Ok(self.inner.store.set_paused(address, true).await?)
    }

    /// Resumes the mailbox of `address` (`POST /actors/{type}/{key}/mailbox/resume`) and wakes the dispatch loop. False
    /// when the instance is absent.
    pub async fn resume_mailbox(&self, address: &ActorAddress) -> Result<bool, OpError> {
        let found = self.inner.store.set_paused(address, false).await?;
        if found {
            self.wake_up();
        }
        Ok(found)
    }

    /// Pauses at most [`BULK_LIMIT`] actors (`POST /actors/bulk-pause`, ADR 0144), each as [`Self::pause_mailbox`] does,
    /// in one transaction. Ones that are paused already or do not exist are skipped and not counted, so call again until
    /// [`more`](BulkResult::more) is false. [`OpError::Invalid`] for a selection that is empty or beyond its bounds.
    ///
    /// It holds the actors that exist now. For every actor of a type, also one that is created later, use
    /// [`Self::pause_type`], which costs one write.
    ///
    /// ```no_run
    /// # async fn example(system: cicada::ActorSystem) -> Result<(), cicada::OpError> {
    /// use cicada::{ActorFilter, ActorSelection};
    ///
    /// let tenant = ActorSelection::Matching(ActorFilter::prefix("order/").label("tenant", "acme"));
    /// while system.bulk_pause_actors(tenant.clone()).await?.more {}
    /// // ... and later
    /// while system.bulk_resume_actors(tenant.clone()).await?.more {}
    /// # Ok(()) }
    /// ```
    pub async fn bulk_pause_actors(&self, selection: ActorSelection) -> Result<BulkResult, OpError> {
        self.bulk_set_paused(selection, true).await
    }

    /// Resumes at most [`BULK_LIMIT`] paused actors (`POST /actors/bulk-resume`) in one transaction, as
    /// [`Self::bulk_pause_actors`] pauses them, and wakes the dispatch loop.
    pub async fn bulk_resume_actors(&self, selection: ActorSelection) -> Result<BulkResult, OpError> {
        let resumed = self.bulk_set_paused(selection, false).await?;
        if resumed.affected > 0 {
            self.wake_up();
        }
        Ok(resumed)
    }

    async fn bulk_set_paused(&self, selection: ActorSelection, paused: bool) -> Result<BulkResult, OpError> {
        let selection = checked_selection(selection)?;
        // The store asks for the actors without the wanted flag, so a filter for those with it finds none.
        if matches!(&selection, ActorSelection::Matching(filter) if filter.paused == Some(paused)) {
            return Ok(BulkResult { affected: 0, more: false });
        }
        let (affected, more) = self.inner.store.set_paused_many(&selection, paused, BULK_LIMIT).await?;
        Ok(BulkResult { affected, more })
    }

    /// Deletes at most [`BULK_LIMIT`] actors (`POST /actors/bulk-delete`, ADR 0144), each as [`Self::delete_actor`]
    /// does: with every descendant, also one that does not pass the filter. A descendant that went with its ancestor is
    /// not counted. After [`BULK_TIME`] it stops, once it has deleted one, with `more`. Call again until
    /// [`more`](BulkResult::more) is false; an actor created meanwhile can still be missed.
    ///
    /// Each actor is a transaction of its own: a store failure half way is [`OpError::DeleteStopped`], which names the
    /// actor and how many went before it. [`OpError::Invalid`] for a selection that is empty or beyond its bounds, with
    /// nothing deleted.
    ///
    /// The filter is read once, at the start of the call. So an actor that somebody deletes and creates again under its
    /// address before the call comes to it goes too, as it does with addresses.
    ///
    /// ```no_run
    /// # async fn example(system: cicada::ActorSystem) -> Result<(), cicada::OpError> {
    /// use cicada::ActorSelection;
    ///
    /// // A type can only be removed once it has no actors.
    /// let every_sync = ActorSelection::Matching("sync/".into());
    /// while system.bulk_delete_actors(every_sync.clone()).await?.more {}
    /// system.remove_type(&"sync".parse().expect("a type name")).await?;
    /// # Ok(()) }
    /// ```
    pub async fn bulk_delete_actors(&self, selection: ActorSelection) -> Result<BulkResult, OpError> {
        self.bulk_delete_for(selection, BULK_TIME).await
    }

    /// Deletes the actors of `selection` for at most `time`.
    pub(crate) async fn bulk_delete_for(
        &self,
        selection: ActorSelection,
        time: Duration,
    ) -> Result<BulkResult, OpError> {
        let stop = tokio::time::Instant::now() + time;
        let (addresses, more) = match checked_selection(selection)? {
            ActorSelection::Addresses(addresses) => (addresses, false),
            ActorSelection::Matching(filter) => {
                let page = self.inner.store.list(&filter, None, BULK_LIMIT).await?;
                (page.items, page.next.is_some())
            }
        };
        let mut affected = 0;
        for address in &addresses {
            // Each call deletes at least one, so that repeating it comes to an end.
            if affected > 0 && tokio::time::Instant::now() >= stop {
                return Ok(BulkResult { affected, more: true });
            }
            match self.delete_actor(address).await {
                Ok(DeleteResult::Deleted { .. }) => affected += 1,
                Ok(_) => {}
                Err(OpError::Store(source)) => {
                    return Err(OpError::DeleteStopped { address: address.clone(), deleted: affected, source });
                }
                Err(e) => return Err(e),
            }
        }
        Ok(BulkResult { affected, more })
    }

    /// Gives outcome `purged` to every pending message of `address` except one being handled, and keeps the instance
    /// (`POST /actors/{type}/{key}/mailbox/purge`). `None` when the instance is absent.
    pub async fn purge_mailbox(&self, address: &ActorAddress) -> Result<Option<u64>, OpError> {
        Ok(self.inner.store.purge(address).await?)
    }

    /// The pending messages that `filter` takes, or those of the actors under a prefix (`GET /messages`): in the order
    /// of address, delivery time and sequence, or with [`MessageFilter::overdue`] the first message of each actor that
    /// is due while nobody runs it, the longest overdue first. Read each page with the same filter. With a filter by
    /// type, or by correlation id among the overdue ones, a page may hold fewer messages than `limit`, or none, while it
    /// has a `next`: read on until `next` is `None`. A filter beyond its bounds, and a cursor of the other order, are [`OpError::Invalid`].
    ///
    /// ```no_run
    /// # async fn example(system: cicada::ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
    /// use cicada::MessageFilter;
    ///
    /// let waiting = system.list_pending("order/", None, 100).await?;
    /// let longest_overdue = system.list_pending(MessageFilter::prefix("order/").overdue(), None, 10).await?;
    /// # let _ = (waiting, longest_overdue);
    /// # Ok(()) }
    /// ```
    pub async fn list_pending(
        &self,
        filter: impl Into<MessageFilter>,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> Result<Page<Message>, OpError> {
        let filter = filter.into();
        filter.check().map_err(OpError::Invalid)?;
        Ok(self.inner.store.list_pending(&filter, cursor, limit).await?)
    }

    /// Status of a message (`GET /messages/{id}`): pending, running or finished; `None` when unknown or expired.
    pub async fn status(&self, id: &MessageId) -> Result<Option<MessageStatus>, OpError> {
        Ok(self.inner.store.status(id).await?)
    }

    /// The messages sent by the turn that handled `id`, one level down: pending ones and retained outcomes, in message-id
    /// order (`GET /messages/{id}/caused`). `None` when `id` itself is unknown or past retention.
    pub async fn caused_by(
        &self,
        id: &MessageId,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> Result<Option<Page<MessageStatus>>, OpError> {
        if self.inner.store.status(id).await?.is_none() {
            return Ok(None);
        }
        Ok(Some(self.inner.store.caused_by(id, cursor, limit).await?))
    }

    /// The retained outcome of a message.
    pub async fn outcome(&self, id: &MessageId) -> Result<Option<OutcomeRecord>, OpError> {
        Ok(match self.inner.store.status(id).await? {
            Some(MessageStatus::Finished(outcome)) => Some(outcome),
            _ => None,
        })
    }

    /// Admin cancel of a pending message (`POST /messages/{id}/cancel`).
    pub async fn cancel(&self, id: &MessageId) -> Result<CancelResult, OpError> {
        Ok(self.inner.store.cancel(id).await?)
    }

    /// Makes a pending, not running message due at store now with a new `seq` (`POST /messages/{id}/deliver-now`) and
    /// wakes the dispatch loop.
    pub async fn deliver_now(&self, id: &MessageId) -> Result<DeliverNowResult, OpError> {
        let result = self.inner.store.deliver_now(id).await?;
        if matches!(result, DeliverNowResult::Delivered(_)) {
            self.wake_up();
        }
        Ok(result)
    }

    /// Sends a message that ended `failed` or `cancelled` again (`POST /messages/{id}/retry`): a new message with a new
    /// id and `caused_by` the original, otherwise equal in target, sender, type, payload, correlation id, headers,
    /// retry and retention. A retry is not idempotent: every call sends another message. It marks the original as
    /// retried, so that [`Self::bulk_retry`] with a filter skips it. A target that is gone is
    /// [`RetryResult::NoSuchInstance`], or is created when its type has a first state ([`Actor::create_on_send`]). A
    /// stored payload nested deeper than [`MAX_DEPTH`](super::limits::MAX_DEPTH) is not sent again:
    /// [`RetryResult::TooDeep`].
    pub async fn retry_message(&self, id: &MessageId) -> Result<RetryResult, OpError> {
        let not_retryable = |state: &str| Ok(RetryResult::NotRetryable { state: state.to_owned() });
        let original = match self.inner.store.status(id).await? {
            None => return Ok(RetryResult::NotFound),
            Some(MessageStatus::Pending(_)) => return not_retryable("pending"),
            Some(MessageStatus::Running { .. }) => return not_retryable("running"),
            Some(MessageStatus::Finished(o)) => match o.status {
                OutcomeStatus::Failed | OutcomeStatus::Cancelled => o.envelope,
                status => return not_retryable(status.wire_name()),
            },
        };
        Ok(self.send_copy(original, RetryUnless::Never).await?.unwrap_or(RetryResult::NotFound))
    }

    /// As [`Self::retry_message`], for the message `id` of `actor` and of no other: any other is
    /// [`RetryResult::NotFound`]. It sends a purged one again too. `None` when `once` and a retry has sent a copy of it
    /// already, whether it was dismissed or not. For the crates of Cicada, and no part of the API.
    #[doc(hidden)]
    pub async fn retry_ended(
        &self,
        actor: &ActorAddress,
        id: &MessageId,
        once: bool,
    ) -> Result<Option<RetryResult>, OpError> {
        let unless = if once { RetryUnless::Retried } else { RetryUnless::Never };
        match self.outcome(id).await? {
            Some(o) if o.actor == *actor && o.envelope.to == *actor && o.status != OutcomeStatus::Done => {
                self.send_copy(o.envelope, unless).await
            }
            _ => Ok(Some(RetryResult::NotFound)),
        }
    }

    /// Sends the copy of a finished message and marks its outcome as retried; `None` when it has a mark that `unless`
    /// names, or is gone.
    async fn send_copy(&self, original: Message, unless: RetryUnless) -> Result<Option<RetryResult>, OpError> {
        if let Err(why) = limits::check_depth("payload", &original.payload) {
            return Ok(Some(RetryResult::TooDeep(why)));
        }
        let to = original.to.clone();
        let copy = OutgoingMessage {
            from: original.from,
            correlation_id: original.correlation_id,
            headers: original.headers,
            retry: original.retry,
            retention: original.retention,
            caused_by: Some(original.id.clone()),
            ..OutgoingMessage::new(original.to, original.message_type, original.payload)
        };
        Ok(match self.inner.store.enqueue_retry(&original.id, copy, unless).await? {
            Some(EnqueueResult::Enqueued(message)) => {
                self.wake_up();
                Some(RetryResult::Accepted(message))
            }
            Some(EnqueueResult::NoSuchInstance) => Some(RetryResult::NoSuchInstance(to)),
            Some(EnqueueResult::Duplicate(id)) => {
                return Err(OpError::Store(StoreError::Corrupt(format!("the new message id {id} is already in use"))));
            }
            None => None,
        })
    }

    /// Cancels at most [`BULK_LIMIT`] messages (`POST /messages/bulk-cancel`), each as [`Self::cancel`] does; ones that
    /// are not pending are skipped and not counted. Not one transaction: a store failure half way reports it as an
    /// error, with the work done so far kept. Paging is the listing's keyset, not a snapshot.
    pub async fn bulk_cancel(&self, selection: BulkSelection) -> Result<BulkResult, OpError> {
        match selection {
            BulkSelection::Ids(ids) => {
                check_bulk_ids(&ids)?;
                let mut affected = 0;
                for id in &ids {
                    if matches!(self.cancel(id).await?, CancelResult::Cancelled(_)) {
                        affected += 1;
                    }
                }
                Ok(BulkResult { affected, more: false })
            }
            BulkSelection::Filter { prefix, message_type } => {
                let mut affected = 0;
                let mut cursor = None;
                loop {
                    let page = self.list_pending(&prefix, cursor.as_ref(), BULK_LIMIT).await?;
                    for message in page.items.iter().filter(|m| of_type(&message_type, &m.message_type)) {
                        if affected < BULK_LIMIT as u64 {
                            if matches!(self.cancel(&message.id).await?, CancelResult::Cancelled(_)) {
                                affected += 1;
                            }
                        } else if matches!(self.inner.store.status(&message.id).await?, Some(MessageStatus::Pending(_)))
                        {
                            return Ok(BulkResult { affected, more: true });
                        }
                    }
                    match page.next {
                        Some(next) => cursor = Some(next),
                        None => return Ok(BulkResult { affected, more: false }),
                    }
                }
            }
        }
    }

    /// Retries at most [`BULK_LIMIT`] messages (`POST /messages/bulk-retry`), each as [`Self::retry_message`] does;
    /// ones that are not eligible, also one whose payload is too deep, are skipped and not counted. With a query it
    /// takes the open failures only: sending the copy marks the outcome in the same transaction, for as long as the
    /// outcome is kept and whatever becomes of the copy. So calling again until `more` is false, or two calls at once,
    /// do not send a message twice; a copy that fails again is a failure of its own, which the next call retries,
    /// unless the query has an [`until`](OutcomesQuery::until) before it failed. With a query it also stops after
    /// [`BULK_TIME`], once it has sent one, with `more` when one more matches; by ids it does not, as a repeat sends
    /// those again. Not one transaction: a store failure half way reports it as an error, with the work done so far
    /// kept.
    ///
    /// ```no_run
    /// # async fn example(system: cicada::ActorSystem, looked_at: cicada::time::Timestamp) -> Result<(), cicada::OpError> {
    /// use cicada::OutcomesQuery;
    /// use cicada::runtime::FailureSelection;
    /// use cicada::store::OutcomeStatus;
    ///
    /// let refused = OutcomesQuery::new().prefix("order/").error_contains("connection refused").until(looked_at);
    /// // What the retry takes.
    /// let page = system.outcomes(&refused.clone().status(OutcomeStatus::Failed).handled(false)).await?;
    /// let retried = system.bulk_retry(FailureSelection::Matching(refused)).await?;
    /// println!("{} retried, more: {}", retried.affected, retried.more);
    /// # let _ = page;
    /// # Ok(()) }
    /// ```
    pub async fn bulk_retry(&self, selection: FailureSelection) -> Result<BulkResult, OpError> {
        match selection {
            FailureSelection::Ids(ids) => {
                check_bulk_ids(&ids)?;
                let mut affected = 0;
                for id in &ids {
                    if matches!(self.retry_message(id).await?, RetryResult::Accepted(_)) {
                        affected += 1;
                    }
                }
                Ok(BulkResult { affected, more: false })
            }
            FailureSelection::Matching(query) => self.bulk_retry_for(query, BULK_TIME).await,
        }
    }

    /// Retries the open failures of `query` for at most `time`.
    pub(crate) async fn bulk_retry_for(&self, query: OutcomesQuery, time: Duration) -> Result<BulkResult, OpError> {
        let stop = tokio::time::Instant::now() + time;
        let mut affected = 0;
        let mut query = open_failures(query)?;
        loop {
            let page = self.outcomes(&query).await?;
            for outcome in page.items {
                // Each call sends at least one, so that repeating it comes to an end.
                if affected == BULK_LIMIT as u64 || (affected > 0 && tokio::time::Instant::now() >= stop) {
                    return Ok(BulkResult { affected, more: true });
                }
                if let Some(RetryResult::Accepted(_)) = self.send_copy(outcome.envelope, RetryUnless::Handled).await? {
                    affected += 1;
                }
            }
            query.cursor = page.next;
            if query.cursor.is_none() {
                return Ok(BulkResult { affected, more: false });
            }
        }
    }

    /// Dismisses at most [`BULK_LIMIT`] failed messages (`POST /messages/bulk-dismiss`): it marks them as seen, for
    /// failures that nobody will retry. A dismissed one is no open failure any more, so a query of [`Self::bulk_retry`]
    /// skips it; a retry by its id still sends it. Nothing is deleted: the outcome stays until its retention removes
    /// it, and its id still catches duplicates. By ids it also dismisses one that was retried, and with a query only
    /// open failures; a message that did not fail, is unknown or was dismissed before is skipped and not counted. There
    /// is no undo.
    ///
    /// Not one transaction with a query: a store failure half way reports it as an error, with the work done so far
    /// kept. A retry and a dismissal of one message at the same moment can both apply: it is sent, and has both marks.
    pub async fn bulk_dismiss(&self, selection: FailureSelection) -> Result<BulkResult, OpError> {
        let query = match selection {
            FailureSelection::Ids(ids) => {
                check_bulk_ids(&ids)?;
                return Ok(BulkResult { affected: self.inner.store.dismiss(&ids).await?, more: false });
            }
            FailureSelection::Matching(query) => query,
        };
        let mut query = open_failures(query)?;
        let mut affected = 0;
        loop {
            let page = self.outcomes(&query).await?;
            let mut ids: Vec<MessageId> = page.items.into_iter().map(|o| o.message_id).collect();
            let more = ids.len() > BULK_LIMIT - affected;
            ids.truncate(BULK_LIMIT - affected);
            if !ids.is_empty() {
                affected += self.inner.store.dismiss(&ids).await? as usize;
            }
            query.cursor = page.next;
            if more || query.cursor.is_none() {
                return Ok(BulkResult { affected: affected as u64, more });
            }
        }
    }

    /// Finished messages with envelope and error (`GET /outcomes`): one page of those `query` takes, the oldest first
    /// unless it says [`newest_first`](OutcomesQuery::newest_first). A query with an address and a prefix, and a filter
    /// beyond its bounds, are [`OpError::Invalid`]. With a filter that has no index, such as a message type, a page may
    /// hold fewer outcomes than its limit, or none, while it has a `next`: read on until `next` is `None`.
    ///
    /// ```no_run
    /// # async fn example(system: cicada::ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
    /// use cicada::{ActorAddress, OutcomesQuery};
    ///
    /// let last_ten = OutcomesQuery::new().address(&ActorAddress::parse("order/7")?).newest_first().limit(10);
    /// let page = system.outcomes(&last_ten).await?;
    /// if let Some(next) = page.next {
    ///     let ten_before = system.outcomes(&last_ten.after(next)).await?;
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn outcomes(&self, query: &OutcomesQuery) -> Result<Page<OutcomeRecord>, OpError> {
        query.check().map_err(OpError::Invalid)?;
        Ok(self.inner.store.outcomes(query).await?)
    }

    /// The number of actors, running turns, pending messages and visible failed outcomes under `prefix`, and the
    /// delivery time of the oldest due message, in total and per type (`GET /stats?prefix=`). A type that is no longer
    /// registered is counted too, as long as it has failures. The cost grows with the number of rows under the prefix.
    pub async fn stats(&self, prefix: &str) -> Result<StoreStats, OpError> {
        Ok(self.inner.store.stats(prefix).await?)
    }

    /// All registered types with their contracts (`GET /types`), ordered by name.
    pub async fn types(&self) -> Result<Vec<RegisteredType>, OpError> {
        let defs = self.inner.store.list_types().await?;
        let mut types = defs.into_iter().map(|d| self.inner.resolver.registered(d)).collect::<Result<Vec<_>, _>>()?;
        types.sort_by(|a, b| a.name().cmp(b.name()));
        Ok(types)
    }

    /// Whether this system was built with [`ActorSystemBuilder::replace_contracts`]: `GET /types` tells workers so.
    pub fn replaces_contracts(&self) -> bool {
        self.inner.replace_contracts
    }

    /// Registers `contract` without hosting its type (`PUT /types/{name}`): for a worker or a peer that runs the type
    /// elsewhere, so that this system's HTTP door can accept its creates and sends. Works on any system, started or
    /// not; it neither initializes the node nor adds a hosted type, a node row or a change hint.
    ///
    /// Checks the contract first ([`RegisterContractResult::InvalidContract`], before any write): the state and each
    /// message schema is an object or a boolean, at most [`MAX_SCHEMA_DEPTH`](super::limits::MAX_SCHEMA_DEPTH) deep,
    /// with no NUL character, each message name obeys the send limits, and a first state (ADR 0118) can be stored.
    /// Schemas are not compiled, so the first state is not checked against its schema. Then it computes the hash from
    /// the name, the versions, the schemas and the first state, ignoring a hash `contract` carries (as one made by
    /// [`Contract::of`] does), and registers it atomically. An equal hash answers the stored contract, with the
    /// descriptions it was first registered with. A different hash with a higher version or base version, and none
    /// lower, replaces the registration ([`RegisterContractResult::Replaced`], ADR 0100); any other different hash
    /// answers [`RegisterContractResult::Conflict`] and changes nothing. On a system with
    /// [`ActorSystemBuilder::replace_contracts`] such a hash replaces the registration too, with a warning, unless the
    /// system hosts the type with another contract than `contract` (ADR 0114).
    pub async fn register_contract(&self, contract: &Contract) -> Result<RegisterContractResult, OpError> {
        if let Err(why) = limits::check_contract(contract) {
            return Ok(RegisterContractResult::InvalidContract(why));
        }
        let contract = contract.clone().versioned(contract.version(), contract.base_version());
        let Inner { store, resolver, hosted, replace_contracts, .. } = &*self.inner;
        // A type of this node that `contract` would take from its handler.
        let taken = hosted
            .iter()
            .filter_map(|h| h.contract())
            .any(|own| own.type_name() == contract.type_name() && own.hash() != contract.hash());
        let def = contract.to_type_def();
        let result =
            if *replace_contracts && !taken { store.register_over(def).await? } else { store.register(def).await? };
        Ok(match result {
            RegisterResult::Registered(stored) => RegisterContractResult::Registered(resolver.registered(stored)?),
            RegisterResult::Replaced { previous, registered } => {
                log_registered_over(&previous, &registered);
                RegisterContractResult::Replaced {
                    registered: resolver.registered(registered)?,
                    previous: resolver.registered(previous)?,
                }
            }
            RegisterResult::Conflict { existing, reason } => RegisterContractResult::Conflict {
                existing: resolver.registered(existing)?,
                requested_hash: contract.hash().to_owned(),
                reason: if *replace_contracts {
                    format!(
                        "This node hosts type {} with another contract: start the node again with the code of the \
                         worker, or give one of the two types a new name",
                        contract.type_name()
                    )
                } else {
                    reason
                },
            },
        })
    }

    /// Removes the registration of the type `name` (`DELETE /types/{name}`), unless actors of the type exist. A node that
    /// still hosts the type registers it again at its next start.
    pub async fn remove_type(&self, name: &TypeName) -> Result<RemoveTypeResult, OpError> {
        Ok(self.inner.store.remove_type(name).await?)
    }

    /// Pauses the type `name` (`POST /types/{name}/pause`, ADR 0140): no new turn of any actor of it is claimed, by a
    /// node or by a worker, also of an actor created later. Messages still queue up and a running turn finishes. It
    /// leaves the pause of each actor ([`Self::pause_mailbox`]) as it is, a new version of the contract keeps it, and
    /// [`Self::remove_type`] ends it. False when the type is not registered.
    ///
    /// Once it returns, no turn of the type starts: it waits for the claims under way, whose turns are then in
    /// [`Self::list_running_turns`]. When one of them hangs, it fails after 5 seconds with
    /// [`StoreError::Unavailable`](crate::store::StoreError::Unavailable), whose cause is a
    /// [`ClaimUnderWay`](crate::store::ClaimUnderWay): the type is paused, but that turn may still start. Pause it again
    /// to wait again.
    ///
    /// ```no_run
    /// # async fn example(system: cicada::ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
    /// let sync = "sync".parse()?;
    /// assert!(system.pause_type(&sync).await?, "no such type");
    /// assert!(system.paused_types().await?.contains(&sync));
    /// system.resume_type(&sync).await?;
    /// # Ok(()) }
    /// ```
    pub async fn pause_type(&self, name: &TypeName) -> Result<bool, OpError> {
        Ok(self.inner.store.set_type_paused(name, true).await?)
    }

    /// Resumes the type `name` (`POST /types/{name}/resume`) and wakes the dispatch loop. An actor that was paused by
    /// itself stays paused. False when the type is not registered.
    pub async fn resume_type(&self, name: &TypeName) -> Result<bool, OpError> {
        let found = self.inner.store.set_type_paused(name, false).await?;
        if found {
            self.wake_up();
        }
        Ok(found)
    }

    /// The names of the registered types that are paused ([`Self::pause_type`]), in order.
    pub async fn paused_types(&self) -> Result<BTreeSet<TypeName>, OpError> {
        Ok(self.inner.store.paused_types().await?)
    }

    /// Every node in the node table (`GET /nodes`), by id, with its status from store time and its running turns.
    /// For observability, including node-down alerts. The node table grants no authority to claim, move or fence
    /// actors; leases decide who runs what.
    pub async fn nodes(&self) -> Result<Vec<NodeInfo>, OpError> {
        let records = self.inner.store.list_nodes().await?;
        let now = self.inner.store.now().await?;
        let mut turns: HashMap<NodeId, Vec<RunningTurn>> = HashMap::new();
        for turn in self.all_running_turns(None).await? {
            turns.entry(turn.node.clone()).or_default().push(turn);
        }
        Ok(records
            .into_iter()
            .map(|r| {
                let status = health(r.last_seen, now);
                let running_turns = turns.remove(&r.id).unwrap_or_default();
                NodeInfo {
                    id: r.id,
                    hosted: r.hosted,
                    started_at: r.started_at,
                    last_seen: r.last_seen,
                    hostname: r.hostname,
                    cicada_version: r.cicada_version,
                    label: r.label,
                    settings: r.settings,
                    status,
                    running_turns,
                }
            })
            .collect())
    }

    /// Every worker in the worker table (`GET /workers`, ADR 0084), by id: each owner of an accepted lease request seen
    /// in the last day or still holding a lease, with its types, its status from store time and its count of running
    /// turns. For display only: nothing reads the worker table to decide who runs what; leases do. A serving system
    /// records a worker at most once per 10 s, and a worker never says it stopped: its row turns suspect, then dead,
    /// and goes a day after it was last seen.
    pub async fn workers(&self) -> Result<Vec<WorkerInfo>, OpError> {
        let records = self.inner.store.list_workers().await?;
        let now = self.inner.store.now().await?;
        let mut turns: HashMap<NodeId, usize> = HashMap::new();
        for turn in self.all_running_turns(None).await? {
            *turns.entry(turn.node).or_default() += 1;
        }
        Ok(records
            .into_iter()
            .map(|r| {
                let running_turns = turns.get(&r.id).copied().unwrap_or(0);
                worker_info(r, now, running_turns)
            })
            .collect())
    }

    /// One worker of [`Self::workers`] with its running turns (`GET /workers/{worker}`), or `None`.
    pub async fn worker(&self, id: &NodeId) -> Result<Option<WorkerDetail>, OpError> {
        let Some(record) = self.inner.store.list_workers().await?.into_iter().find(|r| &r.id == id) else {
            return Ok(None);
        };
        let now = self.inner.store.now().await?;
        let turns = self.all_running_turns(Some(id)).await?;
        Ok(Some(WorkerDetail { worker: worker_info(record, now, turns.len()), turns }))
    }

    /// One node as [`Self::nodes`] reports it (`GET /nodes/{node}`), or `None`.
    pub async fn node(&self, id: &NodeId) -> Result<Option<NodeInfo>, OpError> {
        Ok(self.nodes().await?.into_iter().find(|n| &n.id == id))
    }

    async fn all_running_turns(&self, node: Option<&NodeId>) -> Result<Vec<RunningTurn>, OpError> {
        let mut turns = Vec::new();
        let mut cursor = None;
        loop {
            let page = self.inner.store.running_turns(node, "", cursor.as_ref(), PAGE_OF_TURNS).await?;
            turns.extend(page.items);
            match page.next {
                Some(next) => cursor = Some(next),
                None => return Ok(turns),
            }
        }
    }

    /// The turns running now, with a valid lease, of `node` or of any node, under the address `prefix` (`GET
    /// /turns?node=&prefix=`), in address order. A snapshot of running work, approximate by nature.
    pub async fn list_running_turns(
        &self,
        node: Option<&NodeId>,
        prefix: &str,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> Result<Page<RunningTurn>, OpError> {
        Ok(self.inner.store.running_turns(node, prefix, cursor, limit).await?)
    }

    /// The turn running now on `address` (`GET /actors/{type}/{key}/turn`), or `None`.
    pub async fn running_turn(&self, address: &ActorAddress) -> Result<Option<RunningTurn>, OpError> {
        Ok(self.inner.store.running_turn(address).await?)
    }

    /// Asks the node running the turn on `address` to cancel it (`POST /actors/{type}/{key}/turn/cancel`); it does so
    /// within one heartbeat. False when no turn is running. A turn that ends first is not affected.
    pub async fn cancel_turn(&self, address: &ActorAddress) -> Result<bool, OpError> {
        Ok(self.inner.store.request_cancel(address).await?)
    }

    /// The store's time: the one clock of every node (S9).
    pub async fn now(&self) -> Result<Timestamp, OpError> {
        Ok(self.inner.store.now().await?)
    }

    /// The earliest store time at which an instance of a type this node hosts may become claimable by this node: the
    /// delivery time of the head of its mailbox, or the end of its lease when that is later. `None` when no message is
    /// pending. Paused instances, instances of a paused type ([`Self::pause_type`]), instances pinned to another owner
    /// than [`NodeConfig::node_id`], and instances of a type registered with another contract than this node's (one a
    /// newer version replaced, ADR 0100) do not count.
    pub async fn next_due_at(&self) -> Result<Option<Timestamp>, OpError> {
        let types: BTreeMap<TypeName, String> = self
            .inner
            .hosted
            .iter()
            .filter_map(|h| h.contract().map(|c| (c.type_name().clone(), c.hash().to_owned())))
            .collect();
        if types.is_empty() {
            return Ok(None);
        }
        Ok(self.inner.store.next_due_at(&types, &self.inner.config.node_id).await?)
    }

    /// True when the node is running (or usable) and the store is reachable (`GET /health`).
    pub async fn health(&self) -> bool {
        !matches!(self.state(), NodeState::Stopping | NodeState::Stopped) && self.inner.store.now().await.is_ok()
    }

    // ---- typed conveniences ----

    /// Creates `r` with `initial_state`: `true` when it was created, `false` when it existed and was left untouched. A
    /// refusal is an error. [`Self::create_actor`] is the call with every answer as a value.
    pub async fn create<R: ActorRef, S: serde::Serialize + ?Sized>(
        &self,
        r: &R,
        initial_state: &S,
    ) -> Result<bool, ActorApiError> {
        self.calls().create(r, initial_state).await
    }

    /// [`Self::create`] with `options`, such as a pin or labels; see [`Self::create_actor_with`].
    pub async fn create_with<R: ActorRef, S: serde::Serialize + ?Sized>(
        &self,
        r: &R,
        initial_state: &S,
        options: CreateOptions,
    ) -> Result<bool, ActorApiError> {
        self.calls().create_with(r, initial_state, options).await
    }

    /// Sends `msg` to `to`, due now; the compiler checks that `to` accepts it.
    ///
    /// A refusal is an error whose text names the actor, and what to do where there is a cure, so `?` is enough. An actor
    /// that does not exist is [`ActorApiError::NoSuchInstance`], unless its type has a first state
    /// ([`Actor::create_on_send`](crate::Actor::create_on_send)): then the message creates it. A type that no node has
    /// registered is [`ActorApiError::NoSuchType`], and a message that the registered type does not take is
    /// [`ActorApiError::Invalid`]. [`Self::send_message`] is the call with a variant for each refusal.
    pub async fn send<R: ActorRef>(&self, to: &R, msg: impl Into<R::Message>) -> Result<SendReceipt, ActorApiError> {
        self.calls().send(to, msg).await
    }

    /// [`Self::send`] with `options`. A repeated id ([`SendOptions::id`]) is a receipt with
    /// [`duplicate`](SendReceipt::duplicate) set.
    pub async fn send_with<R: ActorRef>(
        &self,
        to: &R,
        msg: impl Into<R::Message>,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        self.calls().send_with(to, msg, options).await
    }

    /// Sends a message of any family to a raw address; the refusals are those of [`Self::send`].
    pub async fn send_to<M: MessageFamily>(
        &self,
        to: &ActorAddress,
        msg: &M,
        options: SendOptions,
    ) -> Result<SendReceipt, ActorApiError> {
        let encoded = message::encode(msg).map_err(|e| refused_message(to, &e.to_string()))?;
        ActorCalls::send_message(self, to, &encoded.message_type, encoded.payload, options).await
    }

    fn calls(&self) -> &dyn ActorCalls {
        self
    }

    // ---- waits ----

    /// Sends `msg` to `to`, due now, and waits until it has ended: [`Self::send`], then [`Self::wait_outcome`]. A
    /// failed message is an `Ok` too, with its reason in [`OutcomeRecord::error`].
    ///
    /// `timeout` covers the send and the wait. When it passes, this is [`ActorApiError::TimedOut`]: the message may still
    /// be accepted and may still run, so calling this again would send a second one. The text names the message's id. To
    /// wait on, or to repeat a send without a second message, use [`Self::send_with`] with an id of your own
    /// ([`SendOptions::id`]) and then [`Self::wait_outcome`].
    ///
    /// A send that is refused is an error, such as [`ActorApiError::NoSuchInstance`]. A send that finds the
    /// store unavailable is not tried again: it is [`ActorApiError::Unavailable`], the message may have been accepted, and
    /// the text names its id.
    ///
    /// Something has to run the turns: a started node, or in a test `advance_time_by` of `TestActors` beside this
    /// call.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use cicada::testing::TestActors;
    /// use std::time::Duration;
    /// use cicada::store::OutcomeStatus;
    /// # #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)] struct Counter { id: String }
    /// # impl ActorRef for Counter { const TYPE: &'static str = "counter"; type Message = CounterMsg; }
    /// # #[derive(Debug, serde::Serialize, serde::Deserialize, JsonSchema)] #[serde(tag = "type")]
    /// # enum CounterMsg { Add { amount: i64 } }
    /// # #[derive(Default, serde::Serialize, serde::Deserialize, JsonSchema)] struct CounterState { total: i64 }
    /// # struct CounterActor;
    /// # impl Actor for CounterActor {
    /// #     type Ref = Counter; type State = CounterState;
    /// #     async fn handle(&self, turn: &mut Turn<Self>, msg: CounterMsg) -> HandlerResult {
    /// #         let CounterMsg::Add { amount } = msg;
    /// #         turn.state_mut().total += amount;
    /// #         Ok(())
    /// #     }
    /// # }
    /// # #[tokio::main(flavor = "current_thread", start_paused = true)]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let test = TestActors::builder().with(|node| node.host(CounterActor)).build().await?;
    /// # let system = test.system();
    /// let counter = Counter { id: "a".into() };
    /// system.create(&counter, &CounterState::default()).await?;
    /// # let example = async {
    /// let outcome = system.send_and_wait(&counter, CounterMsg::Add { amount: 5 }, Duration::from_secs(5)).await?;
    /// assert_eq!(outcome.status, OutcomeStatus::Done);
    /// let fits = |s: CounterState| (s.total >= 5).then_some(s.total);
    /// let total = system.wait_state(&counter, Duration::from_secs(5), fits).await?;
    /// assert_eq!(total, 5);
    /// # Ok::<_, cicada::ActorApiError>(()) };
    /// # tokio::join!(example, test.advance_time_by(Duration::from_secs(1))).0?;
    /// # Ok(()) }
    /// ```
    pub async fn send_and_wait<R: ActorRef>(
        &self,
        to: &R,
        msg: impl Into<R::Message>,
        timeout: Duration,
    ) -> Result<OutcomeRecord, ActorApiError> {
        let wait = Wait::new(timeout);
        let id = wait.send(self, to, msg).await?;
        self.outcome_within(wait, &id).await?.ok_or_else(|| wait::no_record(&id))
    }

    /// Waits until the message `id` has ended and returns how: done, failed with its reason, cancelled or purged. At
    /// once when it has ended already. A failed attempt that will be tried again is no end.
    ///
    /// `None` says that there is no record, so waiting on has no use: the message ended and its record was removed, as
    /// with [`Retention::REMOVE_ON_DONE`](crate::retention::Retention::REMOVE_ON_DONE), or the id is unknown.
    ///
    /// [`ActorApiError::TimedOut`] when `timeout` passes first; the text says where the message is. The wait only reads,
    /// so nothing changes and a later call waits again. It reads at once, then after 50 ms, doubles the pause up to 1 s,
    /// and reads once more when the time runs out; that read may take a second longer. While the store is unavailable it
    /// tries again; every other error ends the wait.
    pub async fn wait_outcome(
        &self,
        id: &MessageId,
        timeout: Duration,
    ) -> Result<Option<OutcomeRecord>, ActorApiError> {
        self.outcome_within(Wait::new(timeout), id).await
    }

    async fn outcome_within(&self, wait: Wait, id: &MessageId) -> Result<Option<OutcomeRecord>, ActorApiError> {
        let awaited = format!("message {id} had not ended");
        let read = || async move { Ok(self.status(id).await?) };
        wait.poll(awaited, read, |status| match status {
            None => ControlFlow::Break(None),
            Some(MessageStatus::Finished(outcome)) => ControlFlow::Break(Some(outcome)),
            Some(open) => {
                let running = matches!(open, MessageStatus::Running { .. });
                ControlFlow::Continue(wait::unfinished(running, open.envelope().last_error.as_deref()))
            }
        })
        .await
    }

    /// Reads the state of `r` until `until` gives a value, and returns that value. At once when the state fits already.
    ///
    /// An actor that does not exist, at the first read or a later one, is [`ActorApiError::NoSuchInstance`]: this does
    /// not wait for one to appear. A state that does not decode as `S` is [`ActorApiError::Fatal`].
    ///
    /// [`ActorApiError::TimedOut`] when `timeout` passes first. The reads and the timeout are those of
    /// [`Self::wait_outcome`]; a state that came and went between two reads is not seen.
    pub async fn wait_state<R: ActorRef, S: DeserializeOwned, T>(
        &self,
        r: &R,
        timeout: Duration,
        until: impl FnMut(S) -> Option<T>,
    ) -> Result<T, ActorApiError> {
        let address = r.address().map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        wait::wait_state(self, &address, timeout, until).await
    }
}

fn check_bulk_ids(ids: &[MessageId]) -> Result<(), OpError> {
    if ids.len() > BULK_LIMIT {
        return Err(OpError::Invalid(format!("At most {BULK_LIMIT} ids per call, got {}", ids.len())));
    }
    Ok(())
}

/// `selection` when it is within its bounds and selects something: an empty filter would take every actor.
fn checked_selection(selection: ActorSelection) -> Result<ActorSelection, OpError> {
    let invalid = |why: String| Err(OpError::Invalid(why));
    match selection {
        ActorSelection::Addresses(addresses) if addresses.is_empty() => {
            invalid("Give at least one address, or a filter".to_owned())
        }
        ActorSelection::Addresses(addresses) if addresses.len() > BULK_LIMIT => {
            invalid(format!("At most {BULK_LIMIT} addresses per call, got {}", addresses.len()))
        }
        ActorSelection::Matching(filter) if filter.prefix.is_empty() && filter.labels.is_empty() => {
            invalid("Give a prefix that is not empty, or a label: this filter would select every actor".to_owned())
        }
        ActorSelection::Matching(filter) => checked(filter).map(ActorSelection::Matching),
        addresses => Ok(addresses),
    }
}

/// The query of the open failures that `query` takes, from the oldest on, a whole bulk call at a time.
fn open_failures(query: OutcomesQuery) -> Result<OutcomesQuery, OpError> {
    if query.status.is_some_and(|status| status != OutcomeStatus::Failed) || query.handled == Some(true) {
        let why =
            "Only failures that were neither retried nor dismissed can be selected by a query; give the ids of others";
        return Err(OpError::Invalid(why.to_owned()));
    }
    let query = query.status(OutcomeStatus::Failed).handled(false).limit(BULK_LIMIT);
    Ok(OutcomesQuery { newest_first: false, cursor: None, ..query })
}

/// A worker of the list, from its row and the number of its running turns at store `now`.
fn worker_info(record: WorkerRecord, now: Timestamp, running_turns: usize) -> WorkerInfo {
    let status = if running_turns > 0 { NodeHealth::Alive } else { health(record.last_seen, now) };
    WorkerInfo {
        id: record.id,
        hosted: record.hosted,
        first_seen: record.first_seen,
        last_seen: record.last_seen,
        status,
        running_turns,
        about: record.about,
    }
}

/// Checks the bounds of a [`ActorSystem::lease_turns`] request before anything reads the store.
fn check_lease_request(owner: &NodeId, types: &BTreeMap<TypeName, String>, limit: usize) -> Result<(), OpError> {
    if !(1..=MAX_LEASE_BATCH).contains(&limit) {
        return Err(OpError::Invalid(format!("The limit must be between 1 and {MAX_LEASE_BATCH}, was {limit}")));
    }
    if types.is_empty() || types.len() > MAX_LEASE_TYPES {
        return Err(OpError::Invalid(format!(
            "Between 1 and {MAX_LEASE_TYPES} types must be selected, got {}",
            types.len()
        )));
    }
    let id = owner.as_str();
    if id.chars().count() > limits::MAX_ID_LENGTH {
        return Err(OpError::Invalid(format!("The owner must be at most {} characters long", limits::MAX_ID_LENGTH)));
    }
    if id.contains('\0') {
        return Err(OpError::Invalid("The owner must not contain a NUL character".to_owned()));
    }
    Ok(())
}

/// True when `actual` is the wanted message type, or none is wanted.
fn of_type(wanted: &Option<String>, actual: &str) -> bool {
    wanted.as_deref().is_none_or(|w| w == actual)
}

/// A repeated id: the same send again, or a different message that happens to reuse the id.
fn duplicate_of(existing: Option<Message>, to: &ActorAddress, message_type: &str) -> SendResult {
    match existing {
        Some(m) if &m.to != to || m.message_type != message_type => SendResult::IdConflict(m),
        other => SendResult::Duplicate(other),
    }
}

/// Claims on their way from the store to the caller. Claims still in the batch when it is dropped (the caller was gone
/// when they arrived) are released in the background, so their messages are claimable again at once.
struct ClaimBatch {
    store: Store,
    claims: Vec<Claim>,
}

impl ClaimBatch {
    /// Takes the claims out: the caller now owns their leases.
    fn take(&mut self) -> Vec<Claim> {
        std::mem::take(&mut self.claims)
    }
}

impl Drop for ClaimBatch {
    fn drop(&mut self) {
        let claims = std::mem::take(&mut self.claims);
        if claims.is_empty() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!("{} claims dropped outside a runtime; their leases expire", claims.len());
            return;
        };
        let store = self.store.clone();
        runtime.spawn(async move {
            for c in claims {
                tracing::info!("Releasing the claim of {} for {}: nobody takes it any more", c.actor, c.message.id);
                let _ = store.release(&c.actor, c.epoch).await;
            }
        });
    }
}

/// Counts a running turn for as long as it lives.
struct RunningGuard(Arc<AtomicUsize>);

impl RunningGuard {
    fn new(counter: Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        Self(counter)
    }
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn check<T: Send + Sync>() {}
    check::<ActorSystem>();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scenario: Lookup cannot provide a usable hostname.
    #[test]
    fn a_hostname_lookup_that_gives_no_usable_name_gives_none_and_a_usable_one_is_kept_as_given() {
        assert_eq!(usable_hostname::<()>(Err(())), Err("the lookup failed or gave no UTF-8 text"));
        assert_eq!(usable_hostname::<()>(Ok(String::new())), Err("it is blank"));
        assert_eq!(usable_hostname::<()>(Ok(" \t ".into())), Err("it is blank"));
        assert_eq!(usable_hostname::<()>(Ok("a\0b".into())), Err("it contains NUL"));
        assert_eq!(usable_hostname::<()>(Ok("é".repeat(201))), Err("it is longer than 200 characters"));
        assert_eq!(usable_hostname::<()>(Ok("é".repeat(200))), Ok("é".repeat(200)), "characters, not bytes");
        assert_eq!(usable_hostname::<()>(Ok(" web-1 ".into())), Ok(" web-1 ".into()), "not trimmed");
        // A reason never holds the value it rejects.
        for rejected in ["secret\0name".to_owned(), format!("secret{}", "x".repeat(200))] {
            assert!(!usable_hostname::<()>(Ok(rejected)).unwrap_err().contains("secret"));
        }
    }

    #[test]
    fn the_details_carry_the_core_version_the_label_and_the_settings() {
        let settings = ActorSystem::builder(Store::memory()).build().settings();
        let details = node_details(node_hostname(None), Some(" app 1.2 ".into()), settings.clone());
        assert_eq!(details.settings, Some(settings));
        assert_eq!(details.cicada_version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(details.label.as_deref(), Some(" app 1.2 "));
        assert!(details.hostname.as_ref().is_none_or(|h| usable_hostname::<()>(Ok(h.clone())).is_ok()));
        assert_eq!(node_hostname(Some(" runner-1 ")).as_deref(), Some(" runner-1 "), "an override, kept as given");
    }

    #[test]
    fn a_pool_below_the_concurrency_plus_4_warns_with_both_numbers_and_the_settings() {
        assert_eq!(pool_warning(None, 64, true, 0), None, "a store without a pool never warns");
        assert_eq!(pool_warning(None, usize::MAX, true, 0), None);
        assert_eq!(pool_warning(Some(68), 64, true, 0), None, "exactly the concurrency plus 4");
        assert_eq!(pool_warning(Some(u32::MAX), 64, true, 0), None);
        let warning = pool_warning(Some(67), 64, true, 0).expect("one connection short");
        for part in [
            "has 67 connections",
            "the 68 this node needs",
            "concurrency 64",
            "PostgresOptions::max_pool_size",
            "--store-pool-size",
            "CICADA_STORE_POOL_SIZE",
            "NodeConfig::concurrency",
        ] {
            assert!(warning.contains(part), "{part:?} in {warning:?}");
        }
        let huge = pool_warning(Some(u32::MAX), usize::MAX, true, 1).expect("no overflow");
        assert!(huge.contains(&format!("the {} this node needs", usize::MAX)), "{huge}");
    }

    /// Projections, decision 5: one connection per declared projection, also on a node that hosts no type.
    #[test]
    fn each_projection_needs_one_connection_more_and_a_node_without_types_needs_no_concurrency() {
        assert_eq!(pool_warning(Some(70), 64, true, 2), None);
        let warning = pool_warning(Some(69), 64, true, 2).expect("one connection short");
        assert!(warning.contains("the 70 this node needs (concurrency 64 + 4 + 2 projections)"), "{warning}");
        assert_eq!(pool_warning(Some(5), 64, false, 1), None, "no turns, so no concurrency");
        let warning = pool_warning(Some(4), 64, false, 1).expect("one connection short");
        assert!(warning.contains("the 5 this node needs (no hosted types: 4 + 1 projection)"), "{warning}");
    }
}
