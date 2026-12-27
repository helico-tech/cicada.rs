//! A complete store held in memory.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::address::{ActorAddress, TypeName};
use crate::change::{ChangeCollector, ChangeHub, SourceState};
use crate::runtime::WorkerAbout;
use crate::store::projection::{
    self, Behind, CompleteResult, CountRows, Group, Life, ProjectionRow, ProjectionVersion, ReadRows, RemoveResult,
    ReplaceResult, RowsFilter, StoredProjection, StoredProjectionVersion, StoredRow,
};
use crate::store::support::{self, Notice, Ran, Removal, check_limit};
use crate::store::{
    ActorFilter, ActorRecord, ActorSelection, Backend, CancelResult, Claim, Clock, CommitRequest, CommitResult,
    CreateResult, DeleteResult, DeliverNowResult, EndedWake, EnqueueResult, Message, MessageFilter, MessageId,
    MessageStatus, NextTurn, NextTurnOf, NodeDetails, NodeId, NodeRecord, OutcomeRecord, OutcomeStatus, OutcomesQuery,
    OutgoingMessage, Page, PageCursor, PendingWake, RegisterResult, RemoveTypeResult, RenewResult, ReplaceStateResult,
    RetryUnless, RunningTurn, SetWatchResult, StateChange, StoreError, StoreResult, StoreStats, SystemClock,
    TurnOutcome, TypeDef, TypeStats, WorkerRecord,
};
use crate::time::{self, DEFAULT_RETENTION, Timestamp};
use crate::watch::{self, FailureCause, Watch, WatchTarget};
use async_trait::async_trait;
use serde_json::Value;

struct ActorRow {
    address: ActorAddress,
    state: Value,
    version: i64,
    created_at: Timestamp,
    /// The number of its life, which no other life gets.
    life: i64,
    epoch: i64,
    lease_owner: Option<NodeId>,
    lease_until: Option<Timestamp>,
    lease_message: Option<MessageId>,
    /// The epoch an operator asked to cancel.
    cancel_epoch: Option<i64>,
    paused: bool,
    /// The instance whose commit created this one as a child.
    parent: Option<ActorAddress>,
    /// The only claim owner that may claim it (ADR 0052).
    pinned_to: Option<NodeId>,
    /// Its labels, the parent's merged in (ADR 0098).
    labels: BTreeMap<String, String>,
    /// The store time of the latest commit of a turn of it (ADR 0094).
    last_turn_at: Option<Timestamp>,
    /// The store time of the latest claim: the start of the turn while the lease is held.
    claimed_at: Option<Timestamp>,
    /// Pending messages ordered by `(deliver_at, seq)`.
    mailbox: BTreeSet<(Timestamp, i64, MessageId)>,
}

impl ActorRow {
    fn has_valid_lease(&self, now: Timestamp) -> bool {
        self.lease_owner.is_some() && self.lease_until.is_some_and(|u| u > now)
    }

    fn clear_lease(&mut self) {
        self.lease_owner = None;
        self.lease_until = None;
        self.lease_message = None;
        self.claimed_at = None;
    }

    /// Its life, for what a projection made of it.
    fn life(&self) -> Life {
        Life { id: self.life, created_at: self.created_at }
    }

    fn snapshot(&self) -> ActorRecord {
        ActorRecord {
            address: self.address.clone(),
            state: self.state.clone(),
            version: self.version,
            created_at: self.created_at,
            paused: self.paused,
            parent: self.parent.clone(),
            pinned_to: self.pinned_to.clone(),
            labels: self.labels.clone(),
            last_turn_at: self.last_turn_at,
        }
    }

    /// The turn running now, when a lease is valid at `now`.
    fn running(&self, now: Timestamp) -> Option<RunningTurn> {
        self.has_valid_lease(now).then(|| RunningTurn {
            actor: self.address.clone(),
            message_id: self.lease_message.clone().expect("a held lease has a message"),
            node: self.lease_owner.clone().expect("a valid lease has an owner"),
            lease_until: self.lease_until.expect("a valid lease has an expiry"),
            started_at: self.claimed_at,
            cancel_requested: self.cancel_epoch == Some(self.epoch),
        })
    }

    fn head(&self) -> Option<&(Timestamp, i64, MessageId)> {
        self.mailbox.iter().next()
    }
}

/// A retained outcome with its retention: visible until `visible_until` (`None`: for the store retention), and part
/// of the trimming of its instance, in `keep_seq` order, when `keep_seq` is set.
struct OutcomeRow {
    record: OutcomeRecord,
    visible_until: Option<Timestamp>,
    keep_seq: Option<i64>,
    stripped: bool,
}

#[derive(Default)]
struct State {
    types: BTreeMap<String, TypeDef>,
    /// The names of the registered types that are paused (ADR 0140).
    paused_types: BTreeSet<TypeName>,
    actors: BTreeMap<String, ActorRow>,
    nodes: BTreeMap<String, NodeRecord>,
    workers: BTreeMap<String, WorkerRecord>,
    messages: HashMap<MessageId, Message>,
    outcomes: HashMap<MessageId, OutcomeRow>,
    /// The watches as `(target, watcher)`, in that order.
    watches: BTreeSet<(String, ActorAddress)>,
    last_seq: i64,
    last_epoch: i64,
    last_life: i64,
    last_now: Option<Timestamp>,
    /// The change hints of the operation running under the lock, published after it.
    changes: ChangeCollector,
    /// The recorded versions of each projection, by `(name, version)` (ADR 0102).
    projections: BTreeMap<(String, u32), StoredProjectionVersion>,
    /// The snapshot each projection version handled of each source, `(life, version)`, by `(name, version, source)`.
    projection_sources: BTreeMap<(String, u32, String), (Life, i64)>,
    /// The rows, by `(name, version, source, key)`.
    projection_rows: BTreeMap<(String, u32, String, String), ProjectionRow>,
}

impl State {
    /// Registers `def`; `rule` decides when its name is registered already.
    fn register(&mut self, def: TypeDef, rule: fn(TypeDef, &TypeDef) -> RegisterResult) -> RegisterResult {
        let result = match self.types.get(def.name.as_str()) {
            Some(existing) => rule(existing.clone(), &def),
            None => {
                self.types.insert(def.name.as_str().to_owned(), def.clone());
                RegisterResult::Registered(def)
            }
        };
        if let RegisterResult::Replaced { registered, .. } = &result {
            self.types.insert(registered.name.as_str().to_owned(), registered.clone());
        }
        result
    }
}

/// A complete [`Backend`] held in memory, for tests and single-process experiments. Passes the S1–S10 conformance suite
/// except S1 (durability across process restarts), which an in-memory store cannot offer.
///
/// Every operation runs under one lock and never awaits while holding it, so all operations are linearizable (S3) and
/// commits are atomic (S2). Store time never goes backwards: when the clock steps back, the store keeps the latest
/// time it handed out until the clock catches up. The change hints of an operation are collected under the lock and
/// published right after it, with no `await` in between.
pub(crate) struct InMemoryStore {
    clock: Arc<dyn Clock>,
    retention: Duration,
    state: Mutex<State>,
    closed: AtomicBool,
    hub: Arc<ChangeHub>,
}

impl Default for InMemoryStore {
    fn default() -> Self {
        Self::new(Arc::new(SystemClock), DEFAULT_RETENTION)
    }
}

impl InMemoryStore {
    /// A store on `clock` that keeps outcomes for `retention`.
    pub(crate) fn new(clock: Arc<dyn Clock>, retention: Duration) -> Self {
        Self {
            clock,
            retention,
            state: Mutex::new(State::default()),
            closed: AtomicBool::new(false),
            hub: Arc::new(ChangeHub::new(SourceState::Up)),
        }
    }

    /// A store on `clock` with the default retention.
    pub(crate) fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self::new(clock, DEFAULT_RETENTION)
    }

    /// Removes the row of `address` alone, past the rules of the store, as SQL could in a database: its mailbox and
    /// the watches it holds stay. For the conformance case of a watcher that does not exist.
    #[cfg(test)]
    pub(crate) fn remove_row_by_hand(&self, address: &ActorAddress) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).actors.remove(address.as_str());
    }

    /// Sets the creation time of `address`, past the rules of the store, as SQL could in a database.
    #[cfg(test)]
    pub(crate) fn set_created_at_by_hand(&self, address: &ActorAddress, at: Timestamp) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.actors.get_mut(address.as_str()).expect("the actor exists").created_at = at;
    }

    /// The instances whose URIs start with `prefix`, in URI order, after `cursor` when it is given.
    fn prefix_rows<'a>(
        s: &'a State,
        prefix: &'a str,
        cursor: Option<&PageCursor>,
    ) -> impl Iterator<Item = &'a ActorRow> + 'a {
        use std::ops::Bound;
        let start = match cursor {
            Some(c) => Bound::Excluded(c.0.clone()),
            None => Bound::Included(prefix.to_owned()),
        };
        s.actors
            .range((start, Bound::Unbounded))
            .map(|(_, r)| r)
            .skip_while(move |r| !r.address.as_str().starts_with(prefix) && r.address.as_str() < prefix)
            .take_while(move |r| r.address.as_str().starts_with(prefix))
    }

    /// The rows under the prefix of `filter` after `cursor` that pass it, in address order.
    fn filtered_rows<'a>(
        s: &'a State,
        filter: &'a ActorFilter,
        cursor: Option<&PageCursor>,
    ) -> impl Iterator<Item = &'a ActorRow> + 'a {
        Self::prefix_rows(s, &filter.prefix, cursor)
            .filter(move |r| filter.matches(r.address.as_str(), &r.labels, r.paused))
    }

    fn locked<T>(&self, f: impl FnOnce(&mut State, Timestamp) -> StoreResult<T>) -> StoreResult<T> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(StoreError::unavailable("Store is closed"));
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut now = time::truncate(self.clock.now());
        if let Some(last) = state.last_now
            && last > now
        {
            now = last;
        }
        state.last_now = Some(now);
        let result = f(&mut state, now);
        let mut changes = std::mem::take(&mut state.changes);
        drop(state);
        if result.is_ok() {
            self.hub.publish_collected(&mut changes);
        }
        result
    }

    fn cutoff(&self, now: Timestamp) -> Timestamp {
        time::sub(now, self.retention)
    }

    fn is_visible(&self, row: &OutcomeRow, now: Timestamp) -> bool {
        match row.visible_until {
            Some(until) => until > now,
            None => row.record.finished_at > self.cutoff(now),
        }
    }

    /// Still within the dedup window (or kept visible longer than it).
    fn is_retained(&self, row: &OutcomeRow, now: Timestamp) -> bool {
        row.record.finished_at > self.cutoff(now) || self.is_visible(row, now)
    }

    fn is_id_in_use(&self, s: &State, id: &MessageId, now: Timestamp) -> bool {
        s.messages.contains_key(id) || s.outcomes.get(id).is_some_and(|r| self.is_retained(r, now))
    }

    fn live_outcome(&self, s: &State, id: &MessageId, now: Timestamp) -> Option<OutcomeRecord> {
        s.outcomes.get(id).filter(|r| self.is_visible(r, now)).map(|r| r.record.clone())
    }

    fn insert(
        &self,
        s: &mut State,
        message: OutgoingMessage,
        now: Timestamp,
        notification: bool,
    ) -> StoreResult<Message> {
        let deliver_at = message.delivery.resolve(now).map_err(|e| StoreError::Invalid(e.0))?;
        s.outcomes.remove(&message.id); // an expired, not yet swept outcome with the same id
        s.last_seq += 1;
        let stored = message.into_message(deliver_at, s.last_seq, notification);
        let row = s.actors.get_mut(stored.to.as_str()).expect("target exists");
        row.mailbox.insert((stored.deliver_at, stored.seq, stored.id.clone()));
        s.messages.insert(stored.id.clone(), stored.clone());
        Ok(stored)
    }

    fn enqueue_locked(&self, s: &mut State, message: OutgoingMessage, now: Timestamp) -> StoreResult<EnqueueResult> {
        if self.is_id_in_use(s, &message.id, now) {
            return Ok(EnqueueResult::Duplicate(message.id));
        }
        if !s.actors.contains_key(message.to.as_str()) {
            let Some(state) = Self::first_state(s, &message.to) else {
                return Ok(EnqueueResult::NoSuchInstance);
            };
            // Nothing rolls back here: what can refuse the message comes before the create.
            message.delivery.resolve(now).map_err(|e| StoreError::Invalid(e.0))?;
            Self::create_locked(s, &message.to, state, None, None, BTreeMap::new(), now);
        }
        Ok(EnqueueResult::Enqueued(self.insert(s, message, now, false)?))
    }

    /// The state in which a message creates the instance at `address`, when its type has one (ADR 0118).
    fn first_state(s: &State, address: &ActorAddress) -> Option<Value> {
        support::first_state(&s.types.get(address.type_name().as_str())?.contract).cloned()
    }

    /// The page `query` asks for, of the visible outcomes.
    fn outcome_page(&self, query: &OutcomesQuery) -> StoreResult<Page<OutcomeRecord>> {
        let (limit, newest_first) = (query.page_size(), query.newest_first);
        check_limit(limit)?;
        let after = query.cursor.as_ref().map(support::decode_outcome_cursor).transpose()?;
        let in_order = |a: (i64, &str), b: (i64, &str)| if newest_first { b.cmp(&a) } else { a.cmp(&b) };
        fn place(r: &OutcomeRecord) -> (i64, &str) {
            (time::to_micros(r.finished_at), r.message_id.as_str())
        }
        self.locked(|s, now| {
            let mut looked: Vec<&OutcomeRecord> = s
                .outcomes
                .values()
                .filter(|r| self.is_visible(r, now) && query.looks_at(&r.record))
                .map(|r| &r.record)
                .filter(|r| after.as_ref().is_none_or(|(at, id)| in_order(place(r), (*at, id)).is_gt()))
                .collect();
            looked.sort_by(|a, b| in_order(place(a), place(b)));
            let cursor = |o: &OutcomeRecord| support::outcome_cursor(o.finished_at, &o.message_id);
            Ok(looked_page(looked.into_iter(), query.bound(), limit, |o| query.matches(o), cursor))
        })
    }

    fn finish(
        &self,
        s: &mut State,
        message: Message,
        status: OutcomeStatus,
        error: Option<String>,
        ran: Option<Ran>,
        now: Timestamp,
    ) -> OutcomeRecord {
        s.messages.remove(&message.id);
        let (node, started_at) = ran.map_or((None, None), |ran| (Some(ran.node), ran.started_at));
        let record = OutcomeRecord {
            message_id: message.id.clone(),
            actor: message.to.clone(),
            status,
            error: error.clone(),
            finished_at: now,
            envelope: message.clone(),
            retried_by: None,
            dismissed_at: None,
            node,
            started_at,
        };
        let kept = if support::removed_at_once(&message, status) {
            OutcomeRecord { error: None, envelope: support::stripped(&message), ..record.clone() }
        } else {
            record.clone()
        };
        let keep_last = support::keep_last(&message, status);
        let keep_seq = keep_last.map(|_| {
            s.last_seq += 1;
            s.last_seq
        });
        s.outcomes.insert(
            message.id.clone(),
            OutcomeRow {
                record: kept,
                visible_until: support::visible_until(&message, status, now),
                keep_seq,
                stripped: false,
            },
        );
        if let Some(count) = keep_last {
            self.trim(s, &message.to, status, count as usize, now);
        }
        record
    }

    /// Hides the visible keep-last outcomes of `actor` with `status` beyond the newest `count`.
    fn trim(&self, s: &mut State, actor: &ActorAddress, status: OutcomeStatus, count: usize, now: Timestamp) {
        let mut rows: Vec<(i64, MessageId)> = s
            .outcomes
            .iter()
            .filter(|(_, r)| {
                r.keep_seq.is_some() && &r.record.actor == actor && r.record.status == status && self.is_visible(r, now)
            })
            .map(|(id, r)| (r.keep_seq.unwrap_or_default(), id.clone()))
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        for (_, id) in rows.into_iter().skip(count) {
            if let Some(r) = s.outcomes.get_mut(&id) {
                r.visible_until = Some(now);
            }
        }
    }

    /// `root` and every descendant, in address order. The set of the addresses seen keeps each once, so the walk ends
    /// on parent links that form a cycle.
    fn tree(s: &State, root: &ActorAddress) -> BTreeSet<ActorAddress> {
        let mut seen = BTreeSet::from([root.clone()]);
        let mut level = vec![root.clone()];
        while !level.is_empty() {
            let next: Vec<ActorAddress> = s
                .actors
                .values()
                .filter(|r| r.parent.as_ref().is_some_and(|p| level.contains(p)) && !seen.contains(&r.address))
                .map(|r| r.address.clone())
                .collect();
            seen.extend(next.iter().cloned());
            level = next;
        }
        seen
    }

    /// Removes every instance of `tree` with its mailbox and the watches it holds as a watcher; returns how many
    /// messages were purged.
    fn remove_all(&self, s: &mut State, tree: &BTreeSet<ActorAddress>, now: Timestamp) -> usize {
        let mut purged = 0;
        for address in tree {
            purged += self.purge_mailbox(s, address, now);
            if s.actors.remove(address.as_str()).is_some() {
                s.changes.add(address);
            }
        }
        s.watches.retain(|(_, watcher)| !tree.contains(watcher));
        // The projection data of a removed actor goes with it (ADR 0102).
        let removed: BTreeSet<&str> = tree.iter().map(ActorAddress::as_str).collect();
        s.projection_rows.retain(|(_, _, source, _), _| !removed.contains(source.as_str()));
        s.projection_sources.retain(|(_, _, source), _| !removed.contains(source.as_str()));
        purged
    }

    /// The notices of an event: `absent`, the `Stopped` of the absent targets of the commit's `watch_existing`, the
    /// `Failed` of `failed` (a message that ends `failed`, with its error) for the watchers of its failure, and a
    /// `Stopped` of each actor of `removed` for the watchers of its address. A watcher the event removes gets nothing;
    /// one that does not exist gets nothing and loses its watches.
    fn notices(
        s: &mut State,
        absent: Vec<Notice>,
        failed: Option<(&Message, &str, FailureCause)>,
        removed: Option<(&Removal, &BTreeSet<ActorAddress>)>,
    ) -> Vec<Notice> {
        let mut notices = absent;
        if let Some((message, error, cause)) = failed {
            let targets = watch::failure_targets(&message.to);
            let watchers: BTreeSet<&ActorAddress> =
                s.watches.iter().filter(|(target, _)| targets.contains(target)).map(|(_, w)| w).collect();
            notices.extend(watchers.into_iter().map(|w| Notice::failed(message, error, cause, w)));
        }
        if let Some((removal, tree)) = removed {
            for actor in tree {
                let watchers = s.watches.iter().filter(|(target, _)| target == actor.as_str()).map(|(_, w)| w);
                notices.extend(watchers.map(|w| removal.notice(actor, w)));
            }
        }
        let gone: BTreeSet<ActorAddress> =
            notices.iter().map(|n| n.watcher.clone()).filter(|w| !s.actors.contains_key(w.as_str())).collect();
        s.watches.retain(|(_, watcher)| !gone.contains(watcher));
        let removed = removed.map(|(_, tree)| tree);
        notices.retain(|n| !gone.contains(&n.watcher) && !removed.is_some_and(|tree| tree.contains(&n.watcher)));
        notices
    }

    /// Writes the notifications of `notices`, named after `event`, into the watchers' mailboxes; one whose id is in use
    /// is skipped.
    fn notify(&self, s: &mut State, event: &MessageId, notices: Vec<Notice>, now: Timestamp) -> StoreResult<()> {
        for message in support::notifications(event, notices) {
            if self.is_id_in_use(s, &message.id, now) {
                tracing::warn!("Skipping the notification {} for {}: its id is in use", message.id, message.to);
                continue;
            }
            self.insert(s, message, now, true)?;
        }
        Ok(())
    }

    fn purge_mailbox(&self, s: &mut State, address: &ActorAddress, now: Timestamp) -> usize {
        let ids: Vec<MessageId> = match s.actors.get_mut(address.as_str()) {
            Some(row) => {
                row.clear_lease();
                std::mem::take(&mut row.mailbox).into_iter().map(|(_, _, id)| id).collect()
            }
            None => return 0,
        };
        for id in &ids {
            if let Some(m) = s.messages.get(id).cloned() {
                self.finish(s, m, OutcomeStatus::Purged, None, None, now);
            }
        }
        ids.len()
    }

    /// Gives `purged` to every pending message of `address` except the one being handled: `own`, the message of the
    /// committing turn when its commit purges its own instance, or else the message of a valid lease. Purging a message
    /// whose lease expired also voids that lease, so the stale turn cannot commit. `None` when the instance is absent.
    fn purge_locked(
        &self,
        s: &mut State,
        address: &ActorAddress,
        own: Option<&MessageId>,
        now: Timestamp,
    ) -> Option<u64> {
        let row = s.actors.get_mut(address.as_str())?;
        let held = match own {
            Some(id) => Some(id.clone()),
            None if row.has_valid_lease(now) => row.lease_message.clone(),
            None => None,
        };
        if held.is_none() {
            row.clear_lease();
        }
        let purged: Vec<_> = row.mailbox.iter().filter(|e| held.as_ref() != Some(&e.2)).cloned().collect();
        for entry in &purged {
            row.mailbox.remove(entry);
        }
        for (_, _, id) in &purged {
            let message = s.messages.get(id).cloned().expect("mailbox entry has a message");
            self.finish(s, message, OutcomeStatus::Purged, None, None, now);
        }
        Some(purged.len() as u64)
    }

    fn status_locked(&self, s: &State, id: &MessageId, now: Timestamp) -> Option<MessageStatus> {
        if let Some(message) = s.messages.get(id) {
            let row = s.actors.get(message.to.as_str())?;
            return Some(if row.lease_message.as_ref() == Some(id) && row.has_valid_lease(now) {
                MessageStatus::Running {
                    message: message.clone(),
                    node: row.lease_owner.clone().expect("valid lease has an owner"),
                    lease_until: row.lease_until.expect("valid lease has an expiry"),
                    started_at: row.claimed_at,
                }
            } else {
                MessageStatus::Pending(message.clone())
            });
        }
        self.live_outcome(s, id, now).map(MessageStatus::Finished)
    }

    fn create_locked(
        s: &mut State,
        address: &ActorAddress,
        state: Value,
        parent: Option<&ActorAddress>,
        pinned_to: Option<&NodeId>,
        labels: BTreeMap<String, String>,
        now: Timestamp,
    ) -> CreateResult {
        if !s.types.contains_key(address.type_name().as_str()) {
            return CreateResult::NoSuchType;
        }
        if let Some(row) = s.actors.get(address.as_str()) {
            return CreateResult::Exists(row.snapshot());
        }
        s.last_life += 1;
        s.actors.insert(
            address.as_str().to_owned(),
            ActorRow {
                address: address.clone(),
                state,
                version: 0,
                created_at: now,
                life: s.last_life,
                epoch: 0,
                lease_owner: None,
                lease_until: None,
                lease_message: None,
                cancel_epoch: None,
                paused: false,
                parent: parent.cloned(),
                pinned_to: pinned_to.cloned(),
                labels,
                last_turn_at: None,
                claimed_at: None,
                mailbox: BTreeSet::new(),
            },
        );
        s.changes.add(address);
        CreateResult::Created
    }
}

fn held_lease<'a>(s: &'a mut State, address: &ActorAddress, epoch: i64) -> Option<&'a mut ActorRow> {
    s.actors.get_mut(address.as_str()).filter(|r| r.epoch == epoch && r.lease_owner.is_some())
}

/// The page of a listing over `rows`, which are in its order: at most `limit` of those that `keep` takes among the first
/// `bound`, continuing after the last row looked at when there were as many (ADR 0130).
fn looked_page<'a, T: Clone + 'a>(
    rows: impl Iterator<Item = &'a T>,
    bound: Option<usize>,
    limit: usize,
    keep: impl Fn(&T) -> bool,
    cursor: impl Fn(&T) -> PageCursor,
) -> Page<T> {
    let looked: Vec<&T> = rows.take(bound.unwrap_or(usize::MAX)).collect();
    let edge = looked.last().filter(|_| Some(looked.len()) == bound).map(|row| cursor(row));
    let found = looked.into_iter().filter(|row| keep(row)).take(limit + 1).cloned().collect();
    support::page_within(found, limit, cursor, edge)
}

/// The rows of `version` of projection `name` that pass `filter`, each with its source.
fn filtered<'a>(
    s: &'a State,
    name: &'a str,
    version: u32,
    filter: &'a RowsFilter,
) -> impl Iterator<Item = (&'a str, &'a ProjectionRow)> {
    s.projection_rows
        .iter()
        .filter(move |((n, v, _, _), _)| n == name && *v == version)
        .filter(move |((_, _, source, _), row)| {
            s.actors
                .get(source.as_str())
                .is_some_and(|actor| filter.matches(source, row, &actor.labels, actor.parent.as_ref()))
        })
        .map(|((_, _, source, _), row)| (source.as_str(), row))
}

/// Whether a version of projection `name` above `version` is complete.
fn superseded(s: &State, name: &str, version: u32) -> bool {
    s.projections.iter().any(|((n, v), stored)| n == name && *v > version && stored.complete)
}

/// True when `types` gives `name` the hash it is registered with (ADR 0100) and the type is not paused (ADR 0140).
fn admitted(s: &State, types: &BTreeMap<TypeName, String>, name: &TypeName) -> bool {
    !s.paused_types.contains(name)
        && types.get(name).is_some_and(|hash| s.types.get(name.as_str()).is_some_and(|d| &d.contract_hash == hash))
}

#[async_trait]
impl Backend for InMemoryStore {
    async fn now(&self) -> StoreResult<Timestamp> {
        self.locked(|_, now| Ok(now))
    }

    async fn register(&self, def: TypeDef) -> StoreResult<RegisterResult> {
        self.locked(|s, _| Ok(s.register(def, support::register_again)))
    }

    async fn register_over(&self, def: TypeDef) -> StoreResult<RegisterResult> {
        self.locked(|s, _| Ok(s.register(def, support::register_over)))
    }

    async fn list_types(&self) -> StoreResult<Vec<TypeDef>> {
        self.locked(|s, _| Ok(s.types.values().cloned().collect()))
    }

    async fn remove_type(&self, name: &TypeName) -> StoreResult<RemoveTypeResult> {
        self.locked(|s, _| {
            if !s.types.contains_key(name.as_str()) {
                return Ok(RemoveTypeResult::Absent);
            }
            if s.actors.values().any(|r| r.address.type_name() == name) {
                return Ok(RemoveTypeResult::InUse);
            }
            s.types.remove(name.as_str());
            s.paused_types.remove(name);
            Ok(RemoveTypeResult::Removed)
        })
    }

    async fn set_type_paused(&self, name: &TypeName, paused: bool) -> StoreResult<bool> {
        self.locked(|s, _| {
            if !s.types.contains_key(name.as_str()) {
                return Ok(false);
            }
            if paused {
                s.paused_types.insert(name.clone());
            } else {
                s.paused_types.remove(name);
            }
            Ok(true)
        })
    }

    async fn paused_types(&self) -> StoreResult<BTreeSet<TypeName>> {
        self.locked(|s, _| Ok(s.paused_types.clone()))
    }

    async fn create_with(
        &self,
        address: &ActorAddress,
        state: Value,
        pinned_to: Option<&NodeId>,
        labels: &BTreeMap<String, String>,
    ) -> StoreResult<CreateResult> {
        if let Some(pin) = pinned_to {
            support::check_pin(pin)?;
        }
        support::check_labels(labels)?;
        self.locked(|s, now| Ok(Self::create_locked(s, address, state, None, pinned_to, labels.clone(), now)))
    }

    async fn get(&self, address: &ActorAddress) -> StoreResult<Option<ActorRecord>> {
        self.locked(|s, _| Ok(s.actors.get(address.as_str()).map(ActorRow::snapshot)))
    }

    async fn get_many(&self, addresses: &[ActorAddress]) -> StoreResult<Vec<ActorRecord>> {
        self.locked(|s, _| {
            Ok(addresses.iter().filter_map(|a| s.actors.get(a.as_str())).map(ActorRow::snapshot).collect())
        })
    }

    async fn next_turns(&self, asked: &[NextTurnOf]) -> StoreResult<BTreeMap<ActorAddress, NextTurn>> {
        self.locked(|s, now| {
            let one = |of: &NextTurnOf| {
                let row = s.actors.get(of.actor.as_str())?;
                let mut mailbox = row.mailbox.iter().filter_map(|(_, _, id)| s.messages.get(id));
                let wake = mailbox.find(|m| of.wakes.contains(&m.message_type.as_str())).map(|m| PendingWake {
                    deliver_at: m.deliver_at,
                    failures: m.failures,
                    last_error: m.last_error.clone(),
                });
                let newest = |ty: &&str| {
                    let of_type =
                        |o: &&OutcomeRow| o.record.actor == of.actor && o.record.envelope.message_type == **ty;
                    s.outcomes
                        .values()
                        .filter(|o| of_type(o) && o.record.finished_at >= row.created_at && self.is_visible(o, now))
                        .max_by_key(|o| (o.record.finished_at, o.record.envelope.seq))
                };
                let ended = match wake {
                    Some(_) => None,
                    None => of.ends.iter().find_map(newest).map(|o| EndedWake {
                        message: o.record.message_id.clone(),
                        status: o.record.status,
                        error: o.record.error.clone(),
                        finished_at: o.record.finished_at,
                        retried: o.record.retried_by.is_some(),
                    }),
                };
                let (version, paused, running) = (row.version, row.paused, row.has_valid_lease(now));
                Some((of.actor.clone(), NextTurn { version, paused, running, wake, ended }))
            };
            Ok(asked.iter().filter_map(one).collect())
        })
    }

    async fn list(
        &self,
        filter: &ActorFilter,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<ActorAddress>> {
        check_limit(limit)?;
        self.locked(|s, _| {
            let items = Self::filtered_rows(s, filter, cursor).take(limit + 1).map(|r| r.address.clone()).collect();
            Ok(support::page_of(items, limit, |a| PageCursor(a.to_string())))
        })
    }

    async fn list_records(
        &self,
        filter: &ActorFilter,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<ActorRecord>> {
        check_limit(limit)?;
        self.locked(|s, _| {
            let items = Self::filtered_rows(s, filter, cursor).take(limit + 1).map(ActorRow::snapshot).collect();
            Ok(support::page_of(items, limit, |r: &ActorRecord| PageCursor(r.address.to_string())))
        })
    }

    async fn children(
        &self,
        parent: &ActorAddress,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<ActorAddress>> {
        check_limit(limit)?;
        let after = cursor.map_or("", |c| c.0.as_str());
        self.locked(|s, _| {
            let items: Vec<ActorAddress> = s
                .actors
                .values()
                .filter(|r| r.parent.as_ref() == Some(parent) && r.address.as_str() > after)
                .take(limit + 1)
                .map(|r| r.address.clone())
                .collect();
            Ok(support::page_of(items, limit, |a| PageCursor(a.to_string())))
        })
    }

    async fn delete(&self, address: &ActorAddress, event: &MessageId) -> StoreResult<DeleteResult> {
        self.locked(|s, now| {
            if !s.actors.contains_key(address.as_str()) {
                return Ok(DeleteResult::Absent);
            }
            let tree = Self::tree(s, address);
            let notices = Self::notices(s, Vec::new(), None, Some((&Removal::delete(address), &tree)));
            let purged = self.remove_all(s, &tree, now);
            self.notify(s, event, notices, now)?;
            Ok(DeleteResult::Deleted { purged })
        })
    }

    async fn replace_state(
        &self,
        address: &ActorAddress,
        state: Value,
        expected_version: i64,
    ) -> StoreResult<ReplaceStateResult> {
        self.locked(|s, now| {
            let Some(row) = s.actors.get_mut(address.as_str()) else { return Ok(ReplaceStateResult::NoSuchInstance) };
            if row.has_valid_lease(now) {
                return Ok(ReplaceStateResult::TurnRunning);
            }
            if row.version != expected_version {
                return Ok(ReplaceStateResult::VersionChanged(row.version));
            }
            // A lease that ran out goes, so that its turn cannot commit over the new state, and its claim is lost
            // (ADR 0025).
            if row.lease_owner.is_some()
                && let Some(lost) = row.lease_message.as_ref().and_then(|id| s.messages.get_mut(id))
            {
                lost.lost_claims += 1;
            }
            row.clear_lease();
            row.state = state;
            row.version += 1;
            let replaced = row.snapshot();
            s.changes.add(address);
            Ok(ReplaceStateResult::Replaced(replaced))
        })
    }

    async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> StoreResult<SetWatchResult> {
        self.locked(|s, _| {
            if !s.actors.contains_key(watcher.as_str()) {
                return Ok(SetWatchResult::NoSuchWatcher);
            }
            Ok(if s.watches.insert((target.to_string(), watcher.clone())) {
                SetWatchResult::Created
            } else {
                SetWatchResult::Exists
            })
        })
    }

    async fn unwatch(&self, target: &WatchTarget, watcher: &ActorAddress) -> StoreResult<bool> {
        self.locked(|s, _| Ok(s.watches.remove(&(target.to_string(), watcher.clone()))))
    }

    async fn watches(
        &self,
        watcher: Option<&ActorAddress>,
        target: Option<&WatchTarget>,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<Watch>> {
        check_limit(limit)?;
        let after = cursor.map(support::decode_watch_cursor).transpose()?;
        let target = target.map(WatchTarget::to_string);
        self.locked(|s, _| {
            let mut items = Vec::new();
            for (t, w) in &s.watches {
                let past = after.as_ref().is_none_or(|(at, aw)| (t.as_str(), w.as_str()) > (at.as_str(), aw.as_str()));
                if past && target.as_ref().is_none_or(|x| x == t) && watcher.is_none_or(|x| x == w) {
                    items.push(support::stored_watch(t, w.as_str())?);
                    if items.len() > limit {
                        break;
                    }
                }
            }
            Ok(support::page_of(items, limit, support::watch_cursor))
        })
    }

    async fn enqueue(&self, message: OutgoingMessage) -> StoreResult<EnqueueResult> {
        self.locked(|s, now| self.enqueue_locked(s, message, now))
    }

    async fn enqueue_retry(
        &self,
        original: &MessageId,
        copy: OutgoingMessage,
        unless: RetryUnless,
    ) -> StoreResult<Option<EnqueueResult>> {
        self.locked(|s, now| {
            let marked = |r: &OutcomeRecord| match unless {
                RetryUnless::Never => false,
                RetryUnless::Retried => r.retried_by.is_some(),
                RetryUnless::Handled => r.is_handled(),
            };
            if unless != RetryUnless::Never && s.outcomes.get(original).is_none_or(|r| marked(&r.record)) {
                return Ok(None);
            }
            let result = self.enqueue_locked(s, copy, now)?;
            if let EnqueueResult::Enqueued(copy) = &result
                && let Some(row) = s.outcomes.get_mut(original)
            {
                row.record.retried_by = Some(copy.id.clone());
            }
            Ok(Some(result))
        })
    }

    async fn dismiss(&self, ids: &[MessageId]) -> StoreResult<u64> {
        self.locked(|s, now| {
            let mut dismissed = 0;
            for id in ids {
                if let Some(row) = s.outcomes.get_mut(id)
                    && self.is_visible(row, now)
                    && row.record.status == OutcomeStatus::Failed
                    && row.record.dismissed_at.is_none()
                {
                    row.record.dismissed_at = Some(now);
                    dismissed += 1;
                }
            }
            Ok(dismissed)
        })
    }

    async fn claim_due(
        &self,
        types: &BTreeMap<TypeName, String>,
        node: &NodeId,
        ttl: Duration,
        limit: usize,
    ) -> StoreResult<Vec<Claim>> {
        if !support::check_claim(types, ttl, limit)? {
            return Ok(Vec::new());
        }
        self.locked(|s, now| {
            let mut due: Vec<(Timestamp, String)> = s
                .actors
                .values()
                .filter(|r| {
                    admitted(s, types, r.address.type_name())
                        && !r.paused
                        && support::eligible(r.pinned_to.as_ref(), node)
                        && !r.has_valid_lease(now)
                })
                .filter_map(|r| r.head().filter(|h| h.0 <= now).map(|h| (h.0, r.address.as_str().to_owned())))
                .collect();
            due.sort();
            due.truncate(limit);
            let lease_until = time::truncate(time::add(now, ttl).map_err(|e| StoreError::Invalid(e.0))?);
            let mut claims = Vec::with_capacity(due.len());
            for (_, key) in due {
                s.last_epoch += 1;
                let epoch = s.last_epoch;
                let row = s.actors.get_mut(&key).expect("candidate exists");
                // A lease that ran out and that nothing cleared: its claim is lost (ADR 0025).
                if row.lease_owner.is_some()
                    && let Some(lost) = row.lease_message.as_ref().and_then(|id| s.messages.get_mut(id))
                {
                    lost.lost_claims += 1;
                }
                let head_id = row.head().expect("due head").2.clone();
                let message = s.messages.get_mut(&head_id).expect("head message exists");
                message.attempt += 1;
                let claimed = message.clone();
                row.epoch = epoch;
                row.lease_owner = Some(node.clone());
                row.lease_until = Some(lease_until);
                row.lease_message = Some(claimed.id.clone());
                row.claimed_at = Some(now);
                claims.push(Claim {
                    actor: row.address.clone(),
                    epoch,
                    message: claimed,
                    state: row.state.clone(),
                    version: row.version,
                    claimed_at: now,
                    lease_until,
                });
            }
            Ok(claims)
        })
    }

    async fn renew(&self, address: &ActorAddress, epoch: i64, ttl: Duration) -> StoreResult<RenewResult> {
        self.locked(|s, now| {
            let lease_until = time::truncate(time::add(now, ttl).map_err(|e| StoreError::Invalid(e.0))?);
            Ok(match held_lease(s, address, epoch) {
                Some(row) => {
                    // Never shorter than the lease it holds (ADR 0037).
                    let lease_until = row.lease_until.map_or(lease_until, |held| held.max(lease_until));
                    row.lease_until = Some(lease_until);
                    if row.cancel_epoch == Some(epoch) {
                        RenewResult::CancelRequested(lease_until)
                    } else {
                        RenewResult::Renewed(lease_until)
                    }
                }
                None => RenewResult::LeaseLost,
            })
        })
    }

    async fn release(&self, address: &ActorAddress, epoch: i64) -> StoreResult<()> {
        self.locked(|s, _| {
            if let Some(row) = held_lease(s, address, epoch) {
                row.clear_lease();
            }
            Ok(())
        })
    }

    async fn next_due_at(&self, types: &BTreeMap<TypeName, String>, owner: &NodeId) -> StoreResult<Option<Timestamp>> {
        self.locked(|s, now| {
            Ok(s.actors
                .values()
                .filter(|r| {
                    admitted(s, types, r.address.type_name())
                        && !r.paused
                        && support::eligible(r.pinned_to.as_ref(), owner)
                })
                .filter_map(|r| {
                    let head = r.head()?.0;
                    Some(if r.has_valid_lease(now) { head.max(r.lease_until.expect("valid lease")) } else { head })
                })
                .min())
        })
    }

    async fn pending(
        &self,
        address: &ActorAddress,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<Message>> {
        check_limit(limit)?;
        let after = cursor.map(support::decode_mailbox_cursor).transpose()?;
        self.locked(|s, _| {
            let Some(row) = s.actors.get(address.as_str()) else {
                return Ok(Page::new(Vec::new(), None));
            };
            let items: Vec<Message> = row
                .mailbox
                .iter()
                .filter(|(at, seq, _)| match after {
                    None => true,
                    Some((a, q)) => {
                        let at = time::to_micros(*at);
                        at > a || (at == a && *seq > q)
                    }
                })
                .take(limit + 1)
                .map(|(_, _, id)| s.messages[id].clone())
                .collect();
            Ok(support::page_of(items, limit, support::mailbox_cursor))
        })
    }

    async fn list_pending(
        &self,
        filter: &MessageFilter,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<Message>> {
        check_limit(limit)?;
        let prefix = filter.prefix.as_str();
        if filter.overdue {
            let after = cursor.map(support::decode_overdue_cursor).transpose()?;
            return self.locked(|s, now| {
                let mut first: Vec<&Message> = s
                    .actors
                    .values()
                    .filter(|r| r.address.has_prefix(prefix) && !r.paused && !r.has_valid_lease(now))
                    .filter_map(|r| r.head().filter(|(at, _, _)| *at <= now))
                    .map(|(_, _, id)| &s.messages[id])
                    .collect();
                let place = |m: &Message| (time::to_micros(m.deliver_at), m.to.to_string());
                first.sort_by_key(|m| place(m));
                let rest = first.into_iter().filter(|m| after.as_ref().is_none_or(|after| place(m) > *after));
                Ok(looked_page(rest, filter.bound(), limit, |m| filter.matches(m), support::overdue_cursor))
            });
        }
        let after = cursor.map(support::decode_pending_cursor).transpose()?;
        self.locked(|s, _| {
            let from = match &after {
                Some((address_text, _, _)) if address_text.as_str() >= prefix => address_text.clone(),
                _ => prefix.to_owned(),
            };
            // The correlation id has an index in the SQL stores, so what it leaves out is not looked at.
            let indexed = |m: &&Message| match &filter.correlation_id {
                Some(id) => m.correlation_id.as_ref() == Some(id),
                None => true,
            };
            let rows = s
                .actors
                .range(from..)
                .map(|(_, r)| r)
                .take_while(|r| r.address.as_str().starts_with(prefix))
                .flat_map(|r| r.mailbox.iter().map(|(_, _, id)| &s.messages[id]))
                .filter(|m| match &after {
                    None => true,
                    Some((address_text, at, seq)) => {
                        let m_at = time::to_micros(m.deliver_at);
                        m.to.as_str() > address_text.as_str()
                            || (m.to.as_str() == address_text && (m_at > *at || (m_at == *at && m.seq > *seq)))
                    }
                })
                .filter(indexed);
            Ok(looked_page(rows, filter.bound(), limit, |m| filter.matches(m), support::pending_cursor))
        })
    }

    async fn cancel(&self, id: &MessageId) -> StoreResult<CancelResult> {
        self.locked(|s, now| {
            let Some(message) = s.messages.get(id).cloned() else {
                return Ok(match self.live_outcome(s, id, now) {
                    Some(o) => CancelResult::AlreadyFinished(o),
                    None => CancelResult::NotFound,
                });
            };
            let row = s.actors.get_mut(message.to.as_str()).expect("target exists");
            if row.lease_message.as_ref() == Some(id) && row.lease_owner.is_some() {
                if row.has_valid_lease(now) {
                    return Ok(CancelResult::Running);
                }
                row.clear_lease(); // void the expired lease so the stale turn cannot commit
            }
            row.mailbox.remove(&(message.deliver_at, message.seq, message.id.clone()));
            Ok(CancelResult::Cancelled(self.finish(s, message, OutcomeStatus::Cancelled, None, None, now)))
        })
    }

    async fn deliver_now(&self, id: &MessageId) -> StoreResult<DeliverNowResult> {
        self.locked(|s, now| {
            let Some(message) = s.messages.get(id).cloned() else {
                return Ok(match self.live_outcome(s, id, now) {
                    Some(o) => DeliverNowResult::AlreadyFinished(o),
                    None => DeliverNowResult::NotFound,
                });
            };
            s.last_seq += 1;
            let seq = s.last_seq;
            let row = s.actors.get_mut(message.to.as_str()).expect("target exists");
            if row.lease_message.as_ref() == Some(id) && row.has_valid_lease(now) {
                return Ok(DeliverNowResult::Running);
            }
            row.mailbox.remove(&(message.deliver_at, message.seq, message.id.clone()));
            let due = Message { deliver_at: now, seq, ..message };
            row.mailbox.insert((due.deliver_at, due.seq, due.id.clone()));
            s.messages.insert(due.id.clone(), due.clone());
            Ok(DeliverNowResult::Delivered(due))
        })
    }

    async fn set_paused(&self, address: &ActorAddress, paused: bool) -> StoreResult<bool> {
        self.locked(|s, _| {
            Ok(match s.actors.get_mut(address.as_str()) {
                Some(row) => {
                    row.paused = paused;
                    s.changes.add(address);
                    true
                }
                None => false,
            })
        })
    }

    async fn set_paused_many(
        &self,
        selection: &ActorSelection,
        paused: bool,
        limit: usize,
    ) -> StoreResult<(u64, bool)> {
        check_limit(limit)?;
        self.locked(|s, _| {
            let mut found: Vec<ActorAddress> = match selection {
                ActorSelection::Addresses(addresses) => {
                    let asked: BTreeSet<&str> = addresses.iter().map(ActorAddress::as_str).collect();
                    let rows = asked.into_iter().filter_map(|a| s.actors.get(a)).filter(|r| r.paused != paused);
                    rows.take(limit + 1).map(|r| r.address.clone()).collect()
                }
                ActorSelection::Matching(filter) => {
                    let filter = filter.clone().paused(!paused);
                    Self::filtered_rows(s, &filter, None).take(limit + 1).map(|r| r.address.clone()).collect()
                }
            };
            let more = found.len() > limit;
            found.truncate(limit);
            for address in &found {
                s.actors.get_mut(address.as_str()).expect("found above").paused = paused;
            }
            s.changes.add_all(&found);
            Ok((found.len() as u64, more))
        })
    }

    async fn purge(&self, address: &ActorAddress) -> StoreResult<Option<u64>> {
        self.locked(|s, now| Ok(self.purge_locked(s, address, None, now)))
    }

    async fn status(&self, id: &MessageId) -> StoreResult<Option<MessageStatus>> {
        self.locked(|s, now| Ok(self.status_locked(s, id, now)))
    }

    async fn outcomes(&self, query: &OutcomesQuery) -> StoreResult<Page<OutcomeRecord>> {
        self.outcome_page(query)
    }

    async fn caused_by(
        &self,
        id: &MessageId,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<MessageStatus>> {
        check_limit(limit)?;
        let after = cursor.map_or("", |c| c.0.as_str());
        self.locked(|s, now| {
            let ids: BTreeSet<&MessageId> = s
                .messages
                .values()
                .filter(|m| m.caused_by.as_ref() == Some(id))
                .map(|m| &m.id)
                .chain(
                    s.outcomes
                        .values()
                        .filter(|r| r.record.envelope.caused_by.as_ref() == Some(id) && self.is_visible(r, now))
                        .map(|r| &r.record.message_id),
                )
                .filter(|found| found.as_str() > after)
                .collect();
            let ids: Vec<MessageId> = ids.into_iter().take(limit + 1).cloned().collect();
            let page = support::page_of(ids, limit, |id| PageCursor(id.to_string()));
            let items = page.items.iter().filter_map(|id| self.status_locked(s, id, now)).collect();
            Ok(Page::new(items, page.next))
        })
    }

    async fn stats(&self, prefix: &str) -> StoreResult<StoreStats> {
        self.locked(|s, now| {
            let mut types: BTreeMap<TypeName, TypeStats> = BTreeMap::new();
            for row in s.actors.values().filter(|r| r.address.has_prefix(prefix)) {
                let counts = types.entry(row.address.type_name().clone()).or_default();
                let due = row.mailbox.iter().map(|(at, _, _)| *at).take_while(|at| *at <= now);
                counts.actors += 1;
                counts.paused += u64::from(row.paused);
                counts.running += u64::from(row.has_valid_lease(now));
                counts.pending += row.mailbox.len() as u64;
                counts.oldest_due = counts.oldest_due.into_iter().chain(due.clone().next()).min();
                counts.due += due.count() as u64;
            }
            for OutcomeRow { record, .. } in s.outcomes.values().filter(|r| {
                r.record.status == OutcomeStatus::Failed && r.record.actor.has_prefix(prefix) && self.is_visible(r, now)
            }) {
                let counts = types.entry(record.actor.type_name().clone()).or_default();
                counts.failed += 1;
                counts.open_failed += u64::from(record.retried_by.is_none() && record.dismissed_at.is_none());
            }
            Ok(StoreStats::of(types))
        })
    }

    async fn sweep_expired(&self) -> StoreResult<u64> {
        self.locked(|s, now| {
            // Hidden records lose their content; records past both the dedup window and their visibility go.
            let hidden: Vec<MessageId> = s
                .outcomes
                .iter()
                .filter(|(_, r)| !r.stripped && !self.is_visible(r, now))
                .map(|(id, _)| id.clone())
                .collect();
            for id in hidden {
                if let Some(r) = s.outcomes.get_mut(&id) {
                    r.record.error = None;
                    r.record.envelope = support::stripped(&r.record.envelope);
                    r.stripped = true;
                }
            }
            let expired: Vec<MessageId> =
                s.outcomes.iter().filter(|(_, r)| !self.is_retained(r, now)).map(|(id, _)| id.clone()).collect();
            for id in &expired {
                s.outcomes.remove(id);
            }
            Ok(expired.len() as u64)
        })
    }

    async fn commit(&self, mut commit: CommitRequest) -> StoreResult<CommitResult> {
        support::check_creates(&commit.creates)?;
        support::check_controls(&commit.address, &commit.controls)?;
        support::check_watches(&commit.watches)?;
        self.locked(|s, now| {
            let Some(row) = held_lease(s, &commit.address, commit.epoch) else {
                return Ok(CommitResult::LeaseLost);
            };
            if row.lease_message.as_ref() != Some(&commit.message_id) {
                return Err(StoreError::Invalid(format!(
                    "Message {} is not the message claimed under epoch {}",
                    commit.message_id, commit.epoch
                )));
            }
            if commit.cancels.contains(&commit.message_id) {
                return Err(StoreError::Invalid(format!("A turn cannot cancel its own message {}", commit.message_id)));
            }
            // Validate everything before changing anything (S2).
            if let Some(create) = commit.creates.iter().find(|c| !s.types.contains_key(c.address.type_name().as_str()))
            {
                return Ok(CommitResult::Rejected(format!("Create of {}: its type is not registered", create.address)));
            }
            // The trees of the deletes, read before anything changes: deletes come before the creates and the sends.
            let mut deleted = BTreeSet::new();
            for target in commit.deletes() {
                if !s.actors.contains_key(target.as_str()) || deleted.contains(target) {
                    continue;
                }
                let tree = Self::tree(s, target);
                if tree.contains(&commit.address) {
                    return Ok(CommitResult::Rejected(support::ancestor_delete_reason(target, &commit.address)));
                }
                deleted.extend(tree);
            }
            // A send to an instance that is not there after the deletes creates it, when its type has a first state.
            for send in &commit.sends {
                let there = s.actors.contains_key(send.to.as_str()) && !deleted.contains(&send.to);
                if !there
                    && !commit.creates.iter().any(|c| c.address == send.to)
                    && let Some(state) = Self::first_state(s, &send.to)
                {
                    commit.creates.push(support::create_of_send(&send.to, state));
                }
            }
            // The labels of each create, a child's merged with this instance's (ADR 0098), whether it exists or not.
            let own = &s.actors[commit.address.as_str()].labels;
            let labels: Vec<BTreeMap<String, String>> =
                match commit.creates.iter().map(|c| support::create_labels(c, own)).collect() {
                    Ok(labels) => labels,
                    Err(reason) => return Ok(CommitResult::Rejected(reason)),
                };
            let remains =
                |address: &ActorAddress| s.actors.contains_key(address.as_str()) && !deleted.contains(address);
            let foreign =
                commit.creates.iter().filter(|c| c.child).find(|c| {
                    remains(&c.address) && s.actors[c.address.as_str()].parent.as_ref() != Some(&commit.address)
                });
            if let Some(create) = foreign {
                return Ok(CommitResult::Rejected(support::foreign_child_reason(&create.address, &commit.address)));
            }
            let mut send_ids = HashSet::new();
            for send in &commit.sends {
                let exists = remains(&send.to) || commit.creates.iter().any(|c| c.address == send.to);
                if !exists {
                    return Ok(CommitResult::Rejected(format!("Send to absent instance {}", send.to)));
                }
                if !send_ids.insert(send.id.clone())
                    || send.id == commit.message_id
                    || self.is_id_in_use(s, &send.id, now)
                {
                    return Ok(CommitResult::Rejected(format!("Message id {} is already in use", send.id)));
                }
                send.delivery.resolve(now).map_err(|e| StoreError::Invalid(e.0))?;
            }
            let reschedule_at = match &commit.outcome {
                TurnOutcome::Rescheduled { delivery, .. } => {
                    Some(delivery.resolve(now).map_err(|e| StoreError::Invalid(e.0))?)
                }
                _ => None,
            };

            // 0. the turn's watches, in the order of its calls; an existing one of an absent actor is a Stopped
            let mut absent = Vec::new();
            for change in &commit.watches {
                let key = (change.target.to_string(), commit.address.clone());
                let gone = match &change.target {
                    WatchTarget::Actor(a) if change.existing && !s.actors.contains_key(a.as_str()) => Some(a),
                    _ => None,
                };
                if let Some(actor) = gone {
                    s.watches.remove(&key);
                    absent.push(Notice::absent(actor, &commit.address, &commit.message_id));
                } else if change.set {
                    s.watches.insert(key);
                } else {
                    s.watches.remove(&key);
                }
            }
            // 1. outcome, or back to pending
            let message = s.messages.get(&commit.message_id).cloned().expect("claimed message is pending");
            let row = s.actors.get_mut(commit.address.as_str()).expect("lease holder exists");
            let ran = row.lease_owner.clone().and_then(|node| Ran::by(node, row.claimed_at, commit.cause));
            row.mailbox.remove(&(message.deliver_at, message.seq, message.id.clone()));
            let failed = match &commit.outcome {
                TurnOutcome::Failed(error) if !message.notification => Some((message.clone(), error.clone())),
                _ => None,
            };
            match &commit.outcome {
                TurnOutcome::Rescheduled { error, .. } => {
                    s.last_seq += 1;
                    let again = Message {
                        deliver_at: reschedule_at.expect("resolved above"),
                        seq: s.last_seq,
                        failures: message.failures + 1,
                        last_error: Some(error.clone()),
                        ..message
                    };
                    row.mailbox.insert((again.deliver_at, again.seq, again.id.clone()));
                    s.messages.insert(again.id.clone(), again);
                }
                outcome => {
                    let status = outcome.status().expect("final outcome");
                    self.finish(s, message, status, outcome.error().map(str::to_owned), ran, now);
                }
            }
            // 2. cancels: only this instance's pending messages
            let mut cancelled = Vec::new();
            let mut seen = HashSet::new();
            for id in commit.cancels.iter().filter(|id| seen.insert(*id)) {
                let Some(m) = s.messages.get(id).filter(|m| m.to == commit.address).cloned() else {
                    continue;
                };
                if let Some(row) = s.actors.get_mut(commit.address.as_str()) {
                    row.mailbox.remove(&(m.deliver_at, m.seq, m.id.clone()));
                }
                self.finish(s, m, OutcomeStatus::Cancelled, None, None, now);
                cancelled.push(id.clone());
            }
            // 3. deletes, 4. creates, 5. purges, 6. pauses and resumes, 7. sends
            self.remove_all(s, &deleted, now);
            for (c, labels) in commit.creates.iter().zip(labels) {
                let parent = c.child.then_some(&commit.address);
                Self::create_locked(s, &c.address, c.state.clone(), parent, c.pinned_to.as_ref(), labels, now);
            }
            for target in support::purges(&commit.controls) {
                let own = (*target == commit.address).then_some(&commit.message_id);
                self.purge_locked(s, target, own, now);
            }
            for (target, paused) in support::pauses(&commit.controls) {
                if let Some(row) = s.actors.get_mut(target.as_str()) {
                    row.paused = paused;
                    s.changes.add(target);
                }
            }
            let mut sent = Vec::with_capacity(commit.sends.len());
            for send in commit.sends {
                sent.push(self.insert(s, send, now, false)?);
            }
            for (original, copy) in commit.retried {
                if let Some(row) = s.outcomes.get_mut(&original).filter(|r| r.record.status == OutcomeStatus::Failed) {
                    row.record.retried_by = Some(copy);
                }
            }
            // 8. state, 9. release, 10. the notifications of the event
            let stops = matches!(commit.state, StateChange::Stop);
            let version = match commit.state {
                StateChange::Unchanged | StateChange::Stop => s.actors[commit.address.as_str()].version,
                StateChange::NewState(state) => {
                    let row = s.actors.get_mut(commit.address.as_str()).expect("lease holder exists");
                    row.state = state;
                    row.version += 1;
                    let version = row.version;
                    s.changes.add(&commit.address);
                    version
                }
            };
            // The tree of a stop is read after the creates, so the children of this commit go with it.
            let tree = if stops { Self::tree(s, &commit.address) } else { BTreeSet::new() };
            let removed: BTreeSet<ActorAddress> = deleted.iter().chain(&tree).cloned().collect();
            let removal = Removal::of_commit(&commit.address, &commit.message_id, &commit.controls, stops);
            let failed = failed.as_ref().map(|(m, e)| (m, e.as_str(), commit.cause));
            let notices = Self::notices(s, absent, failed, (!removed.is_empty()).then_some((&removal, &removed)));
            self.remove_all(s, &tree, now);
            if let Some(row) = s.actors.get_mut(commit.address.as_str()) {
                row.clear_lease();
                row.last_turn_at = Some(now);
            }
            self.notify(s, &commit.event, notices, now)?;
            Ok(CommitResult::Committed { version, sent, cancelled })
        })
    }

    async fn projection_source(&self, address: &ActorAddress) -> StoreResult<Option<(ActorRecord, Life)>> {
        self.locked(|s, _| Ok(s.actors.get(address.as_str()).map(|r| (r.snapshot(), r.life()))))
    }

    async fn replace_rows(
        &self,
        name: &str,
        version: u32,
        source: &ActorAddress,
        life: Life,
        version_of_source: i64,
        rows: Vec<ProjectionRow>,
    ) -> StoreResult<ReplaceResult> {
        self.locked(|s, now| {
            if superseded(s, name, version) {
                return Ok(ReplaceResult::Superseded);
            }
            let Some(actor) = s.actors.get(source.as_str()) else {
                return Ok(ReplaceResult::Gone);
            };
            let at = (name.to_owned(), version, source.to_string());
            let written = s.projection_sources.get(&at).filter(|(written, _)| *written == life).map(|(_, v)| *v);
            if actor.life() != life
                || version_of_source > actor.version
                || written.is_some_and(|v| version_of_source < v)
            {
                return Ok(ReplaceResult::Stale);
            }
            let recorded = StoredProjectionVersion { version, complete: false, created_at: now };
            s.projections.entry((name.to_owned(), version)).or_insert(recorded);
            s.projection_sources.insert(at.clone(), (life, version_of_source));
            if let Some(before) = written {
                let old = s.projection_rows.iter().filter(|((n, v, src, _), _)| (n, *v, src) == (&at.0, at.1, &at.2));
                let old: BTreeMap<&str, &ProjectionRow> = old.map(|(_, row)| (row.key.as_str(), row)).collect();
                if old == rows.iter().map(|row| (row.key.as_str(), row)).collect() {
                    return Ok(ReplaceResult::Unchanged { before });
                }
            }
            s.projection_rows.retain(|(n, v, src, _), _| (n, *v, src) != (&at.0, at.1, &at.2));
            for row in rows {
                s.projection_rows.insert((at.0.clone(), at.1, at.2.clone(), row.key.clone()), row);
            }
            Ok(ReplaceResult::Replaced)
        })
    }

    async fn projection_lag(
        &self,
        name: &str,
        version: u32,
        types: &BTreeSet<TypeName>,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<Behind>> {
        check_limit(limit)?;
        self.locked(|s, _| {
            let after = cursor.map_or("", |c| c.0.as_str());
            let items: Vec<Behind> = s
                .actors
                .values()
                .filter(|r| r.address.as_str() > after && types.contains(r.address.type_name()))
                .filter(|r| {
                    let at = (name.to_owned(), version, r.address.to_string());
                    s.projection_sources.get(&at) != Some(&(r.life(), r.version))
                })
                .take(limit + 1)
                .map(|r| Behind { address: r.address.clone(), version: r.version })
                .collect();
            Ok(support::page_of(items, limit, |b| PageCursor(b.address.to_string())))
        })
    }

    async fn projection_types(&self, name: &str, types: &BTreeSet<TypeName>) -> StoreResult<BTreeSet<TypeName>> {
        self.locked(|s, _| {
            let handled = |t: &&TypeName| {
                let prefix = format!("{t}/");
                s.projection_sources.keys().any(|(n, _, source)| n == name && source.starts_with(&prefix))
            };
            Ok(types.iter().filter(handled).cloned().collect())
        })
    }

    async fn complete_projection(&self, name: &str, version: u32) -> StoreResult<CompleteResult> {
        self.locked(|s, now| {
            if superseded(s, name, version) {
                return Ok(CompleteResult::Superseded);
            }
            let recorded = StoredProjectionVersion { version, complete: true, created_at: now };
            s.projections.entry((name.to_owned(), version)).or_insert(recorded).complete = true;
            s.projection_rows.retain(|(n, v, _, _), _| n != name || *v >= version);
            s.projection_sources.retain(|(n, v, _), _| n != name || *v >= version);
            s.projections.retain(|(n, v), _| n != name || *v >= version);
            Ok(CompleteResult::Completed)
        })
    }

    async fn projection_versions(&self, name: &str) -> StoreResult<Vec<ProjectionVersion>> {
        self.locked(|s, _| {
            Ok(s.projections
                .iter()
                .filter(|((n, _), _)| n == name)
                .map(|(_, stored)| ProjectionVersion { version: stored.version, complete: stored.complete })
                .collect())
        })
    }

    async fn stored_projections(&self) -> StoreResult<Vec<StoredProjection>> {
        self.locked(|s, _| {
            Ok(StoredProjection::group(s.projections.iter().map(|((name, _), stored)| (name.clone(), *stored))))
        })
    }

    async fn remove_projection(&self, name: &str) -> StoreResult<RemoveResult> {
        self.locked(|s, _| {
            s.projection_rows.retain(|(n, _, _, _), _| n != name);
            s.projection_sources.retain(|(n, _, _), _| n != name);
            let before = s.projections.len();
            s.projections.retain(|(n, _), _| n != name);
            let versions = (before - s.projections.len()) as u64;
            Ok(if versions == 0 { RemoveResult::Absent } else { RemoveResult::Removed { versions } })
        })
    }

    async fn read_rows(
        &self,
        name: &str,
        version: u32,
        filter: &RowsFilter,
        descending: bool,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<ReadRows> {
        check_limit(limit)?;
        let after = cursor.map(projection::decode_row_cursor).transpose()?;
        self.locked(|s, _| {
            if !s.projections.contains_key(&(name.to_owned(), version)) {
                return Ok(ReadRows::Superseded);
            }
            let mut rows: Vec<(i64, &str, &str, &ProjectionRow)> = filtered(s, name, version, filter)
                .map(|(source, row)| (row.ord, source, row.key.as_str(), row))
                .collect();
            rows.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));
            if descending {
                rows.reverse();
            }
            let past = |row: &(i64, &str, &str, &ProjectionRow)| match &after {
                None => true,
                Some((ord, source, key)) => {
                    let at = (row.0, row.1, row.2);
                    let cursor = (*ord, source.as_str(), key.as_str());
                    if descending { at < cursor } else { at > cursor }
                }
            };
            let items = rows
                .into_iter()
                .filter(past)
                .take(limit + 1)
                .map(|(ord, source, key, row)| {
                    Ok(StoredRow {
                        source: ActorAddress::parse(source)
                            .map_err(|e| StoreError::Corrupt(format!("projection source '{source}': {e}")))?,
                        key: key.to_owned(),
                        ord,
                        row: row.row.clone(),
                    })
                })
                .collect::<StoreResult<Vec<_>>>()?;
            Ok(ReadRows::Rows(support::page_of(items, limit, projection::row_cursor)))
        })
    }

    async fn count_rows(&self, name: &str, version: u32, filter: &RowsFilter, by: &[&str]) -> StoreResult<CountRows> {
        self.locked(|s, _| {
            if !s.projections.contains_key(&(name.to_owned(), version)) {
                return Ok(CountRows::Superseded);
            }
            let mut counts: BTreeMap<Vec<Option<String>>, u64> = BTreeMap::new();
            for (_, row) in filtered(s, name, version, filter) {
                let value = |field: &&str| row.filters.get(*field).and_then(Value::as_str).map(str::to_owned);
                *counts.entry(by.iter().map(value).collect()).or_default() += 1;
            }
            projection::count_of(counts.into_iter().map(|(values, count)| Group { values, count }).collect())
        })
    }

    async fn heartbeat_node(&self, id: &NodeId, hosted: &BTreeSet<TypeName>, details: &NodeDetails) -> StoreResult<()> {
        self.locked(|s, now| {
            let started_at = s.nodes.get(id.as_str()).map_or(now, |row| row.started_at);
            let NodeDetails { hostname, cicada_version, label, settings } = details.clone();
            let row = NodeRecord {
                id: id.clone(),
                hosted: hosted.iter().cloned().collect(),
                started_at,
                last_seen: now,
                hostname,
                cicada_version,
                label,
                settings,
            };
            s.nodes.insert(id.as_str().to_owned(), row);
            let oldest = time::sub(now, support::NODE_ROW_KEPT);
            s.nodes.retain(|_, r| r.last_seen >= oldest);
            Ok(())
        })
    }

    async fn list_nodes(&self) -> StoreResult<Vec<NodeRecord>> {
        self.locked(|s, _| Ok(s.nodes.values().cloned().collect()))
    }

    async fn remove_node(&self, id: &NodeId) -> StoreResult<()> {
        self.locked(|s, _| {
            s.nodes.remove(id.as_str());
            Ok(())
        })
    }

    async fn record_worker(
        &self,
        id: &NodeId,
        hosted: &BTreeSet<TypeName>,
        about: Option<&WorkerAbout>,
    ) -> StoreResult<()> {
        self.locked(|s, now| {
            let first_seen = s.workers.get(id.as_str()).map_or(now, |row| row.first_seen);
            let row = WorkerRecord {
                id: id.clone(),
                hosted: hosted.iter().cloned().collect(),
                first_seen,
                last_seen: now,
                about: about.cloned(),
            };
            s.workers.insert(id.as_str().to_owned(), row);
            let oldest = time::sub(now, support::WORKER_ROW_KEPT);
            let leasing: BTreeSet<&NodeId> =
                s.actors.values().filter(|a| a.has_valid_lease(now)).filter_map(|a| a.lease_owner.as_ref()).collect();
            s.workers.retain(|_, r| r.last_seen >= oldest || leasing.contains(&r.id));
            Ok(())
        })
    }

    async fn list_workers(&self) -> StoreResult<Vec<WorkerRecord>> {
        self.locked(|s, _| Ok(s.workers.values().cloned().collect()))
    }

    async fn running_turns(
        &self,
        node: Option<&NodeId>,
        prefix: &str,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<RunningTurn>> {
        check_limit(limit)?;
        self.locked(|s, now| {
            use std::ops::Bound;
            let start = match cursor {
                Some(c) => Bound::Excluded(c.0.clone()),
                None => Bound::Included(prefix.to_owned()),
            };
            let items: Vec<RunningTurn> = s
                .actors
                .range((start, Bound::Unbounded))
                .map(|(_, r)| r)
                .skip_while(|r| !r.address.as_str().starts_with(prefix) && r.address.as_str() < prefix)
                .take_while(|r| r.address.as_str().starts_with(prefix))
                .filter_map(|r| r.running(now))
                .filter(|t| node.is_none_or(|n| &t.node == n))
                .take(limit + 1)
                .collect();
            Ok(support::page_of(items, limit, |t| PageCursor(t.actor.to_string())))
        })
    }

    async fn running_turn(&self, address: &ActorAddress) -> StoreResult<Option<RunningTurn>> {
        self.locked(|s, now| Ok(s.actors.get(address.as_str()).and_then(|r| r.running(now))))
    }

    async fn request_cancel(&self, address: &ActorAddress) -> StoreResult<bool> {
        self.locked(|s, now| {
            Ok(match s.actors.get_mut(address.as_str()).filter(|r| r.has_valid_lease(now)) {
                Some(row) => {
                    row.cancel_epoch = Some(row.epoch);
                    true
                }
                None => false,
            })
        })
    }

    fn changes(&self) -> Arc<ChangeHub> {
        self.hub.clone()
    }

    fn kind(&self) -> &'static str {
        "memory"
    }

    fn retention(&self) -> Duration {
        self.retention
    }

    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.hub.close();
    }
}
