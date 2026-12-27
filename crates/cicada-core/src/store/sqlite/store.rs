//! [`SqliteStore`]: the [`Backend`] on one SQLite file.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::address::{ActorAddress, TypeName};
use crate::change::{ChangeBatch, ChangeCollector, ChangeHub, SourceState};
use crate::retention::Retention;
use crate::retry::RetryPolicy;
use crate::runtime::WorkerAbout;
use crate::store::projection::{
    self, Behind, CompleteResult, CountRows, Group, Life, ProjectionRow, ProjectionVersion, ReadRows, RemoveResult,
    ReplaceResult, RowsFilter, StoredProjection, StoredProjectionVersion, StoredRow,
};
use crate::store::sqlite::listing::{self, OutcomePage, PendingPage};
use crate::store::support::{self, Notice, PendingAfter, Ran, Removal, check_limit};
use crate::store::{
    ActorFilter, ActorRecord, ActorSelection, Backend, CancelResult, Claim, Clock, CommitRequest, CommitResult,
    CreateResult, DeleteResult, DeliverNowResult, EnqueueResult, Message, MessageFilter, MessageId, MessageStatus,
    NextTurn, NextTurnOf, NodeDetails, NodeId, NodeRecord, OutcomeRecord, OutcomeStatus, OutcomesQuery,
    OutgoingMessage, Page, PageCursor, RegisterResult, RemoveTypeResult, RenewResult, ReplaceStateResult, RetryUnless,
    RunningTurn, SetWatchResult, StateChange, StoreError, StoreResult, StoreStats, SystemClock, TurnOutcome, TypeDef,
    TypeStats, WorkerRecord,
};
use crate::time::{self, DEFAULT_RETENTION, Timestamp};
use crate::watch::{self, FailureCause, Watch, WatchTarget};
use async_trait::async_trait;
use serde_json::Value;
use sqlx::sqlite::{SqliteArguments, SqliteConnectOptions, SqliteRow, SqliteSynchronous};
use sqlx::{AssertSqlSafe, QueryBuilder, Row, Sqlite, SqliteConnection};
use tokio::sync::{OwnedMutexGuard, Semaphore, SemaphorePermit};

use crate::store::sqlite::conn::{Conn, Mode, db_error, is_busy};
use crate::store::sqlite::rows::{self, col, instant, json, micros};
use crate::store::sqlite::schema;

/// Number of read connections of a store.
const READERS: usize = 4;

/// Turns the database file to WAL mode; a property of the file, so it holds for every later connection.
const SET_WAL: &str = "PRAGMA journal_mode = WAL";

/// The options of the SQLite store, for [`Store::sqlite`](crate::Store::sqlite). Every field has a usable default.
#[derive(Clone)]
pub struct SqliteOptions {
    /// The store clock; pass a virtual clock in tests.
    pub clock: Arc<dyn Clock>,
    /// Outcome retention and dedup window (S10).
    pub retention: Duration,
    /// How long a statement waits for another connection's (or process's) lock, and how long opening the store
    /// ([`Store::sqlite`](crate::Store::sqlite)) keeps trying again when a step of the open is busy.
    pub busy_timeout: Duration,
}

impl Default for SqliteOptions {
    fn default() -> Self {
        Self { clock: Arc::new(SystemClock), retention: DEFAULT_RETENTION, busy_timeout: Duration::from_secs(5) }
    }
}

impl std::fmt::Debug for SqliteOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteOptions")
            .field("retention", &self.retention)
            .field("busy_timeout", &self.busy_timeout)
            .finish_non_exhaustive()
    }
}

/// [`Backend`] on one SQLite database file in WAL mode, for single-host deployments.
///
/// Concurrency: all writes of this instance go through one writer connection, serialised by an async mutex, and each
/// write is one explicit `BEGIN IMMEDIATE` … `COMMIT` transaction; that transaction is the atomic commit (S2). A sweep
/// takes one for each part (`support::SWEEP_PART`). Several instances, also in other processes, may open the same file:
/// SQLite admits one writer at a time and the others wait up to the busy timeout. A write that still cannot get the
/// lock fails with [`StoreError::Unavailable`], without side effects, and leaves the connection usable. Reads use a
/// small pool of separate read-only connections, which WAL lets run alongside the writer and which see every committed
/// write (S3).
///
/// Durability (S1): `synchronous = FULL`, so an acknowledged commit survives power loss.
///
/// Time (S9): the clock of [`SqliteOptions`] is the store clock. Instants are stored as microseconds. A wall clock can
/// step backwards (an NTP correction), which would let a new message sort before one already due and make leases and
/// delays unreliable. The store therefore keeps a high-water mark of the time it handed out, persisted in the database
/// (so it also holds across restarts and for every process on the file): store time is `max(clock, mark)` and never
/// goes backwards; after a step back it stands still until the clock catches up.
///
/// Limitation: a wall clock that steps *forwards* moves store time forwards with it. Leases then expire early in store
/// time while the node that holds one still runs its turn by its local deadline: another claimer may take the instance
/// and run the turn as well (the first commit is fenced off by epoch). Delayed messages fall due early by the size of
/// the jump. Run the host with a disciplined clock (NTP slewing).
pub struct SqliteStore {
    clock: Arc<dyn Clock>,
    retention: Duration,
    /// The writer connection; an interrupted write keeps it until settlement (see [`Writer`]).
    writer: Arc<tokio::sync::Mutex<Option<Conn>>>,
    readers: Mutex<Vec<Conn>>,
    reader_permits: Semaphore,
    /// The latest store time this instance handed out; see [`SqliteStore::store_now`].
    high_water: Mutex<Timestamp>,
    /// Set by the first poll of [`Backend::close`]: no new work is admitted. Cleanup may still be unfinished.
    closed: AtomicBool,
    /// Whether close finished its cleanup; its lock serialises the callers of [`Backend::close`].
    cleaned_up: tokio::sync::Mutex<bool>,
    /// The change hints of the writes through this store, published after their commits.
    hub: Arc<ChangeHub>,
    /// A fault the next write transaction takes, for the tests of commit endings.
    #[cfg(test)]
    pub(crate) commit_fault: Mutex<Option<CommitFault>>,
    /// The stopping points of the tests of close.
    #[cfg(test)]
    pub(crate) close_hooks: CloseHooks,
}

/// Where the tests of close stop a close or a returning reader.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct CloseHooks {
    /// Close stops for good right after it took this connection for its own close (0: the writer, then the readers in
    /// the order it pops them), after notifying.
    pub(crate) taken: Mutex<Option<(usize, Arc<tokio::sync::Notify>)>>,
    /// Close stops right after it set the closed flag, before the rest of its prefix.
    pub(crate) after_flag: support::PausePoint,
    /// A returning reader stops before it takes the readers' lock.
    pub(crate) return_before_lock: support::PausePoint,
    /// A returning reader stops under the readers' lock, after it read the closed flag.
    pub(crate) return_under_lock: support::PausePoint,
}

impl std::fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteStore").field("retention", &self.retention).finish_non_exhaustive()
    }
}

fn closed() -> StoreError {
    StoreError::unavailable("Store is closed")
}

/// The shortest and the longest pause between two tries of an open, in milliseconds.
const OPEN_PAUSE_MS: (u64, u64) = (10, 50);

/// Whether `e` holds SQLite's busy answer (`SQLITE_BUSY` or an extended code), which [`db_error`] wrapped.
fn is_busy_error(e: &StoreError) -> bool {
    match e {
        StoreError::Unavailable(source) => source.downcast_ref::<sqlx::Error>().is_some_and(is_busy),
        _ => false,
    }
}

/// Runs `attempt` until it succeeds, fails with an error that is not busy, or `timeout` has passed since the first try
/// began, by real time. Between tries it pauses 10 to 50 ms at random, so that two opens do not keep meeting. No try
/// starts after `timeout`: the last busy error is returned. On paused tokio time (a test) the pauses take no real time,
/// so a busy open tries again without pausing until `timeout` has passed in real time; it stays bounded.
pub(crate) async fn while_busy<T, F>(timeout: Duration, mut attempt: impl FnMut() -> F) -> StoreResult<T>
where
    F: Future<Output = StoreResult<T>>,
{
    let began = std::time::Instant::now();
    loop {
        let error = match attempt().await {
            Err(e) if is_busy_error(&e) => e,
            result => return result,
        };
        if began.elapsed() >= timeout {
            return Err(error);
        }
        let (shortest, longest) = OPEN_PAUSE_MS;
        tokio::time::sleep(Duration::from_millis(shortest + support::random_below(longest - shortest + 1))).await;
        if began.elapsed() >= timeout {
            return Err(error);
        }
        tracing::debug!("Opening the SQLite store was busy, trying again: {error}");
    }
}

fn invalid(e: impl std::fmt::Display) -> StoreError {
    StoreError::Invalid(e.to_string())
}

// `message_columns!()`: the columns of `messages` that `rows::message` reads; `outcome_columns!()`: those of `outcomes`
// that `rows::outcome` reads. Statements name their columns and never read with `*`: sqlx keeps the columns of the
// statement it prepared first, and a column added under an open store would crash its worker (ADR 0025).

macro_rules! message_columns {
    () => {
        "id, actor_address, seq, type, payload, sender, correlation_id, headers, deliver_at, attempt, failures, \
         lost_claims, last_error, retry_policy, caused_by, retention_policy, notification"
    };
}

macro_rules! outcome_columns {
    () => {
        "message_id, actor_address, status, error, finished_at, envelope, retried_by, dismissed_at, node, started_at"
    };
}

pub(super) const MESSAGE_COLUMNS: &str = message_columns!();
pub(super) const OUTCOME_COLUMNS: &str = outcome_columns!();

/// The outcome row is visible to reads (parameters: cutoff, now; by position, or by the numbers given).
macro_rules! visible {
    () => {
        "(CASE WHEN visible_until IS NULL THEN finished_at > ? ELSE visible_until > ? END)"
    };
    ($cutoff:literal, $now:literal) => {
        concat!(
            "(CASE WHEN visible_until IS NULL THEN finished_at > ?",
            $cutoff,
            " ELSE visible_until > ?",
            $now,
            " END)"
        )
    };
}

/// The columns of an actor snapshot, which [`rows::actor_record`] decodes.
macro_rules! actor_columns {
    () => {
        "address, type, state, version, created_at, paused, parent, pinned_to, labels, last_turn_at"
    };
}

/// The columns of a running turn; `cancel_requested` is true only for the current epoch.
const RUNNING_TURN: &str = "address, lease_message, lease_owner, lease_until, claimed_at, (cancel_epoch IS NOT NULL AND cancel_epoch = epoch) AS cancel_requested";

/// Finds a handled actor of one type in any version of a projection: bind its name twice, then the bounds of the type's
/// addresses. By the version and the source, so it is one step in the primary key for each version.
const HANDLED_TYPE: &str = "SELECT 1 FROM projection_sources
    WHERE name = ? AND version IN (SELECT version FROM projections WHERE name = ?) AND source >= ? AND source < ?
    LIMIT 1";

/// [`Backend::next_turns`] in one statement. The actors come by the primary key, the pending message from the mailbox
/// index, which has the messages of an actor in order, and the newest outcome from the index of the outcomes of one
/// actor; of two that ended at one moment the one that was sent last. It gives a row for each type of `ends`, in their
/// order. Bind what is asked for as JSON, now and the cutoff.
const NEXT_TURNS: &str = concat!(
    "SELECT a.address, a.version, a.paused, (a.lease_owner IS NOT NULL AND a.lease_until > ?2) AS running,
        w.deliver_at, w.failures, w.last_error, e.message_id, e.status, e.error, e.finished_at,
        e.retried_by IS NOT NULL AS retried
    FROM json_each(?1) asked
    CROSS JOIN actors a ON a.address = json_extract(asked.value, '$.actor')
    LEFT JOIN messages w ON w.id = (
        SELECT m.id FROM messages m
        WHERE m.actor_address = a.address AND m.type IN (SELECT value FROM json_each(asked.value, '$.wakes'))
        ORDER BY m.deliver_at, m.seq LIMIT 1)
    LEFT JOIN json_each(asked.value, '$.ends') t ON w.id IS NULL
    LEFT JOIN outcomes e ON e.message_id = (
        SELECT message_id FROM outcomes
        WHERE actor_address = a.address AND finished_at >= a.created_at
            AND json_extract(envelope, '$.type') = t.value AND ",
    visible!(3, 2),
    "   ORDER BY finished_at DESC, json_extract(envelope, '$.seq') DESC LIMIT 1)
    ORDER BY t.key"
);

/// `values` as one JSON array, for `IN (SELECT value FROM json_each(?))`: any number of them in one statement.
fn json_list<'a>(values: impl Iterator<Item = &'a str>) -> String {
    Value::from(values.collect::<Vec<_>>()).to_string()
}

/// `(?, ?, …)` for an IN clause with `n` parameters.
fn placeholders(n: usize) -> String {
    format!("({})", vec!["?"; n].join(", "))
}

/// A subquery of the names of `n` types that are not paused (ADR 0140) and are registered with the hash bound after each
/// name: the claim's check of the registered hash (ADR 0100). Bind a name, then its hash, `n` times.
fn admitted_types(n: usize) -> String {
    let pairs = vec!["(name = ? AND contract_hash = ?)"; n].join(" OR ");
    format!("(SELECT name FROM actor_types WHERE ({pairs}) AND paused = 0)")
}

/// The SQL `substr(column, 1, n) = prefix` compares characters; this is `n`.
pub(super) fn prefix_len(prefix: &str) -> i64 {
    prefix.chars().count() as i64
}

/// The page of the instances that pass `filter`, in URI order, after `cursor` when it lies at or past the prefix (which
/// is compared literally): the `columns` of at most `limit + 1` of them.
fn actors_page(columns: &str, filter: &ActorFilter, cursor: Option<&PageCursor>, limit: usize) -> QueryBuilder<Sqlite> {
    let prefix = filter.prefix.as_str();
    let (lower_bound, op) = match cursor {
        Some(c) if c.0.as_str() >= prefix => (c.0.as_str(), ">"),
        _ => (prefix, ">="),
    };
    // The index by name: SQLite has no statistics here that tell how few actors are paused.
    let index = if filter.paused == Some(true) { " INDEXED BY actors_paused" } else { "" };
    let mut q = QueryBuilder::new(format!("SELECT {columns} FROM actors{index} WHERE address {op} "));
    q.push_bind(lower_bound.to_owned()).push(" AND substr(address, 1, ").push_bind(prefix_len(prefix));
    q.push(") = ").push_bind(prefix.to_owned());
    // One condition per label, its JSON path bound as a parameter: no index, so the prefix range is scanned.
    for (name, value) in &filter.labels {
        q.push(" AND json_extract(labels, ").push_bind(format!("$.\"{name}\"")).push(") = ").push_bind(value.clone());
    }
    if let Some(paused) = filter.paused {
        q.push(if paused { " AND paused = 1" } else { " AND paused = 0" });
    }
    q.push(" ORDER BY address LIMIT ").push_bind(limit as i64 + 1);
    q
}

/// Adds the conditions of `filter` to `q`, a statement over `projection_rows`, for a count, or for a page of rows in
/// the order of `descending`, after a cursor or not.
///
/// A page reads its rows in order, through `projection_rows_order`: SQLite keeps no statistics here, and by the bounds
/// of a prefix it would read every row under it and sort them, so only a count gets those. And it starts a search at
/// one bound, so the bound of the order on the side of a cursor, which is the narrower one, gets a `+` and stays out of
/// it.
fn push_rows_filter(q: &mut QueryBuilder<Sqlite>, filter: &RowsFilter, page: Option<(bool, bool)>) {
    for (field, values) in &filter.fields {
        // The name is of a-z, A-Z, 0-9 and '_' (checked by the caller), so the path is exact.
        q.push(" AND json_extract(filters, ").push_bind(format!("$.\"{field}\"")).push(") IN (");
        let mut list = q.separated(", ");
        for value in values {
            list.push_bind(value.clone());
        }
        q.push(")");
    }
    let prefix = filter.prefix.as_str();
    if !prefix.is_empty() {
        q.push(" AND substr(source, 1, ").push_bind(prefix_len(prefix)).push(") = ").push_bind(prefix.to_owned());
        if page.is_none() {
            q.push(" AND source >= ").push_bind(prefix.to_owned());
            q.push(" AND source < ").push_bind(format!("{prefix}{}", char::MAX));
        }
    }
    if let Some(min) = filter.min_ord {
        q.push(if page == Some((false, true)) { " AND +ord >= " } else { " AND ord >= " }).push_bind(min);
    }
    if let Some(max) = filter.max_ord {
        q.push(if page == Some((true, true)) { " AND +ord <= " } else { " AND ord <= " }).push_bind(max);
    }
    if filter.reads_actors() {
        // One look at the actor of each row, by its address, so an index on the rows gives the order.
        q.push(" AND EXISTS (SELECT 1 FROM actors a WHERE a.address = projection_rows.source");
        for (name, value) in &filter.labels {
            q.push(" AND json_extract(a.labels, ").push_bind(format!("$.\"{name}\""));
            q.push(") = ").push_bind(value.clone());
        }
        if let Some(parent) = &filter.parent {
            q.push(" AND a.parent = ").push_bind(parent.to_string());
        }
        q.push(")");
    }
}

/// The statement of [`Backend::read_rows`]: a page after `after`, with one row more than `limit`.
fn read_rows_query(
    name: &str,
    version: u32,
    filter: &RowsFilter,
    descending: bool,
    after: Option<(i64, String, String)>,
    limit: usize,
) -> QueryBuilder<Sqlite> {
    let (direction, past) = if descending { ("DESC", "<") } else { ("ASC", ">") };
    let mut q = QueryBuilder::new("SELECT source, key, ord, row FROM projection_rows WHERE name = ");
    q.push_bind(name.to_owned()).push(" AND version = ").push_bind(i64::from(version));
    push_rows_filter(&mut q, filter, Some((descending, after.is_some())));
    if let Some((ord, source, key)) = after {
        q.push(format!(" AND (ord, source, key) {past} (")).push_bind(ord);
        q.push(", ").push_bind(source).push(", ").push_bind(key).push(")");
    }
    q.push(format!(" ORDER BY ord {direction}, source {direction}, key {direction} LIMIT "));
    q.push_bind(limit as i64 + 1);
    q
}

/// The statement of [`Backend::count_rows`]: the value of each field of `by`, then the count, with one group more than
/// the most a count has.
fn count_rows_query(name: &str, version: u32, filter: &RowsFilter, by: &[&str]) -> QueryBuilder<Sqlite> {
    let mut q = QueryBuilder::new("SELECT ");
    for field in by {
        q.push("json_extract(filters, ").push_bind(format!("$.\"{field}\"")).push("), ");
    }
    q.push("count(*) FROM projection_rows WHERE name = ").push_bind(name.to_owned());
    q.push(" AND version = ").push_bind(i64::from(version));
    push_rows_filter(&mut q, filter, None);
    if !by.is_empty() {
        q.push(" GROUP BY ");
        let mut columns = q.separated(", ");
        for column in 1..=by.len() {
            columns.push(column);
        }
    }
    q.push(" LIMIT ").push_bind(projection::MAX_GROUPS as i64 + 1);
    q
}

/// The pause between two parts of a sweep. A write of another process that found the file locked tries again every
/// 100 ms at the latest (SQLite's busy handler): without the pause it could miss every gap until its busy timeout.
const SWEEP_PAUSE: Duration = Duration::from_millis(100);

/// The two statements of one kind of sweep (see [`SqliteStore::sweep`]), with numbered parameters: cutoff, now, then the
/// time to go on from and the limit in `find`, and a JSON array of the ids in `apply`.
pub(crate) struct Sweep {
    pub(crate) find: &'static str,
    pub(crate) apply: &'static str,
}

macro_rules! sweep {
    ($action:literal, due: $due:literal, oldest: $time:literal) => {
        Sweep {
            find: concat!(
                "SELECT message_id, ",
                $time,
                " AS at FROM outcomes WHERE ",
                $time,
                " >= ?3 AND ",
                $due,
                " ORDER BY ",
                $time,
                " LIMIT ?4"
            ),
            apply: concat!($action, " WHERE message_id IN (SELECT value FROM json_each(?3)) AND ", $due),
        }
    };
}

const REMOVE_EXPIRED: Sweep = sweep!(
    "DELETE FROM outcomes",
    due: "finished_at <= ?1 AND (visible_until IS NULL OR visible_until <= ?2)",
    oldest: "finished_at"
);

pub(crate) const STRIP_HIDDEN: Sweep = sweep!(
    "UPDATE outcomes SET error = NULL, stripped = 1,
         envelope = json_set(envelope, '$.payload', json('null'), '$.headers', json('{}'),
                             '$.correlationId', json('null'), '$.lastError', json('null'))",
    due: "stripped = 0 AND visible_until IS NOT NULL AND visible_until <= ?2",
    oldest: "visible_until"
);

type Query<'q> = sqlx::query::Query<'q, Sqlite, SqliteArguments>;

/// The pooled connection of a read, returned to the pool when dropped.
struct Reader<'a> {
    store: &'a SqliteStore,
    conn: Option<Conn>,
    _permit: SemaphorePermit<'a>,
}

impl Reader<'_> {
    fn conn(&mut self) -> &mut Conn {
        self.conn.as_mut().expect("a reader holds its connection until dropped")
    }
}

impl Drop for Reader<'_> {
    /// Returns the connection to the pool, or drops it once the store is closed. The flag is read under the pool's
    /// lock, which close sets it before draining under: a return cannot refill a pool that close has drained. A read
    /// whose caller went away is rolled back first: the connection may wait long for its next use, and an open snapshot
    /// keeps SQLite from checkpointing, so the write-ahead log would grow until then.
    fn drop(&mut self) {
        let Some(mut conn) = self.conn.take() else { return };
        conn.send_rollback();
        #[cfg(test)]
        self.store.close_hooks.return_before_lock.hit();
        let mut readers = self.store.readers.lock().unwrap_or_else(|e| e.into_inner());
        let closed = self.store.closed.load(Ordering::SeqCst);
        #[cfg(test)]
        self.store.close_hooks.return_under_lock.hit();
        if closed {
            drop(readers);
            drop(conn);
        } else {
            readers.push(conn);
        }
    }
}

/// How far a write transaction got: open, `COMMIT` asked for (sent, or about to be), or ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    Committing,
    Done,
}

/// A fault of the tests of commit endings, taken by the next write transaction.
#[cfg(test)]
pub(crate) enum CommitFault {
    /// At the start of the ending, before `COMMIT` is asked for: notifies, then never goes on.
    BeforeCommit(Arc<tokio::sync::Notify>),
    /// `COMMIT` is asked for but not sent to the driver: notifies, then never goes on.
    Queued(Arc<tokio::sync::Notify>),
    /// `COMMIT` is sent to the driver, which runs it, but its result is never awaited: notifies, then never goes on.
    InFlight(Arc<tokio::sync::Notify>),
    /// `COMMIT` fails without being sent.
    Fail,
}

/// Owns the writer from before BEGIN until the transaction settles. On cancellation a task queues ROLLBACK
/// behind any outstanding driver work, even if the caller left during BEGIN and the handle stays idle.
/// A COMMIT already sent may still land. With collected hints the task publishes one resync after settlement,
/// before releasing the writer. If runtime shutdown prevents cleanup, the next BEGIN rolls back first.
struct Writer {
    guard: Option<OwnedMutexGuard<Option<Conn>>>,
    /// The caller can drop a pending write outside the runtime that polled it.
    runtime: Option<tokio::runtime::Handle>,
    changes: ChangeCollector,
    phase: Phase,
    hub: Arc<ChangeHub>,
}

impl Writer {
    fn connection(&mut self) -> &mut Conn {
        self.guard.as_mut().and_then(|g| g.as_mut()).expect("checked when the transaction began")
    }
}

/// A transaction holding the write lock, with store time read inside it.
struct WriteTx {
    writer: Writer,
    now: Timestamp,
    #[cfg(test)]
    fault: Option<CommitFault>,
}

impl WriteTx {
    fn conn(&mut self) -> &mut SqliteConnection {
        self.writer.connection().raw()
    }

    /// The connection and the change hints, borrowed together.
    fn parts(&mut self) -> (&mut SqliteConnection, &mut ChangeCollector) {
        let conn = self.writer.guard.as_mut().and_then(|g| g.as_mut()).expect("checked when the transaction began");
        (conn.raw(), &mut self.writer.changes)
    }

    /// Commits `result`'s transaction when it is `Ok` and publishes its hints, rolls it back otherwise; a failed commit
    /// rolls back and, with hints collected, publishes a resync.
    async fn end<T>(mut self, result: StoreResult<T>) -> StoreResult<T> {
        let value = match result {
            Ok(value) => value,
            Err(e) => {
                self.writer.connection().rollback().await;
                self.writer.phase = Phase::Done;
                return Err(e);
            }
        };
        #[cfg(test)]
        if let Some(CommitFault::BeforeCommit(reached)) = &self.fault {
            reached.notify_one();
            std::future::pending::<()>().await;
        }
        self.writer.phase = Phase::Committing;
        match self.commit().await {
            Ok(()) => {
                self.writer.phase = Phase::Done;
                self.writer.hub.publish_collected(&mut self.writer.changes);
                Ok(value)
            }
            Err(e) => {
                self.writer.connection().rollback().await;
                self.writer.phase = Phase::Done;
                if !self.writer.changes.is_empty() {
                    self.writer.hub.publish(ChangeBatch::Resync);
                }
                Err(db_error(e))
            }
        }
    }

    async fn commit(&mut self) -> Result<(), sqlx::Error> {
        #[cfg(test)]
        match self.fault.take() {
            Some(CommitFault::Queued(reached)) => {
                reached.notify_one();
                std::future::pending::<()>().await;
            }
            Some(CommitFault::InFlight(reached)) => {
                let mut commit = std::pin::pin!(self.writer.connection().commit());
                let _ = futures::poll!(commit.as_mut()); // sends COMMIT to the driver's worker
                reached.notify_one();
                std::future::pending::<()>().await;
            }
            Some(CommitFault::Fail) => return Err(sqlx::Error::Protocol("a commit failure of a test".into())),
            Some(CommitFault::BeforeCommit(_)) | None => {}
        }
        self.writer.connection().commit().await
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if self.phase == Phase::Done {
            return;
        }
        let (Some(mut guard), Some(runtime)) = (self.guard.take(), self.runtime.take()) else {
            return;
        };
        let resync = self.phase == Phase::Committing && !self.changes.is_empty();
        let hub = self.hub.clone();
        runtime.spawn(async move {
            if let Some(conn) = guard.as_mut() {
                conn.rollback().await; // runs after a COMMIT still in the driver: the transaction has settled
            }
            if resync {
                hub.publish(ChangeBatch::Resync);
            }
            drop(guard);
        });
    }
}

/// A read transaction on a pooled reader; `now` is store time read inside it.
struct ReadTx<'a> {
    reader: Reader<'a>,
    now: Timestamp,
}

impl ReadTx<'_> {
    fn conn(&mut self) -> &mut SqliteConnection {
        self.reader.conn().raw()
    }

    async fn end<T>(mut self, result: StoreResult<T>) -> StoreResult<T> {
        self.reader.conn().end(result).await
    }
}

impl SqliteStore {
    /// Opens (or creates, with its schema) the database file at `path` and migrates it to the current schema version.
    /// A new or empty file is set up. Fails with [`StoreError::Invalid`] when the file was written by a newer schema
    /// version, holds the tables of another program (it has tables but no schema version; the file is left as it
    /// was), or holds data that a migration's constraint refuses (the file stays at its version), and with
    /// [`StoreError::Unavailable`] when the file cannot be opened or is locked.
    ///
    /// Opens of the same new file at the same moment, also from other processes, can make a step of its setup answer
    /// busy at once, without waiting the busy timeout. When any step answers busy, the open closes what it opened,
    /// pauses 10 to 50 ms and tries the whole open again, until [`SqliteOptions::busy_timeout`] has passed since it
    /// began (by real time, not the store clock). No try starts after that, but a try under way may still wait for a
    /// lock, so an open that fails as locked can take longer than the busy timeout.
    pub async fn open(path: impl AsRef<Path>, options: SqliteOptions) -> StoreResult<Self> {
        let path = path.as_ref();
        let base = SqliteConnectOptions::new()
            .filename(path)
            .busy_timeout(options.busy_timeout)
            .synchronous(SqliteSynchronous::Full)
            .foreign_keys(true);
        let (writer, readers) = while_busy(options.busy_timeout, || Self::connect(path, &base)).await?;
        Ok(Self {
            high_water: Mutex::new(time::truncate(options.clock.now())),
            clock: options.clock,
            retention: options.retention,
            writer: Arc::new(tokio::sync::Mutex::new(Some(writer))),
            reader_permits: Semaphore::new(readers.len()),
            readers: Mutex::new(readers),
            closed: AtomicBool::new(false),
            cleaned_up: tokio::sync::Mutex::new(false),
            hub: Arc::new(ChangeHub::new(SourceState::Up)),
            #[cfg(test)]
            commit_fault: Mutex::new(None),
            #[cfg(test)]
            close_hooks: CloseHooks::default(),
        })
    }

    /// One try of [`Self::open`]: the writer, the migration, WAL and the readers. Closes every connection it opened when
    /// a step fails.
    async fn connect(path: &Path, base: &SqliteConnectOptions) -> StoreResult<(Conn, Vec<Conn>)> {
        let mut writer = Conn::connect(&base.clone().create_if_missing(true)).await?;
        // WAL mode is set after the migration, so that a database the migration refuses stays as it was.
        let setup = match schema::migrate(&mut writer, path).await {
            Ok(()) => sqlx::raw_sql(SET_WAL).execute(writer.raw()).await.map(drop).map_err(db_error),
            Err(e) => Err(e),
        };
        if let Err(e) = setup {
            writer.close().await;
            return Err(e);
        }
        // WAL is a property of the file, set by the writer; readers only read.
        let reader_options = base.clone().read_only(true);
        let mut readers = Vec::with_capacity(READERS);
        for _ in 0..READERS {
            match Conn::connect(&reader_options).await {
                Ok(conn) => readers.push(conn),
                Err(e) => {
                    for conn in readers {
                        conn.close().await;
                    }
                    writer.close().await;
                    return Err(e);
                }
            }
        }
        Ok((writer, readers))
    }

    /// Stops for good when the tests of close asked to stop after `connection` was taken.
    #[cfg(test)]
    async fn taken_for_close(&self, connection: usize) {
        let armed = {
            let mut taken = self.close_hooks.taken.lock().unwrap_or_else(|e| e.into_inner());
            if taken.as_ref().is_some_and(|(at, _)| *at == connection) { taken.take() } else { None }
        };
        if let Some((_, reached)) = armed {
            reached.notify_one();
            std::future::pending::<()>().await;
        }
    }

    fn check_open(&self) -> StoreResult<()> {
        if self.closed.load(Ordering::SeqCst) { Err(closed()) } else { Ok(()) }
    }

    /// Store time inside a transaction on `c`: `max(clock, the persisted mark, the latest time this instance handed
    /// out)`. A write transaction (`persist`) also moves the persisted mark forward.
    async fn store_now(&self, c: &mut SqliteConnection, persist: bool) -> StoreResult<Timestamp> {
        let mark: i64 = sqlx::query_scalar("SELECT value FROM sequences WHERE name = 'clock'")
            .fetch_optional(&mut *c)
            .await
            .map_err(db_error)?
            .ok_or_else(|| StoreError::Corrupt("the sequence 'clock' is missing".into()))?;
        let now = {
            let mut high_water = self.high_water.lock().unwrap_or_else(|e| e.into_inner());
            *high_water = (*high_water).max(time::truncate(self.clock.now())).max(instant(mark));
            *high_water
        };
        if persist && micros(now) > mark {
            sqlx::query("UPDATE sequences SET value = ? WHERE name = 'clock'")
                .bind(micros(now))
                .execute(&mut *c)
                .await
                .map_err(db_error)?;
        }
        Ok(now)
    }

    /// Starts a write transaction on the writer connection.
    async fn write(&self) -> StoreResult<WriteTx> {
        self.check_open()?;
        let guard = self.writer.clone().lock_owned().await;
        guard.as_ref().ok_or_else(closed)?;
        let mut writer = Writer {
            guard: Some(guard),
            runtime: tokio::runtime::Handle::try_current().ok(),
            changes: ChangeCollector::default(),
            phase: Phase::Open,
            hub: self.hub.clone(),
        };
        if let Err(e) = writer.connection().begin(Mode::Write).await {
            writer.phase = Phase::Done; // begin rolled back
            return Err(db_error(e));
        }
        match self.store_now(writer.connection().raw(), true).await {
            Ok(now) => Ok(WriteTx {
                writer,
                now,
                #[cfg(test)]
                fault: self.commit_fault.lock().unwrap_or_else(|e| e.into_inner()).take(),
            }),
            Err(e) => {
                writer.connection().rollback().await;
                writer.phase = Phase::Done;
                Err(e)
            }
        }
    }

    /// Starts a read transaction on a pooled reader connection.
    async fn read(&self) -> StoreResult<ReadTx<'_>> {
        self.check_open()?;
        let permit = self.reader_permits.acquire().await.map_err(|_| closed())?;
        let conn = self.readers.lock().unwrap_or_else(|e| e.into_inner()).pop().ok_or_else(closed)?;
        let mut reader = Reader { store: self, conn: Some(conn), _permit: permit };
        reader.conn().begin(Mode::Read).await.map_err(db_error)?;
        match self.store_now(reader.conn().raw(), false).await {
            Ok(now) => Ok(ReadTx { reader, now }),
            Err(e) => {
                reader.conn().rollback().await;
                Err(e)
            }
        }
    }

    /// Runs `sweep` over every outcome that is due for it, oldest first, at most [`support::SWEEP_PART`] in one
    /// transaction; returns how many it changed. A reader finds the outcomes of a part, so the writer is held only to
    /// change them, and pauses between two parts, so that waiting writes go first.
    async fn sweep(&self, sweep: &Sweep) -> StoreResult<u64> {
        let (mut from, mut swept) = (i64::MIN, 0);
        loop {
            let mut tx = self.read().await?;
            let find = sqlx::query(sweep.find)
                .bind(self.cutoff(tx.now))
                .bind(micros(tx.now))
                .bind(from)
                .bind(support::SWEEP_PART as i64);
            let found =
                fetch_all(tx.conn(), find, |r| Ok((col::<String>(r, "message_id")?, col::<i64>(r, "at")?))).await;
            let found = tx.end(found).await?;
            let Some((_, last)) = found.last() else { return Ok(swept) };
            from = *last;
            let more = found.len() == support::SWEEP_PART;
            let ids: Value = found.into_iter().map(|(id, _)| id).collect();
            // The condition again: another process may have changed an outcome since the read.
            let mut tx = self.write().await?;
            let apply = sqlx::query(sweep.apply).bind(self.cutoff(tx.now)).bind(micros(tx.now)).bind(ids.to_string());
            let applied = execute(tx.conn(), apply).await;
            swept += tx.end(applied).await?;
            if !more {
                return Ok(swept);
            }
            tokio::time::sleep(SWEEP_PAUSE).await;
        }
    }

    fn cutoff(&self, now: Timestamp) -> i64 {
        micros(time::sub(now, self.retention))
    }

    // ---- registry ----

    /// Registers `def`; `rule` decides when its name is registered already.
    async fn register_in(
        c: &mut SqliteConnection,
        def: TypeDef,
        rule: fn(TypeDef, &TypeDef) -> RegisterResult,
    ) -> StoreResult<RegisterResult> {
        let existing = fetch_optional(
            c,
            sqlx::query("SELECT name, contract, contract_hash, version, base_version FROM actor_types WHERE name = ?")
                .bind(def.name.as_str()),
        )
        .await?
        .map(|row| rows::type_def(&row))
        .transpose()?;
        // The write transaction holds the database's one write lock, so the rule and the replace are one step.
        if let Some(existing) = existing {
            let result = rule(existing, &def);
            if let RegisterResult::Replaced { registered, .. } = &result {
                execute(
                    c,
                    sqlx::query(
                        "UPDATE actor_types SET contract = ?, contract_hash = ?, version = ?, base_version = ?
                         WHERE name = ?",
                    )
                    .bind(json(&registered.contract))
                    .bind(registered.contract_hash.as_str())
                    .bind(i64::from(registered.version))
                    .bind(i64::from(registered.base_version))
                    .bind(registered.name.as_str()),
                )
                .await?;
            }
            return Ok(result);
        }
        execute(
            c,
            sqlx::query(
                "INSERT INTO actor_types (name, contract, contract_hash, version, base_version) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(def.name.as_str())
            .bind(json(&def.contract))
            .bind(def.contract_hash.as_str())
            .bind(i64::from(def.version))
            .bind(i64::from(def.base_version)),
        )
        .await?;
        Ok(RegisterResult::Registered(def))
    }

    // ---- state store ----

    #[allow(clippy::too_many_arguments)]
    async fn create_in(
        c: &mut SqliteConnection,
        changes: &mut ChangeCollector,
        address: &ActorAddress,
        state: &Value,
        parent: Option<&ActorAddress>,
        pinned_to: Option<&NodeId>,
        labels: &BTreeMap<String, String>,
        now: Timestamp,
    ) -> StoreResult<CreateResult> {
        if !Self::type_registered(c, address.type_name()).await? {
            return Ok(CreateResult::NoSuchType);
        }
        // A create that finds the actor leaves its number unused.
        let life = next_value(c, "life").await?;
        let inserted = execute(
            c,
            sqlx::query(
                "INSERT INTO actors (address, type, state, parent, pinned_to, labels, created_at, life)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (address) DO NOTHING",
            )
            .bind(address.as_str())
            .bind(address.type_name().as_str())
            .bind(json(state))
            .bind(parent.map(ActorAddress::as_str))
            .bind(pinned_to.map(NodeId::as_str))
            .bind(rows::labels_json(labels))
            .bind(micros(now))
            .bind(life),
        )
        .await?;
        if inserted == 1 {
            changes.add(address);
            return Ok(CreateResult::Created);
        }
        let existing =
            Self::get_in(c, address).await?.ok_or_else(|| StoreError::Corrupt(format!("{address} vanished")))?;
        Ok(CreateResult::Exists(existing))
    }

    async fn replace_state_in(
        c: &mut SqliteConnection,
        address: &ActorAddress,
        state: &Value,
        expected_version: i64,
        now: Timestamp,
    ) -> StoreResult<ReplaceStateResult> {
        let row = fetch_optional(
            c,
            sqlx::query("SELECT version, lease_owner, lease_until, lease_message FROM actors WHERE address = ?")
                .bind(address.as_str()),
        )
        .await?;
        let Some(row) = row else { return Ok(ReplaceStateResult::NoSuchInstance) };
        let leased = col::<Option<String>>(&row, "lease_owner")?.is_some();
        if leased && col::<Option<i64>>(&row, "lease_until")?.is_some_and(|until| instant(until) > now) {
            return Ok(ReplaceStateResult::TurnRunning);
        }
        let version = col::<i64>(&row, "version")?;
        if version != expected_version {
            return Ok(ReplaceStateResult::VersionChanged(version));
        }
        // A lease that ran out goes, so that its turn cannot commit over the new state, and its claim is lost (ADR 0025).
        if leased && let Some(lost) = col::<Option<String>>(&row, "lease_message")? {
            execute(c, sqlx::query("UPDATE messages SET lost_claims = lost_claims + 1 WHERE id = ?").bind(lost))
                .await?;
        }
        execute(
            c,
            sqlx::query(
                "UPDATE actors SET state = ?, version = version + 1,
                     lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL
                 WHERE address = ?",
            )
            .bind(json(state))
            .bind(address.as_str()),
        )
        .await?;
        let replaced =
            Self::get_in(c, address).await?.ok_or_else(|| StoreError::Corrupt(format!("{address} vanished")))?;
        Ok(ReplaceStateResult::Replaced(replaced))
    }

    async fn type_registered(c: &mut SqliteConnection, name: &TypeName) -> StoreResult<bool> {
        Ok(fetch_optional(c, sqlx::query("SELECT 1 FROM actor_types WHERE name = ?").bind(name.as_str()))
            .await?
            .is_some())
    }

    /// The state in which a message creates an instance of `name`, when the type has one (ADR 0118).
    async fn first_state(c: &mut SqliteConnection, name: &TypeName) -> StoreResult<Option<Value>> {
        let query =
            sqlx::query("SELECT name, contract, contract_hash, version, base_version FROM actor_types WHERE name = ?");
        let def = fetch_optional(c, query.bind(name.as_str())).await?.map(|row| rows::type_def(&row)).transpose()?;
        Ok(def.and_then(|def| support::first_state(&def.contract).cloned()))
    }

    async fn get_in(c: &mut SqliteConnection, address: &ActorAddress) -> StoreResult<Option<ActorRecord>> {
        fetch_optional(
            c,
            sqlx::query(concat!("SELECT ", actor_columns!(), " FROM actors WHERE address = ?")).bind(address.as_str()),
        )
        .await?
        .map(|row| rows::actor_record(&row))
        .transpose()
    }

    async fn actor_exists(c: &mut SqliteConnection, addr: &str) -> StoreResult<bool> {
        Ok(fetch_optional(c, sqlx::query("SELECT 1 FROM actors WHERE address = ?").bind(addr)).await?.is_some())
    }

    /// The labels of the instance at `address`, none when it is absent.
    async fn labels_of(c: &mut SqliteConnection, address: &ActorAddress) -> StoreResult<BTreeMap<String, String>> {
        match fetch_optional(c, sqlx::query("SELECT labels FROM actors WHERE address = ?").bind(address.as_str()))
            .await?
        {
            Some(row) => rows::labels(&col::<String>(&row, "labels")?),
            None => Ok(BTreeMap::new()),
        }
    }

    /// The parent of the instance at `addr`: `None` when it is absent, `Some(None)` when it is independent.
    async fn parent_of(c: &mut SqliteConnection, addr: &str) -> StoreResult<Option<Option<String>>> {
        fetch_optional(c, sqlx::query("SELECT parent FROM actors WHERE address = ?").bind(addr))
            .await?
            .map(|row| col::<Option<String>>(&row, "parent"))
            .transpose()
    }

    /// `root` and every descendant, in address order. `UNION` leaves out the rows found already, so the walk ends on
    /// parent links that form a cycle; the single writer makes it a consistent snapshot.
    async fn tree(c: &mut SqliteConnection, root: &ActorAddress) -> StoreResult<Vec<ActorAddress>> {
        fetch_all(
            c,
            sqlx::query(
                "WITH RECURSIVE tree (address) AS (
                     SELECT ?
                     UNION
                     SELECT actors.address FROM actors JOIN tree ON actors.parent = tree.address
                 )
                 SELECT address FROM tree ORDER BY address",
            )
            .bind(root.as_str()),
            |row| rows::address(&col::<String>(row, "address")?),
        )
        .await
    }

    /// Whether a version of projection `name` above `version` is complete.
    async fn projection_superseded(c: &mut SqliteConnection, name: &str, version: u32) -> StoreResult<bool> {
        let row = fetch_optional(
            c,
            sqlx::query("SELECT 1 FROM projections WHERE name = ? AND version > ? AND complete = 1 LIMIT 1")
                .bind(name)
                .bind(i64::from(version)),
        )
        .await?;
        Ok(row.is_some())
    }

    /// Whether `version` of projection `name` is recorded.
    async fn projection_recorded(c: &mut SqliteConnection, name: &str, version: u32) -> StoreResult<bool> {
        let query = sqlx::query("SELECT 1 FROM projections WHERE name = ? AND version = ?");
        Ok(fetch_optional(c, query.bind(name).bind(i64::from(version))).await?.is_some())
    }

    /// Whether the rows of `source` in `version` of projection `name` are `rows`: key, order, filter fields and row, by
    /// the text they are stored as.
    async fn has_rows(
        c: &mut SqliteConnection,
        name: &str,
        version: u32,
        source: &ActorAddress,
        rows: &[ProjectionRow],
    ) -> StoreResult<bool> {
        let stored = fetch_all(
            c,
            sqlx::query(
                "SELECT key, ord, filters, row FROM projection_rows WHERE name = ? AND version = ? AND source = ?",
            )
            .bind(name)
            .bind(i64::from(version))
            .bind(source.as_str()),
            |row| Ok((col::<String>(row, "key")?, (col(row, "ord")?, col(row, "filters")?, col(row, "row")?))),
        )
        .await?;
        let stored: HashMap<String, (i64, String, String)> = stored.into_iter().collect();
        let same = |row: &ProjectionRow| {
            stored.get(&row.key).is_some_and(|(ord, filters, text)| {
                *ord == row.ord && *filters == json(&projection::filters_json(&row.filters)) && *text == json(&row.row)
            })
        };
        Ok(stored.len() == rows.len() && rows.iter().all(same))
    }

    /// Removes every instance of `tree` with its mailbox, the watches it holds as a watcher and its projection data;
    /// returns how many messages were purged.
    async fn remove_all(
        &self,
        c: &mut SqliteConnection,
        changes: &mut ChangeCollector,
        tree: &[ActorAddress],
        now: Timestamp,
    ) -> StoreResult<usize> {
        changes.add_all(tree);
        let mut purged = 0;
        for address in tree {
            purged += self.purge_mailbox(c, address, now).await?;
            execute(c, sqlx::query("DELETE FROM actors WHERE address = ?").bind(address.as_str())).await?;
            execute(c, sqlx::query("DELETE FROM watches WHERE watcher = ?").bind(address.as_str())).await?;
            // Its projection data goes with it (ADR 0102): the rows, then the handled snapshots.
            execute(c, sqlx::query("DELETE FROM projection_rows WHERE source = ?").bind(address.as_str())).await?;
            execute(c, sqlx::query("DELETE FROM projection_sources WHERE source = ?").bind(address.as_str())).await?;
        }
        Ok(purged)
    }

    /// The notices of an event: `absent`, the `Stopped` of the absent targets of the commit's `watch_existing`, the
    /// `Failed` of `failed` (a message that ends `failed`, with its error) for the watchers of its failure, and a
    /// `Stopped` of each actor of `removed` for the watchers of its address. A watcher the event removes gets nothing;
    /// one that does not exist gets nothing and loses its watches.
    async fn notices(
        c: &mut SqliteConnection,
        absent: Vec<Notice>,
        failed: Option<(&Message, &str, FailureCause)>,
        removed: Option<(&Removal<'_>, &[ActorAddress])>,
    ) -> StoreResult<Vec<Notice>> {
        let watcher = |row: &SqliteRow| rows::address(&col::<String>(row, "watcher")?);
        let mut notices = absent;
        if let Some((message, error, cause)) = failed {
            let targets = watch::failure_targets(&message.to);
            let sql = format!(
                "SELECT DISTINCT watcher FROM watches WHERE target IN {} ORDER BY watcher",
                placeholders(targets.len())
            );
            let mut query = sqlx::query(AssertSqlSafe(sql));
            for target in &targets {
                query = query.bind(target.as_str());
            }
            for w in fetch_all(c, query, watcher).await? {
                notices.push(Notice::failed(message, error, cause, &w));
            }
        }
        if let Some((removal, tree)) = removed {
            for actor in tree {
                let query =
                    sqlx::query("SELECT watcher FROM watches WHERE target = ? ORDER BY watcher").bind(actor.as_str());
                for w in fetch_all(c, query, watcher).await? {
                    notices.push(removal.notice(actor, &w));
                }
            }
        }
        let removed = removed.map_or(&[][..], |(_, tree)| tree);
        let mut kept = Vec::with_capacity(notices.len());
        let mut gone = HashSet::new();
        for notice in notices {
            if removed.contains(&notice.watcher) || gone.contains(&notice.watcher) {
                continue;
            }
            if !Self::actor_exists(c, notice.watcher.as_str()).await? {
                execute(c, sqlx::query("DELETE FROM watches WHERE watcher = ?").bind(notice.watcher.as_str())).await?;
                gone.insert(notice.watcher);
                continue;
            }
            kept.push(notice);
        }
        Ok(kept)
    }

    /// Writes the notifications of `notices`, named after `event`, into the watchers' mailboxes; one whose id is in use
    /// is skipped.
    async fn notify(
        &self,
        c: &mut SqliteConnection,
        event: &MessageId,
        notices: Vec<Notice>,
        now: Timestamp,
    ) -> StoreResult<()> {
        for message in support::notifications(event, notices) {
            if self.is_id_in_use(c, &message.id, now).await? {
                tracing::warn!("Skipping the notification {} for {}: its id is in use", message.id, message.to);
                continue;
            }
            self.insert(c, message, now, true).await?;
        }
        Ok(())
    }

    async fn purge_mailbox(
        &self,
        c: &mut SqliteConnection,
        address: &ActorAddress,
        now: Timestamp,
    ) -> StoreResult<usize> {
        let pending = fetch_all(
            c,
            sqlx::query(concat!(
                "SELECT ",
                message_columns!(),
                " FROM messages WHERE actor_address = ? ORDER BY deliver_at, seq"
            ))
            .bind(address.as_str()),
            rows::message,
        )
        .await?;
        let purged = pending.len();
        for message in pending {
            self.finish(c, message, OutcomeStatus::Purged, None, None, now).await?;
        }
        Ok(purged)
    }

    /// Gives `purged` to every pending message of `address` except the one being handled: `own`, the message of the
    /// committing turn when its commit purges its own instance, or else the message of a valid lease. Purging a message
    /// whose lease expired also voids that lease, so that the stale turn cannot commit. `None` when it is absent.
    async fn purge_in(
        &self,
        c: &mut SqliteConnection,
        address: &ActorAddress,
        own: Option<&MessageId>,
        now: Timestamp,
    ) -> StoreResult<Option<u64>> {
        let Some(row) = fetch_optional(
            c,
            sqlx::query("SELECT lease_owner, lease_until, lease_message FROM actors WHERE address = ?")
                .bind(address.as_str()),
        )
        .await?
        else {
            return Ok(None);
        };
        let valid = col::<Option<String>>(&row, "lease_owner")?.is_some()
            && col::<Option<i64>>(&row, "lease_until")?.is_some_and(|until| instant(until) > now);
        let held = match own {
            Some(id) => Some(id.as_str().to_owned()),
            None if valid => col::<Option<String>>(&row, "lease_message")?,
            None => None,
        };
        let pending = fetch_all(
            c,
            sqlx::query(concat!(
                "SELECT ",
                message_columns!(),
                " FROM messages WHERE actor_address = ? ORDER BY deliver_at, seq"
            ))
            .bind(address.as_str()),
            rows::message,
        )
        .await?;
        let mut purged = 0;
        for message in pending.into_iter().filter(|m| held.as_deref() != Some(m.id.as_str())) {
            self.finish(c, message, OutcomeStatus::Purged, None, None, now).await?;
            purged += 1;
        }
        if held.is_none() {
            // Void an expired lease whose message is gone, so that the stale turn cannot commit.
            execute(
                c,
                sqlx::query(
                    "UPDATE actors SET lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL
                     WHERE address = ?",
                )
                .bind(address.as_str()),
            )
            .await?;
        }
        Self::refresh_next_due(c, address.as_str()).await?;
        Ok(Some(purged))
    }

    // ---- mailbox ----

    async fn is_id_in_use(&self, c: &mut SqliteConnection, id: &MessageId, now: Timestamp) -> StoreResult<bool> {
        if fetch_optional(c, sqlx::query("SELECT 1 FROM messages WHERE id = ?").bind(id.as_str())).await?.is_some() {
            return Ok(true);
        }
        let retained = fetch_optional(
            c,
            sqlx::query(r"SELECT 1 FROM outcomes WHERE message_id = ? AND (finished_at > ? OR visible_until > ?)")
                .bind(id.as_str())
                .bind(self.cutoff(now))
                .bind(micros(now)),
        )
        .await?;
        Ok(retained.is_some())
    }

    async fn insert(
        &self,
        c: &mut SqliteConnection,
        message: OutgoingMessage,
        now: Timestamp,
        notification: bool,
    ) -> StoreResult<Message> {
        let deliver_at = message.delivery.resolve(now).map_err(invalid)?;
        // An expired, not yet swept outcome with the same id.
        execute(c, sqlx::query("DELETE FROM outcomes WHERE message_id = ?").bind(message.id.as_str())).await?;
        let stored = message.into_message(deliver_at, next_value(c, "seq").await?, notification);
        execute(
            c,
            sqlx::query(
                "INSERT INTO messages
                    (id, actor_address, seq, type, payload, sender, correlation_id, headers, deliver_at, attempt, retry_policy,
                     caused_by, retention_policy, notification)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?, ?)",
            )
            .bind(stored.id.as_str())
            .bind(stored.to.as_str())
            .bind(stored.seq)
            .bind(stored.message_type.as_str())
            .bind(json(&stored.payload))
            .bind(stored.from.as_ref().map(ActorAddress::as_str))
            .bind(stored.correlation_id.as_deref())
            .bind(json(&support::headers_to_json(&stored.headers)))
            .bind(micros(stored.deliver_at))
            .bind(stored.retry.as_ref().map(|r| json(&RetryPolicy::to_json(r))))
            .bind(stored.caused_by.as_ref().map(MessageId::as_str))
            .bind(stored.retention.as_ref().map(|r| json(&Retention::to_json(r))))
            .bind(i64::from(stored.notification)),
        )
        .await?;
        execute(
            c,
            sqlx::query("UPDATE actors SET next_due_at = min(coalesce(next_due_at, ?), ?) WHERE address = ?")
                .bind(micros(stored.deliver_at))
                .bind(micros(stored.deliver_at))
                .bind(stored.to.as_str()),
        )
        .await?;
        Ok(stored)
    }

    /// The page `query` asks for, of the visible outcomes: one read transaction, so what it looks at and where the next
    /// page starts are of one snapshot.
    async fn outcome_page(&self, query: &OutcomesQuery) -> StoreResult<Page<OutcomeRecord>> {
        let limit = query.page_size();
        check_limit(limit)?;
        let after = query.cursor.as_ref().map(support::decode_outcome_cursor).transpose()?;
        let mut tx = self.read().await?;
        let (cutoff, now) = (self.cutoff(tx.now), micros(tx.now));
        let result = async {
            let c = tx.conn();
            let by_actor = listing::lists_by_actor(c, query).await?;
            let page = OutcomePage { query, by_actor, cutoff, now, after };
            let items = fetch_all(c, page.page(limit).build(), rows::outcome).await?;
            let mut edge = None;
            if let Some(bound) = query.bound().filter(|_| items.len() <= limit)
                && let Some(row) = fetch_optional(c, page.edge(bound).build()).await?
            {
                edge = Some(support::outcome_cursor(
                    instant(col(&row, "finished_at")?),
                    &rows::message_id(col(&row, "message_id")?)?,
                ));
            }
            Ok(support::page_within(items, limit, |o| support::outcome_cursor(o.finished_at, &o.message_id), edge))
        }
        .await;
        tx.end(result).await
    }

    async fn enqueue_in(
        &self,
        c: &mut SqliteConnection,
        changes: &mut ChangeCollector,
        message: OutgoingMessage,
        now: Timestamp,
    ) -> StoreResult<EnqueueResult> {
        if self.is_id_in_use(c, &message.id, now).await? {
            return Ok(EnqueueResult::Duplicate(message.id));
        }
        if !Self::actor_exists(c, message.to.as_str()).await? {
            let Some(state) = Self::first_state(c, message.to.type_name()).await? else {
                return Ok(EnqueueResult::NoSuchInstance);
            };
            Self::create_in(c, changes, &message.to, &state, None, None, &BTreeMap::new(), now).await?;
        }
        Ok(EnqueueResult::Enqueued(self.insert(c, message, now, false).await?))
    }

    async fn finish(
        &self,
        c: &mut SqliteConnection,
        message: Message,
        status: OutcomeStatus,
        error: Option<String>,
        ran: Option<Ran>,
        now: Timestamp,
    ) -> StoreResult<OutcomeRecord> {
        execute(c, sqlx::query("DELETE FROM messages WHERE id = ?").bind(message.id.as_str())).await?;
        let removed = support::removed_at_once(&message, status);
        let keep_last = support::keep_last(&message, status);
        let keep_seq = match keep_last {
            Some(_) => Some(next_value(c, "seq").await?),
            None => None,
        };
        let envelope = if removed { support::stripped(&message) } else { message.clone() };
        let (node, started_at) = ran.map_or((None, None), |ran| (Some(ran.node), ran.started_at));
        execute(
            c,
            sqlx::query(
                "INSERT INTO outcomes
                    (message_id, actor_address, status, error, finished_at, envelope, caused_by, visible_until, keep_last,
                     keep_seq, stripped, node, started_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (message_id) DO UPDATE SET actor_address = excluded.actor_address, status = excluded.status,
                    error = excluded.error, finished_at = excluded.finished_at, envelope = excluded.envelope,
                    caused_by = excluded.caused_by,
                    visible_until = excluded.visible_until, keep_last = excluded.keep_last,
                    keep_seq = excluded.keep_seq, stripped = excluded.stripped, node = excluded.node,
                    started_at = excluded.started_at, retried_by = NULL, dismissed_at = NULL",
            )
            .bind(message.id.as_str())
            .bind(message.to.as_str())
            .bind(status.wire_name())
            .bind(if removed { None } else { error.as_deref() })
            .bind(micros(now))
            .bind(json(&support::envelope_to_json(&envelope)))
            .bind(message.caused_by.as_ref().map(MessageId::as_str))
            .bind(support::visible_until(&message, status, now).map(micros))
            .bind(i64::from(keep_last.is_some()))
            .bind(keep_seq)
            .bind(i64::from(removed))
            .bind(node.as_ref().map(NodeId::as_str))
            .bind(started_at.map(micros)),
        )
        .await?;
        if let Some(count) = keep_last {
            // Hide this instance's visible keep-last outcomes of this status beyond the newest `count`. They leave
            // `outcomes_keep_last` with their flag, so the next trim does not read them again.
            execute(
                c,
                sqlx::query(
                    "UPDATE outcomes SET visible_until = ?, keep_last = 0
                     WHERE message_id IN (
                         SELECT message_id FROM outcomes
                         WHERE actor_address = ? AND status = ? AND keep_last = 1
                           AND (CASE WHEN visible_until IS NULL THEN finished_at > ? ELSE visible_until > ? END)
                         ORDER BY keep_seq DESC LIMIT -1 OFFSET ?
                     )",
                )
                .bind(micros(now))
                .bind(message.to.as_str())
                .bind(status.wire_name())
                .bind(self.cutoff(now))
                .bind(micros(now))
                .bind(i64::from(count)),
            )
            .await?;
        }
        Ok(OutcomeRecord {
            message_id: message.id.clone(),
            actor: message.to.clone(),
            status,
            error,
            finished_at: now,
            envelope: message,
            retried_by: None,
            dismissed_at: None,
            node,
            started_at,
        })
    }

    async fn refresh_next_due(c: &mut SqliteConnection, addr: &str) -> StoreResult<()> {
        execute(
            c,
            sqlx::query("UPDATE actors SET next_due_at = (SELECT min(deliver_at) FROM messages WHERE actor_address = ?) WHERE address = ?")
                .bind(addr)
                .bind(addr),
        )
        .await?;
        Ok(())
    }

    async fn claim_due_in(
        c: &mut SqliteConnection,
        types: &BTreeMap<TypeName, String>,
        node: &NodeId,
        ttl: Duration,
        limit: usize,
        now: Timestamp,
    ) -> StoreResult<Vec<Claim>> {
        let n = micros(now);
        let sql = format!(
            "SELECT address, type, state, version, CASE WHEN lease_owner IS NULL THEN NULL ELSE lease_message END AS lost
             FROM actors
             WHERE type IN {} AND next_due_at <= ? AND paused = 0
               AND (pinned_to IS NULL OR pinned_to = ?)
               AND (lease_owner IS NULL OR lease_until <= ?)
             ORDER BY next_due_at LIMIT ?",
            admitted_types(types.len())
        );
        let mut query = sqlx::query(AssertSqlSafe(sql));
        for (t, hash) in types {
            query = query.bind(t.as_str()).bind(hash.as_str());
        }
        let query = query.bind(n).bind(node.as_str()).bind(n).bind(limit as i64);
        let candidates = fetch_all(c, query, |row| {
            Ok((
                col::<String>(row, "address")?,
                col::<String>(row, "state")?,
                col::<i64>(row, "version")?,
                col::<Option<String>>(row, "lost")?,
            ))
        })
        .await?;
        let lease_until = time::truncate(time::add(now, ttl).map_err(invalid)?);
        let mut claims = Vec::with_capacity(candidates.len());
        for (addr, state, version, lost) in candidates {
            // A lease that ran out and that nothing cleared: its claim is lost (ADR 0025). The table holds only pending
            // messages, so a message that is gone counts nothing.
            if let Some(lost) = lost {
                execute(c, sqlx::query("UPDATE messages SET lost_claims = lost_claims + 1 WHERE id = ?").bind(lost))
                    .await?;
            }
            let head = fetch_optional(
                c,
                sqlx::query(concat!(
                    "SELECT ",
                    message_columns!(),
                    " FROM messages WHERE actor_address = ? ORDER BY deliver_at, seq LIMIT 1"
                ))
                .bind(addr.as_str()),
            )
            .await?
            .map(|row| rows::message(&row))
            .transpose()?
            .filter(|head| head.deliver_at <= now)
            .ok_or_else(|| StoreError::Corrupt(format!("next_due_at out of sync for {addr}")))?;
            let claimed = Message { attempt: head.attempt + 1, ..head };
            let epoch = next_value(c, "epoch").await?;
            execute(
                c,
                sqlx::query("UPDATE messages SET attempt = ? WHERE id = ?")
                    .bind(i64::from(claimed.attempt))
                    .bind(claimed.id.as_str()),
            )
            .await?;
            execute(
                c,
                sqlx::query(
                    "UPDATE actors SET epoch = ?, lease_owner = ?, lease_until = ?, lease_message = ?, claimed_at = ?
                     WHERE address = ?",
                )
                .bind(epoch)
                .bind(node.as_str())
                .bind(micros(lease_until))
                .bind(claimed.id.as_str())
                .bind(micros(now))
                .bind(addr.as_str()),
            )
            .await?;
            claims.push(Claim {
                actor: rows::address(&addr)?,
                epoch,
                message: claimed,
                state: rows::parse_json(&state, "state")?,
                version,
                claimed_at: now,
                lease_until,
            });
        }
        Ok(claims)
    }

    /// The message claimed under `epoch` while the lease is held, who claimed it, and when.
    async fn holds_lease(
        c: &mut SqliteConnection,
        address: &ActorAddress,
        epoch: i64,
    ) -> StoreResult<Option<(String, NodeId, Option<Timestamp>)>> {
        let row = fetch_optional(
            c,
            sqlx::query(
                "SELECT lease_message, lease_owner, claimed_at FROM actors
                 WHERE address = ? AND epoch = ? AND lease_owner IS NOT NULL AND lease_message IS NOT NULL",
            )
            .bind(address.as_str())
            .bind(epoch),
        )
        .await?;
        let Some(row) = row else { return Ok(None) };
        let started_at = col::<Option<i64>>(&row, "claimed_at")?.map(instant);
        Ok(Some((col(&row, "lease_message")?, rows::node_id(col(&row, "lease_owner")?)?, started_at)))
    }

    async fn live_outcome(
        &self,
        c: &mut SqliteConnection,
        id: &MessageId,
        now: Timestamp,
    ) -> StoreResult<Option<OutcomeRecord>> {
        fetch_optional(
            c,
            sqlx::query(concat!(
                "SELECT ",
                outcome_columns!(),
                " FROM outcomes WHERE message_id = ?
                   AND (CASE WHEN visible_until IS NULL THEN finished_at > ? ELSE visible_until > ? END)"
            ))
            .bind(id.as_str())
            .bind(self.cutoff(now))
            .bind(micros(now)),
        )
        .await?
        .map(|row| rows::outcome(&row))
        .transpose()
    }

    async fn message_in(c: &mut SqliteConnection, id: &MessageId) -> StoreResult<Option<Message>> {
        fetch_optional(
            c,
            sqlx::query(concat!("SELECT ", message_columns!(), " FROM messages WHERE id = ?")).bind(id.as_str()),
        )
        .await?
        .map(|row| rows::message(&row))
        .transpose()
    }

    async fn status_in(
        &self,
        c: &mut SqliteConnection,
        id: &MessageId,
        now: Timestamp,
    ) -> StoreResult<Option<MessageStatus>> {
        let Some(message) = Self::message_in(c, id).await? else {
            return Ok(self.live_outcome(c, id, now).await?.map(MessageStatus::Finished));
        };
        let running = fetch_optional(
            c,
            sqlx::query(
                "SELECT lease_owner, lease_until, claimed_at FROM actors
                 WHERE address = ? AND lease_message = ? AND lease_owner IS NOT NULL AND lease_until > ?",
            )
            .bind(message.to.as_str())
            .bind(id.as_str())
            .bind(micros(now)),
        )
        .await?;
        Ok(Some(match running {
            Some(row) => MessageStatus::Running {
                node: NodeId::new(col::<String>(&row, "lease_owner")?)
                    .map_err(|e| StoreError::Corrupt(e.to_string()))?,
                lease_until: instant(col(&row, "lease_until")?),
                started_at: col::<Option<i64>>(&row, "claimed_at")?.map(instant),
                message,
            },
            None => MessageStatus::Pending(message),
        }))
    }

    async fn cancel_in(&self, c: &mut SqliteConnection, id: &MessageId, now: Timestamp) -> StoreResult<CancelResult> {
        let Some(message) = Self::message_in(c, id).await? else {
            return Ok(match self.live_outcome(c, id, now).await? {
                Some(o) => CancelResult::AlreadyFinished(o),
                None => CancelResult::NotFound,
            });
        };
        let lease = fetch_optional(
            c,
            sqlx::query(
                "SELECT lease_until FROM actors WHERE address = ? AND lease_message = ? AND lease_owner IS NOT NULL",
            )
            .bind(message.to.as_str())
            .bind(id.as_str()),
        )
        .await?;
        if let Some(row) = lease {
            if col::<Option<i64>>(&row, "lease_until")?.is_some_and(|until| instant(until) > now) {
                return Ok(CancelResult::Running);
            }
            // Void the expired lease so that the stale turn cannot commit.
            execute(
                c,
                sqlx::query(
                    "UPDATE actors SET lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL
                     WHERE address = ?",
                )
                .bind(message.to.as_str()),
            )
            .await?;
        }
        let addr = message.to.as_str().to_owned();
        let outcome = self.finish(c, message, OutcomeStatus::Cancelled, None, None, now).await?;
        Self::refresh_next_due(c, &addr).await?;
        Ok(CancelResult::Cancelled(outcome))
    }

    async fn commit_in(
        &self,
        c: &mut SqliteConnection,
        changes: &mut ChangeCollector,
        commit: CommitRequest,
        now: Timestamp,
    ) -> StoreResult<CommitResult> {
        let targets: Vec<ActorAddress> = commit.deletes().cloned().collect();
        let CommitRequest {
            event,
            address,
            epoch,
            message_id,
            outcome,
            cause,
            state,
            mut creates,
            sends,
            retried,
            cancels,
            watches,
            controls,
        } = commit;
        let Some((claimed, owner, started_at)) = Self::holds_lease(c, &address, epoch).await? else {
            return Ok(CommitResult::LeaseLost);
        };
        if claimed != message_id.as_str() {
            return Err(StoreError::Invalid(format!(
                "Message {message_id} is not the message claimed under epoch {epoch}"
            )));
        }
        if cancels.contains(&message_id) {
            return Err(StoreError::Invalid(format!("A turn cannot cancel its own message {message_id}")));
        }

        // Validate everything before writing anything (S2); a rejected commit leaves the transaction empty.
        for create in &creates {
            if !Self::type_registered(c, create.address.type_name()).await? {
                return Ok(CommitResult::Rejected(format!("Create of {}: its type is not registered", create.address)));
            }
        }
        // The trees of the deletes, read before anything is written: deletes come before the creates and the sends.
        let mut deleted = BTreeSet::new();
        for target in &targets {
            if deleted.contains(target) || !Self::actor_exists(c, target.as_str()).await? {
                continue;
            }
            let tree = Self::tree(c, target).await?;
            if tree.contains(&address) {
                return Ok(CommitResult::Rejected(support::ancestor_delete_reason(target, &address)));
            }
            deleted.extend(tree);
        }
        // A send to an instance that is not there after the deletes creates it, when its type has a first state.
        for send in &sends {
            if !creates.iter().any(|c| c.address == send.to)
                && (deleted.contains(&send.to) || !Self::actor_exists(c, send.to.as_str()).await?)
                && let Some(state) = Self::first_state(c, send.to.type_name()).await?
            {
                creates.push(support::create_of_send(&send.to, state));
            }
        }
        // The labels of each create, a child's merged with this instance's (ADR 0098), whether it exists or not.
        let own = if creates.iter().any(|c| c.child) { Self::labels_of(c, &address).await? } else { BTreeMap::new() };
        let labels: Vec<BTreeMap<String, String>> =
            match creates.iter().map(|c| support::create_labels(c, &own)).collect() {
                Ok(labels) => labels,
                Err(reason) => return Ok(CommitResult::Rejected(reason)),
            };
        for create in creates.iter().filter(|c| c.child && !deleted.contains(&c.address)) {
            if let Some(parent) = Self::parent_of(c, create.address.as_str()).await?
                && parent.as_deref() != Some(address.as_str())
            {
                return Ok(CommitResult::Rejected(support::foreign_child_reason(&create.address, &address)));
            }
        }
        let created: HashSet<&ActorAddress> = creates.iter().map(|c| &c.address).collect();
        let mut send_ids = HashSet::new();
        for send in &sends {
            let exists = created.contains(&send.to)
                || (!deleted.contains(&send.to) && Self::actor_exists(c, send.to.as_str()).await?);
            if !exists {
                return Ok(CommitResult::Rejected(format!("Send to absent instance {}", send.to)));
            }
            if !send_ids.insert(&send.id) || send.id == message_id || self.is_id_in_use(c, &send.id, now).await? {
                return Ok(CommitResult::Rejected(format!("Message id {} is already in use", send.id)));
            }
        }

        // 0. the turn's watches, in the order of its calls; an existing one of an absent actor is a Stopped. The
        // transaction holds the write lock, so no delete comes between the check and the watch (ADR 0063).
        let mut absent = Vec::new();
        for change in &watches {
            if let WatchTarget::Actor(actor) = &change.target
                && change.existing
                && !Self::actor_exists(c, actor.as_str()).await?
            {
                let sql = "DELETE FROM watches WHERE target = ? AND watcher = ?";
                execute(c, sqlx::query(sql).bind(actor.as_str()).bind(address.as_str())).await?;
                absent.push(Notice::absent(actor, &address, &message_id));
                continue;
            }
            let sql = if change.set {
                "INSERT INTO watches (target, watcher) VALUES (?, ?) ON CONFLICT DO NOTHING"
            } else {
                "DELETE FROM watches WHERE target = ? AND watcher = ?"
            };
            execute(c, sqlx::query(sql).bind(change.target.as_str()).bind(address.as_str())).await?;
        }
        // 1. outcome, or back to pending
        let message = Self::message_in(c, &message_id)
            .await?
            .ok_or_else(|| StoreError::Corrupt(format!("the claimed message {message_id} is not pending")))?;
        let failed = match &outcome {
            TurnOutcome::Failed(error) if !message.notification => Some((message.clone(), error.clone())),
            _ => None,
        };
        match &outcome {
            TurnOutcome::Rescheduled { delivery, error } => {
                let deliver_at = delivery.resolve(now).map_err(invalid)?;
                let seq = next_value(c, "seq").await?;
                execute(
                    c,
                    sqlx::query("UPDATE messages SET deliver_at = ?, seq = ?, failures = failures + 1, last_error = ? WHERE id = ?")
                        .bind(micros(deliver_at))
                        .bind(seq)
                        .bind(error.as_str())
                        .bind(message_id.as_str()),
                )
                .await?;
            }
            outcome => {
                let status = outcome.status().expect("a final outcome has a status");
                self.finish(
                    c,
                    message,
                    status,
                    outcome.error().map(str::to_owned),
                    Ran::by(owner, started_at, cause),
                    now,
                )
                .await?;
            }
        }
        // 2. cancels: only this instance's pending messages (next_due_at is refreshed below)
        let mut cancelled = Vec::new();
        let mut seen = HashSet::new();
        for id in cancels.iter().filter(|id| seen.insert(*id)) {
            let pending = fetch_optional(
                c,
                sqlx::query(concat!(
                    "SELECT ",
                    message_columns!(),
                    " FROM messages WHERE id = ? AND actor_address = ?"
                ))
                .bind(id.as_str())
                .bind(address.as_str()),
            )
            .await?
            .map(|row| rows::message(&row))
            .transpose()?;
            if let Some(m) = pending {
                self.finish(c, m, OutcomeStatus::Cancelled, None, None, now).await?;
                cancelled.push(id.clone());
            }
        }
        // 3. deletes, 4. creates, 5. purges, 6. pauses and resumes, 7. sends
        let deleted: Vec<ActorAddress> = deleted.into_iter().collect();
        self.remove_all(c, changes, &deleted, now).await?;
        for (create, labels) in creates.iter().zip(&labels) {
            let parent = create.child.then_some(&address);
            let pin = create.pinned_to.as_ref();
            Self::create_in(c, changes, &create.address, &create.state, parent, pin, labels, now).await?;
        }
        for target in support::purges(&controls) {
            self.purge_in(c, target, (*target == address).then_some(&message_id), now).await?;
        }
        for (target, paused) in support::pauses(&controls) {
            let updated = execute(
                c,
                sqlx::query("UPDATE actors SET paused = ? WHERE address = ?")
                    .bind(i64::from(paused))
                    .bind(target.as_str()),
            )
            .await?;
            if updated == 1 {
                changes.add(target);
            }
        }
        let mut sent = Vec::with_capacity(sends.len());
        for send in sends {
            sent.push(self.insert(c, send, now, false).await?);
        }
        for (original, copy) in &retried {
            let mark = sqlx::query("UPDATE outcomes SET retried_by = ? WHERE message_id = ? AND status = 'failed'");
            execute(c, mark.bind(copy.as_str()).bind(original.as_str())).await?;
        }
        // 8. state, 9. release, 10. the notifications of the event
        let stop = matches!(state, StateChange::Stop);
        if let StateChange::NewState(state) = state {
            execute(
                c,
                sqlx::query("UPDATE actors SET state = ?, version = version + 1 WHERE address = ?")
                    .bind(json(&state))
                    .bind(address.as_str()),
            )
            .await?;
            changes.add(&address);
        }
        let version: i64 =
            fetch_optional(c, sqlx::query("SELECT version FROM actors WHERE address = ?").bind(address.as_str()))
                .await?
                .map(|row| col(&row, "version"))
                .transpose()?
                .ok_or_else(|| StoreError::Corrupt(format!("the lease holder {address} vanished")))?;
        // The tree is read after the creates, so the children of this commit go with it.
        let tree = if stop { Self::tree(c, &address).await? } else { Vec::new() };
        let removed: Vec<ActorAddress> =
            deleted.iter().chain(&tree).cloned().collect::<BTreeSet<_>>().into_iter().collect();
        let removal = Removal::of_commit(&address, &message_id, &controls, stop);
        let failed = failed.as_ref().map(|(m, e)| (m, e.as_str(), cause));
        let notices =
            Self::notices(c, absent, failed, (!removed.is_empty()).then_some((&removal, &removed[..]))).await?;
        if stop {
            self.remove_all(c, changes, &tree, now).await?;
        } else {
            // The release records the turn's time: the commit's store time, the `finished_at` of its outcome.
            execute(
                c,
                sqlx::query(
                    "UPDATE actors SET lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL,
                         last_turn_at = ?
                     WHERE address = ?",
                )
                .bind(micros(now))
                .bind(address.as_str()),
            )
            .await?;
            Self::refresh_next_due(c, address.as_str()).await?;
        }
        self.notify(c, &event, notices, now).await?;
        Ok(CommitResult::Committed { version, sent, cancelled })
    }
}

// ---- statement helpers ----

async fn execute(c: &mut SqliteConnection, query: Query<'_>) -> StoreResult<u64> {
    Ok(query.execute(&mut *c).await.map_err(db_error)?.rows_affected())
}

pub(super) async fn fetch_optional(c: &mut SqliteConnection, query: Query<'_>) -> StoreResult<Option<SqliteRow>> {
    query.fetch_optional(&mut *c).await.map_err(db_error)
}

async fn fetch_all<T>(
    c: &mut SqliteConnection,
    query: Query<'_>,
    map: impl Fn(&SqliteRow) -> StoreResult<T>,
) -> StoreResult<Vec<T>> {
    query.fetch_all(&mut *c).await.map_err(db_error)?.iter().map(map).collect()
}

/// Increments the named sequence and returns its new value.
async fn next_value(c: &mut SqliteConnection, name: &str) -> StoreResult<i64> {
    let row = fetch_optional(
        c,
        sqlx::query("UPDATE sequences SET value = value + 1 WHERE name = ? RETURNING value").bind(name),
    )
    .await?
    .ok_or_else(|| StoreError::Corrupt(format!("the sequence '{name}' is missing")))?;
    Ok(row.get(0))
}

#[cfg(test)]
#[path = "change_tests.rs"]
mod change_tests;

#[cfg(test)]
#[path = "read_tests.rs"]
mod read_tests;

#[async_trait]
impl Backend for SqliteStore {
    async fn now(&self) -> StoreResult<Timestamp> {
        let tx = self.read().await?;
        let now = tx.now;
        tx.end(Ok(now)).await
    }

    async fn register(&self, def: TypeDef) -> StoreResult<RegisterResult> {
        let mut tx = self.write().await?;
        let result = Self::register_in(tx.conn(), def, support::register_again).await;
        tx.end(result).await
    }

    async fn register_over(&self, def: TypeDef) -> StoreResult<RegisterResult> {
        let mut tx = self.write().await?;
        let result = Self::register_in(tx.conn(), def, support::register_over).await;
        tx.end(result).await
    }

    async fn list_types(&self) -> StoreResult<Vec<TypeDef>> {
        let mut tx = self.read().await?;
        let result = fetch_all(
            tx.conn(),
            sqlx::query("SELECT name, contract, contract_hash, version, base_version FROM actor_types ORDER BY name"),
            rows::type_def,
        )
        .await;
        tx.end(result).await
    }

    async fn remove_type(&self, name: &TypeName) -> StoreResult<RemoveTypeResult> {
        let prefix = format!("{name}/");
        let mut tx = self.write().await?;
        let result = async {
            let c = tx.conn();
            let registered =
                fetch_optional(c, sqlx::query("SELECT 1 FROM actor_types WHERE name = ?").bind(name.as_str()));
            if registered.await?.is_none() {
                return Ok(RemoveTypeResult::Absent);
            }
            let used = fetch_optional(
                c,
                sqlx::query("SELECT 1 FROM actors WHERE address >= ? AND address < ? LIMIT 1")
                    .bind(&prefix)
                    .bind(format!("{prefix}{}", char::MAX)),
            );
            if used.await?.is_some() {
                return Ok(RemoveTypeResult::InUse);
            }
            execute(c, sqlx::query("DELETE FROM actor_types WHERE name = ?").bind(name.as_str())).await?;
            Ok(RemoveTypeResult::Removed)
        }
        .await;
        tx.end(result).await
    }

    async fn set_type_paused(&self, name: &TypeName, paused: bool) -> StoreResult<bool> {
        let mut tx = self.write().await?;
        let query = sqlx::query("UPDATE actor_types SET paused = ? WHERE name = ?");
        let updated = execute(tx.conn(), query.bind(i64::from(paused)).bind(name.as_str())).await;
        tx.end(updated.map(|updated| updated == 1)).await
    }

    async fn paused_types(&self) -> StoreResult<BTreeSet<TypeName>> {
        let mut tx = self.read().await?;
        let query = sqlx::query("SELECT name FROM actor_types WHERE paused = 1");
        let names = fetch_all(tx.conn(), query, |row| rows::type_name(&col::<String>(row, "name")?)).await;
        tx.end(names.map(BTreeSet::from_iter)).await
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
        let mut tx = self.write().await?;
        let now = tx.now;
        let (c, changes) = tx.parts();
        let result = Self::create_in(c, changes, address, &state, None, pinned_to, labels, now).await;
        tx.end(result).await
    }

    async fn get(&self, address: &ActorAddress) -> StoreResult<Option<ActorRecord>> {
        let mut tx = self.read().await?;
        let result = Self::get_in(tx.conn(), address).await;
        tx.end(result).await
    }

    async fn get_many(&self, addresses: &[ActorAddress]) -> StoreResult<Vec<ActorRecord>> {
        let addresses = json_list(addresses.iter().map(ActorAddress::as_str));
        let query = sqlx::query(concat!(
            "SELECT ",
            actor_columns!(),
            " FROM actors WHERE address IN (SELECT value FROM json_each(?))"
        ));
        let mut tx = self.read().await?;
        let result = fetch_all(tx.conn(), query.bind(addresses), rows::actor_record).await;
        tx.end(result).await
    }

    async fn next_turns(&self, asked: &[NextTurnOf]) -> StoreResult<BTreeMap<ActorAddress, NextTurn>> {
        let mut tx = self.read().await?;
        let now = tx.now;
        let query = sqlx::query(NEXT_TURNS).bind(support::next_turns_asked(asked).to_string());
        let result = fetch_all(tx.conn(), query.bind(micros(now)).bind(self.cutoff(now)), rows::next_turn).await;
        let result = result.map(support::first_ends);
        tx.end(result).await
    }

    async fn list(
        &self,
        filter: &ActorFilter,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<ActorAddress>> {
        check_limit(limit)?;
        let mut tx = self.read().await?;
        let result = fetch_all(tx.conn(), actors_page("address", filter, cursor, limit).build(), |row| {
            rows::address(&col::<String>(row, "address")?)
        })
        .await
        .map(|items| support::page_of(items, limit, |a| PageCursor(a.to_string())));
        tx.end(result).await
    }

    async fn list_records(
        &self,
        filter: &ActorFilter,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<ActorRecord>> {
        check_limit(limit)?;
        let mut tx = self.read().await?;
        let mut query = actors_page(actor_columns!(), filter, cursor, limit);
        let result = fetch_all(tx.conn(), query.build(), rows::actor_record)
            .await
            .map(|items| support::page_of(items, limit, |r: &ActorRecord| PageCursor(r.address.to_string())));
        tx.end(result).await
    }

    async fn children(
        &self,
        parent: &ActorAddress,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<ActorAddress>> {
        check_limit(limit)?;
        let after = cursor.map_or("", |c| c.0.as_str());
        let mut tx = self.read().await?;
        let result = fetch_all(
            tx.conn(),
            sqlx::query("SELECT address FROM actors WHERE parent = ? AND address > ? ORDER BY address LIMIT ?")
                .bind(parent.as_str())
                .bind(after)
                .bind(limit as i64 + 1),
            |row| rows::address(&col::<String>(row, "address")?),
        )
        .await
        .map(|items| support::page_of(items, limit, |a| PageCursor(a.to_string())));
        tx.end(result).await
    }

    async fn delete(&self, address: &ActorAddress, event: &MessageId) -> StoreResult<DeleteResult> {
        let mut tx = self.write().await?;
        let now = tx.now;
        let result = async {
            let (c, changes) = tx.parts();
            if !Self::actor_exists(c, address.as_str()).await? {
                return Ok(DeleteResult::Absent);
            }
            let tree = Self::tree(c, address).await?;
            let removal = Removal::delete(address);
            let notices = Self::notices(c, Vec::new(), None, Some((&removal, &tree[..]))).await?;
            let purged = self.remove_all(c, changes, &tree, now).await?;
            self.notify(c, event, notices, now).await?;
            Ok(DeleteResult::Deleted { purged })
        }
        .await;
        tx.end(result).await
    }

    async fn replace_state(
        &self,
        address: &ActorAddress,
        state: Value,
        expected_version: i64,
    ) -> StoreResult<ReplaceStateResult> {
        let mut tx = self.write().await?;
        let now = tx.now;
        let (c, changes) = tx.parts();
        let result = Self::replace_state_in(c, address, &state, expected_version, now).await;
        if let Ok(ReplaceStateResult::Replaced(_)) = result {
            changes.add(address);
        }
        tx.end(result).await
    }

    async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> StoreResult<SetWatchResult> {
        let mut tx = self.write().await?;
        let result = async {
            let c = tx.conn();
            if !Self::actor_exists(c, watcher.as_str()).await? {
                return Ok(SetWatchResult::NoSuchWatcher);
            }
            let inserted = execute(
                c,
                sqlx::query("INSERT INTO watches (target, watcher) VALUES (?, ?) ON CONFLICT DO NOTHING")
                    .bind(target.as_str())
                    .bind(watcher.as_str()),
            )
            .await?;
            Ok(if inserted == 1 { SetWatchResult::Created } else { SetWatchResult::Exists })
        }
        .await;
        tx.end(result).await
    }

    async fn unwatch(&self, target: &WatchTarget, watcher: &ActorAddress) -> StoreResult<bool> {
        let mut tx = self.write().await?;
        let result = execute(
            tx.conn(),
            sqlx::query("DELETE FROM watches WHERE target = ? AND watcher = ?")
                .bind(target.as_str())
                .bind(watcher.as_str()),
        )
        .await
        .map(|removed| removed == 1);
        tx.end(result).await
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
        let mut sql = "SELECT target, watcher FROM watches WHERE 1 = 1".to_owned();
        if target.is_some() {
            sql.push_str(" AND target = ?");
        }
        if watcher.is_some() {
            sql.push_str(" AND watcher = ?");
        }
        if after.is_some() {
            sql.push_str(" AND (target > ? OR (target = ? AND watcher > ?))");
        }
        sql.push_str(" ORDER BY target, watcher LIMIT ?");
        let mut query = sqlx::query(AssertSqlSafe(sql));
        if let Some(target) = target {
            query = query.bind(target.as_str());
        }
        if let Some(watcher) = watcher {
            query = query.bind(watcher.as_str());
        }
        if let Some((at, aw)) = &after {
            query = query.bind(at.as_str()).bind(at.as_str()).bind(aw.as_str());
        }
        let mut tx = self.read().await?;
        let result = fetch_all(tx.conn(), query.bind(limit as i64 + 1), |row| {
            support::stored_watch(&col::<String>(row, "target")?, &col::<String>(row, "watcher")?)
        })
        .await
        .map(|items| support::page_of(items, limit, support::watch_cursor));
        tx.end(result).await
    }

    async fn enqueue(&self, message: OutgoingMessage) -> StoreResult<EnqueueResult> {
        let mut tx = self.write().await?;
        let now = tx.now;
        let (c, changes) = tx.parts();
        let result = self.enqueue_in(c, changes, message, now).await;
        tx.end(result).await
    }

    async fn enqueue_retry(
        &self,
        original: &MessageId,
        copy: OutgoingMessage,
        unless: RetryUnless,
    ) -> StoreResult<Option<EnqueueResult>> {
        let unmarked = match unless {
            RetryUnless::Never => None,
            RetryUnless::Retried => Some("SELECT 1 FROM outcomes WHERE message_id = ? AND retried_by IS NULL"),
            RetryUnless::Handled => {
                Some("SELECT 1 FROM outcomes WHERE message_id = ? AND retried_by IS NULL AND dismissed_at IS NULL")
            }
        };
        let mut tx = self.write().await?;
        let now = tx.now;
        let result = async {
            let (c, changes) = tx.parts();
            if let Some(unmarked) = unmarked
                && fetch_optional(c, sqlx::query(unmarked).bind(original.as_str())).await?.is_none()
            {
                return Ok(None);
            }
            let result = self.enqueue_in(c, changes, copy, now).await?;
            if let EnqueueResult::Enqueued(copy) = &result {
                let mark = sqlx::query("UPDATE outcomes SET retried_by = ? WHERE message_id = ?");
                execute(c, mark.bind(copy.id.as_str()).bind(original.as_str())).await?;
            }
            Ok(Some(result))
        }
        .await;
        tx.end(result).await
    }

    async fn dismiss(&self, ids: &[MessageId]) -> StoreResult<u64> {
        let ids = json_list(ids.iter().map(MessageId::as_str));
        let mut tx = self.write().await?;
        let (cutoff, now) = (self.cutoff(tx.now), micros(tx.now));
        let dismiss = sqlx::query(
            "UPDATE outcomes SET dismissed_at = ?2
             WHERE message_id IN (SELECT value FROM json_each(?1)) AND status = 'failed' AND dismissed_at IS NULL
               AND (CASE WHEN visible_until IS NULL THEN finished_at > ?3 ELSE visible_until > ?2 END)",
        );
        let result = execute(tx.conn(), dismiss.bind(ids).bind(now).bind(cutoff)).await;
        tx.end(result).await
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
        let mut tx = self.write().await?;
        let now = tx.now;
        let result = Self::claim_due_in(tx.conn(), types, node, ttl, limit, now).await;
        tx.end(result).await
    }

    async fn renew(&self, address: &ActorAddress, epoch: i64, ttl: Duration) -> StoreResult<RenewResult> {
        let mut tx = self.write().await?;
        let now = tx.now;
        let result = async {
            let lease_until = time::truncate(time::add(now, ttl).map_err(invalid)?);
            let renewed = fetch_optional(
                tx.conn(),
                sqlx::query(
                    "UPDATE actors SET lease_until = max(coalesce(lease_until, ?1), ?1)
                     WHERE address = ?2 AND epoch = ?3 AND lease_owner IS NOT NULL
                     RETURNING cancel_epoch, lease_until",
                )
                .bind(micros(lease_until))
                .bind(address.as_str())
                .bind(epoch),
            )
            .await?;
            let Some(row) = renewed else {
                return Ok(RenewResult::LeaseLost);
            };
            // The later of the held expiry and the requested one (ADR 0037).
            let lease_until = instant(col(&row, "lease_until")?);
            Ok(if col::<Option<i64>>(&row, "cancel_epoch")? == Some(epoch) {
                RenewResult::CancelRequested(lease_until)
            } else {
                RenewResult::Renewed(lease_until)
            })
        }
        .await;
        tx.end(result).await
    }

    async fn release(&self, address: &ActorAddress, epoch: i64) -> StoreResult<()> {
        let mut tx = self.write().await?;
        let result = execute(
            tx.conn(),
            sqlx::query(
                "UPDATE actors SET lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL
                 WHERE address = ? AND epoch = ? AND lease_owner IS NOT NULL",
            )
            .bind(address.as_str())
            .bind(epoch),
        )
        .await
        .map(|_| ());
        tx.end(result).await
    }

    async fn next_due_at(&self, types: &BTreeMap<TypeName, String>, owner: &NodeId) -> StoreResult<Option<Timestamp>> {
        if types.is_empty() {
            return Ok(None);
        }
        let sql = format!(
            "SELECT min(CASE WHEN lease_owner IS NOT NULL AND lease_until > ? THEN max(next_due_at, lease_until)
                            ELSE next_due_at END) AS due
             FROM actors WHERE type IN {} AND next_due_at IS NOT NULL AND paused = 0
               AND (pinned_to IS NULL OR pinned_to = ?)",
            admitted_types(types.len())
        );
        let mut tx = self.read().await?;
        let mut query = sqlx::query(AssertSqlSafe(sql)).bind(micros(tx.now));
        for (t, hash) in types {
            query = query.bind(t.as_str()).bind(hash.as_str());
        }
        let query = query.bind(owner.as_str());
        let result = fetch_optional(tx.conn(), query)
            .await
            .and_then(|row| row.map(|row| col::<Option<i64>>(&row, "due")).transpose())
            .map(|due| due.flatten().map(instant));
        tx.end(result).await
    }

    async fn pending(
        &self,
        address: &ActorAddress,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<Message>> {
        check_limit(limit)?;
        let (after_at, after_seq) =
            cursor.map(support::decode_mailbox_cursor).transpose()?.unwrap_or((i64::MIN, i64::MIN));
        let mut tx = self.read().await?;
        let result = fetch_all(
            tx.conn(),
            sqlx::query(concat!(
                "SELECT ",
                message_columns!(),
                " FROM messages WHERE actor_address = ? AND (deliver_at > ? OR (deliver_at = ? AND seq > ?))
                 ORDER BY deliver_at, seq LIMIT ?"
            ))
            .bind(address.as_str())
            .bind(after_at)
            .bind(after_at)
            .bind(after_seq)
            .bind(limit as i64 + 1),
            rows::message,
        )
        .await
        .map(|items| support::page_of(items, limit, support::mailbox_cursor));
        tx.end(result).await
    }

    async fn list_pending(
        &self,
        filter: &MessageFilter,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<Message>> {
        check_limit(limit)?;
        let after = cursor.map(|cursor| PendingAfter::decode(cursor, filter.overdue)).transpose()?;
        let mut tx = self.read().await?;
        let now = micros(tx.now);
        let result = async {
            let c = tx.conn();
            let page = PendingPage { filter, now, after };
            let items = fetch_all(c, page.page(limit).build(), rows::message).await?;
            let cursor = if filter.overdue { support::overdue_cursor } else { support::pending_cursor };
            let mut edge = None;
            if let Some(bound) = filter.bound().filter(|_| items.len() <= limit)
                && let Some(row) = fetch_optional(c, page.edge(bound).build()).await?
            {
                let (at, seq): (i64, i64) = (col(&row, "at")?, col(&row, "seq")?);
                edge = Some(support::pending_edge(at, seq, &col::<String>(&row, "address")?, filter.overdue));
            }
            Ok(support::page_within(items, limit, cursor, edge))
        }
        .await;
        tx.end(result).await
    }

    async fn cancel(&self, id: &MessageId) -> StoreResult<CancelResult> {
        let mut tx = self.write().await?;
        let now = tx.now;
        let result = self.cancel_in(tx.conn(), id, now).await;
        tx.end(result).await
    }

    async fn status(&self, id: &MessageId) -> StoreResult<Option<MessageStatus>> {
        let mut tx = self.read().await?;
        let now = tx.now;
        let result = self.status_in(tx.conn(), id, now).await;
        tx.end(result).await
    }

    async fn outcomes(&self, query: &OutcomesQuery) -> StoreResult<Page<OutcomeRecord>> {
        self.outcome_page(query).await
    }

    async fn caused_by(
        &self,
        id: &MessageId,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<MessageStatus>> {
        check_limit(limit)?;
        let after = cursor.map_or("", |c| c.0.as_str());
        let mut tx = self.read().await?;
        let now = tx.now;
        let result = async {
            // The ids first, from the pending messages and the visible outcomes; then each one's status.
            let ids = fetch_all(
                tx.conn(),
                sqlx::query(
                    "SELECT id FROM (
                         SELECT id FROM messages WHERE caused_by = ? AND id > ?
                         UNION
                         SELECT message_id AS id FROM outcomes WHERE caused_by = ? AND message_id > ?
                           AND (CASE WHEN visible_until IS NULL THEN finished_at > ? ELSE visible_until > ? END)
                     ) ORDER BY id LIMIT ?",
                )
                .bind(id.as_str())
                .bind(after)
                .bind(id.as_str())
                .bind(after)
                .bind(self.cutoff(now))
                .bind(micros(now))
                .bind(limit as i64 + 1),
                |row| rows::message_id(col(row, "id")?),
            )
            .await?;
            let page = support::page_of(ids, limit, |id| PageCursor(id.to_string()));
            let mut items = Vec::with_capacity(page.items.len());
            for id in &page.items {
                items.extend(self.status_in(tx.conn(), id, now).await?);
            }
            Ok(Page::new(items, page.next))
        }
        .await;
        tx.end(result).await
    }

    async fn stats(&self, prefix: &str) -> StoreResult<StoreStats> {
        let upper = format!("{prefix}{}", char::MAX);
        let mut tx = self.read().await?;
        let now = tx.now;
        let result = async {
            let mut types: BTreeMap<TypeName, TypeStats> = BTreeMap::new();
            // Each count from an index of its own, by the type in the address: a row of `actors` has the state in it.
            for (which, count) in [
                ("", (|t| &mut t.actors) as fn(&mut TypeStats) -> &mut u64),
                (" AND paused = 1", |t| &mut t.paused),
                (" AND lease_owner IS NOT NULL AND lease_until > ?", |t| &mut t.running),
            ] {
                let sql = format!(
                    "SELECT substr(address, 1, instr(address, '/') - 1) AS type, count(*) AS n FROM actors
                     WHERE address >= ? AND address < ? AND substr(address, 1, ?) = ?{which} GROUP BY 1"
                );
                let mut query =
                    sqlx::query(AssertSqlSafe(sql)).bind(prefix).bind(&upper).bind(prefix_len(prefix)).bind(prefix);
                if which.contains('?') {
                    query = query.bind(micros(now));
                }
                for (name, n) in fetch_all(tx.conn(), query, |row| {
                    Ok((rows::type_name(&col::<String>(row, "type")?)?, col::<i64>(row, "n")?))
                })
                .await?
                {
                    *count(types.entry(name).or_default()) = n as u64;
                }
            }
            let query = sqlx::query(
                "SELECT substr(actor_address, 1, instr(actor_address, '/') - 1) AS type, count(*) AS n,
                     count(*) FILTER (WHERE deliver_at <= ?1) AS due,
                     min(deliver_at) FILTER (WHERE deliver_at <= ?1) AS oldest
                 FROM messages WHERE actor_address >= ?2 AND actor_address < ?3 AND substr(actor_address, 1, ?4) = ?2
                 GROUP BY 1",
            )
            .bind(micros(now))
            .bind(prefix)
            .bind(&upper)
            .bind(prefix_len(prefix));
            let messages = fetch_all(tx.conn(), query, |row| {
                let oldest = col::<Option<i64>>(row, "oldest")?.map(instant);
                Ok((
                    rows::type_name(&col::<String>(row, "type")?)?,
                    col::<i64>(row, "n")?,
                    col::<i64>(row, "due")?,
                    oldest,
                ))
            });
            for (name, pending, due, oldest_due) in messages.await? {
                let counts = types.entry(name).or_default();
                (counts.pending, counts.due) = (pending as u64, due as u64);
                counts.oldest_due = oldest_due;
            }
            let query = sqlx::query(concat!(
                "SELECT substr(actor_address, 1, instr(actor_address, '/') - 1) AS type, count(*) AS n,
                     count(*) FILTER (WHERE retried_by IS NULL AND dismissed_at IS NULL) AS open
                 FROM outcomes WHERE status = 'failed' AND ",
                visible!(),
                " AND substr(actor_address, 1, ?) = ? GROUP BY 1",
            ))
            .bind(self.cutoff(now))
            .bind(micros(now))
            .bind(prefix_len(prefix))
            .bind(prefix);
            let failures = fetch_all(tx.conn(), query, |row| {
                Ok((rows::type_name(&col::<String>(row, "type")?)?, col::<i64>(row, "n")?, col::<i64>(row, "open")?))
            });
            for (name, failed, open) in failures.await? {
                let counts = types.entry(name).or_default();
                (counts.failed, counts.open_failed) = (failed as u64, open as u64);
            }
            Ok(StoreStats::of(types))
        }
        .await;
        tx.end(result).await
    }

    async fn sweep_expired(&self) -> StoreResult<u64> {
        let removed = self.sweep(&REMOVE_EXPIRED).await?;
        // Hidden records lose their content (the minimal record stays for dedup).
        self.sweep(&STRIP_HIDDEN).await?;
        Ok(removed)
    }

    async fn deliver_now(&self, id: &MessageId) -> StoreResult<DeliverNowResult> {
        let mut tx = self.write().await?;
        let now = tx.now;
        let result = async {
            let c = tx.conn();
            let Some(message) = Self::message_in(c, id).await? else {
                return Ok(match self.live_outcome(c, id, now).await? {
                    Some(o) => DeliverNowResult::AlreadyFinished(o),
                    None => DeliverNowResult::NotFound,
                });
            };
            let running = fetch_optional(
                c,
                sqlx::query(
                    "SELECT 1 FROM actors
                     WHERE address = ? AND lease_message = ? AND lease_owner IS NOT NULL AND lease_until > ?",
                )
                .bind(message.to.as_str())
                .bind(id.as_str())
                .bind(micros(now)),
            )
            .await?;
            if running.is_some() {
                return Ok(DeliverNowResult::Running);
            }
            let seq = next_value(c, "seq").await?;
            execute(
                c,
                sqlx::query("UPDATE messages SET deliver_at = ?, seq = ? WHERE id = ?")
                    .bind(micros(now))
                    .bind(seq)
                    .bind(id.as_str()),
            )
            .await?;
            Self::refresh_next_due(c, message.to.as_str()).await?;
            Ok(DeliverNowResult::Delivered(Message { deliver_at: now, seq, ..message }))
        }
        .await;
        tx.end(result).await
    }

    async fn set_paused(&self, address: &ActorAddress, paused: bool) -> StoreResult<bool> {
        let mut tx = self.write().await?;
        let (c, changes) = tx.parts();
        let result = execute(
            c,
            sqlx::query("UPDATE actors SET paused = ? WHERE address = ?")
                .bind(i64::from(paused))
                .bind(address.as_str()),
        )
        .await
        .map(|updated| updated == 1);
        if let Ok(true) = result {
            changes.add(address);
        }
        tx.end(result).await
    }

    async fn set_paused_many(
        &self,
        selection: &ActorSelection,
        paused: bool,
        limit: usize,
    ) -> StoreResult<(u64, bool)> {
        check_limit(limit)?;
        let mut select = match selection {
            ActorSelection::Matching(filter) => actors_page("address", &filter.clone().paused(!paused), None, limit),
            ActorSelection::Addresses(addresses) => {
                let mut q =
                    QueryBuilder::new("SELECT address FROM actors WHERE address IN (SELECT value FROM json_each(");
                q.push_bind(json_list(addresses.iter().map(ActorAddress::as_str)));
                q.push(")) AND paused = ").push_bind(i64::from(!paused));
                q.push(" ORDER BY address LIMIT ").push_bind(limit as i64 + 1);
                q
            }
        };
        let mut tx = self.write().await?;
        let result = async {
            let (c, changes) = tx.parts();
            let mut found = fetch_all(c, select.build(), |row| rows::address(&col::<String>(row, "address")?)).await?;
            let more = found.len() > limit;
            found.truncate(limit);
            let update = "UPDATE actors SET paused = ? WHERE address IN (SELECT value FROM json_each(?))";
            let addresses = json_list(found.iter().map(ActorAddress::as_str));
            let updated = execute(c, sqlx::query(update).bind(i64::from(paused)).bind(addresses)).await?;
            changes.add_all(&found);
            Ok((updated, more))
        }
        .await;
        tx.end(result).await
    }

    async fn purge(&self, address: &ActorAddress) -> StoreResult<Option<u64>> {
        let mut tx = self.write().await?;
        let now = tx.now;
        let result = self.purge_in(tx.conn(), address, None, now).await;
        tx.end(result).await
    }

    async fn projection_source(&self, address: &ActorAddress) -> StoreResult<Option<(ActorRecord, Life)>> {
        let mut tx = self.read().await?;
        let result = fetch_optional(
            tx.conn(),
            sqlx::query(concat!("SELECT ", actor_columns!(), ", life FROM actors WHERE address = ?"))
                .bind(address.as_str()),
        )
        .await
        .and_then(|row| row.map(|row| Ok((rows::actor_record(&row)?, rows::life(&row)?))).transpose());
        tx.end(result).await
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
        let mut tx = self.write().await?;
        let now = tx.now;
        let result = async {
            let c = tx.conn();
            if Self::projection_superseded(c, name, version).await? {
                return Ok(ReplaceResult::Superseded);
            }
            let actor = fetch_optional(
                c,
                sqlx::query("SELECT life, created_at, version FROM actors WHERE address = ?").bind(source.as_str()),
            )
            .await?;
            let Some(actor) = actor else {
                return Ok(ReplaceResult::Gone);
            };
            if rows::life(&actor)? != life || version_of_source > col::<i64>(&actor, "version")? {
                return Ok(ReplaceResult::Stale);
            }
            // An older snapshot of this life than the last one written is stale; an older one than the actor's is not.
            let written = fetch_optional(
                c,
                sqlx::query(
                    "SELECT source_version FROM projection_sources
                     WHERE name = ? AND version = ? AND source = ? AND source_life = ? AND source_created_at = ?",
                )
                .bind(name)
                .bind(i64::from(version))
                .bind(source.as_str())
                .bind(life.id)
                .bind(micros(life.created_at)),
            )
            .await?
            .map(|row| col::<i64>(&row, "source_version"))
            .transpose()?;
            if written.is_some_and(|written| version_of_source < written) {
                return Ok(ReplaceResult::Stale);
            }
            if let Some(before) = written
                && Self::has_rows(c, name, version, source, &rows).await?
            {
                if before < version_of_source {
                    execute(
                        c,
                        sqlx::query(
                            "UPDATE projection_sources SET source_version = ?
                             WHERE name = ? AND version = ? AND source = ?",
                        )
                        .bind(version_of_source)
                        .bind(name)
                        .bind(i64::from(version))
                        .bind(source.as_str()),
                    )
                    .await?;
                }
                return Ok(ReplaceResult::Unchanged { before });
            }
            execute(
                c,
                sqlx::query(
                    "INSERT INTO projections (name, version, complete, created_at) VALUES (?, ?, 0, ?)
                     ON CONFLICT (name, version) DO NOTHING",
                )
                .bind(name)
                .bind(i64::from(version))
                .bind(micros(now)),
            )
            .await?;
            execute(
                c,
                sqlx::query(
                    "INSERT INTO projection_sources
                         (name, version, source, source_life, source_created_at, source_version)
                     VALUES (?, ?, ?, ?, ?, ?)
                     ON CONFLICT (name, version, source)
                     DO UPDATE SET source_life = excluded.source_life,
                         source_created_at = excluded.source_created_at,
                         source_version = excluded.source_version",
                )
                .bind(name)
                .bind(i64::from(version))
                .bind(source.as_str())
                .bind(life.id)
                .bind(micros(life.created_at))
                .bind(version_of_source),
            )
            .await?;
            execute(
                c,
                sqlx::query("DELETE FROM projection_rows WHERE name = ? AND version = ? AND source = ?")
                    .bind(name)
                    .bind(i64::from(version))
                    .bind(source.as_str()),
            )
            .await?;
            for row in &rows {
                execute(
                    c,
                    sqlx::query(
                        "INSERT INTO projection_rows (name, version, source, key, ord, filters, row)
                         VALUES (?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(name)
                    .bind(i64::from(version))
                    .bind(source.as_str())
                    .bind(row.key.as_str())
                    .bind(row.ord)
                    .bind(json(&projection::filters_json(&row.filters)))
                    .bind(json(&row.row)),
                )
                .await?;
            }
            Ok(ReplaceResult::Replaced)
        }
        .await;
        tx.end(result).await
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
        if types.is_empty() {
            return Ok(Page::new(Vec::new(), None));
        }
        let sql = format!(
            "SELECT a.address, a.version FROM actors a
             LEFT JOIN projection_sources s ON s.name = ? AND s.version = ? AND s.source = a.address
             WHERE a.type IN {} AND a.address > ?
                 AND (s.source IS NULL OR s.source_life <> a.life OR s.source_created_at <> a.created_at
                     OR s.source_version <> a.version)
             ORDER BY a.address LIMIT ?",
            placeholders(types.len())
        );
        let mut query = sqlx::query(AssertSqlSafe(sql)).bind(name).bind(i64::from(version));
        for t in types {
            query = query.bind(t.as_str());
        }
        let query = query.bind(cursor.map_or("", |c| c.0.as_str())).bind(limit as i64 + 1);
        let mut tx = self.read().await?;
        let result = fetch_all(tx.conn(), query, |row| {
            Ok(Behind { address: rows::address(&col::<String>(row, "address")?)?, version: col(row, "version")? })
        })
        .await
        .map(|items| support::page_of(items, limit, |b| PageCursor(b.address.to_string())));
        tx.end(result).await
    }

    async fn projection_types(&self, name: &str, types: &BTreeSet<TypeName>) -> StoreResult<BTreeSet<TypeName>> {
        let mut tx = self.read().await?;
        let result = async {
            let c = tx.conn();
            let mut handled = BTreeSet::new();
            for t in types {
                let query = sqlx::query(HANDLED_TYPE).bind(name).bind(name);
                let query = query.bind(format!("{t}/")).bind(format!("{t}/{}", char::MAX));
                if fetch_optional(c, query).await?.is_some() {
                    handled.insert(t.clone());
                }
            }
            Ok(handled)
        }
        .await;
        tx.end(result).await
    }

    async fn complete_projection(&self, name: &str, version: u32) -> StoreResult<CompleteResult> {
        let mut tx = self.write().await?;
        let now = tx.now;
        let result = async {
            let c = tx.conn();
            if Self::projection_superseded(c, name, version).await? {
                return Ok(CompleteResult::Superseded);
            }
            let v = i64::from(version);
            execute(
                c,
                sqlx::query(
                    "INSERT INTO projections (name, version, complete, created_at) VALUES (?, ?, 1, ?)
                     ON CONFLICT (name, version) DO UPDATE SET complete = 1",
                )
                .bind(name)
                .bind(v)
                .bind(micros(now)),
            )
            .await?;
            for table in ["projection_rows", "projection_sources", "projections"] {
                let sql = format!("DELETE FROM {table} WHERE name = ? AND version < ?");
                execute(c, sqlx::query(AssertSqlSafe(sql)).bind(name).bind(v)).await?;
            }
            Ok(CompleteResult::Completed)
        }
        .await;
        tx.end(result).await
    }

    async fn stored_projections(&self) -> StoreResult<Vec<StoredProjection>> {
        let mut tx = self.read().await?;
        let query = sqlx::query("SELECT name, version, complete, created_at FROM projections ORDER BY name, version");
        let result = fetch_all(tx.conn(), query, |row| {
            let version: i64 = col(row, "version")?;
            let version = StoredProjectionVersion {
                version: u32::try_from(version)
                    .map_err(|_| StoreError::Corrupt(format!("projection version {version}")))?,
                complete: col::<i64>(row, "complete")? != 0,
                created_at: instant(col(row, "created_at")?),
            };
            Ok((col::<String>(row, "name")?, version))
        })
        .await
        .map(StoredProjection::group);
        tx.end(result).await
    }

    async fn projection_versions(&self, name: &str) -> StoreResult<Vec<ProjectionVersion>> {
        let mut tx = self.read().await?;
        let result = fetch_all(
            tx.conn(),
            sqlx::query("SELECT version, complete FROM projections WHERE name = ? ORDER BY version").bind(name),
            |row| {
                let version: i64 = col(row, "version")?;
                Ok(ProjectionVersion {
                    version: u32::try_from(version)
                        .map_err(|_| StoreError::Corrupt(format!("projection version {version}")))?,
                    complete: col::<i64>(row, "complete")? != 0,
                })
            },
        )
        .await;
        tx.end(result).await
    }

    async fn remove_projection(&self, name: &str) -> StoreResult<RemoveResult> {
        let mut tx = self.write().await?;
        let result = async {
            let c = tx.conn();
            for table in ["projection_rows", "projection_sources"] {
                let sql = format!("DELETE FROM {table} WHERE name = ?");
                execute(c, sqlx::query(AssertSqlSafe(sql)).bind(name)).await?;
            }
            let versions = execute(c, sqlx::query("DELETE FROM projections WHERE name = ?").bind(name)).await?;
            Ok(if versions == 0 { RemoveResult::Absent } else { RemoveResult::Removed { versions } })
        }
        .await;
        tx.end(result).await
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
        let mut query = read_rows_query(name, version, filter, descending, after, limit);
        // One read transaction: the version and its rows are of one snapshot.
        let mut tx = self.read().await?;
        let result = async {
            let c = tx.conn();
            if !Self::projection_recorded(c, name, version).await? {
                return Ok(ReadRows::Superseded);
            }
            let items = fetch_all(c, query.build(), |row| {
                Ok(StoredRow {
                    source: rows::address(&col::<String>(row, "source")?)?,
                    key: col(row, "key")?,
                    ord: col(row, "ord")?,
                    row: rows::parse_json(&col::<String>(row, "row")?, "a projection row")?,
                })
            })
            .await?;
            Ok(ReadRows::Rows(support::page_of(items, limit, projection::row_cursor)))
        }
        .await;
        tx.end(result).await
    }

    async fn count_rows(&self, name: &str, version: u32, filter: &RowsFilter, by: &[&str]) -> StoreResult<CountRows> {
        let mut query = count_rows_query(name, version, filter, by);
        let mut tx = self.read().await?;
        let result = async {
            let c = tx.conn();
            if !Self::projection_recorded(c, name, version).await? {
                return Ok(CountRows::Superseded);
            }
            let mut groups = fetch_all(c, query.build(), |row| {
                let values = (0..by.len()).map(|i| row.try_get(i).map_err(db_error)).collect::<StoreResult<_>>()?;
                let count: i64 = row.try_get(by.len()).map_err(db_error)?;
                Ok(Group { values, count: count as u64 })
            })
            .await?;
            // Without a field the count of no rows is one group of 0.
            groups.retain(|group| group.count > 0);
            projection::count_of(groups)
        }
        .await;
        tx.end(result).await
    }

    async fn heartbeat_node(&self, id: &NodeId, hosted: &BTreeSet<TypeName>, details: &NodeDetails) -> StoreResult<()> {
        let mut tx = self.write().await?;
        let now = micros(tx.now);
        let result = async {
            execute(
                tx.conn(),
                sqlx::query(
                    "INSERT INTO nodes (id, hosted, started_at, last_seen, hostname, cicada_version, label, settings)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen,
                       hostname = excluded.hostname, cicada_version = excluded.cicada_version, label = excluded.label,
                       settings = excluded.settings",
                )
                .bind(id.as_str())
                .bind(json(&support::hosted_to_json(hosted)))
                .bind(now)
                .bind(now)
                .bind(details.hostname.as_deref())
                .bind(details.cicada_version.as_deref())
                .bind(details.label.as_deref())
                .bind(details.settings.as_ref().map(|s| json(&support::node_settings_to_json(s)))),
            )
            .await?;
            let oldest = micros(time::sub(tx.now, support::NODE_ROW_KEPT));
            execute(tx.conn(), sqlx::query("DELETE FROM nodes WHERE last_seen < ?").bind(oldest)).await.map(|_| ())
        }
        .await;
        tx.end(result).await
    }

    async fn list_nodes(&self) -> StoreResult<Vec<NodeRecord>> {
        let mut tx = self.read().await?;
        let result = fetch_all(
            tx.conn(),
            sqlx::query(
                "SELECT id, hosted, started_at, last_seen, hostname, cicada_version, label, settings
                 FROM nodes ORDER BY id",
            ),
            rows::node_record,
        )
        .await;
        tx.end(result).await
    }

    async fn remove_node(&self, id: &NodeId) -> StoreResult<()> {
        let mut tx = self.write().await?;
        let result =
            execute(tx.conn(), sqlx::query("DELETE FROM nodes WHERE id = ?").bind(id.as_str())).await.map(|_| ());
        tx.end(result).await
    }

    async fn record_worker(
        &self,
        id: &NodeId,
        hosted: &BTreeSet<TypeName>,
        about: Option<&WorkerAbout>,
    ) -> StoreResult<()> {
        let mut tx = self.write().await?;
        let now = micros(tx.now);
        let result = async {
            execute(
                tx.conn(),
                sqlx::query(
                    "INSERT INTO workers (id, hosted, first_seen, last_seen, about) VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen,
                       about = excluded.about",
                )
                .bind(id.as_str())
                .bind(json(&support::hosted_to_json(hosted)))
                .bind(now)
                .bind(now)
                .bind(about.map(|a| json(&support::worker_about_to_json(a)))),
            )
            .await?;
            let oldest = micros(time::sub(tx.now, support::WORKER_ROW_KEPT));
            execute(
                tx.conn(),
                sqlx::query(
                    "DELETE FROM workers WHERE last_seen < ? AND NOT EXISTS (SELECT 1 FROM actors
                       WHERE lease_owner = workers.id AND lease_until > ?)",
                )
                .bind(oldest)
                .bind(now),
            )
            .await
            .map(|_| ())
        }
        .await;
        tx.end(result).await
    }

    async fn list_workers(&self) -> StoreResult<Vec<WorkerRecord>> {
        let mut tx = self.read().await?;
        let result = fetch_all(
            tx.conn(),
            sqlx::query("SELECT id, hosted, first_seen, last_seen, about FROM workers ORDER BY id"),
            rows::worker_record,
        )
        .await;
        tx.end(result).await
    }

    async fn running_turns(
        &self,
        node: Option<&NodeId>,
        prefix: &str,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<RunningTurn>> {
        check_limit(limit)?;
        let after = cursor.map_or("", |c| c.0.as_str());
        let sql = format!(
            "SELECT {RUNNING_TURN} FROM actors
             WHERE lease_owner IS NOT NULL AND lease_until > ? AND address >= ? AND substr(address, 1, ?) = ?
               AND address > ?{}
             ORDER BY address LIMIT ?",
            if node.is_some() { " AND lease_owner = ?" } else { "" }
        );
        let mut tx = self.read().await?;
        let mut query = sqlx::query(AssertSqlSafe(sql))
            .bind(micros(tx.now))
            .bind(prefix)
            .bind(prefix_len(prefix))
            .bind(prefix)
            .bind(after);
        if let Some(node) = node {
            query = query.bind(node.as_str());
        }
        let result = fetch_all(tx.conn(), query.bind(limit as i64 + 1), rows::running_turn)
            .await
            .map(|items| support::page_of(items, limit, |t| PageCursor(t.actor.to_string())));
        tx.end(result).await
    }

    async fn running_turn(&self, address: &ActorAddress) -> StoreResult<Option<RunningTurn>> {
        let sql = format!(
            "SELECT {RUNNING_TURN} FROM actors WHERE address = ? AND lease_owner IS NOT NULL AND lease_until > ?"
        );
        let mut tx = self.read().await?;
        let now = micros(tx.now);
        let result = fetch_optional(tx.conn(), sqlx::query(AssertSqlSafe(sql)).bind(address.as_str()).bind(now))
            .await
            .and_then(|row| row.as_ref().map(rows::running_turn).transpose());
        tx.end(result).await
    }

    async fn request_cancel(&self, address: &ActorAddress) -> StoreResult<bool> {
        let mut tx = self.write().await?;
        let now = micros(tx.now);
        let result = execute(
            tx.conn(),
            sqlx::query(
                "UPDATE actors SET cancel_epoch = epoch WHERE address = ? AND lease_owner IS NOT NULL AND lease_until > ?",
            )
            .bind(address.as_str())
            .bind(now),
        )
        .await
        .map(|updated| updated == 1);
        tx.end(result).await
    }

    async fn commit(&self, commit: CommitRequest) -> StoreResult<CommitResult> {
        support::check_creates(&commit.creates)?;
        support::check_controls(&commit.address, &commit.controls)?;
        support::check_watches(&commit.watches)?;
        let mut tx = self.write().await?;
        let now = tx.now;
        let (c, changes) = tx.parts();
        let result = self.commit_in(c, changes, commit, now).await;
        tx.end(result).await
    }

    fn changes(&self) -> Arc<ChangeHub> {
        self.hub.clone()
    }

    fn kind(&self) -> &'static str {
        "sqlite"
    }

    fn retention(&self) -> Duration {
        self.retention
    }

    /// Every call first stops admission, before it awaits: an idempotent prefix that each caller runs, so none skips
    /// it because another set the flag first. Then the callers take turns at the cleanup gate: the first that gets
    /// there waits for the writer (a write or its settle task may hold it) and closes it, then pops and closes the idle
    /// readers one at a time. A cancelled caller leaves the connections it did not take for the next one; a connection
    /// taken for its own close drops into sqlx's cleanup. Reads in flight are not waited for: their connections drop
    /// on return (see [`Reader`]).
    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        #[cfg(test)]
        self.close_hooks.after_flag.hit();
        self.hub.close();
        self.reader_permits.close();
        let mut cleaned_up = self.cleaned_up.lock().await;
        if *cleaned_up {
            return;
        }
        let writer = self.writer.lock().await.take();
        if let Some(writer) = writer {
            #[cfg(test)]
            self.taken_for_close(0).await;
            writer.close().await;
        }
        #[cfg(test)]
        let mut taken = 0;
        loop {
            let reader = self.readers.lock().unwrap_or_else(|e| e.into_inner()).pop();
            let Some(reader) = reader else { break };
            #[cfg(test)]
            {
                taken += 1;
                self.taken_for_close(taken).await;
            }
            reader.close().await;
        }
        *cleaned_up = true;
    }
}
