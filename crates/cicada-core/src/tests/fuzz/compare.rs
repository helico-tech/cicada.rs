//! Runs one list of store operations on two backends, one operation at a time on one virtual clock, and compares every
//! answer and the final state.
//!
//! What a backend picks itself or words itself does not count as a difference:
//!
//! - `seq` and `epoch` are compared by rank within each backend (see [`Ranker`]). Epochs are ranked per instance, as
//!   only per instance is their order promised (S4).
//! - Errors are compared by kind.
//! - The reasons of `Rejected` and `Conflict` are not compared. They are explanations for people.
//! - Each backend pages with its own cursors, as cursors are opaque and contain `seq`.
//! - Which instances one claim takes among those that are due, and in which order, is free: S6 promises an order per
//!   instance only. The backends would then hold different leases, so a claim always asks for every due instance
//!   ([`ALL_DUE`]), or for none, and the claims are compared sorted by address.
//! - Because of that, the epochs of different instances can come in another order in each backend. An `epoch_delta`
//!   therefore moves by rank among the epochs a backend handed to the same address, not by value: `-1` is the epoch
//!   handed just before the claim's, `1` the one just after, and where there is none, a number never handed to that
//!   address. It reaches the same claim of the same instance in both backends, or no claim in both.
//!
//! Commits carry control effects on the addresses of the pool, and some restart one (a delete and a create of one
//! address), so that deletes meet creates, sends, watches and trees.
//!
//! A message is compared with its count of lost claims, so a claim of an actor whose lease ran out (a step past the
//! ttl, and no commit or release) is compared with the count it adds.
//!
//! The notifications of watches are not special: each backend writes them on its own, named after an event id that
//! the list gives (`e1`, `e2`, …), and they are compared with the mailboxes and outcomes they land in.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::address::{ActorAddress, TypeName};
use crate::retention::{Keep, Retention};
use crate::retry::{Backoff, RetryPolicy};
use crate::store::sqlite::{SqliteOptions, SqliteStore};
use crate::store::{
    ActorCreate, ActorFilter, ActorRecord, ActorSelection, Backend, CancelResult, Claim, CommitRequest, CommitResult,
    Control, ControlEffect, CreateResult, DeleteResult, DeliverNowResult, Delivery, EnqueueResult, Message,
    MessageFilter, MessageId, MessageStatus, NodeId, OutcomeRecord, OutcomeStatus, OutcomesQuery, OutgoingMessage,
    PageCursor, RegisterResult, RemoveTypeResult, RenewResult, ReplaceStateResult, RunningTurn, SetWatchResult,
    StateChange, StoreError, StoreResult, TurnOutcome, TypeDef,
};
use crate::testing::{InMemoryStore, VirtualClock};
use crate::time::{self, Timestamp};
use crate::watch::{FailureCause, Watch, WatchChange, WatchTarget};
use proptest::prelude::*;
use serde_json::{Value, json};
use tempfile::TempDir;

/// The type names operations choose from. The last is not registered at the start.
pub const TYPES: [&str; 3] = ["alpha", "beta", "ghost"];

/// The addresses operations choose from: few, so that conflicts are common. `_` is a wildcard in SQL `LIKE`, and two
/// keys differ only there. The last two start as a tree: `beta/1` a child of `beta/0`, `beta/2` a child of `beta/1`.
pub const ADDRESSES: [&str; 8] =
    ["alpha/0", "alpha/1", "alpha/a_b", "alpha/axb", "beta/0", "ghost/0", "beta/1", "beta/2"];

/// The targets of watches operations choose from: addresses (one that is never created), type prefixes, one that
/// ends inside a type name and so matches nothing (`alph`), and every type.
pub const TARGETS: [&str; 8] = ["alpha/0", "beta/1", "beta/2", "ghost/0", "alpha", "beta", "alph", "*"];

/// The prefixes operations choose from, including SQL wildcards.
pub const PREFIXES: [&str; 10] = ["", "alpha/", "alpha", "alpha/a_", "alpha/a", "b", "%", "alpha/%", "_", "zzz"];

/// How many message ids exist: enough that a list mostly sends new ones and sometimes repeats one.
pub const IDS: usize = 40;

/// The nodes operations choose from.
pub const NODES: [&str; 2] = ["n0", "n1"];

/// The cursors used to probe listings: well-formed, wrong and at the limits of the numbers.
pub const CURSORS: [&str; 11] = [
    "",
    "* beta/0",
    "x",
    "1",
    ":",
    "1:2",
    "-1:-1",
    "1:2:alpha/0",
    "99999999999999999999:1",
    "9223372036854775807:9223372036854775807",
    "253402300799999999:1:alpha/0",
];

/// How a message is due, relative to the store clock when the operation runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// Due now.
    Now,
    /// After a delay.
    After(Duration),
    /// At the instant this far ahead.
    AtAhead(Duration),
    /// At the instant this far back.
    AtBehind(Duration),
}

/// What a commit does to the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateOp {
    /// Left alone.
    Unchanged,
    /// Written, from the pool of [`STATES`].
    New(usize),
    /// Stopped.
    Stop,
}

/// How a commit ends the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// `done`.
    Done,
    /// `failed`.
    Failed,
    /// `cancelled`.
    Cancelled,
    /// Back to the mailbox.
    Rescheduled(Due),
}

/// A message to send.
#[derive(Debug, Clone)]
pub struct Send {
    /// Into [`ADDRESSES`].
    pub to: usize,
    /// The id: below [`IDS`].
    pub id: usize,
    /// When it is due.
    pub due: Due,
    /// Into [`PAYLOADS`].
    pub payload: usize,
    /// Into [`ADDRESSES`].
    pub from: Option<usize>,
    /// Counted back from the latest message sent (see [`Side::recent_id`]).
    pub caused_by: Option<usize>,
    /// Attach a retry policy.
    pub retry: bool,
    /// Into the pool of retention policies.
    pub retention: usize,
    /// Set a correlation id and a header.
    pub extras: bool,
}

/// A commit, addressed to one of the claims seen so far.
#[derive(Debug, Clone)]
pub struct Commit {
    /// Which claim, counted back from the latest.
    pub claim: usize,
    /// Moves the claim's epoch by rank among the epochs handed to its address, for a stale or a future one.
    pub epoch_delta: i64,
    /// Commit for another message than the claimed one; an id below [`IDS`].
    pub wrong_message: Option<usize>,
    /// How the message ends.
    pub end: End,
    /// What happens to the state.
    pub state: StateOp,
    /// Instances to create, as `(address, state, child, pin)`; the pin into [`NODES`].
    pub creates: Vec<(usize, usize, bool, Option<usize>)>,
    /// Messages to send.
    pub sends: Vec<Send>,
    /// The message that the first send sends again, counted back from the latest that failed: its failure is marked.
    pub repeats: Option<usize>,
    /// Messages to cancel, counted back from the latest message sent.
    pub cancels: Vec<usize>,
    /// Watches of the committing instance to set (`true`) or remove, as `(target, set)`; the target into [`TARGETS`].
    pub watches: Vec<(usize, bool)>,
    /// Control effects, as `(effect, address)`; the address into [`ADDRESSES`].
    pub controls: Vec<(ControlEffect, usize)>,
    /// A restart, as `(address, state, child, pin)`: a delete of the address and a create of it, as a supervisor writes
    /// it.
    pub restart: Option<(usize, usize, bool, Option<usize>)>,
}

/// One operation of a list. Indexes pick from the small pools above, so a shrunk list stays valid.
#[derive(Debug, Clone)]
#[allow(missing_docs)]
pub enum Op {
    /// Moves the clock; both backends see it.
    Advance(Duration),
    Now,
    Register {
        ty: usize,
        variant: u8,
    },
    RemoveType {
        ty: usize,
    },
    ListTypes,
    SetTypePaused {
        ty: usize,
        paused: bool,
    },
    Create {
        to: usize,
        state: usize,
        pin: Option<usize>,
    },
    Get {
        to: usize,
    },
    List {
        prefix: usize,
        paused: Option<bool>,
        limit: usize,
    },
    Children {
        to: usize,
        limit: usize,
    },
    Delete {
        to: usize,
    },
    ReplaceState {
        to: usize,
        state: usize,
        version: i64,
    },
    Watch {
        target: usize,
        watcher: usize,
    },
    Unwatch {
        target: usize,
        watcher: usize,
    },
    Watches {
        watcher: Option<usize>,
        target: Option<usize>,
        limit: usize,
    },
    Enqueue(Send),
    ClaimDue {
        types: Vec<usize>,
        node: usize,
        ttl: Duration,
        limit: usize,
    },
    Renew {
        claim: usize,
        epoch_delta: i64,
        ttl: Duration,
    },
    Release {
        claim: usize,
        epoch_delta: i64,
    },
    NextDueAt {
        types: Vec<usize>,
        node: usize,
    },
    Pending {
        to: usize,
        limit: usize,
    },
    ListPending {
        prefix: usize,
        /// One of [`pending_filter`].
        filter: usize,
        limit: usize,
    },
    DeliverNow {
        id: usize,
    },
    Cancel {
        id: usize,
    },
    SetPaused {
        to: usize,
        paused: bool,
    },
    SetPausedMany {
        prefix: usize,
        paused: bool,
        limit: usize,
    },
    Purge {
        to: usize,
    },
    /// Counted back from the latest message that failed.
    Dismiss {
        ids: Vec<usize>,
    },
    Status {
        id: usize,
    },
    Outcomes {
        newest_first: bool,
        status: Option<OutcomeStatus>,
        /// The one actor to list, in place of `prefix`.
        of: Option<usize>,
        prefix: usize,
        since_back: Option<Duration>,
        until_back: Option<Duration>,
        /// One of [`outcomes_filter`].
        filter: usize,
        limit: usize,
    },
    CausedBy {
        id: usize,
        limit: usize,
    },
    Stats {
        prefix: usize,
    },
    SweepExpired,
    RunningTurns {
        node: Option<usize>,
        prefix: usize,
        limit: usize,
    },
    RunningTurn {
        to: usize,
    },
    RequestCancel {
        to: usize,
    },
    Commit(Commit),
    /// One of the listings, started from a cursor of [`CURSORS`].
    ProbeCursor {
        listing: usize,
        cursor: usize,
        limit: usize,
    },
}

impl Op {
    /// The operation's name.
    pub fn name(&self) -> &'static str {
        match self {
            Op::Advance(_) => "advance",
            Op::Now => "now",
            Op::Register { .. } => "register",
            Op::RemoveType { .. } => "remove_type",
            Op::ListTypes => "list_types",
            Op::SetTypePaused { .. } => "set_type_paused",
            Op::Create { .. } => "create",
            Op::Get { .. } => "get",
            Op::List { .. } => "list",
            Op::Children { .. } => "children",
            Op::Delete { .. } => "delete",
            Op::ReplaceState { .. } => "replace_state",
            Op::Watch { .. } => "watch",
            Op::Unwatch { .. } => "unwatch",
            Op::Watches { .. } => "watches",
            Op::Enqueue(_) => "enqueue",
            Op::ClaimDue { .. } => "claim_due",
            Op::Renew { .. } => "renew",
            Op::Release { .. } => "release",
            Op::NextDueAt { .. } => "next_due_at",
            Op::Pending { .. } => "pending",
            Op::ListPending { .. } => "list_pending",
            Op::DeliverNow { .. } => "deliver_now",
            Op::Cancel { .. } => "cancel",
            Op::SetPaused { .. } => "set_paused",
            Op::SetPausedMany { .. } => "set_paused_many",
            Op::Purge { .. } => "purge",
            Op::Dismiss { .. } => "dismiss",
            Op::Status { .. } => "status",
            Op::Outcomes { .. } => "outcomes",
            Op::CausedBy { .. } => "caused_by",
            Op::Stats { .. } => "stats",
            Op::SweepExpired => "sweep_expired",
            Op::RunningTurns { .. } => "running_turns",
            Op::RunningTurn { .. } => "running_turn",
            Op::RequestCancel { .. } => "request_cancel",
            Op::Commit(_) => "commit",
            Op::ProbeCursor { .. } => "probe_cursor",
        }
    }

    /// The names of every operation the generator can produce.
    pub const ALL: [&'static str; 38] = [
        "advance",
        "now",
        "register",
        "remove_type",
        "list_types",
        "set_type_paused",
        "create",
        "get",
        "list",
        "children",
        "delete",
        "replace_state",
        "watch",
        "unwatch",
        "watches",
        "enqueue",
        "claim_due",
        "renew",
        "release",
        "next_due_at",
        "pending",
        "list_pending",
        "deliver_now",
        "cancel",
        "set_paused",
        "set_paused_many",
        "purge",
        "dismiss",
        "status",
        "outcomes",
        "caused_by",
        "stats",
        "sweep_expired",
        "running_turns",
        "running_turn",
        "request_cancel",
        "commit",
        "probe_cursor",
    ];
}

// ---- generators ----

fn address() -> impl Strategy<Value = usize> {
    0..ADDRESSES.len()
}

fn id() -> impl Strategy<Value = usize> {
    0..IDS
}

/// Counts back from the latest: usually something recent, sometimes anything.
fn recent() -> impl Strategy<Value = usize> {
    prop_oneof![6 => 0usize..4, 1 => 0usize..64]
}

fn target() -> impl Strategy<Value = usize> {
    0..TARGETS.len()
}

fn prefix() -> impl Strategy<Value = usize> {
    0..PREFIXES.len()
}

fn limit() -> impl Strategy<Value = usize> {
    prop_oneof![1 => Just(0usize), 3 => Just(1usize), 3 => Just(2usize), 1 => Just(100usize)]
}

/// The filter of a listing of messages or outcomes; every second one has none.
fn filter() -> impl Strategy<Value = usize> {
    prop_oneof![Just(0usize), 1..FILTERS]
}

/// How many filters [`pending_filter`] and [`outcomes_filter`] tell apart.
const FILTERS: usize = 9;

/// The rows a page looks at with a filter without an index: few, so that pages reach it.
const LOOK_AT: Option<usize> = Some(2);

fn pending_filter(prefix: &str, filter: usize) -> MessageFilter {
    let all = MessageFilter { look_at: LOOK_AT, ..MessageFilter::prefix(prefix) };
    match filter {
        1 => all.message_type("M"),
        2 => all.message_type("Failed"),
        3 => all.correlation_id("corr"),
        4 => all.correlation_id("corr").message_type("M"),
        5 | 6 => all.overdue(),
        7 => all.overdue().message_type("Failed"),
        8 => all.overdue().correlation_id("corr"),
        _ => all,
    }
}

fn outcomes_filter(all: OutcomesQuery, filter: usize) -> OutcomesQuery {
    let all = OutcomesQuery { look_at: LOOK_AT, ..all };
    match filter {
        1 => all.message_type("Failed"),
        2 => all.correlation_id("corr"),
        3 => all.correlation_id("corr").handled(false),
        4 => all.error_contains("oo"),
        5 => all.node(&NodeId::new(NODES[0]).unwrap()),
        6 => all.handled(true),
        7 => all.handled(false),
        8 => all.message_type("M").error_contains("boom"),
        _ => all,
    }
}

fn states() -> impl Strategy<Value = usize> {
    0..STATES.len()
}

fn ttl() -> BoxedStrategy<Duration> {
    prop_oneof![
        1 => Just(Duration::ZERO),
        1 => Just(Duration::from_micros(1)),
        3 => Just(Duration::from_secs(1)),
        12 => Just(Duration::from_secs(30)),
    ]
    .boxed()
}

fn step() -> BoxedStrategy<Duration> {
    prop_oneof![
        3 => Just(Duration::from_micros(1)),
        3 => Just(Duration::from_millis(1)),
        6 => Just(Duration::from_secs(1)),
        2 => Just(Duration::from_secs(5)),
        2 => Just(Duration::from_secs(31)),
        1 => Just(Duration::from_secs(301)),
    ]
    .boxed()
}

fn due() -> BoxedStrategy<Due> {
    let span = prop_oneof![
        1 => Just(Duration::from_nanos(1)),
        1 => Just(Duration::from_micros(1)),
        3 => Just(Duration::from_secs(1)),
        3 => Just(Duration::from_secs(10)),
    ];
    prop_oneof![
        4 => Just(Due::Now),
        3 => span.clone().prop_map(Due::After),
        1 => Just(Due::After(Duration::ZERO)),
        1 => span.clone().prop_map(Due::AtAhead),
        1 => span.prop_map(Due::AtBehind),
    ]
    .boxed()
}

fn send() -> BoxedStrategy<Send> {
    (
        address(),
        id(),
        due(),
        0..PAYLOADS.len(),
        prop::option::of(address()),
        prop::option::of(recent()),
        any::<bool>(),
        0..RETENTIONS,
        any::<bool>(),
    )
        .prop_map(|(to, id, due, payload, from, caused_by, retry, retention, extras)| Send {
            to,
            id,
            due,
            payload,
            from,
            caused_by,
            retry,
            retention,
            extras,
        })
        .boxed()
}

/// A create of a commit, as `(address, state, child, pin)`: as often a child create as an independent one, and
/// sometimes pinned to a node of [`NODES`] (ADR 0052).
fn create() -> impl Strategy<Value = (usize, usize, bool, Option<usize>)> {
    (address(), states(), any::<bool>(), pin())
}

/// A pin into [`NODES`], or none, mostly.
fn pin() -> impl Strategy<Value = Option<usize>> {
    prop::option::weighted(0.15, 0..NODES.len())
}

/// A control effect of a commit, as `(effect, address)`; deletes as often as the other three together.
fn control() -> impl Strategy<Value = (ControlEffect, usize)> {
    let effect = prop_oneof![
        1 => Just(ControlEffect::Pause),
        1 => Just(ControlEffect::Resume),
        1 => Just(ControlEffect::Purge),
        3 => Just(ControlEffect::Delete),
    ];
    (effect, address())
}

fn epoch_delta() -> impl Strategy<Value = i64> {
    prop_oneof![8 => Just(0i64), 1 => Just(-1i64), 1 => Just(1i64)]
}

fn commit() -> BoxedStrategy<Commit> {
    let end = prop_oneof![
        5 => Just(End::Done),
        2 => Just(End::Failed),
        1 => Just(End::Cancelled),
        3 => due().prop_map(End::Rescheduled),
    ];
    let state = prop_oneof![
        3 => Just(StateOp::Unchanged),
        3 => states().prop_map(StateOp::New),
        1 => Just(StateOp::Stop),
    ];
    (
        recent(),
        epoch_delta(),
        prop::option::weighted(0.05, id()),
        end,
        state,
        prop::collection::vec(create(), 0..2),
        prop::collection::vec(send(), 0..3),
        prop::collection::vec(recent(), 0..2),
        prop::collection::vec((target(), any::<bool>()), 0..2),
        (
            prop::collection::vec(control(), 0..3),
            prop::option::weighted(0.2, create()),
            prop::option::weighted(0.3, recent()),
        ),
    )
        .prop_map(|(claim, epoch_delta, wrong_message, end, state, creates, sends, cancels, watches, more)| {
            let (controls, restart, repeats) = more;
            Commit {
                claim,
                epoch_delta,
                wrong_message,
                end,
                state,
                creates,
                sends,
                repeats,
                cancels,
                watches,
                controls,
                restart,
            }
        })
        .boxed()
}

/// Mostly the registered types together, as a node hosts them; sometimes any.
fn type_set() -> impl Strategy<Value = Vec<usize>> {
    prop_oneof![8 => Just(vec![0usize, 1]), 2 => prop::collection::vec(0..TYPES.len(), 0..3)]
}

/// One operation. Writes that move mailboxes are weighted up, so that lists reach interesting states.
pub fn op() -> BoxedStrategy<Op> {
    prop_oneof![
        10 => step().prop_map(Op::Advance),
        1 => Just(Op::Now),
        1 => (0..TYPES.len(), 0u8..2).prop_map(|(ty, variant)| Op::Register { ty, variant }),
        1 => (0..TYPES.len()).prop_map(|ty| Op::RemoveType { ty }),
        1 => Just(Op::ListTypes),
        // Mostly a resume, as nothing of a paused type runs.
        1 => (0..TYPES.len(), prop::bool::weighted(0.3))
            .prop_map(|(ty, paused)| Op::SetTypePaused { ty, paused }),
        3 => (address(), states(), pin()).prop_map(|(to, state, pin)| Op::Create { to, state, pin }),
        2 => address().prop_map(|to| Op::Get { to }),
        2 => (prefix(), prop::option::of(any::<bool>()), limit())
            .prop_map(|(prefix, paused, limit)| Op::List { prefix, paused, limit }),
        2 => (address(), limit()).prop_map(|(to, limit)| Op::Children { to, limit }),
        1 => address().prop_map(|to| Op::Delete { to }),
        1 => (address(), states(), 0..3_i64)
            .prop_map(|(to, state, version)| Op::ReplaceState { to, state, version }),
        2 => (target(), address()).prop_map(|(target, watcher)| Op::Watch { target, watcher }),
        1 => (target(), address()).prop_map(|(target, watcher)| Op::Unwatch { target, watcher }),
        1 => (prop::option::of(address()), prop::option::of(target()), limit())
            .prop_map(|(watcher, target, limit)| Op::Watches { watcher, target, limit }),
        16 => send().prop_map(Op::Enqueue),
        12 => (type_set(), 0..NODES.len(), ttl(), prop_oneof![1 => Just(0usize), 15 => Just(ALL_DUE)])
            .prop_map(|(types, node, ttl, limit)| Op::ClaimDue { types, node, ttl, limit }),
        3 => (recent(), epoch_delta(), ttl())
            .prop_map(|(claim, epoch_delta, ttl)| Op::Renew { claim, epoch_delta, ttl }),
        2 => (recent(), epoch_delta()).prop_map(|(claim, epoch_delta)| Op::Release { claim, epoch_delta }),
        1 => (type_set(), 0..NODES.len()).prop_map(|(types, node)| Op::NextDueAt { types, node }),
        2 => (address(), limit()).prop_map(|(to, limit)| Op::Pending { to, limit }),
        2 => (prefix(), filter(), limit())
            .prop_map(|(prefix, filter, limit)| Op::ListPending { prefix, filter, limit }),
        2 => recent().prop_map(|id| Op::DeliverNow { id }),
        2 => recent().prop_map(|id| Op::Cancel { id }),
        2 => (address(), any::<bool>()).prop_map(|(to, paused)| Op::SetPaused { to, paused }),
        // Mostly a resume, as nothing of a paused actor runs.
        1 => (0..PREFIXES.len(), prop::bool::weighted(0.15), limit())
            .prop_map(|(prefix, paused, limit)| Op::SetPausedMany { prefix, paused, limit }),
        1 => address().prop_map(|to| Op::Purge { to }),
        1 => prop::collection::vec(recent(), 1..8).prop_map(|ids| Op::Dismiss { ids }),
        3 => recent().prop_map(|id| Op::Status { id }),
        2 => (
            any::<bool>(),
            prop::option::of(prop_oneof![
                Just(OutcomeStatus::Done),
                Just(OutcomeStatus::Failed),
                Just(OutcomeStatus::Cancelled),
                Just(OutcomeStatus::Purged),
            ]),
            prop::option::of(address()),
            prefix(),
            prop::option::of(step()),
            prop::option::weighted(0.2, step()),
            filter(),
            limit(),
        )
            .prop_map(|(newest_first, status, of, prefix, since_back, until_back, filter, limit)| Op::Outcomes {
                newest_first,
                status,
                of,
                prefix,
                since_back,
                until_back,
                filter,
                limit,
            }),
        1 => (recent(), limit()).prop_map(|(id, limit)| Op::CausedBy { id, limit }),
        1 => prefix().prop_map(|prefix| Op::Stats { prefix }),
        2 => Just(Op::SweepExpired),
        1 => (prop::option::of(0..NODES.len()), prefix(), limit())
            .prop_map(|(node, prefix, limit)| Op::RunningTurns { node, prefix, limit }),
        1 => address().prop_map(|to| Op::RunningTurn { to }),
        3 => address().prop_map(|to| Op::RequestCancel { to }),
        15 => commit().prop_map(Op::Commit),
        1 => (0..LISTINGS, 0..CURSORS.len(), limit())
            .prop_map(|(listing, cursor, limit)| Op::ProbeCursor { listing, cursor, limit }),
    ]
    .boxed()
}

/// A list of operations.
pub fn ops() -> impl Strategy<Value = Vec<Op>> {
    prop::collection::vec(op(), 1..120)
}

// ---- pools of values ----

/// A claim limit above the number of addresses: every due instance is claimed.
pub const ALL_DUE: usize = 100;

/// The states operations choose from: an empty object, an object with values a backend might not round-trip, and a
/// state that is not an object.
pub const STATES: [fn() -> Value; 3] = [|| json!({}), || json!({"n": 1, "text": "é"}), || json!([1, null])];

/// The payloads operations choose from, with values a backend might not round-trip.
pub const PAYLOADS: [fn() -> Value; 7] = [
    || json!({}),
    || json!({"b": 1, "a": 2}),
    || json!({"s": "é\u{0}\u{1F600}"}),
    || json!(null),
    || json!(1.5),
    || json!(9_007_199_254_740_993_i64),
    || json!([1e300, -0.0, {"nested": [true]}]),
];

const RETENTIONS: usize = 5;

fn retention(index: usize) -> Option<Retention> {
    match index {
        0 => None,
        1 => Some(Retention::REMOVE_ON_DONE),
        2 => Some(Retention::REMOVE_ON_FAILED),
        3 => Some(Retention { done: Some(Keep::For { age: Duration::from_secs(4) }), failed: None }),
        _ => Some(Retention { done: Some(Keep::Last { count: 1 }), failed: Some(Keep::Last { count: 1 }) }),
    }
}

fn retry_policy() -> RetryPolicy {
    RetryPolicy::new(3, Backoff::fixed(Duration::from_secs(1)).expect("valid")).expect("valid")
}

fn resolve_due(due: Due, now: Timestamp) -> Delivery {
    match due {
        Due::Now => Delivery::Now,
        Due::After(d) => Delivery::After(d),
        Due::AtAhead(d) => Delivery::At(time::add(now, d).expect("in range")),
        Due::AtBehind(d) => Delivery::At(time::sub(now, d)),
    }
}

fn address_at(index: usize) -> ActorAddress {
    ActorAddress::parse(ADDRESSES[index]).expect("a valid address")
}

fn target_at(index: usize) -> WatchTarget {
    WatchTarget::parse(TARGETS[index]).expect("a valid target")
}

fn id_at(index: usize) -> MessageId {
    MessageId::new(format!("m{index}")).expect("a valid id")
}

fn node_at(index: usize) -> NodeId {
    NodeId::new(NODES[index]).expect("a valid id")
}

fn type_at(index: usize) -> TypeName {
    TypeName::parse(TYPES[index]).expect("a valid type")
}

/// The types at `indexes` that `store` registers, each with its registered hash: a claim of the registered contracts.
async fn types_of(store: &dyn Backend, indexes: &[usize]) -> StoreResult<BTreeMap<TypeName, String>> {
    let wanted: BTreeSet<TypeName> = indexes.iter().map(|i| type_at(*i)).collect();
    let registered = store.list_types().await?;
    Ok(registered.into_iter().filter(|d| wanted.contains(&d.name)).map(|d| (d.name, d.contract_hash)).collect())
}

/// The contract of `variant`, at version `variant + 1`: a later variant replaces an earlier one (ADR 0100). The second
/// one of each type but the first has a first state, so that a message creates its instances (ADR 0118).
fn type_def(ty: usize, variant: u8) -> TypeDef {
    let mut contract = json!({"v": variant});
    if ty > 0 && variant == 1 {
        contract["createOnSend"] = json!({"first": ty});
    }
    TypeDef {
        name: type_at(ty),
        contract,
        contract_hash: format!("hash-{variant}"),
        version: u32::from(variant) + 1,
        base_version: 0,
    }
}

// ---- rules ----

/// Replaces a number a backend picks itself by the order in which it was first seen, and checks its rank.
///
/// Two backends that pick different numbers still give the same tokens, as long as they reveal the numbers in the same
/// order. When a number is first seen, its token also holds its rank among the numbers seen so far, so a backend that
/// orders its numbers differently gives a different token.
#[derive(Debug, Default)]
pub struct Ranker {
    sorted: Vec<i64>,
    first_seen: HashMap<i64, usize>,
}

impl Ranker {
    /// The token of `value`.
    pub fn token(&mut self, value: i64) -> String {
        if let Some(index) = self.first_seen.get(&value) {
            return format!("#{index}");
        }
        let index = self.first_seen.len();
        self.first_seen.insert(value, index);
        let rank = self.sorted.partition_point(|v| *v < value);
        self.sorted.insert(rank, value);
        format!("#{index}@{rank}")
    }
}

/// The claims of one `claim_due` in the order they are compared and addressed by later operations.
pub fn in_address_order(mut claims: Vec<Claim>) -> Vec<Claim> {
    claims.sort_by(|a, b| a.actor.cmp(&b.actor));
    claims
}

/// The kind of a store error; its text is not compared.
pub fn error_kind(error: &StoreError) -> &'static str {
    match error {
        StoreError::Unavailable(_) => "unavailable",
        StoreError::Invalid(_) => "invalid",
        StoreError::Corrupt(_) => "corrupt",
    }
}

fn answer<T>(result: StoreResult<T>, normal: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => normal(value),
        Err(error) => json!({"error": error_kind(&error)}),
    }
}

fn instant(t: Timestamp) -> Value {
    json!(time::format_instant(t))
}

fn opt_instant(t: Option<Timestamp>) -> Value {
    t.map(instant).unwrap_or(Value::Null)
}

// ---- one backend ----

/// One backend and what must be kept per backend while a list runs.
pub struct Side {
    /// The backend.
    pub store: Arc<dyn Backend>,
    /// Claims that no commit or release has used yet.
    claims: Vec<Claim>,
    /// Per address, the epochs of every claim, in the order they came.
    handed: HashMap<String, Vec<i64>>,
    sent: Vec<usize>,
    /// The messages that a commit failed, in order.
    failed: Vec<MessageId>,
    seq: Ranker,
    epochs: HashMap<String, Ranker>,
    /// How many events (commits and deletes) the list has sent: their ids are `e1`, `e2`, … in both backends.
    events: usize,
}

macro_rules! paged {
    ($side:ident, $start:expr, $fetch:expr, $item:expr) => {{
        let mut cursor: Option<PageCursor> = $start;
        let mut pages = Vec::new();
        loop {
            let page = $fetch(cursor.clone()).await;
            match page {
                Err(error) => {
                    pages.push(json!({"error": error_kind(&error)}));
                    break;
                }
                Ok(page) => {
                    let mut items = Vec::new();
                    for item in &page.items {
                        items.push($item($side, item));
                    }
                    pages.push(json!({"items": items, "more": page.next.is_some()}));
                    if page.next.is_none() {
                        break;
                    }
                    if pages.len() > 64 {
                        pages.push(json!("the listing did not end"));
                        break;
                    }
                    cursor = page.next;
                }
            }
        }
        Value::from(pages)
    }};
}

impl Side {
    /// A backend at the start of a list.
    pub fn new(store: Arc<dyn Backend>) -> Self {
        Self {
            store,
            claims: Vec::new(),
            handed: HashMap::new(),
            sent: Vec::new(),
            failed: Vec::new(),
            seq: Ranker::default(),
            epochs: HashMap::new(),
            events: 0,
        }
    }

    /// The id of the next event: the same in both backends, and never the id of a message.
    fn event(&mut self) -> MessageId {
        self.events += 1;
        MessageId::new(format!("e{}", self.events)).expect("a valid id")
    }

    fn message(&mut self, m: &Message) -> Value {
        json!({
            "id": m.id.as_str(),
            "to": m.to.as_str(),
            "from": m.from.as_ref().map(|a| a.as_str().to_owned()),
            "type": m.message_type,
            "payload": m.payload,
            "deliverAt": instant(m.deliver_at),
            "correlationId": m.correlation_id,
            "headers": m.headers,
            "seq": self.seq.token(m.seq),
            "attempt": m.attempt,
            "failures": m.failures,
            "lostClaims": m.lost_claims,
            "lastError": m.last_error,
            "retry": m.retry.as_ref().map(|r| r.to_json()),
            "causedBy": m.caused_by.as_ref().map(|i| i.as_str().to_owned()),
            "retention": m.retention.as_ref().map(|r| r.to_json()),
            "notification": m.notification,
        })
    }

    fn watch(w: &Watch) -> Value {
        json!([w.target.as_str(), w.watcher.as_str()])
    }

    fn outcome(&mut self, o: &OutcomeRecord) -> Value {
        json!({
            "id": o.message_id.as_str(),
            "actor": o.actor.as_str(),
            "status": o.status.wire_name(),
            "error": o.error,
            "finishedAt": instant(o.finished_at),
            "envelope": self.message(&o.envelope),
            "retriedBy": o.retried_by.as_ref().map(MessageId::as_str),
            "dismissedAt": o.dismissed_at.map(instant),
            "node": o.node.as_ref().map(NodeId::as_str),
            "startedAt": o.started_at.map(instant),
        })
    }

    fn status(&mut self, s: &MessageStatus) -> Value {
        match s {
            MessageStatus::Pending(m) => json!({"pending": self.message(m)}),
            MessageStatus::Running { message, node, lease_until, started_at } => json!({
                "running": self.message(message),
                "node": node.as_str(),
                "leaseUntil": instant(*lease_until),
                "startedAt": started_at.map(instant),
            }),
            MessageStatus::Finished(o) => json!({"finished": self.outcome(o)}),
        }
    }

    fn epoch(&mut self, address: &ActorAddress, epoch: i64) -> String {
        self.epochs.entry(address.to_string()).or_default().token(epoch)
    }

    fn claim(&mut self, c: &Claim) -> Value {
        json!({
            "actor": c.actor.as_str(),
            "epoch": self.epoch(&c.actor, c.epoch),
            "message": self.message(&c.message),
            "state": c.state,
            "version": c.version,
            "claimedAt": instant(c.claimed_at),
            "leaseUntil": instant(c.lease_until),
        })
    }

    fn turn(&mut self, t: &RunningTurn) -> Value {
        json!({
            "actor": t.actor.as_str(),
            "message": t.message_id.as_str(),
            "node": t.node.as_str(),
            "leaseUntil": instant(t.lease_until),
            "startedAt": t.started_at.map(instant),
            "cancelRequested": t.cancel_requested,
        })
    }

    fn record(r: &ActorRecord) -> Value {
        json!({
            "address": r.address.as_str(),
            "state": r.state,
            "version": r.version,
            "createdAt": instant(r.created_at),
            "paused": r.paused,
            "parent": r.parent.as_ref().map(|p| p.as_str().to_owned()),
            "pinnedTo": r.pinned_to.as_ref().map(|p| p.as_str().to_owned()),
            "labels": r.labels,
            "lastTurnAt": r.last_turn_at.map(instant),
        })
    }

    fn type_def(d: &TypeDef) -> Value {
        json!({
            "name": d.name.as_str(),
            "contract": d.contract,
            "hash": d.contract_hash,
            "version": d.version,
            "baseVersion": d.base_version,
        })
    }

    /// The open claim an operation refers to, counted back from the latest, with its epoch moved by `delta`; `None`
    /// when no claim is open. A claim stays open until a commit or a release has used it, so later operations reach a
    /// turn that is still running. Its lease can still have expired: stale epochs come from that and from `delta`.
    ///
    /// `delta` moves by rank among the epochs handed to the claim's address. Past the first or the last of them it
    /// moves on from there by value, to a number never handed to that address.
    fn claimed(&self, back: usize, delta: i64) -> Option<(ActorAddress, i64, MessageId)> {
        if self.claims.is_empty() {
            return None;
        }
        let claim = &self.claims[self.claims.len() - 1 - back % self.claims.len()];
        let handed = &self.handed[claim.actor.as_str()];
        let rank = handed.iter().position(|e| *e == claim.epoch).expect("an open claim's epoch was handed") as i64;
        let (to, last) = (rank + delta, handed.len() as i64 - 1);
        let epoch = if to < 0 {
            handed[0] + to
        } else if to > last {
            handed[last as usize] + (to - last)
        } else {
            handed[to as usize]
        };
        Some((claim.actor.clone(), epoch, claim.message.id.clone()))
    }

    /// The id of a message sent earlier in the list, counted back from the latest; while nothing was sent, some id.
    pub fn recent_id(&self, back: usize) -> MessageId {
        match self.sent.len() {
            0 => id_at(back % IDS),
            sent => id_at(self.sent[sent - 1 - back % sent]),
        }
    }

    /// The message that a commit failed, counted back from the latest; [`Side::recent_id`] while there is none.
    fn failed_id(&self, back: usize) -> MessageId {
        match self.failed.len() {
            0 => self.recent_id(back),
            failed => self.failed[failed - 1 - back % failed].clone(),
        }
    }

    fn outgoing(&mut self, send: &Send, now: Timestamp) -> OutgoingMessage {
        let mut message = OutgoingMessage::new(address_at(send.to), "M", PAYLOADS[send.payload]());
        message.id = id_at(send.id);
        message.delivery = resolve_due(send.due, now);
        message.from = send.from.map(address_at);
        message.caused_by = send.caused_by.map(|back| self.recent_id(back));
        message.retry = send.retry.then(retry_policy);
        message.retention = retention(send.retention);
        if send.extras {
            message.correlation_id = Some("corr".to_owned());
            message.headers = BTreeMap::from([("h".to_owned(), "v".to_owned())]);
        }
        self.sent.push(send.id);
        message
    }

    async fn listing(&mut self, listing: usize, cursor: Option<PageCursor>, prefix: &str, limit: usize) -> Value {
        let store = self.store.clone();
        let store = &*store;
        let target = address_at(0);
        let id = id_at(0);
        let epoch = time::from_micros(0);
        let this = &mut *self;
        match listing {
            0 => paged!(
                this,
                cursor,
                |c: Option<PageCursor>| async move { store.list(&prefix.into(), c.as_ref(), limit).await },
                |_: &mut Side, a: &ActorAddress| json!(a.as_str())
            ),
            1 => {
                let target = &target;
                paged!(
                    this,
                    cursor,
                    |c: Option<PageCursor>| async move { store.pending(target, c.as_ref(), limit).await },
                    |s: &mut Side, m: &Message| s.message(m)
                )
            }
            2 => paged!(
                this,
                cursor,
                |c: Option<PageCursor>| async move { store.list_pending(&prefix.into(), c.as_ref(), limit).await },
                |s: &mut Side, m: &Message| s.message(m)
            ),
            3 => paged!(
                this,
                cursor,
                |c: Option<PageCursor>| async move {
                    store
                        .outcomes(&OutcomesQuery {
                            cursor: c,
                            ..OutcomesQuery::new().prefix(prefix).since(epoch).limit(limit)
                        })
                        .await
                },
                |s: &mut Side, o: &OutcomeRecord| s.outcome(o)
            ),
            4 => {
                let id = &id;
                paged!(
                    this,
                    cursor,
                    |c: Option<PageCursor>| async move { store.caused_by(id, c.as_ref(), limit).await },
                    |s: &mut Side, m: &MessageStatus| s.status(m)
                )
            }
            5 => paged!(
                this,
                cursor,
                |c: Option<PageCursor>| async move { store.running_turns(None, prefix, c.as_ref(), limit).await },
                |s: &mut Side, t: &RunningTurn| s.turn(t)
            ),
            _ => paged!(
                this,
                cursor,
                |c: Option<PageCursor>| async move { store.watches(None, None, c.as_ref(), limit).await },
                |_: &mut Side, w: &Watch| Side::watch(w)
            ),
        }
    }

    /// Runs `op` at store time `now` and returns its answer in the form that is compared.
    pub async fn apply(&mut self, op: &Op, now: Timestamp) -> Value {
        let store = self.store.clone();
        let store = &*store;
        match op {
            Op::Advance(_) => Value::Null,
            Op::Now => answer(store.now().await, instant),
            Op::Register { ty, variant } => answer(store.register(type_def(*ty, *variant)).await, |r| match r {
                RegisterResult::Registered(d) => json!({"registered": Self::type_def(&d)}),
                RegisterResult::Replaced { previous, registered } => {
                    json!({"replaced": Self::type_def(&previous), "by": Self::type_def(&registered)})
                }
                RegisterResult::Conflict { existing, reason } => {
                    json!({"conflict": Self::type_def(&existing), "reason": reason})
                }
            }),
            Op::RemoveType { ty } => answer(store.remove_type(&type_at(*ty)).await, |r| match r {
                RemoveTypeResult::Removed => json!("removed"),
                RemoveTypeResult::Absent => json!("absent"),
                RemoveTypeResult::InUse => json!("in-use"),
            }),
            Op::ListTypes => {
                let types = match store.list_types().await {
                    Ok(types) => store.paused_types().await.map(|paused| (types, paused)),
                    Err(e) => Err(e),
                };
                answer(types, |(types, paused)| json!([types.iter().map(Self::type_def).collect::<Vec<_>>(), paused]))
            }
            Op::SetTypePaused { ty, paused } => {
                answer(store.set_type_paused(&type_at(*ty), *paused).await, |found| json!(found))
            }
            Op::Create { to, state, pin } => {
                let pin = pin.map(node_at);
                answer(store.create(&address_at(*to), STATES[*state](), pin.as_ref()).await, |r| match r {
                    CreateResult::Created => json!("created"),
                    CreateResult::Exists(record) => json!({"exists": Self::record(&record)}),
                    CreateResult::NoSuchType => json!("no-such-type"),
                })
            }
            Op::Get { to } => answer(store.get(&address_at(*to)).await, |r| match r {
                Some(record) => Self::record(&record),
                None => Value::Null,
            }),
            Op::List { prefix, paused, limit } => {
                let store_ref = store;
                let filter = &ActorFilter { paused: *paused, ..PREFIXES[*prefix].into() };
                let this = &mut *self;
                paged!(
                    this,
                    None,
                    |c: Option<PageCursor>| async move { store_ref.list(filter, c.as_ref(), *limit).await },
                    |_: &mut Side, a: &ActorAddress| json!(a.as_str())
                )
            }
            Op::Children { to, limit } => {
                let store_ref = store;
                let parent = address_at(*to);
                let parent = &parent;
                let this = &mut *self;
                paged!(
                    this,
                    None,
                    |c: Option<PageCursor>| async move { store_ref.children(parent, c.as_ref(), *limit).await },
                    |_: &mut Side, a: &ActorAddress| json!(a.as_str())
                )
            }
            Op::Delete { to } => answer(store.delete(&address_at(*to), &self.event()).await, |r| match r {
                DeleteResult::Deleted { purged } => json!({"deleted": purged}),
                DeleteResult::Absent => json!("absent"),
            }),
            Op::ReplaceState { to, state, version } => {
                answer(store.replace_state(&address_at(*to), STATES[*state](), *version).await, |r| match r {
                    ReplaceStateResult::Replaced(record) => json!({"replaced": Self::record(&record)}),
                    ReplaceStateResult::NoSuchInstance => json!("absent"),
                    ReplaceStateResult::TurnRunning => json!("running"),
                    ReplaceStateResult::VersionChanged(version) => json!({"version": version}),
                })
            }
            Op::Watch { target, watcher } => {
                answer(store.watch(&target_at(*target), &address_at(*watcher)).await, |r| match r {
                    SetWatchResult::Created => json!("created"),
                    SetWatchResult::Exists => json!("exists"),
                    SetWatchResult::NoSuchWatcher => json!("no-such-watcher"),
                })
            }
            Op::Unwatch { target, watcher } => {
                answer(store.unwatch(&target_at(*target), &address_at(*watcher)).await, |r| json!(r))
            }
            Op::Watches { watcher, target, limit } => {
                let store_ref = store;
                let watcher = watcher.map(address_at);
                let watcher = watcher.as_ref();
                let target = target.map(target_at);
                let target = target.as_ref();
                let this = &mut *self;
                paged!(
                    this,
                    None,
                    |c: Option<PageCursor>| async move { store_ref.watches(watcher, target, c.as_ref(), *limit).await },
                    |_: &mut Side, w: &Watch| Side::watch(w)
                )
            }
            Op::Enqueue(send) => match store.enqueue(self.outgoing(send, now)).await {
                Ok(EnqueueResult::Enqueued(m)) => json!({"enqueued": self.message(&m)}),
                Ok(EnqueueResult::Duplicate(id)) => json!({"duplicate": id.as_str()}),
                Ok(EnqueueResult::NoSuchInstance) => json!("no-such-instance"),
                Err(error) => json!({"error": error_kind(&error)}),
            },
            Op::ClaimDue { types, node, ttl, limit } => {
                let claimed = match types_of(store, types).await {
                    Ok(types) => store.claim_due(&types, &node_at(*node), *ttl, *limit).await,
                    Err(e) => Err(e),
                };
                match claimed {
                    Ok(claims) => {
                        let claims = in_address_order(claims);
                        let mut answers = Vec::new();
                        for claim in &claims {
                            answers.push(self.claim(claim));
                            self.handed.entry(claim.actor.to_string()).or_default().push(claim.epoch);
                        }
                        self.claims.extend(claims);
                        Value::from(answers)
                    }
                    Err(error) => json!({"error": error_kind(&error)}),
                }
            }
            Op::Renew { claim, epoch_delta, ttl } => match self.claimed(*claim, *epoch_delta) {
                None => json!("no claim"),
                Some((address, epoch, _)) => answer(store.renew(&address, epoch, *ttl).await, |r| match r {
                    RenewResult::Renewed(t) => json!({"renewed": instant(t)}),
                    RenewResult::CancelRequested(t) => json!({"cancel-requested": instant(t)}),
                    RenewResult::LeaseLost => json!("lease-lost"),
                }),
            },
            Op::Release { claim, epoch_delta } => match self.claimed(*claim, *epoch_delta) {
                None => json!("no claim"),
                Some((address, epoch, _)) => {
                    let released = answer(store.release(&address, epoch).await, |()| json!("released"));
                    self.close_claim(&address, epoch);
                    released
                }
            },
            Op::NextDueAt { types, node } => {
                let next = match types_of(store, types).await {
                    Ok(types) => store.next_due_at(&types, &node_at(*node)).await,
                    Err(e) => Err(e),
                };
                answer(next, opt_instant)
            }
            Op::Pending { to, limit } => {
                let store_ref = store;
                let target = address_at(*to);
                let target = &target;
                let this = &mut *self;
                paged!(
                    this,
                    None,
                    |c: Option<PageCursor>| async move { store_ref.pending(target, c.as_ref(), *limit).await },
                    |s: &mut Side, m: &Message| s.message(m)
                )
            }
            Op::ListPending { prefix, filter, limit } => {
                let store_ref = store;
                let filter = &pending_filter(PREFIXES[*prefix], *filter);
                let this = &mut *self;
                paged!(
                    this,
                    None,
                    |c: Option<PageCursor>| async move { store_ref.list_pending(filter, c.as_ref(), *limit).await },
                    |s: &mut Side, m: &Message| s.message(m)
                )
            }
            Op::DeliverNow { id } => match store.deliver_now(&self.recent_id(*id)).await {
                Ok(DeliverNowResult::Delivered(m)) => json!({"delivered": self.message(&m)}),
                Ok(DeliverNowResult::Running) => json!("running"),
                Ok(DeliverNowResult::AlreadyFinished(o)) => json!({"finished": self.outcome(&o)}),
                Ok(DeliverNowResult::NotFound) => json!("not-found"),
                Err(error) => json!({"error": error_kind(&error)}),
            },
            Op::Cancel { id } => match store.cancel(&self.recent_id(*id)).await {
                Ok(CancelResult::Cancelled(o)) => json!({"cancelled": self.outcome(&o)}),
                Ok(CancelResult::Running) => json!("running"),
                Ok(CancelResult::AlreadyFinished(o)) => json!({"finished": self.outcome(&o)}),
                Ok(CancelResult::NotFound) => json!("not-found"),
                Err(error) => json!({"error": error_kind(&error)}),
            },
            Op::SetPaused { to, paused } => answer(store.set_paused(&address_at(*to), *paused).await, |r| json!(r)),
            Op::SetPausedMany { prefix, paused, limit } => {
                let selection = ActorSelection::Matching(PREFIXES[*prefix].into());
                answer(store.set_paused_many(&selection, *paused, *limit).await, |r| json!(r))
            }
            Op::Purge { to } => answer(store.purge(&address_at(*to)).await, |r| json!(r)),
            Op::Dismiss { ids } => {
                let ids: Vec<MessageId> = ids.iter().map(|back| self.failed_id(*back)).collect();
                answer(store.dismiss(&ids).await, |n| json!(n))
            }
            Op::Status { id } => match store.status(&self.recent_id(*id)).await {
                Ok(Some(status)) => self.status(&status),
                Ok(None) => Value::Null,
                Err(error) => json!({"error": error_kind(&error)}),
            },
            Op::Outcomes { newest_first, status, of, prefix, since_back, until_back, filter, limit } => {
                let store_ref = store;
                let since = since_back.map_or(time::from_micros(0), |back| time::sub(now, back));
                let query = match of {
                    Some(to) => OutcomesQuery::new().address(&address_at(*to)),
                    None => OutcomesQuery::new().prefix(PREFIXES[*prefix]),
                };
                let query = OutcomesQuery { status: *status, newest_first: *newest_first, ..query };
                let until = until_back.map(|back| time::sub(now, back));
                let query = &OutcomesQuery { until, ..outcomes_filter(query, *filter) }.since(since).limit(*limit);
                let this = &mut *self;
                paged!(
                    this,
                    None,
                    |c: Option<PageCursor>| async move {
                        store_ref.outcomes(&OutcomesQuery { cursor: c, ..query.clone() }).await
                    },
                    |s: &mut Side, o: &OutcomeRecord| s.outcome(o)
                )
            }
            Op::CausedBy { id, limit } => {
                let store_ref = store;
                let id = self.recent_id(*id);
                let id = &id;
                let this = &mut *self;
                paged!(
                    this,
                    None,
                    |c: Option<PageCursor>| async move { store_ref.caused_by(id, c.as_ref(), *limit).await },
                    |s: &mut Side, m: &MessageStatus| s.status(m)
                )
            }
            Op::Stats { prefix } => answer(store.stats(PREFIXES[*prefix]).await, |s| {
                let types = s.types.iter().map(|(name, t)| {
                    let counts = [t.actors, t.paused, t.running, t.pending, t.due, t.failed, t.open_failed];
                    json!([name.as_str(), counts, opt_instant(t.oldest_due)])
                });
                Value::from(types.collect::<Vec<_>>())
            }),
            Op::SweepExpired => answer(store.sweep_expired().await, |n| json!(n)),
            Op::RunningTurns { node, prefix, limit } => {
                let store_ref = store;
                let node = node.map(node_at);
                let node = node.as_ref();
                let prefix = PREFIXES[*prefix];
                let this = &mut *self;
                paged!(
                    this,
                    None,
                    |c: Option<PageCursor>| async move { store_ref.running_turns(node, prefix, c.as_ref(), *limit).await },
                    |s: &mut Side, t: &RunningTurn| s.turn(t)
                )
            }
            Op::RunningTurn { to } => match store.running_turn(&address_at(*to)).await {
                Ok(Some(turn)) => self.turn(&turn),
                Ok(None) => Value::Null,
                Err(error) => json!({"error": error_kind(&error)}),
            },
            Op::RequestCancel { to } => answer(store.request_cancel(&address_at(*to)).await, |r| json!(r)),
            Op::Commit(commit) => self.commit(commit, now).await,
            Op::ProbeCursor { listing, cursor, limit } => {
                self.listing(*listing, Some(PageCursor(CURSORS[*cursor].to_owned())), "", *limit).await
            }
        }
    }

    /// Closes the open claim of `address` with the epoch that was sent: through [`Side::claimed`], the same claim in
    /// both backends, or none in both.
    fn close_claim(&mut self, address: &ActorAddress, epoch: i64) {
        self.claims.retain(|c| !(c.actor == *address && c.epoch == epoch));
    }

    async fn commit(&mut self, commit: &Commit, now: Timestamp) -> Value {
        let Some((address, epoch, claimed)) = self.claimed(commit.claim, commit.epoch_delta) else {
            return json!("no claim");
        };
        let outcome = match &commit.end {
            End::Done => TurnOutcome::Done,
            End::Failed => TurnOutcome::Failed("boom".to_owned()),
            End::Cancelled => TurnOutcome::Cancelled,
            End::Rescheduled(due) => {
                TurnOutcome::Rescheduled { delivery: resolve_due(*due, now), error: "again".to_owned() }
            }
        };
        let sends: Vec<_> = commit.sends.iter().map(|send| self.outgoing(send, now)).collect();
        let retried =
            commit.repeats.iter().zip(&sends).map(|(back, send)| (self.failed_id(*back), send.id.clone())).collect();
        let cancels: Vec<_> = commit.cancels.iter().map(|back| self.recent_id(*back)).collect();
        let restart = commit.restart.iter();
        let mut controls: Vec<Control> = restart
            .clone()
            .map(|(to, _, _, _)| Control { effect: ControlEffect::Delete, actor: address_at(*to) })
            .collect();
        controls.extend(commit.controls.iter().map(|(effect, to)| Control { effect: *effect, actor: address_at(*to) }));
        let message_id = commit.wrong_message.map_or(claimed, id_at);
        let failed = matches!(outcome, TurnOutcome::Failed(_));
        let request = CommitRequest {
            event: self.event(),
            address: address.clone(),
            epoch,
            message_id: message_id.clone(),
            outcome,
            cause: FailureCause::Timeout,
            state: match commit.state {
                StateOp::Unchanged => StateChange::Unchanged,
                StateOp::New(state) => StateChange::NewState(STATES[state]()),
                StateOp::Stop => StateChange::Stop,
            },
            creates: commit
                .creates
                .iter()
                .chain(restart)
                .map(|(to, state, child, pin)| ActorCreate {
                    address: address_at(*to),
                    state: STATES[*state](),
                    child: *child,
                    pinned_to: pin.map(node_at),
                    labels: Default::default(),
                })
                .collect(),
            sends,
            retried,
            cancels,
            watches: commit
                .watches
                .iter()
                .map(|(target, set)| WatchChange { target: target_at(*target), set: *set, existing: false })
                .collect(),
            controls,
        };
        match self.store.commit(request).await {
            Ok(CommitResult::Committed { version, sent, cancelled }) => {
                if failed {
                    self.failed.push(message_id);
                }
                let mut sent_answers = Vec::new();
                for message in &sent {
                    sent_answers.push(self.message(message));
                }
                let cancelled: Vec<_> = cancelled.iter().map(|id| id.as_str().to_owned()).collect();
                self.close_claim(&address, epoch);
                json!({"committed": {"version": version, "sent": sent_answers, "cancelled": cancelled}})
            }
            Ok(CommitResult::LeaseLost) => {
                self.close_claim(&address, epoch);
                json!("lease-lost")
            }
            Ok(CommitResult::Rejected(_)) => json!("rejected"),
            Err(error) => json!({"error": error_kind(&error)}),
        }
    }

    /// Everything the backend holds, in the form that is compared.
    pub async fn final_state(&mut self, now: Timestamp) -> Value {
        let mut state = serde_json::Map::new();
        let steps: Vec<(&str, Op)> = vec![
            ("types", Op::ListTypes),
            ("actors", Op::List { prefix: 0, paused: None, limit: 2 }),
            ("pending", Op::ListPending { prefix: 0, filter: 0, limit: 2 }),
            (
                "outcomes",
                Op::Outcomes {
                    newest_first: false,
                    status: None,
                    of: None,
                    prefix: 0,
                    since_back: None,
                    until_back: None,
                    filter: 0,
                    limit: 2,
                },
            ),
            ("stats", Op::Stats { prefix: 0 }),
            ("nextDue", Op::NextDueAt { types: vec![0, 1, 2], node: 0 }),
            ("running", Op::RunningTurns { node: None, prefix: 0, limit: 2 }),
            ("watches", Op::Watches { watcher: None, target: None, limit: 2 }),
        ];
        for (name, op) in steps {
            state.insert(name.to_owned(), self.apply(&op, now).await);
        }
        let mut records = Vec::new();
        for to in 0..ADDRESSES.len() {
            records.push(self.apply(&Op::Get { to }, now).await);
        }
        state.insert("records".to_owned(), Value::from(records));
        let mut statuses = Vec::new();
        for id in 0..IDS {
            let answer = match self.store.status(&id_at(id)).await {
                Ok(Some(status)) => self.status(&status),
                Ok(None) => Value::Null,
                Err(error) => json!({"error": error_kind(&error)}),
            };
            statuses.push(answer);
        }
        state.insert("statuses".to_owned(), Value::from(statuses));
        Value::Object(state)
    }
}

const LISTINGS: usize = 7;

// ---- two backends ----

/// Two backends disagree.
#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    /// What was compared: the number and name of the operation, or `final state`.
    pub place: String,
    /// The answer of the first backend.
    pub first: Value,
    /// The answer of the second backend.
    pub second: Value,
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "backends differ at {}\n  first:  {}\n  second: {}", self.place, self.first, self.second)
    }
}

/// Two backends on one virtual clock, each with the same starting content.
pub struct Pair {
    /// The clock of both.
    pub clock: Arc<VirtualClock>,
    /// The first backend.
    pub first: Side,
    /// The second backend.
    pub second: Side,
    _dir: Option<TempDir>,
}

const RETENTION: Duration = Duration::from_secs(300);

impl Pair {
    /// `InMemoryStore` and `SqliteStore`.
    pub async fn memory_and_sqlite() -> Self {
        let clock = Arc::new(VirtualClock::default());
        let memory = Arc::new(InMemoryStore::new(clock.clone(), RETENTION));
        let dir = tempfile::Builder::new().prefix("cicada-fuzz").tempdir().expect("a temp dir");
        let options = SqliteOptions { clock: clock.clone(), retention: RETENTION, ..SqliteOptions::default() };
        let sqlite = SqliteStore::open(dir.path().join("actors.db"), options).await.expect("the store opens");
        Self::start(clock, memory, Arc::new(sqlite), Some(dir)).await
    }

    /// Two `InMemoryStore`s, to test the comparison itself.
    pub async fn memory_twice() -> Self {
        let clock = Arc::new(VirtualClock::default());
        let first = Arc::new(InMemoryStore::new(clock.clone(), RETENTION));
        let second = Arc::new(InMemoryStore::new(clock.clone(), RETENTION));
        Self::start(clock, first, second, None).await
    }

    /// Any two stores on `clock`.
    pub async fn of(clock: Arc<VirtualClock>, first: Arc<dyn Backend>, second: Arc<dyn Backend>) -> Self {
        Self::start(clock, first, second, None).await
    }

    async fn start(
        clock: Arc<VirtualClock>,
        first: Arc<dyn Backend>,
        second: Arc<dyn Backend>,
        dir: Option<TempDir>,
    ) -> Self {
        let mut pair = Self { clock, first: Side::new(first), second: Side::new(second), _dir: dir };
        // A turn of `beta/0` creates `beta/1` as its child, and a turn of `beta/1` creates `beta/2`: a tree to list and
        // remove from the start, as lists rarely build one themselves.
        let child_create = |parent: usize, child: usize, id: usize| {
            let message = Send {
                to: parent,
                id,
                due: Due::Now,
                payload: 0,
                from: None,
                caused_by: None,
                retry: false,
                retention: 0,
                extras: false,
            };
            [
                Op::Enqueue(message),
                Op::ClaimDue { types: vec![1], node: 0, ttl: Duration::from_secs(30), limit: ALL_DUE },
                Op::Commit(Commit {
                    claim: 0,
                    epoch_delta: 0,
                    wrong_message: None,
                    end: End::Done,
                    state: StateOp::Unchanged,
                    creates: vec![(child, 0, true, Some(0))],
                    sends: Vec::new(),
                    repeats: None,
                    cancels: Vec::new(),
                    watches: Vec::new(),
                    controls: Vec::new(),
                    restart: None,
                }),
            ]
        };
        let setup = [
            Op::Register { ty: 0, variant: 0 },
            Op::Register { ty: 1, variant: 0 },
            Op::Create { to: 0, state: 1, pin: None },
            Op::Create { to: 1, state: 0, pin: None },
            Op::Create { to: 2, state: 1, pin: None },
            Op::Create { to: 3, state: 1, pin: None },
            Op::Create { to: 4, state: 2, pin: None },
        ]
        .into_iter()
        .chain(child_create(4, 6, IDS - 2))
        .chain(child_create(6, 7, IDS - 1))
        // Watches to start from, as lists rarely set one before the event: `beta/0` watches the types under `alpha`,
        // `alpha/1` watches `beta/1`, and `beta/2` watches every type, so it is told of every failure.
        .chain([
            Op::Watch { target: 4, watcher: 4 },
            Op::Watch { target: 1, watcher: 1 },
            Op::Watch { target: 7, watcher: 7 },
        ]);
        for op in &setup.collect::<Vec<_>>() {
            pair.step(0, op).await.expect("the backends agree on the setup");
        }
        pair
    }

    /// Runs one operation on both backends and compares the answers.
    pub async fn step(&mut self, number: usize, op: &Op) -> Result<(), Box<Difference>> {
        if let Op::Advance(by) = op {
            self.clock.advance_by(*by);
            return Ok(());
        }
        let now = crate::store::Clock::now(&*self.clock);
        let first = self.first.apply(op, now).await;
        let second = self.second.apply(op, now).await;
        if first == second {
            return Ok(());
        }
        Err(Box::new(Difference { place: format!("operation {number} ({op:?})"), first, second }))
    }

    /// Compares what both backends hold.
    pub async fn compare_final_state(&mut self) -> Result<(), Box<Difference>> {
        let now = crate::store::Clock::now(&*self.clock);
        let first = self.first.final_state(now).await;
        let second = self.second.final_state(now).await;
        if first == second {
            return Ok(());
        }
        Err(Box::new(Difference { place: "final state".to_owned(), first, second }))
    }

    /// Runs the whole list and compares the final state.
    pub async fn run(mut self, ops: &[Op]) -> Result<(), Box<Difference>> {
        let result = async {
            for (number, op) in ops.iter().enumerate() {
                self.step(number, op).await?;
            }
            self.compare_final_state().await
        }
        .await;
        self.first.store.close().await;
        self.second.store.close().await;
        result
    }
}
