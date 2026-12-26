//! The permit pool (ADR 0058): an actor that lets at most its capacity of requests hold a permit at once, queues the
//! rest in FIFO order, and fences each grant with a number that only goes up.

use std::collections::{BTreeMap, HashSet};

use cicada::prelude::*;
use cicada::runtime::limits::MAX_TYPE_LENGTH;
use cicada::runtime::{ActorApiError, ActorCalls};
use cicada::time::Timestamp;
use cicada::turn::TurnError;
use cicada::{Failed, FailureCause, Stopped};
use serde::{Deserialize, Serialize};

use crate::ReplyTo;
use crate::headers;
use crate::supervisor::retry_policy;

/// The largest capacity and queue bound of a pool.
const MAX_SIZE: u32 = 1_000;
/// The longest request ID, in characters.
const MAX_REQUEST_LENGTH: usize = 200;

/// A permit pool, `cicada.permits/<pool>`: one for each capacity it guards.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Permits {
    /// The name of the pool: the key of its address.
    pub pool: String,
}

impl Permits {
    /// The pool named `pool`.
    pub fn named(pool: impl Into<String>) -> Self {
        Self { pool: pool.into() }
    }

    /// Sets this pool up from start-up code or a client of the node: creates it with `state`, or, when it exists,
    /// sends it a `Resize` with the capacity of `state`. `true` when this call created it. Build `state` with
    /// [`PermitsState::new`]. The resize follows its rule: a growth grants to the head of the queue; a shrink revokes
    /// nothing, so holders over the new capacity keep their permits and new grants wait until fewer hold. An existing
    /// pool keeps the `maxWaiting` it was created with, and its holders, queue and grant numbers.
    ///
    /// Every call resets the capacity, also one an operator set: a rolling deploy undoes a `Resize { capacity: 0 }`
    /// pause. Give every node the same settings: when two calls with different ones meet, the last one the pool
    /// handles wins. Safe to repeat. A refusal is the [`ActorApiError`] of the create or of the send.
    ///
    /// ```
    /// # use cicada::ActorCalls;
    /// use cicada_actors::{Permits, PermitsState};
    ///
    /// async fn at_start(api: &dyn ActorCalls) -> Result<(), Box<dyn std::error::Error>> {
    ///     Permits::named("builds").ensure(api, PermitsState::new(4, 100)?).await?;
    ///     Ok(())
    /// }
    /// ```
    pub async fn ensure(&self, api: &dyn ActorCalls, state: PermitsState) -> Result<bool, ActorApiError> {
        let capacity = state.capacity;
        let created = api.create(self, &state).await?;
        if !created {
            api.send(self, PermitsMsg::Resize { capacity }).await?;
        }
        Ok(created)
    }
}

impl ActorRef for Permits {
    const TYPE: &'static str = "cicada.permits";
    type Message = PermitsMsg;
}

/// The messages of a [`Permits`] pool. `Notify` is its own: it acts on one only when it sent it itself. A request ID is
/// not empty, at most 200 characters, and holds no NUL; a message with one out of bounds is refused for good.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
pub enum PermitsMsg {
    /// Asks one permit for `request`, and names where its notices go. With room it grants at once; otherwise the request
    /// waits in FIFO order; with the queue full it is refused and nothing is recorded. The answer, `granted`, `queued` or
    /// `refused`, goes to the target in this commit, so a target that is gone, and that a message does not
    /// create, rejects it and nothing is recorded. A repeated `Acquire` of a holder answers `granted` with the same
    /// number, one of a waiting request `queued` with its place kept; both keep the target of the first. A request ID
    /// is forgotten at its release: use a fresh one per attempt.
    Acquire {
        /// The request: names this attempt.
        #[schemars(length(min = 1, max = 200))]
        request: String,
        /// The target of the notices.
        to: ActorAddress,
        /// The message type of the notices, whose payload is a [`PermitNotice`]; not empty, at most 200 characters,
        /// without NUL.
        #[schemars(length(min = 1, max = 200))]
        message_type: String,
    },
    /// Asks one permit for `request` for a flow run (ADR 0091), which acts as `Acquire` with the run of `reply` as the
    /// target, except as said here. Build it with [`PermitsMsg::acquire_with`]. The run gets exactly one answer, as
    /// the `Reply` to its request: `granted` with the grant number, in this commit or later from the queue; `refused`,
    /// in this commit; or `cancelled`, when a `Withdraw` or a `Cancel` ends the request before its grant. It never gets
    /// `queued` nor a `check`. A request whose run is the pool itself is refused for good; so is one out of bounds,
    /// built by hand: its run then never hears. The pool watches the run, and its deletion frees its permit or takes
    /// its request out of the queue. A repeat keeps the first target: a holder is answered `granted` again through it,
    /// a waiting route gets nothing.
    AcquireWithReply {
        /// The request: names this attempt.
        #[schemars(length(min = 1, max = 200))]
        request: String,
        /// The run and the request message the answer goes to.
        reply: ReplyTo<PermitNotice>,
    },
    /// Frees the permit of `request` when it holds `grant`; ignored otherwise, so a late release of an earlier grant
    /// frees nothing.
    Release {
        /// The request.
        #[schemars(length(min = 1, max = 200))]
        request: String,
        /// The grant number it releases.
        grant: u64,
    },
    /// Takes a waiting request out of the queue; ignored for a holder, which releases with its grant number instead,
    /// and for a request the pool does not know, also one that still waits for its retry. For the request of an actor,
    /// which needs no answer; a flow run, which waits for one, sends `Withdraw`. A waiting request of a flow run is
    /// answered `cancelled` in this commit, with the headers and the correlation id of its request; if the run is
    /// gone, this commit is rejected and the run's deletion frees the request.
    Cancel {
        /// The request.
        #[schemars(length(min = 1, max = 200))]
        request: String,
    },
    /// Ends the request of a flow run wherever it is, and always answers it (ADR 0111). In this commit, a waiting
    /// request leaves the queue and is answered `cancelled`; a holder is answered `granted` with its number, also when
    /// it was told before; and for a request the pool does not know, its message is cancelled when it still waits in
    /// the pool's mailbox, as for its retry, and the run is answered `cancelled`, so nothing is granted later. The
    /// pool finds the request by `reply`, so a run that repeated the request ID of another gets `cancelled`, never the
    /// other's grant. A route to the pool itself is refused for good; if the run is gone, this commit is rejected.
    Withdraw {
        /// The request, which the answer to an unknown one names.
        #[schemars(length(min = 1, max = 200))]
        request: String,
        /// The route of its `AcquireWithReply`: [`Step::reply_to`](crate::Step::reply_to) of the request.
        reply: ReplyTo<PermitNotice>,
    },
    /// Sets the capacity, 0 through 1,000; 0 pauses the pool. A growth grants to the head of the queue; a shrink
    /// revokes nothing, and new grants wait until fewer hold than the capacity.
    Resize {
        /// The new capacity.
        #[schemars(range(max = 1000))]
        capacity: u32,
    },
    /// Sends a `check` notice to every request of an actor in the books, holders with their grant number and waiting
    /// requests without, each in a turn of its own; a request of a flow run gets none. A holder whose `granted` notice
    /// has not committed yet gets none: its grant is on its way, and the next audit checks it; so a grant number
    /// reaches a holder only through `granted`. It frees nothing: a holder whose work is confirmed stopped answers with
    /// `Release`, a waiting request that gave up with `Cancel`.
    Audit,
    /// Sends `request` what is true when it runs: its `granted` notice, or with `check` a `check` notice; nothing for a
    /// request no longer in the books, and no `check` to a holder not yet told of its grant. Sent by the pool to itself,
    /// with a retry policy.
    Notify {
        /// The request.
        #[schemars(length(min = 1, max = 200))]
        request: String,
        /// A `check` of an audit; false: a grant.
        check: bool,
    },
    /// A message of the pool itself ended `failed`: a grant `Notify` that was refused, or whose target is gone, frees the
    /// permit of a holder that never got its `granted` notice, as the holder never learned its number; one that failed
    /// for another cause, such as a read of the store, is sent again. Only a notification that the store wrote counts.
    Failed(Failed),
    /// A watched flow run was deleted: its permits are freed and its waiting requests leave the queue. Nothing for any
    /// other actor. Only a notification that the store wrote counts.
    Stopped(Stopped),
}

impl PermitsMsg {
    /// An `Acquire` of one permit for `request`, whose notices go to `holder` as `message_type`. Fails for a ref without
    /// an address, a request ID that is empty, longer than 200 characters or holds a NUL, and a message type that is
    /// empty, longer than `MAX_TYPE_LENGTH` characters or holds a NUL. Whether the holder's type takes the message type
    /// is checked at the send.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Debug, Clone, Serialize, Deserialize)]
    /// # struct Build { id: String }
    /// # impl ActorRef for Build { const TYPE: &'static str = "build"; type Message = BuildMsg; }
    /// # #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    /// # #[serde(tag = "type")]
    /// # enum BuildMsg { Permit(cicada_actors::PermitNotice) }
    /// use cicada_actors::PermitsMsg;
    ///
    /// let acquire = PermitsMsg::acquire("b1-attempt-1", &Build { id: "b1".into() }, "Permit")?;
    /// assert_eq!(serde_json::to_value(&acquire)?, serde_json::json!({"type": "Acquire",
    ///     "request": "b1-attempt-1", "to": "build/b1", "messageType": "Permit"}));
    /// assert!(PermitsMsg::acquire("", &Build { id: "b1".into() }, "Permit").is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn acquire<R: ActorRef>(
        request: impl Into<String>,
        holder: &R,
        message_type: impl Into<String>,
    ) -> Result<Self, InvalidPermits> {
        let to = holder.address().map_err(|e| InvalidPermits(e.to_string()))?;
        let (request, message_type) = (request.into(), message_type.into());
        check_request(&request)?;
        check_message_type(&message_type)?;
        Ok(PermitsMsg::Acquire { request, to, message_type })
    }

    /// The builder of an `AcquireWithReply` of one permit for `request`, which [`Step::request`](crate::Step::request)
    /// takes, so that a flow run holds a permit with one request and one wait (ADR 0091). Fails for a request ID that
    /// is empty, longer than 200 characters or holds a NUL, before anything is sent.
    ///
    /// A flow takes a permit with [`Step::take_permit`](crate::Step::take_permit) and gives it back with
    /// [`Step::release`](crate::Step::release) and [`Cleanup::give_back`](crate::Cleanup::give_back), which do the
    /// steps below and use the request's own message id as the request ID. This builder stays for code that needs its
    /// own request ID.
    ///
    /// The run gets exactly one answer: `granted`, `refused` or `cancelled`. Wait for it without a deadline: a wait
    /// closed by a deadline, or lost in a join of the first, drops a later `granted`, and the run then holds that
    /// permit until it is deleted. To stop waiting, send `Withdraw` with the request's route, which
    /// [`Step::reply_to`](crate::Step::reply_to) gives, and wait on the same request: the pool always answers it, also
    /// when the request itself never reached it. In the cleanup, ask
    /// [`Cleanup::main_reply`](crate::Cleanup::main_reply): `Open` means send `Withdraw`, then wait, which ends with
    /// `cancelled`, or with `granted` when the grant crossed the cancel; `granted` means `Release`; `refused` and
    /// `cancelled` leave nothing to do.
    ///
    /// Use one request ID per run instance and attempt: a request that repeats an ID in the books keeps the first
    /// target, so a second run, or a run created again at the same address whose request reaches the pool before the
    /// pool handled the old run's deletion, is never answered. Draw the ID once in a step, such as a UUID, so the
    /// journal keeps it across replays. An operator's `Release` of a grant whose run was not told yet leaves the run's
    /// wait open: cancel the run instead.
    ///
    /// The deletion of the run frees its permit, also when work it started still runs, such as a container a run
    /// deleted before its cleanup leaves behind (ADR 0085): the pool may then grant past that work until it ends.
    /// Delete a run only after its cleanup, or remove its container too. Rarely, a run deleted and created again at
    /// the same address loses its entries to the old run's `Stopped`, even with a fresh request ID, when that
    /// `Stopped` turn is retried after the new run's request.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Cleanup, MainReply, PermitNotice, PermitNoticeKind, Permits, PermitsMsg, Step};
    ///
    /// async fn hold(step: &mut Step, id: &str) -> Result<Option<u64>, HandlerError> {
    ///     let pool = Permits::named("agent-runs");
    ///     let build = PermitsMsg::acquire_with(id).map_err(HandlerError::permanent)?;
    ///     let permit = step.request("permit", &pool, build).await?;
    ///     let notice: PermitNotice = step.wait("permitted", &permit).await?;
    ///     Ok(notice.grant.filter(|_| notice.kind == PermitNoticeKind::Granted))
    /// }
    ///
    /// async fn give_back(cleanup: &mut Cleanup, id: &str) -> HandlerResult {
    ///     let pool = Permits::named("agent-runs");
    ///     let Some(permit) = cleanup.main_request::<PermitNotice>("permit")? else { return Ok(()) };
    ///     let notice = match cleanup.main_reply(&permit)? {
    ///         MainReply::Open => {
    ///             let reply = cleanup.reply_to(&permit);
    ///             cleanup.send("withdraw", &pool, PermitsMsg::Withdraw { request: id.into(), reply }).await?;
    ///             cleanup.wait("withdrawn", &permit).await?
    ///         }
    ///         MainReply::Replied(notice) => notice,
    ///         MainReply::Closed => return Ok(()),
    ///     };
    ///     if let (PermitNoticeKind::Granted, Some(grant)) = (notice.kind, notice.grant) {
    ///         cleanup.send("release", &pool, PermitsMsg::Release { request: id.into(), grant }).await?;
    ///     }
    ///     Ok(())
    /// }
    ///
    /// assert!(PermitsMsg::acquire_with("").is_err());
    /// ```
    pub fn acquire_with(
        request: impl Into<String>,
    ) -> Result<impl FnOnce(ReplyTo<PermitNotice>) -> PermitsMsg + Send, InvalidPermits> {
        let request = request.into();
        check_request(&request)?;
        Ok(move |reply| PermitsMsg::AcquireWithReply { request, reply })
    }
}

/// What a notice of a pool says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PermitNoticeKind {
    /// The request holds a permit, with its grant number.
    Granted,
    /// The request waits in the queue.
    Queued,
    /// The queue was full: nothing was recorded.
    Refused,
    /// An audit asks the request to check in: a holder whose work is confirmed stopped releases, a waiting request
    /// that gave up cancels, one still working ignores it.
    Check,
    /// A `Withdraw` or a `Cancel` ended the request of a flow run before its grant: it is never granted. Only a flow
    /// run gets it.
    Cancelled,
}

/// A notice of a pool to the target of a request, sent as the message type of its `Acquire`, or to a flow run as the
/// `Reply` to its `AcquireWithReply`. A host's family takes it as a variant such as `Permit(PermitNotice)`.
///
/// On the wire: `{"pool":"builds","request":"b1-attempt-1","kind":"granted","grant":4}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PermitNotice {
    /// The pool: the key of its address.
    pub pool: String,
    /// The request it is about.
    pub request: String,
    /// What it says.
    pub kind: PermitNoticeKind,
    /// The grant number, set for a holder: pass it to the guarded resource, and name it in the `Release`.
    #[serde(default)]
    pub grant: Option<u64>,
}

/// A holder of a permit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PermitHolder {
    /// The request; not empty, at most 200 characters, without NUL.
    #[schemars(length(min = 1, max = 200))]
    pub request: String,
    /// The target of its notices: an actor, or the flow run of `replyRequest`.
    pub to: ActorAddress,
    /// The message type of its notices, for a request of an actor; not empty, at most 200 characters, without NUL.
    /// Absent for a request of a flow run. An entry has exactly one of `messageType` and `replyRequest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 200))]
    pub message_type: Option<String>,
    /// The id of the request message of the flow run `to`, for an `AcquireWithReply`: its notices go to the run as the
    /// `Reply` to it. Absent for a request of an actor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_request: Option<MessageId>,
    /// Its grant number: at least 1, below the pool's `nextGrant`.
    #[schemars(range(min = 1))]
    pub grant: u64,
    /// True once a `granted` notice to it committed; while false, a grant `Notify` that is refused or finds its target
    /// gone frees the permit.
    pub notified: bool,
    /// The headers of its `Acquire`, without trace context and within 1,024 bytes of names and values: the pool sets
    /// them on its own `Notify` for this request, so `CopyHeaders` carries them on to the notice; absent: none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// The correlation id of its `Acquire`, given to its notices sent in later turns; absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    /// When it got its permit: the store time of the turn that granted it. Absent when an
    /// older version of Cicada granted it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
}

/// A request waiting for a permit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitingRequest {
    /// The request; not empty, at most 200 characters, without NUL.
    #[schemars(length(min = 1, max = 200))]
    pub request: String,
    /// The target of its notices: an actor, or the flow run of `replyRequest`.
    pub to: ActorAddress,
    /// The message type of its notices, for a request of an actor; not empty, at most 200 characters, without NUL.
    /// Absent for a request of a flow run. An entry has exactly one of `messageType` and `replyRequest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 200))]
    pub message_type: Option<String>,
    /// The id of the request message of the flow run `to`, for an `AcquireWithReply`: its notices go to the run as the
    /// `Reply` to it. Absent for a request of an actor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_request: Option<MessageId>,
    /// The headers of its `Acquire`, without trace context and within 1,024 bytes of names and values: the pool sets
    /// them on its own `Notify` for this request, so `CopyHeaders` carries them on to the notice; absent: none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// The correlation id of its `Acquire`, given to its notices sent in later turns; absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    /// When it joined the queue: the store time of the turn that queued it. Absent when an
    /// older version of Cicada queued it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
}

/// A state or a message of a pool out of its bounds; it prints why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InvalidPermits(String);

/// The state of a [`Permits`] pool: its capacity and queue bound, given at its create, its holders in the order they
/// were granted, its waiting requests in FIFO order, and the next grant number. Build it with `PermitsState::new`; a
/// decoded state is checked the same way.
///
/// On the wire: `{"capacity":4,"maxWaiting":100,"nextGrant":1,"holders":[],"waiting":[]}`; `nextGrant`, `holders` and
/// `waiting` may be left out of a create.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", try_from = "RawState")]
pub struct PermitsState {
    /// The most holders that are granted at once; after a shrink more may hold until they release.
    pub capacity: u32,
    /// The most waiting requests; fixed at the create.
    pub max_waiting: u32,
    /// The number of the next grant; it only goes up.
    pub next_grant: u64,
    /// The holders, in the order they were granted.
    pub holders: Vec<PermitHolder>,
    /// The waiting requests, in FIFO order.
    pub waiting: Vec<WaitingRequest>,
}

/// The wire form of a [`PermitsState`], unchecked: its schema is the contract's.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct RawState {
    /// The most holders that are granted at once; 0 through 1000, 0 pauses the pool. After a shrink more may hold
    /// until they release.
    #[schemars(range(max = 1000))]
    capacity: u32,
    /// The most waiting requests; 0 through 1000.
    #[schemars(range(max = 1000))]
    max_waiting: u32,
    /// The number of the next grant, at least 1; it only goes up. Absent: 1.
    #[serde(default = "first_grant")]
    #[schemars(range(min = 1))]
    next_grant: u64,
    /// The holders, in the order they were granted, each request ID once in the books; absent: none.
    #[serde(default)]
    holders: Vec<PermitHolder>,
    /// The waiting requests, in FIFO order, at most `maxWaiting`, each request ID once in the books; absent: none.
    #[serde(default)]
    waiting: Vec<WaitingRequest>,
}

fn first_grant() -> u64 {
    1
}

impl TryFrom<RawState> for PermitsState {
    type Error = InvalidPermits;

    fn try_from(raw: RawState) -> Result<Self, InvalidPermits> {
        let state = Self {
            capacity: raw.capacity,
            max_waiting: raw.max_waiting,
            next_grant: raw.next_grant,
            holders: raw.holders,
            waiting: raw.waiting,
        };
        state.check()?;
        Ok(state)
    }
}

impl PermitsState {
    /// A pool that grants at most `capacity` permits at once and queues at most `max_waiting` requests, with no holders,
    /// no waiting requests and next grant number 1. Fails unless both are 0 through 1,000; a capacity of 0 pauses the
    /// pool.
    ///
    /// ```
    /// use cicada_actors::PermitsState;
    ///
    /// let state = PermitsState::new(4, 100)?;
    /// assert_eq!(serde_json::to_value(&state)?, serde_json::json!({
    ///     "capacity": 4, "maxWaiting": 100, "nextGrant": 1, "holders": [], "waiting": []}));
    /// assert!(PermitsState::new(1001, 100).is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn new(capacity: u32, max_waiting: u32) -> Result<Self, InvalidPermits> {
        let state = Self { capacity, max_waiting, next_grant: 1, holders: Vec::new(), waiting: Vec::new() };
        state.check()?;
        Ok(state)
    }

    fn check(&self) -> Result<(), InvalidPermits> {
        check_capacity(self.capacity)?;
        if self.max_waiting > MAX_SIZE {
            return Err(InvalidPermits(format!("maxWaiting must be 0 through {MAX_SIZE}, was {}", self.max_waiting)));
        }
        if self.next_grant == 0 {
            return Err(InvalidPermits("nextGrant must be at least 1".to_owned()));
        }
        if self.waiting.len() > self.max_waiting as usize {
            return Err(InvalidPermits(format!(
                "at most maxWaiting ({}) requests wait, had {}",
                self.max_waiting,
                self.waiting.len()
            )));
        }
        let mut seen = HashSet::new();
        let held =
            self.holders.iter().map(|h| (&h.request, &h.message_type, &h.reply_request, &h.headers, &h.correlation_id));
        let waiting =
            self.waiting.iter().map(|w| (&w.request, &w.message_type, &w.reply_request, &w.headers, &w.correlation_id));
        for (request, message_type, reply_request, kept, correlation_id) in held.chain(waiting) {
            check_request(request)?;
            match (message_type, reply_request) {
                (Some(message_type), None) => check_message_type(message_type)?,
                (None, Some(_)) => {}
                (Some(_), Some(_)) => {
                    return Err(InvalidPermits(format!(
                        "the request '{request}' has both a messageType and a replyRequest"
                    )));
                }
                (None, None) => {
                    return Err(InvalidPermits(format!(
                        "the request '{request}' has neither a messageType nor a replyRequest"
                    )));
                }
            }
            headers::check(kept, correlation_id.as_deref()).map_err(InvalidPermits)?;
            if !seen.insert(request.as_str()) {
                return Err(InvalidPermits(format!("the request '{request}' is in the books twice")));
            }
        }
        if let Some(holder) = self.holders.iter().find(|h| h.grant == 0 || h.grant >= self.next_grant) {
            return Err(InvalidPermits(format!(
                "a grant is at least 1 and below nextGrant ({}), was {}",
                self.next_grant, holder.grant
            )));
        }
        Ok(())
    }
}

fn check_capacity(capacity: u32) -> Result<(), InvalidPermits> {
    if capacity > MAX_SIZE {
        return Err(InvalidPermits(format!("capacity must be 0 through {MAX_SIZE}, was {capacity}")));
    }
    Ok(())
}

fn check_request(request: &str) -> Result<(), InvalidPermits> {
    let length = request.chars().count();
    if length == 0 || length > MAX_REQUEST_LENGTH || request.contains('\0') {
        return Err(InvalidPermits(format!(
            "a request ID must be 1 through {MAX_REQUEST_LENGTH} characters without NUL, had {length}"
        )));
    }
    Ok(())
}

fn check_message_type(message_type: &str) -> Result<(), InvalidPermits> {
    let length = message_type.chars().count();
    if length == 0 || length > MAX_TYPE_LENGTH || message_type.contains('\0') {
        return Err(InvalidPermits(format!(
            "messageType must be 1 through {MAX_TYPE_LENGTH} characters without NUL, had {length}"
        )));
    }
    Ok(())
}

/// The permit pool type. It has no settings: the capacity and the queue bound are in the state of each pool, given at
/// its create; a create of a pool that exists changes nothing. It never stops itself.
///
/// Each `Acquire` is answered in its own commit, with the crate's shared retry policy: `granted` with the next grant
/// number when fewer hold than the capacity and nobody waits, `queued` when the queue has room, `refused` otherwise. So
/// a target that is gone rejects the commit and nothing is recorded. After every message, while fewer hold than the
/// capacity and requests wait, the head of the queue becomes a holder with the next grant number, in the commit that
/// made room; its `granted` notice follows in a `Notify` that the pool sends itself, and so does each `check` of an
/// `Audit`. A `Notify` reads the state when it runs, so a holder that is gone fails only its own notice.
///
/// A request keeps the headers of its first `Acquire`, without trace context and within 1,024 bytes, and its
/// correlation id. Each `Notify` for it carries them, so with `CopyHeaders` on the node a notice sent in a later turn,
/// such as a grant in another session's `Release`, carries the requester's work id, not the releaser's. A request
/// without a header stores none, and its notices then take that header of the turn that sends them.
///
/// A delivered permit comes back only by a `Release` that names its grant number, from the holder or an operator; no
/// timeout and no audit frees one. A holder that is gone before its `granted` notice ever committed costs nothing: the
/// pool watches itself, and the `Failed` of its own grant `Notify` frees that permit and grants the next waiter. Only a
/// notice that was refused or whose target is gone does so: one that failed for another cause, such as a read of the
/// store that failed on every attempt, keeps the holder and is sent again. A failed `check` frees nothing, and no
/// `check` goes to a holder before its `granted` committed.
///
/// A flow run acquires with `AcquireWithReply` (ADR 0091): its request acts as an actor's, with the run as the target,
/// and gets exactly one answer as the run's `Reply`, with the request's headers and correlation id: `granted`, in its
/// commit or later through a `Notify`; `refused`; or `cancelled` in the commit of the `Withdraw` or `Cancel` that ends
/// it. A `Withdraw` also ends a request that still waits in the pool's mailbox for its retry (ADR 0111). The run never
/// gets `queued` nor a `check`. The pool watches the run of each such request with
/// [`Turn::watch_existing`](cicada::Turn::watch_existing) from the commit that first records it, and unwatches it at
/// the end of the turn after which the run holds and waits for nothing. Its deletion frees the run's permits and takes its
/// requests out of the queue, also when work the run started still runs; an actor's request stays unwatched. Rarely,
/// a run deleted and created again at the same address loses its entries to the old run's `Stopped`, even with a
/// fresh request ID, when that `Stopped` turn is retried after the new run's request.
///
/// Bad input is refused for good with the state unchanged: a capacity above 1,000, a request ID or message type out of
/// bounds, a reply route to the pool itself, and a target or message type the send refuses (no registered type, or a
/// type that does not take the message); a read of the store that fails is tried again.
#[derive(Debug, Clone, Copy, Default)]
pub struct PermitsActor;

impl Actor for PermitsActor {
    type Ref = Permits;
    type State = PermitsState;
    /// 2: `Withdraw`. 3: `since` of holders and waiting requests.
    const VERSION: u32 = 3;

    async fn handle(&self, turn: &mut Turn<Self>, message: PermitsMsg) -> HandlerResult {
        let before = runs(turn.state());
        match message {
            PermitsMsg::Acquire { request, to, message_type } => {
                check_request(&request).map_err(HandlerError::permanent)?;
                check_message_type(&message_type).map_err(HandlerError::permanent)?;
                acquire(turn, request, to, Some(message_type), None).await?;
            }
            PermitsMsg::AcquireWithReply { request, reply } => {
                check_request(&request).map_err(HandlerError::permanent)?;
                if &reply.run == turn.self_address() {
                    return Err(HandlerError::permanent("a reply route's run cannot be the pool itself"));
                }
                acquire(turn, request, reply.run, None, Some(reply.request)).await?;
            }
            PermitsMsg::Release { request, grant } => {
                check_request(&request).map_err(HandlerError::permanent)?;
                if let Some(i) = turn.state().holders.iter().position(|h| h.request == request && h.grant == grant) {
                    turn.state_mut().holders.remove(i);
                }
            }
            PermitsMsg::Cancel { request } => {
                check_request(&request).map_err(HandlerError::permanent)?;
                if let Some(i) = turn.state().waiting.iter().position(|w| w.request == request) {
                    let waiting = turn.state_mut().waiting.remove(i);
                    let answer = waiting.answer();
                    if answer.is_route() {
                        tell(turn, &answer, &request, PermitNoticeKind::Cancelled, None).await?;
                    }
                }
            }
            PermitsMsg::Withdraw { request, reply } => {
                check_request(&request).map_err(HandlerError::permanent)?;
                if &reply.run == turn.self_address() {
                    return Err(HandlerError::permanent("a reply route's run cannot be the pool itself"));
                }
                withdraw(turn, request, reply).await?;
            }
            PermitsMsg::Resize { capacity } => {
                check_capacity(capacity).map_err(HandlerError::permanent)?;
                if turn.state().capacity != capacity {
                    turn.state_mut().capacity = capacity;
                }
            }
            PermitsMsg::Audit => {
                let state = turn.state();
                let held = state.holders.iter().filter(|h| h.notified && h.reply_request.is_none());
                let held = held.map(|h| (h.request.clone(), h.headers.clone(), h.correlation_id.clone()));
                let waiting = state.waiting.iter().filter(|w| w.reply_request.is_none());
                let waiting = waiting.map(|w| (w.request.clone(), w.headers.clone(), w.correlation_id.clone()));
                let requests: Vec<Notice> = held.chain(waiting).collect();
                notify_later(turn, requests, true)?;
            }
            PermitsMsg::Notify { request, check } => {
                check_request(&request).map_err(HandlerError::permanent)?;
                if turn.message().from.as_ref() == Some(turn.self_address()) {
                    notify(turn, &request, check).await?;
                }
            }
            PermitsMsg::Failed(failed) if turn.message().notification => undelivered(turn, &failed)?,
            PermitsMsg::Stopped(stopped) if turn.message().notification => went_away(turn, &stopped.actor),
            PermitsMsg::Failed(_) | PermitsMsg::Stopped(_) => {}
        }
        grant_waiting(turn)?;
        follow(turn, before)
    }
}

/// Where the notices of a request go, with what they carry: an actor in a message type, or a flow run as the `Reply`
/// to its request message, with the request's kept headers and correlation id.
struct Answer {
    to: ActorAddress,
    message_type: Option<String>,
    reply_request: Option<MessageId>,
    headers: BTreeMap<String, String>,
    correlation_id: Option<String>,
}

impl Answer {
    /// True for a flow run's reply route.
    fn is_route(&self) -> bool {
        self.reply_request.is_some()
    }
}

impl PermitHolder {
    fn answer(&self) -> Answer {
        Answer {
            to: self.to.clone(),
            message_type: self.message_type.clone(),
            reply_request: self.reply_request.clone(),
            headers: self.headers.clone(),
            correlation_id: self.correlation_id.clone(),
        }
    }
}

impl WaitingRequest {
    fn answer(&self) -> Answer {
        Answer {
            to: self.to.clone(),
            message_type: self.message_type.clone(),
            reply_request: self.reply_request.clone(),
            headers: self.headers.clone(),
            correlation_id: self.correlation_id.clone(),
        }
    }
}

/// The flow runs of the requests in the books.
fn runs(state: &PermitsState) -> HashSet<ActorAddress> {
    let held = state.holders.iter().filter(|h| h.reply_request.is_some()).map(|h| &h.to);
    let waiting = state.waiting.iter().filter(|w| w.reply_request.is_some()).map(|w| &w.to);
    held.chain(waiting).cloned().collect()
}

/// Watches the runs new since `before` with `watch_existing`, so one deleted before this commit is told of too, and
/// unwatches those that hold and wait for nothing now.
fn follow(turn: &mut Turn<PermitsActor>, before: HashSet<ActorAddress>) -> HandlerResult {
    let after = runs(turn.state());
    let mut new: Vec<&ActorAddress> = after.difference(&before).collect();
    let mut left: Vec<&ActorAddress> = before.difference(&after).collect();
    new.sort();
    left.sort();
    for run in new {
        turn.watch_existing(run)?;
    }
    for run in left {
        turn.unwatch(run)?;
    }
    Ok(())
}

/// Frees the permits of the flow run `actor`, which was deleted, and takes its requests out of the queue.
fn went_away(turn: &mut Turn<PermitsActor>, actor: &ActorAddress) {
    let gone = |to: &ActorAddress, reply_request: &Option<MessageId>| reply_request.is_some() && to == actor;
    let state = turn.state();
    if !state.holders.iter().any(|h| gone(&h.to, &h.reply_request))
        && !state.waiting.iter().any(|w| gone(&w.to, &w.reply_request))
    {
        return;
    }
    let state = turn.state_mut();
    state.holders.retain(|h| !gone(&h.to, &h.reply_request));
    state.waiting.retain(|w| !gone(&w.to, &w.reply_request));
}

/// Answers an `Acquire` or `AcquireWithReply` in this commit: again for a request in the books, through its first
/// target, otherwise by a grant, a place in the queue, or a refusal that records nothing. A flow run gets no `queued`.
async fn acquire(
    turn: &mut Turn<PermitsActor>,
    request: String,
    to: ActorAddress,
    message_type: Option<String>,
    reply_request: Option<MessageId>,
) -> HandlerResult {
    let state = turn.state();
    if let Some(i) = state.holders.iter().position(|h| h.request == request) {
        let holder = &state.holders[i];
        let (answer, grant, notified) = (holder.answer(), holder.grant, holder.notified);
        tell(turn, &answer, &request, PermitNoticeKind::Granted, Some(grant)).await?;
        if !notified {
            turn.state_mut().holders[i].notified = true;
        }
        return Ok(());
    }
    if let Some(waiting) = state.waiting.iter().find(|w| w.request == request) {
        let answer = waiting.answer();
        if answer.is_route() {
            return Ok(());
        }
        return tell(turn, &answer, &request, PermitNoticeKind::Queued, None).await;
    }
    let kept = headers::kept(&turn.message().headers, turn.self_address());
    let correlation_id = turn.message().correlation_id.clone();
    let since = Some(turn.now());
    let asked = WaitingRequest { request, to, message_type, reply_request, headers: kept, correlation_id, since };
    let answer = asked.answer();
    let state = turn.state();
    if state.holders.len() < state.capacity as usize && state.waiting.is_empty() {
        let grant = state.next_grant;
        let next_grant = next_grant(grant)?;
        tell(turn, &answer, &asked.request, PermitNoticeKind::Granted, Some(grant)).await?;
        let state = turn.state_mut();
        state.next_grant = next_grant;
        let WaitingRequest { request, to, message_type, reply_request, headers, correlation_id, since } = asked;
        let notified = true;
        let holder =
            PermitHolder { request, to, message_type, reply_request, grant, notified, headers, correlation_id, since };
        state.holders.push(holder);
    } else if state.waiting.len() < state.max_waiting as usize {
        if !answer.is_route() {
            tell(turn, &answer, &asked.request, PermitNoticeKind::Queued, None).await?;
        }
        turn.state_mut().waiting.push(asked);
    } else {
        tell(turn, &answer, &asked.request, PermitNoticeKind::Refused, None).await?;
    }
    Ok(())
}

/// Ends the request of the route `reply` and answers it in this commit: `cancelled` for a waiting one and for one not
/// in the books, whose message is cancelled when it is still in the pool's mailbox; `granted` for a holder.
async fn withdraw(turn: &mut Turn<PermitsActor>, request: String, reply: ReplyTo<PermitNotice>) -> HandlerResult {
    let asked =
        |to: &ActorAddress, message: &Option<MessageId>| *to == reply.run && *message == Some(reply.request.clone());
    let state = turn.state();
    if let Some(i) = state.waiting.iter().position(|w| asked(&w.to, &w.reply_request)) {
        let waiting = turn.state_mut().waiting.remove(i);
        return tell(turn, &waiting.answer(), &waiting.request, PermitNoticeKind::Cancelled, None).await;
    }
    if let Some(i) = state.holders.iter().position(|h| asked(&h.to, &h.reply_request)) {
        let holder = &state.holders[i];
        let (answer, request, grant) = (holder.answer(), holder.request.clone(), holder.grant);
        tell(turn, &answer, &request, PermitNoticeKind::Granted, Some(grant)).await?;
        turn.state_mut().holders[i].notified = true;
        return Ok(());
    }
    // The pool runs one turn at a time, so a request not in the books was handled, failed, or waits in the mailbox.
    turn.cancel(&reply.request).map_err(HandlerError::permanent_from)?;
    let answer = Answer {
        to: reply.run,
        message_type: None,
        reply_request: Some(reply.request),
        headers: headers::kept(&turn.message().headers, turn.self_address()),
        correlation_id: turn.message().correlation_id.clone(),
    };
    tell(turn, &answer, &request, PermitNoticeKind::Cancelled, None).await
}

/// The grant number after `grant`; refused for good when the numbers are used up.
fn next_grant(grant: u64) -> Result<u64, HandlerError> {
    grant.checked_add(1).ok_or_else(|| HandlerError::permanent("the grant numbers of this pool are used up"))
}

/// Makes the head of the queue a holder while fewer hold than the capacity, and sends each its `granted` notice in a
/// turn of its own.
fn grant_waiting(turn: &mut Turn<PermitsActor>) -> HandlerResult {
    let since = Some(turn.now());
    let mut granted = Vec::new();
    loop {
        let state = turn.state();
        if state.holders.len() >= state.capacity as usize || state.waiting.is_empty() {
            break;
        }
        let grant = state.next_grant;
        let next_grant = next_grant(grant)?;
        let state = turn.state_mut();
        let WaitingRequest { request, to, message_type, reply_request, headers, correlation_id, since: _ } =
            state.waiting.remove(0);
        state.next_grant = next_grant;
        granted.push((request.clone(), headers.clone(), correlation_id.clone()));
        let notified = false;
        let holder =
            PermitHolder { request, to, message_type, reply_request, grant, notified, headers, correlation_id, since };
        state.holders.push(holder);
    }
    notify_later(turn, granted, false)
}

/// A request to notify, with the headers and the correlation id of its `Acquire`.
type Notice = (String, BTreeMap<String, String>, Option<String>);

/// Sends the pool one `Notify` for each request, with the shared retry policy and the headers and correlation id of
/// the request's `Acquire`, and watches the pool itself, so it hears of a `Notify` that fails.
fn notify_later(turn: &mut Turn<PermitsActor>, requests: Vec<Notice>, check: bool) -> HandlerResult {
    if requests.is_empty() {
        return Ok(());
    }
    for (request, kept, correlation_id) in requests {
        let options = headers::step_options(&kept, correlation_id.as_deref());
        turn.send_self_with(PermitsMsg::Notify { request, check }, options)?;
    }
    let itself = turn.self_address().clone();
    turn.watch(&itself)?;
    Ok(())
}

/// Sends `request` what is true now: a holder its `granted` notice, marked as notified, or its `check` with the grant
/// number once it was told of its grant; a waiting request its `check`; nothing otherwise. A waiter checked by an audit
/// may be granted before its `check` runs: it gets no `check` until its `granted` committed. A flow run gets no
/// `check`.
async fn notify(turn: &mut Turn<PermitsActor>, request: &str, check: bool) -> HandlerResult {
    let state = turn.state();
    if let Some(i) = state.holders.iter().position(|h| h.request == request) {
        let holder = &state.holders[i];
        let (answer, grant, notified) = (holder.answer(), holder.grant, holder.notified);
        if check && (!notified || answer.is_route()) {
            return Ok(());
        }
        let kind = if check { PermitNoticeKind::Check } else { PermitNoticeKind::Granted };
        tell(turn, &answer, request, kind, Some(grant)).await?;
        if !check && !notified {
            turn.state_mut().holders[i].notified = true;
        }
    } else if let Some(waiting) = state.waiting.iter().find(|w| w.request == request)
        && check
        && waiting.reply_request.is_none()
    {
        let answer = waiting.answer();
        tell(turn, &answer, request, PermitNoticeKind::Check, None).await?;
    }
    Ok(())
}

/// Sends a notice to where a request's notices go, with the shared retry policy: to an actor with this message's
/// correlation id, or to a flow run as the `Reply` to its request with the request's headers and correlation id. A send
/// the registry refuses is refused for good; a failed read of the store is tried again.
async fn tell(
    turn: &mut Turn<PermitsActor>,
    answer: &Answer,
    request: &str,
    kind: PermitNoticeKind,
    grant: Option<u64>,
) -> HandlerResult {
    let notice = PermitNotice { pool: turn.self_ref().pool.clone(), request: request.to_owned(), kind, grant };
    let sent = match &answer.reply_request {
        Some(id) => match ReplyTo::<PermitNotice>::new(answer.to.clone(), id.clone()).encode(&notice) {
            Ok((run, encoded)) => {
                let options = headers::step_options(&answer.headers, answer.correlation_id.as_deref());
                turn.send_raw(&run, &encoded.message_type, encoded.payload, options).await
            }
            Err(e) => Err(e),
        },
        None => {
            let mut options = SendOptions::new().retry(retry_policy());
            options.correlation_id = turn.message().correlation_id.clone();
            let message_type = answer.message_type.as_deref().unwrap_or_default();
            turn.send_raw(&answer.to, message_type, serde_json::to_value(notice)?, options).await
        }
    };
    match sent {
        Ok(_) => Ok(()),
        // Tried again by the retry policy of the incoming message.
        Err(e @ TurnError::Store(_)) => Err(e.into()),
        // No registered type, a type that does not take the message, or a field out of bounds.
        Err(e) => Err(HandlerError::permanent_from(e)),
    }
}

/// Handles the `Failed` of a grant `Notify` that the pool sent itself, for a holder whose `granted` notice never
/// committed. When the grant was refused or its target is gone, the causes `refused` and `commit`, it frees the permit: the
/// holder never learned its number, so no work runs under it. For any other cause, such as a read of the store that
/// failed on every attempt, the holder may be there and wait: it keeps its permit and is told again.
fn undelivered(turn: &mut Turn<PermitsActor>, failed: &Failed) -> HandlerResult {
    let itself = turn.self_address();
    if &failed.actor != itself || failed.from.as_ref() != Some(itself) {
        return Ok(());
    }
    let Ok(PermitsMsg::Notify { request, check: false }) =
        cicada::message::decode::<PermitsMsg>(&failed.message_type, &failed.payload)
    else {
        return Ok(());
    };
    let Some(i) = turn.state().holders.iter().position(|h| h.request == request && !h.notified) else {
        return Ok(());
    };
    if matches!(failed.cause, FailureCause::Refused | FailureCause::Commit) {
        turn.state_mut().holders.remove(i);
        return Ok(());
    }
    let holder = &turn.state().holders[i];
    let again = (request, holder.headers.clone(), holder.correlation_id.clone());
    notify_later(turn, vec![again], false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holder(request: &str, grant: u64) -> serde_json::Value {
        serde_json::json!({"request": request, "to": "build/b", "messageType": "Permit", "grant": grant,
            "notified": true})
    }

    fn waiting(request: &str) -> serde_json::Value {
        serde_json::json!({"request": request, "to": "build/b", "messageType": "Permit"})
    }

    fn state(extra: serde_json::Value) -> serde_json::Value {
        let mut json = serde_json::json!({"capacity": 2, "maxWaiting": 2});
        json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json
    }

    #[test]
    fn the_constructor_takes_capacity_and_queue_bound_from_0_through_1000() {
        let state = PermitsState::new(2, 10).unwrap();
        assert_eq!((state.capacity, state.max_waiting, state.next_grant), (2, 10, 1));
        assert!(state.holders.is_empty() && state.waiting.is_empty());
        assert!(PermitsState::new(0, 0).is_ok(), "a paused pool without a queue");
        assert!(PermitsState::new(1000, 1000).is_ok());
        for (capacity, max_waiting, why) in [(1001, 0, "capacity must be"), (0, 1001, "maxWaiting must be")] {
            let built = PermitsState::new(capacity, max_waiting);
            assert!(built.as_ref().is_err_and(|e| e.to_string().contains(why)), "{built:?} for {why}");
        }
    }

    #[test]
    fn a_decoded_state_is_checked_like_a_built_one() {
        let decoded: PermitsState = serde_json::from_value(state(serde_json::json!({}))).unwrap();
        assert_eq!(decoded, PermitsState::new(2, 2).unwrap(), "nextGrant, holders and waiting may be left out");
        let full = state(serde_json::json!({"nextGrant": 5, "holders": [holder("a", 3), holder("b", 4)],
            "waiting": [waiting("c"), waiting("d")]}));
        assert!(serde_json::from_value::<PermitsState>(full).is_ok());
        let long = "r".repeat(MAX_REQUEST_LENGTH + 1);
        let long_type = "T".repeat(MAX_TYPE_LENGTH + 1);
        for (extra, why) in [
            (serde_json::json!({"capacity": 1001}), "capacity must be"),
            (serde_json::json!({"maxWaiting": 1001}), "maxWaiting must be"),
            (serde_json::json!({"nextGrant": 0}), "nextGrant must be at least 1"),
            (serde_json::json!({"waiting": [waiting("a"), waiting("b"), waiting("c")]}), "at most maxWaiting"),
            (serde_json::json!({"nextGrant": 5, "holders": [holder("a", 3), holder("a", 4)]}), "twice"),
            (serde_json::json!({"nextGrant": 5, "holders": [holder("a", 3)], "waiting": [waiting("a")]}), "twice"),
            (serde_json::json!({"waiting": [waiting("a"), waiting("a")]}), "twice"),
            (serde_json::json!({"nextGrant": 3, "holders": [holder("a", 3)]}), "below nextGrant"),
            (serde_json::json!({"nextGrant": 3, "holders": [holder("a", 0)]}), "below nextGrant"),
            (serde_json::json!({"waiting": [waiting("")]}), "a request ID must be"),
            (serde_json::json!({"waiting": [waiting(&long)]}), "a request ID must be"),
            (serde_json::json!({"nextGrant": 2, "holders": [holder("a\0b", 1)]}), "a request ID must be"),
            (
                serde_json::json!({"waiting": [{"request": "a", "to": "build/b", "messageType": long_type}]}),
                "messageType must be",
            ),
        ] {
            let json = state(extra);
            let decoded = serde_json::from_value::<PermitsState>(json.clone());
            assert!(decoded.as_ref().is_err_and(|e| e.to_string().contains(why)), "{decoded:?} for {json}");
        }
        for missing in ["capacity", "maxWaiting"] {
            let mut json = state(serde_json::json!({}));
            json.as_object_mut().unwrap().remove(missing);
            assert!(serde_json::from_value::<PermitsState>(json).is_err(), "{missing} is required");
        }
    }

    #[test]
    fn more_holders_than_the_capacity_is_a_state_after_a_shrink() {
        let json = serde_json::json!({"capacity": 1, "maxWaiting": 0, "nextGrant": 3,
            "holders": [holder("a", 1), holder("b", 2)]});
        assert!(serde_json::from_value::<PermitsState>(json).is_ok());
    }

    #[test]
    fn the_acquire_helper_checks_the_request_and_the_message_type() {
        #[derive(Debug, Clone, Serialize, Deserialize)]
        struct Build;
        impl ActorRef for Build {
            const TYPE: &'static str = "build";
            type Message = PermitsMsg;
        }
        assert!(PermitsMsg::acquire("r".repeat(MAX_REQUEST_LENGTH), &Build, "Permit").is_ok());
        for (request, message_type) in [
            ("".to_owned(), "Permit".to_owned()),
            ("r".repeat(MAX_REQUEST_LENGTH + 1), "Permit".to_owned()),
            ("a\0".to_owned(), "Permit".to_owned()),
            ("a".to_owned(), "".to_owned()),
            ("a".to_owned(), "T".repeat(MAX_TYPE_LENGTH + 1)),
        ] {
            assert!(PermitsMsg::acquire(&request, &Build, &message_type).is_err(), "{request:?} {message_type:?}");
        }
    }

    /// Scenario: A state with both targets; State from before the change.
    #[test]
    fn an_entry_has_exactly_one_of_a_message_type_and_a_reply_request() {
        let route = |request: &str| serde_json::json!({"request": request, "to": "agent/r1", "replyRequest": "m1"});
        let mut held = route("a");
        held.as_object_mut().unwrap().extend([("grant".into(), 1.into()), ("notified".into(), true.into())]);
        let ok = state(serde_json::json!({"nextGrant": 2, "holders": [held], "waiting": [route("b"), waiting("c")]}));
        let decoded: PermitsState = serde_json::from_value(ok.clone()).unwrap();
        assert_eq!(decoded.holders[0].reply_request.as_ref().map(MessageId::as_str), Some("m1"));
        assert_eq!(decoded.holders[0].message_type, None);
        assert_eq!(decoded.waiting[1].message_type.as_deref(), Some("Permit"), "an old entry decodes");
        assert_eq!(serde_json::to_value(&decoded).unwrap()["waiting"][0], route("b"), "absent fields are not written");
        let mut both = route("a");
        both.as_object_mut().unwrap().insert("messageType".into(), "Permit".into());
        let mut neither = route("a");
        neither.as_object_mut().unwrap().remove("replyRequest");
        for (entry, why) in [(both, "has both"), (neither, "has neither")] {
            let decoded = serde_json::from_value::<PermitsState>(state(serde_json::json!({"waiting": [entry]})));
            assert!(decoded.as_ref().is_err_and(|e| e.to_string().contains(why)), "{decoded:?} for {why}");
        }
    }

    /// Scenario: A bad request ID in a flow.
    #[test]
    fn the_acquire_with_helper_checks_the_request_and_builds_the_route_message() {
        let route: ReplyTo<PermitNotice> =
            serde_json::from_value(serde_json::json!({"run": "agent/r1", "request": "m1"})).unwrap();
        let build = PermitsMsg::acquire_with("r1-attempt-1").unwrap();
        assert_eq!(
            serde_json::to_value(build(route)).unwrap(),
            serde_json::json!({"type": "AcquireWithReply", "request": "r1-attempt-1",
                "reply": {"run": "agent/r1", "request": "m1"}})
        );
        for request in ["".to_owned(), "r".repeat(MAX_REQUEST_LENGTH + 1), "a\0".to_owned()] {
            assert!(PermitsMsg::acquire_with(&request).is_err(), "{request:?}");
        }
    }

    #[test]
    fn grant_numbers_end_at_the_largest_number() {
        assert_eq!(next_grant(1).unwrap(), 2);
        assert!(next_grant(u64::MAX).is_err());
    }
}
