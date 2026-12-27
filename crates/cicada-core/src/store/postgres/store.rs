//! [`PostgresStore`]: the multi-node store on PostgreSQL.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::address::{ActorAddress, TypeName};
use crate::change::{ChangeCollector, ChangeHub, HubItem, SourceState};
use crate::retention::Retention;
use crate::retry::RetryPolicy;
use crate::runtime::WorkerAbout;
use crate::store::postgres::listing::{OutcomePage, PendingPage};
use crate::store::projection::{
    self, Behind, CompleteResult, CountRows, Group, Life, ProjectionRow, ProjectionVersion, ReadRows, RemoveResult,
    ReplaceResult, RowsFilter, StoredProjection, StoredProjectionVersion, StoredRow,
};
use crate::store::support::{self, Notice, PendingAfter, Ran, Removal, check_limit};
use crate::store::{
    ActorCreate, ActorFilter, ActorRecord, ActorSelection, Backend, CancelResult, Claim, ClaimUnderWay, CommitRequest,
    CommitResult, CreateResult, DeleteResult, DeliverNowResult, EndedWake, EnqueueResult, Message, MessageFilter,
    MessageId, MessageStatus, NextTurn, NextTurnOf, NodeDetails, NodeId, NodeRecord, OutcomeRecord, OutcomeStatus,
    OutcomesQuery, OutgoingMessage, Page, PageCursor, PendingWake, RegisterResult, RemoveTypeResult, RenewResult,
    ReplaceStateResult, RetryUnless, RunningTurn, SetWatchResult, StateChange, StoreError, StoreResult, StoreStats,
    TurnOutcome, TypeDef, TypeStats, WorkerRecord,
};
use crate::time::{self, Timestamp};
use crate::watch::{self, FailureCause, Watch, WatchTarget};
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::Value;
use sqlx::pool::PoolConnection;
use sqlx::postgres::PgConnectOptions;
use sqlx::postgres::{PgPoolOptions, PgRow};
use sqlx::{AssertSqlSafe, PgPool, Postgres, QueryBuilder, Row};
use tokio::sync::broadcast::error::RecvError;

use crate::store::postgres::config::PostgresOptions;
use crate::store::postgres::error::{is_transient, map_error, sql_state};
use crate::store::postgres::listener::NotificationListener;
use crate::store::postgres::schema;

/// How many times a transaction is re-run after PostgreSQL aborted it for a deadlock or a serialization failure (both
/// are transient under concurrent commits from several nodes), or after it found a watch set while it wrote an event,
/// before the error is reported.
const TRANSACTION_RETRIES: u32 = 8;
/// Number of idle connections the pool keeps open.
const MIN_IDLE: u32 = 1;
/// How long an operation waits for a pooled connection before failing.
pub(crate) const CONNECTION_TIMEOUT: Duration = Duration::from_secs(10);
/// How long an operation waits before each new try after a broken new connection; it fails when these are used up.
const CONNECT_AGAIN: [Duration; 3] =
    [Duration::from_millis(50), Duration::from_millis(100), Duration::from_millis(200)];

/// What a transaction does, which says how PostgreSQL plans its statements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    /// Writes, and what a turn reads to write. A statement stays prepared with one plan, which costs a turn no planning.
    Write,
    /// Writes the rows that a listing finds, which is planned as one of [`Self::Listing`].
    WriteListed,
    /// Reads rows by their key, a whole small table, or what a turn needs. The plans are those of [`Self::Write`].
    Lookup,
    /// Lists or counts: every other read. Each statement is planned with its values at every execution. With one plan
    /// for all values, which PostgreSQL may keep after five executions on a connection, a page can read and sort the
    /// whole table (ADR 0131).
    Listing,
    /// A [`Self::Listing`] that has an index for every table it reads. The planner estimates badly how many outcomes of
    /// an actor it must look at, and then collects and sorts them all (ADR 0133); so it gets no other way than an
    /// index.
    Indexed,
}

impl Access {
    /// The statements that start such a transaction, sent in one round trip.
    fn begin(self) -> &'static str {
        match self {
            Self::Write => "BEGIN ISOLATION LEVEL READ COMMITTED",
            Self::WriteListed => "BEGIN ISOLATION LEVEL READ COMMITTED; SET LOCAL plan_cache_mode = force_custom_plan",
            Self::Lookup => "BEGIN ISOLATION LEVEL READ COMMITTED READ ONLY",
            Self::Listing => {
                "BEGIN ISOLATION LEVEL READ COMMITTED READ ONLY; SET LOCAL plan_cache_mode = force_custom_plan"
            }
            Self::Indexed => {
                "BEGIN ISOLATION LEVEL READ COMMITTED READ ONLY; SET LOCAL plan_cache_mode = force_custom_plan;
                 SET LOCAL enable_bitmapscan = off; SET LOCAL enable_seqscan = off"
            }
        }
    }
}

/// Runs `body` (a block that evaluates to `TxResult<T>`, with `tx: &mut Tx` in scope) as one transaction and sends the
/// collected wake-ups with it; evaluates to `StoreResult<T>`. Re-runs the whole body when PostgreSQL aborted it for a
/// deadlock or serialization failure. A macro rather than a function taking a closure: futures of closures that borrow
/// their argument cannot be proven `Send` for every lifetime, which `async_trait` requires.
macro_rules! transaction {
    ($store:expr, $access:expr, |$tx:ident| -> $t:ty $body:block) => {{
        let store: &PostgresStore = $store;
        store.check_open()?;
        let mut attempt = 0u32;
        loop {
            let result: Result<$t, TxError> = async {
                let mut owned = store.begin($access).await?;
                let outcome: TxResult<$t> = store
                    .timed(async {
                        let $tx: &mut Tx = &mut owned;
                        $body
                    })
                    .await;
                store.timed(store.end(&mut owned, outcome)).await
            }
            .await;
            match result {
                Ok(value) => break Ok(value),
                Err(e) if store.retry(&e, &mut attempt).await => continue,
                Err(e) => break Err(e.into_store_error(store.socket_timeout)),
            }
        }
    }};
}

/// [`Backend`] on PostgreSQL: the multi-node reference backend. Any number of nodes (processes, hosts) may open a store on the same database and schema; the database is their only coordination.
///
/// **Transactions.** Every operation is one transaction at `READ COMMITTED` on a pooled connection, except a sweep,
/// which takes one for each part (`support::SWEEP_PART`), and a listing with a filter that has no index, which reads
/// its page and where the next one starts in two statements at `REPEATABLE READ` (ADR 0130). A transaction that writes an instance or its mailbox first
/// locks the instance's `actors` row (`SELECT … FOR UPDATE`), so all writes to one instance are serialised (S3);
/// `commit` locks the committing instance together with every instance it sends to, creates, pauses, resumes, purges or
/// deletes, in address order, which avoids deadlocks between commits. A bulk pause or resume locks its page of
/// instances in address order too, so it does not deadlock with a commit. A commit that deletes and creates one address
/// restarts it in its row (a new life), so a transaction waiting for that row finds the actor; for an address that is
/// absent, the row it inserts to hold the lock is the create. An enqueue that creates its target (ADR 0118) inserts the
/// row, or waits for the insert of another, before it reads the clock, as the creates of a commit do. `claim_due` locks
/// candidates with `FOR UPDATE SKIP LOCKED`, so concurrent claims from many nodes never wait for each other and never
/// share an instance (S4). They hold a shared advisory lock, for which the pause of a type waits ([`claims_lock`]).
/// A replace and a removal of a type queue for the table of the types before the creates that come later ([`lock_type`]).
/// Transactions PostgreSQL aborts for a deadlock or serialization failure are re-run, up to 8
/// times.
///
/// **Plans.** The statements of a turn stay prepared on their connection and get one plan for all values. A listing or a
/// count is planned with its values at every execution (`Access::Listing`, ADR 0131).
///
/// **Trees.** A removal (`delete`, or a commit that stops or deletes) locks the instance, then its children, then
/// theirs, each level with its own statement. A child is created only in a commit that holds its parent's row lock, so
/// once a level is locked no commit can add a child below it, and the next statement sees every child committed
/// before. One recursive query would read a single snapshot and could miss a child that a commit it waited for added.
/// These locks are not in address order, so a removal can deadlock with a commit that sends up or down the tree, and
/// with a bulk pause or resume that takes several actors of the tree; the re-run covers that.
///
/// **Watches.** A watch changes only under the lock of its watcher's row: the watcher's own commit holds it, and a
/// change from outside takes it. A commit that ends a message `failed`, stops or deletes, and a delete, first read the
/// watchers of the actors they name and lock those rows in the same statement as the other rows they touch, in address
/// order; the watchers of the descendants of a removal are locked after the trees, in address order among themselves.
/// Then they read the watches again: a watcher whose row exists and is not locked set its watch in between, and the
/// transaction is run again; one whose row does not exist is skipped and its watches are removed. All of it comes
/// before the clock is read. A notification wakes the nodes of its watcher's type as a send does.
///
/// **Clock (S9).** The store clock is the database server's `clock_timestamp()`; the local clock is never used for
/// due-ness or leases. Each transaction reads it once, *after* taking its row locks, and uses that single value for
/// every statement (truncated to microseconds, the precision of `timestamptz`). `now()` (the transaction start time)
/// is deliberately not used: a transaction that waited for a row lock would act on a time from before the wait.
///
/// **Sequences.** `seq` and epochs come from the store-wide sequences `message_seq` and `epoch_seq`, which are durable
/// and never reused, so epochs stay monotonic across delete/re-create and restarts (S1, S4). `epoch_seq` also numbers the
/// lives of the actors, by the default of `actors.life`: an epoch only has to go up, so gaps in it do no harm.
///
/// **Dedup (S7).** Message ids are the primary key of `messages`; an id with a retained outcome is a duplicate too.
/// The outcome check runs after inserting the message, so a concurrent commit that moves the same id from `messages`
/// to `outcomes` cannot slip through.
///
/// **Wake-ups.** The store `NOTIFY`s the channel [`PostgresOptions::effective_channel`] whenever a message becomes
/// claimable (enqueue, sends of a commit, a commit leaving messages behind, release, cancel of an expired turn,
/// deliver-now, resume of a paused actor, also by a commit) with
/// the instance's type name as payload. Notifications are transactional, so they are only delivered when the
/// write committed. [`Backend::wake_ups`] listens on one dedicated connection, started on first use and re-connected
/// with back-off when it breaks.
///
/// **Change hints** (ADR 0034). A transaction that creates, removes, pauses or resumes an instance, or writes its state,
/// sends one more payload on the same channel: `@` and the addresses it changed, separated by single spaces, or `@`
/// alone when they are more than 100 or 7,998 bytes. Every pending payload goes in one `pg_notify` statement right
/// before `COMMIT`, so a rollback sends none and a re-run starts empty. Payloads that start with `@` are the feed's;
/// wake-ups ignore them. [`Backend::changes`] starts the same listener, whose hub is up only after `LISTEN` succeeded.
///
/// **JSON.** State, payloads, headers, contracts and envelopes are `jsonb`, which normalises objects (key order,
/// duplicate keys) and rejects the escape `\u0000` in strings.
///
/// **Errors.** Values PostgreSQL refuses (SQLSTATE classes `22` and `54`, e.g. a NUL character or an id too long for
/// its index) are [`StoreError::Invalid`]; stored data that cannot be decoded is [`StoreError::Corrupt`]; everything
/// else, including a closed store and a `COMMIT` that fails because the notification queue is full (`54000`), is
/// [`StoreError::Unavailable`].
///
/// **Connections.** An operation waits up to 10 seconds for a connection. When the pool opens one and it breaks before
/// it is ready, the operation tries again up to 3 times within that time. A wrong password or a missing database ends it
/// at once.
///
/// The store owns its pool and listener; [`Backend::close`] releases them.
pub struct PostgresStore {
    pool: PgPool,
    /// The pool's [`PostgresOptions::max_pool_size`], for [`Backend::pool_size`].
    pool_size: u32,
    retention: Duration,
    socket_timeout: Duration,
    channel: String,
    /// The start of the keys of the advisory locks of projections, from the schema name ([`projection_lock`]).
    lock_seed: u64,
    listener: NotificationListener,
    /// Set by the first poll of [`Backend::close`]: no new work is admitted. Cleanup may still be unfinished.
    closed: AtomicBool,
    /// How far close got; its lock serialises the callers of [`Backend::close`].
    closing: tokio::sync::Mutex<Closing>,
    /// The change hints of every upgraded node on this schema, fed by the listener.
    hub: Arc<ChangeHub>,
    /// Makes the next attempt that would commit roll back, run this future, and run again as after a deadlock, for
    /// the tests.
    #[cfg(test)]
    pub(crate) rerun_next_commit: std::sync::Mutex<Option<futures::future::BoxFuture<'static, ()>>>,
    /// Close stops here right after it set the closed flag, before the rest of its prefix, for the tests of close.
    #[cfg(test)]
    pub(crate) close_after_flag: support::PausePoint,
}

/// The cleanup progress of [`Backend::close`], kept across cancelled callers.
struct Closing {
    /// The aborted listener task, taken from the listener and not yet joined.
    listener: Option<tokio::task::JoinHandle<()>>,
    /// Set last, once the listener is joined and the main pool closed.
    done: bool,
}

impl std::fmt::Debug for PostgresStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PostgresStore").field("channel", &self.channel).finish_non_exhaustive()
    }
}

impl PostgresStore {
    /// Opens a store on the database at `url`, creating or migrating its schema. `url` is a libpq-style URL with
    /// credentials as usually found in `DATABASE_URL` (`postgres://actors:secret@db:5432/actors?sslmode=require`, or
    /// `postgresql://…`), parsed by sqlx ([`PgConnectOptions`]): special characters in the user and password are
    /// percent-encoded, and only the query parameters sqlx knows have an effect (`sslmode`, `sslrootcert`,
    /// `application_name`, `options`, …).
    ///
    /// Fails with [`StoreError::Invalid`] for invalid settings or a URL that is not a PostgreSQL URL (the message never
    /// repeats the URL, which can hold a password), a server older than PostgreSQL 12, a database migrated by a newer version, or data that a migration's
    /// constraint refuses (the schema stays at its version), and with [`StoreError::Unavailable`] when the database
    /// cannot be reached.
    pub async fn connect(url: &str, config: PostgresOptions) -> StoreResult<Self> {
        Self::connect_with(connect_options(url)?, config).await
    }

    /// Opens a store with the connect options of the URL. The store sets `search_path` (from `config.schema`) and,
    /// when the URL sets none, the application name.
    async fn connect_with(base: PgConnectOptions, config: PostgresOptions) -> StoreResult<Self> {
        config.validate()?;
        let mut options = base.clone();
        if options.get_application_name().is_none() {
            options = options.application_name("cicada");
        }
        // The search path is a startup parameter of every connection, so it holds in every transaction.
        let options = options.options([("search_path", config.schema.as_str())]);
        let pool = PgPoolOptions::new()
            .max_connections(config.max_pool_size)
            .min_connections(MIN_IDLE)
            .acquire_timeout(CONNECTION_TIMEOUT)
            .connect_lazy_with(options);
        let migrated = async {
            let mut c = pool.acquire().await.map_err(map_error)?;
            schema::migrate(&mut c, &config.schema).await
        };
        if let Err(e) = migrated.await {
            pool.close().await;
            return Err(e);
        }
        let channel = config.effective_channel();
        let hub = Arc::new(ChangeHub::new(SourceState::Down));
        let listener =
            NotificationListener::new(channel.clone(), base.application_name("cicada-listener"), hub.clone());
        Ok(Self {
            pool,
            pool_size: config.max_pool_size,
            retention: config.retention,
            socket_timeout: config.socket_timeout,
            channel,
            lock_seed: lock_seed(&config.schema),
            listener,
            closed: AtomicBool::new(false),
            closing: tokio::sync::Mutex::new(Closing { listener: None, done: false }),
            hub,
            #[cfg(test)]
            rerun_next_commit: std::sync::Mutex::new(None),
            #[cfg(test)]
            close_after_flag: support::PausePoint::default(),
        })
    }

    /// True while the wake-up listener has `LISTEN` active. For tests and health checks.
    #[cfg(test)]
    pub(crate) fn is_listening(&self) -> bool {
        self.listener.is_listening()
    }

    /// The main pool, for the tests of close.
    #[cfg(test)]
    pub(crate) fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Puts `task` in place of the listener's task, for the tests of close.
    #[cfg(test)]
    pub(crate) fn replace_listener_task(&self, task: tokio::task::JoinHandle<()>) {
        self.listener.replace_task(task);
    }

    /// Whether the listener was stopped for good, for the tests of close.
    #[cfg(test)]
    pub(crate) fn listener_stopped(&self) -> bool {
        self.listener.is_stopped()
    }

    /// Whether close keeps an unjoined listener task and whether it finished, or `None` while a close holds the
    /// gate. For the tests of close.
    #[cfg(test)]
    pub(crate) fn close_progress(&self) -> Option<(bool, bool)> {
        self.closing.try_lock().ok().map(|closing| (closing.listener.is_some(), closing.done))
    }

    // ---- execution ----

    fn check_open(&self) -> StoreResult<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(StoreError::unavailable("Store is closed"));
        }
        Ok(())
    }

    /// A connection of the pool. When a new one breaks before it is ready (a reset or a garbled answer), tries again
    /// after each pause of [`CONNECT_AGAIN`], all within [`CONNECTION_TIMEOUT`]: no statement was sent on it. The pool
    /// itself only tries again when the connection is refused or the server is starting up or full.
    async fn acquire(&self) -> Result<PoolConnection<Postgres>, sqlx::Error> {
        let tries = async {
            for pause in CONNECT_AGAIN {
                match self.pool.acquire().await {
                    Err(e @ (sqlx::Error::Io(_) | sqlx::Error::Protocol(_))) => {
                        tracing::debug!("A new connection to PostgreSQL broke ({e}); trying again in {pause:?}");
                    }
                    acquired => return acquired,
                }
                tokio::time::sleep(pause).await;
            }
            self.pool.acquire().await
        };
        tokio::time::timeout(CONNECTION_TIMEOUT, tries).await.unwrap_or(Err(sqlx::Error::PoolTimedOut))
    }

    /// A transaction at `READ COMMITTED` on a pooled connection.
    async fn begin(&self, access: Access) -> Result<Tx, TxError> {
        let c = self.acquire().await?;
        let mut tx = Tx {
            c,
            now: None,
            notify: Vec::new(),
            changes: ChangeCollector::default(),
            retention: self.retention,
            lock_seed: self.lock_seed,
            stripes: BTreeSet::new(),
            open: true,
        };
        self.timed(async { Ok(sqlx::raw_sql(access.begin()).execute(&mut *tx.c).await?) }).await?;
        Ok(tx)
    }

    /// `work`, cut off after the socket timeout.
    async fn timed<T>(&self, work: impl Future<Output = Result<T, TxError>>) -> Result<T, TxError> {
        if self.socket_timeout.is_zero() {
            return work.await;
        }
        tokio::time::timeout(self.socket_timeout, work).await.unwrap_or(Err(TxError::TimedOut))
    }

    /// Ends `tx` as `outcome` asks: commit (sending the collected wake-ups and change hints with it) or roll back.
    async fn end<T>(&self, tx: &mut Tx, outcome: TxResult<T>) -> Result<T, TxError> {
        let (result, commit) = match outcome {
            Err(TxError::TimedOut) => return Err(TxError::TimedOut), // the connection is busy: it is closed instead
            Ok(Done::Commit(result)) => (Ok(result), true),
            Ok(Done::Rollback(result)) => (Ok(result), false),
            Err(e) => (Err(e), false),
        };
        #[cfg(test)]
        if commit {
            let between = self.rerun_next_commit.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(between) = between {
                sqlx::raw_sql("ROLLBACK").execute(&mut *tx.c).await?;
                tx.open = false;
                between.await;
                return Err(TxError::Again("a re-run of a test".into()));
            }
        }
        if commit {
            let mut payloads = std::mem::take(&mut tx.notify);
            payloads.extend(tx.changes.take().map(|batch| batch.encode()));
            if !payloads.is_empty() {
                sqlx::query("SELECT pg_notify($1, payload) FROM unnest($2::text[]) AS payload")
                    .bind(&self.channel)
                    .bind(&payloads)
                    .execute(&mut *tx.c)
                    .await?;
            }
            sqlx::raw_sql("COMMIT").execute(&mut *tx.c).await.map_err(commit_error)?;
        } else {
            sqlx::raw_sql("ROLLBACK").execute(&mut *tx.c).await?;
        }
        tx.open = false;
        result
    }

    /// Whether a failed attempt is re-run: PostgreSQL aborted it for a deadlock or serialization failure, and retries
    /// are left. Waits a little before the next attempt.
    async fn retry(&self, error: &TxError, attempt: &mut u32) -> bool {
        let transient = match error {
            TxError::Sql(e) => is_transient(e),
            TxError::Again(_) => true,
            TxError::Store(_) | TxError::TimedOut => false,
        };
        if !transient || *attempt >= TRANSACTION_RETRIES {
            return false;
        }
        *attempt += 1;
        tokio::time::sleep(Duration::from_millis(1 + support::random_below(5 * *attempt as u64))).await;
        true
    }

    /// Runs the statement `sweep` until nothing is left that is due for it, oldest first, at most
    /// [`support::SWEEP_PART`] outcomes in one transaction; returns how many it changed.
    async fn sweep(&self, sweep: &'static str) -> StoreResult<u64> {
        // Each part goes on from the time where the one before it ended: it does not read again the outcomes that were
        // kept, or the index entries of removed ones that no vacuum has cleaned up.
        let (mut from, mut swept) = (time::from_micros(0), 0);
        loop {
            let (part, last) = transaction!(self, Access::Write, |tx| -> (i64, Option<Timestamp>) {
                // Reads a part through its index, in order. With statistics from before the backlog the planner takes
                // the outcomes that are due for few, and reads and sorts all of them for every part.
                sqlx::raw_sql("SET LOCAL enable_sort = off").execute(&mut *tx.c).await?;
                let (cutoff, now) = (tx.cutoff().await?, tx.now().await?);
                commit(
                    sqlx::query_as(sweep)
                        .bind(cutoff)
                        .bind(now)
                        .bind(from)
                        .bind(support::SWEEP_PART as i64)
                        .fetch_one(&mut *tx.c)
                        .await?,
                )
            })?;
            swept += part as u64;
            match last {
                Some(last) if part == support::SWEEP_PART as i64 => from = last,
                _ => return Ok(swept),
            }
        }
    }

    // ---- type registry ----

    /// Registers `def`; `rule` decides when its name is registered already.
    async fn register_in(
        tx: &mut Tx,
        def: &TypeDef,
        rule: fn(TypeDef, &TypeDef) -> RegisterResult,
    ) -> Result<RegisterResult, TxError> {
        // The common case, every node re-registering its types at start, needs no write and no lock. Nor does a contract
        // that the rule refuses.
        if let Some(existing) = type_def_in(tx, &def.name).await? {
            let result = rule(existing, def);
            if !matches!(result, RegisterResult::Replaced { .. }) {
                return Ok(result);
            }
            types_turn(tx).await?;
            // The rule again, still without a lock that holds up creates: of nodes that start with one new contract, the
            // first registers it while the others wait for their turn.
            if let Some(existing) = type_def_in(tx, &def.name).await? {
                let result = rule(existing, def);
                if !matches!(result, RegisterResult::Replaced { .. }) {
                    return Ok(result);
                }
            }
            // The rule once more and a replace under the row's lock, so of two replaces the higher numbers end registered
            // (ADR 0100). READ COMMITTED: the lock reads the row as the last committed write left it.
            if let Some(existing) = lock_type(tx, &def.name).await? {
                let result = rule(existing, def);
                if let RegisterResult::Replaced { registered, .. } = &result {
                    sqlx::query(
                        "UPDATE actor_types SET contract = $2, contract_hash = $3, version = $4, base_version = $5
                         WHERE name = $1",
                    )
                    .bind(registered.name.as_str())
                    .bind(&registered.contract)
                    .bind(&registered.contract_hash)
                    .bind(version_column(registered.version)?)
                    .bind(version_column(registered.base_version)?)
                    .execute(&mut *tx.c)
                    .await?;
                }
                return Ok(result);
            }
        } else {
            // The primary key decides a race between nodes: the loser inserts nothing and reads the winner's row.
            let inserted = sqlx::query(
                "INSERT INTO actor_types (name, contract, contract_hash, version, base_version)
                 VALUES ($1, $2, $3, $4, $5) ON CONFLICT (name) DO NOTHING",
            )
            .bind(def.name.as_str())
            .bind(&def.contract)
            .bind(&def.contract_hash)
            .bind(version_column(def.version)?)
            .bind(version_column(def.base_version)?)
            .execute(&mut *tx.c)
            .await?;
            if inserted.rows_affected() == 1 {
                return Ok(RegisterResult::Registered(def.clone()));
            }
        }
        // Another registration or a removal came in between. In a new transaction, as an insert that lost still holds
        // its lock on the table, for which [`lock_type`] would wait in another.
        Err(TxError::Again(format!("The type {} changed while it was registered", def.name)))
    }
}

/// The statement of one part of a sweep (see [`PostgresStore::sweep`]): it changes the outcomes that are due and returns
/// how many and the time of the last one. Its parameters, all of which it names: cutoff, now, the time to go on from,
/// the limit. It skips the outcomes another transaction holds, so two nodes that sweep at once share the work and do
/// not wait for each other.
macro_rules! sweep {
    ($action:literal, due: $due:literal, oldest: $time:literal) => {
        concat!(
            "WITH part AS (SELECT message_id, ",
            $time,
            " AS at FROM outcomes WHERE ",
            $time,
            " >= $3 AND ",
            $due,
            " ORDER BY ",
            $time,
            " LIMIT $4 FOR UPDATE SKIP LOCKED),
             swept AS (",
            $action,
            " WHERE message_id = ANY (ARRAY(SELECT message_id FROM part)))
             SELECT count(*), max(at) FROM part"
        )
    };
}

const REMOVE_EXPIRED: &str = sweep!(
    "DELETE FROM outcomes",
    due: "finished_at <= $1 AND (visible_until IS NULL OR visible_until <= $2)",
    oldest: "finished_at"
);

pub(crate) const STRIP_HIDDEN: &str = sweep!(
    "UPDATE outcomes SET error = NULL, stripped = true,
         envelope = envelope || jsonb_build_object('payload', 'null'::jsonb, 'headers', '{}'::jsonb,
                                                   'correlationId', NULL, 'lastError', NULL)",
    due: "$1::timestamptz IS NOT NULL AND NOT stripped AND visible_until IS NOT NULL AND visible_until <= $2",
    oldest: "visible_until"
);

/// The names of `types` and, in the same order, the contract hash of each, for the claim's check of the registered
/// hash (ADR 0100).
fn names_and_hashes(types: &BTreeMap<TypeName, String>) -> (Vec<String>, Vec<String>) {
    types.iter().map(|(t, hash)| (t.as_str().to_owned(), hash.clone())).unzip()
}

/// A version or base version as its `integer` column; one above 2³¹−1 is refused.
fn version_column(value: u32) -> Result<i32, TxError> {
    i32::try_from(value).map_err(|_| invalid(format!("version {value} is above {}", i32::MAX)))
}

/// The sqlx connect options of the PostgreSQL URL `url`. The errors never repeat the URL or sqlx's own message about
/// it: either can hold a password.
fn connect_options(url: &str) -> StoreResult<PgConnectOptions> {
    let url = url.trim();
    if !url.starts_with("postgres://") && !url.starts_with("postgresql://") {
        return Err(StoreError::Invalid("Not a PostgreSQL URL: expected postgres://… or postgresql://…".into()));
    }
    PgConnectOptions::from_str(url).map_err(|_| {
        StoreError::Invalid(
            "Malformed PostgreSQL URL: expected postgres://user:password@host:port/database?parameters".into(),
        )
    })
}

// ---- transactions ----

/// One transaction: its connection, its clock reading, and the wake-ups and change hints to send at commit. A re-run
/// is a new `Tx`, so a failed attempt's hints never reach a later one.
struct Tx {
    c: PoolConnection<Postgres>,
    now: Option<Timestamp>,
    notify: Vec<String>,
    changes: ChangeCollector,
    retention: Duration,
    /// The store's [`PostgresStore::lock_seed`].
    lock_seed: u64,
    /// The stripes of sources whose advisory lock this transaction holds ([`source_stripe`]).
    stripes: BTreeSet<u64>,
    /// Set before sending BEGIN and cleared only after a successful COMMIT or ROLLBACK.
    open: bool,
}

impl Drop for Tx {
    fn drop(&mut self) {
        // Cancellation can interrupt even BEGIN or COMMIT. Never pool a connection that may be inside a transaction.
        if self.open {
            self.c.close_on_drop();
        }
    }
}

impl Tx {
    /// Store time for this transaction: `clock_timestamp()`, read on first call and fixed afterwards. Writers call it
    /// after taking their row locks.
    async fn now(&mut self) -> Result<Timestamp, TxError> {
        if let Some(now) = self.now {
            return Ok(now);
        }
        let now: Timestamp = sqlx::query_scalar("SELECT clock_timestamp()").fetch_one(&mut *self.c).await?;
        let now = time::truncate(now);
        self.now = Some(now);
        Ok(now)
    }

    /// [`Self::now`] of a claim, and in the same round trip the shared side of [`claims_lock`]. A statement of its own
    /// before the one that reads the pauses of the types: that one has a snapshot from after the lock. The clock is read
    /// with the lock held.
    async fn now_of_claim(&mut self) -> Result<Timestamp, TxError> {
        let (high, low) = claims_lock(self.lock_seed);
        let now: Timestamp = sqlx::query_scalar(
            "WITH held AS MATERIALIZED (SELECT pg_advisory_xact_lock_shared($1, $2)) SELECT clock_timestamp() FROM held",
        )
        .bind(high)
        .bind(low)
        .fetch_one(&mut *self.c)
        .await?;
        let now = time::truncate(now);
        self.now = Some(now);
        Ok(now)
    }

    /// Takes the transaction's advisory lock on the projection `name` (ADR 0102): shared or exclusive.
    async fn lock_name(&mut self, name: &str, shared: bool) -> Result<(), TxError> {
        let sql = if shared { "SELECT pg_advisory_xact_lock_shared($1)" } else { "SELECT pg_advisory_xact_lock($1)" };
        sqlx::query(sql).bind(projection_lock(self.lock_seed, LockKind::Name, name)).execute(&mut *self.c).await?;
        Ok(())
    }

    /// Takes the exclusive advisory locks of the stripes of `sources` that the transaction does not hold yet, in
    /// ascending order, in one statement: at most [`STRIPES`] locks, however many the sources (ADR 0102). A transaction
    /// that removes actors in several steps takes the stripes of all of them first, so it never takes a lower stripe
    /// after a higher one.
    async fn lock_sources<S: AsRef<str>>(&mut self, sources: &[S]) -> Result<(), TxError> {
        let stripes: BTreeSet<u64> = sources.iter().map(|s| source_stripe(s.as_ref())).collect();
        let keys: Vec<i64> = stripes
            .iter()
            .filter(|stripe| !self.stripes.contains(stripe))
            .map(|stripe| projection_lock(self.lock_seed, LockKind::Source, &stripe.to_string()))
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        sqlx::query("SELECT pg_advisory_xact_lock(k) FROM unnest($1::bigint[]) WITH ORDINALITY AS t(k, n) ORDER BY n")
            .bind(&keys)
            .execute(&mut *self.c)
            .await?;
        self.stripes.extend(stripes);
        Ok(())
    }

    /// Removes the projection data of the actors at `sources` (ADR 0102): takes their stripes' exclusive advisory
    /// locks, so a write of their rows in progress ends first or sees the removal; then deletes their rows and then
    /// their handled snapshots, the order of a completion.
    async fn remove_projection_data(&mut self, sources: &[String]) -> Result<(), TxError> {
        if sources.is_empty() {
            return Ok(());
        }
        self.lock_sources(sources).await?;
        sqlx::query("DELETE FROM projection_rows WHERE source = ANY ($1)").bind(sources).execute(&mut *self.c).await?;
        sqlx::query("DELETE FROM projection_sources WHERE source = ANY ($1)")
            .bind(sources)
            .execute(&mut *self.c)
            .await?;
        Ok(())
    }

    /// Makes every later statement of the transaction read the snapshot of the first one. Called before any other
    /// statement; PostgreSQL refuses it after one.
    async fn one_snapshot(&mut self) -> Result<(), TxError> {
        sqlx::raw_sql("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ").execute(&mut *self.c).await?;
        Ok(())
    }

    /// Ends the planning with values of [`Access::Listing`] for the rest of the transaction, before a listing reads many
    /// rows by their key, one by one.
    async fn keep_plans(&mut self) -> Result<(), TxError> {
        sqlx::raw_sql("SET LOCAL plan_cache_mode TO DEFAULT").execute(&mut *self.c).await?;
        Ok(())
    }

    /// Retention cutoff: outcomes that finished at or before it are expired.
    async fn cutoff(&mut self) -> Result<Timestamp, TxError> {
        Ok(time::sub(self.now().await?, self.retention))
    }

    /// Sends a wake-up for the type `type_name` when the transaction commits.
    fn notify(&mut self, type_name: String) {
        if !self.notify.contains(&type_name) {
            self.notify.push(type_name);
        }
    }

    /// Reports the instance at `addr` to the change feed when the transaction commits; an address that does not parse
    /// (a corrupt row) turns the transaction's hints into a resync.
    fn changed(&mut self, addr: &str) {
        match ActorAddress::parse(addr) {
            Ok(address) => self.changes.add(&address),
            Err(_) => self.changes.overflow(),
        }
    }
}

/// How many advisory locks the sources of projections share: a source's lock is that of its stripe, so a removal of
/// any number of actors takes at most this many (ADR 0102).
const STRIPES: u64 = 256;

/// The stripe of the source actor at `source`: the FNV-1a hash of its address modulo [`STRIPES`]. It must not change.
fn source_stripe(source: &str) -> u64 {
    fnv64(0xcbf2_9ce4_8422_2325, source.as_bytes()) % STRIPES
}

/// What an advisory lock of projections is on: a projection's name, or a stripe of source actors (its number).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LockKind {
    Name,
    Source,
}

/// The 64-bit FNV-1a hash of `bytes`, continued from `hash`.
fn fnv64(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |h, byte| (h ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The start of the keys of the advisory locks of projections in `schema`: the hash of the schema name and a NUL.
fn lock_seed(schema: &str) -> u64 {
    fnv64(fnv64(0xcbf2_9ce4_8422_2325, schema.as_bytes()), &[0])
}

/// The key of the advisory lock of projections on `value` of `kind`, from the schema's `seed`: a hash of the schema,
/// the kind and the value, whose lowest bit is the kind's, so a name and a source never share a key. It must not
/// change, so that nodes of different versions lock alike.
fn projection_lock(seed: u64, kind: LockKind, value: &str) -> i64 {
    let (tag, bit) = match kind {
        LockKind::Name => (b"name", 0),
        LockKind::Source => (b"srce", 1),
    };
    let hash = fnv64(fnv64(fnv64(seed, tag), &[0]), value.as_bytes());
    ((hash & !1) | bit) as i64
}

/// The SQLSTATE of a statement that waited for a lock longer than `lock_timeout`.
const LOCK_TIMED_OUT: &str = "55P03";

/// The SQLSTATE of a statement that took longer than `statement_timeout`.
const STATEMENT_TIMED_OUT: &str = "57014";

/// The result of a statement with a time limit, or `None` when it ran out.
fn in_time<T>(result: Result<T, sqlx::Error>) -> Result<Option<T>, TxError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if matches!(sql_state(&e).as_deref(), Some(LOCK_TIMED_OUT | STATEMENT_TIMED_OUT)) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// How long the pause of a type waits for the claims under way. New claims wait behind it for as long, so a claim that
/// hangs, of a node that froze in it, holds up the others no longer than this.
const CLAIMS_UNDER_WAY: Duration = Duration::from_secs(5);

/// The key of the advisory lock that every claim holds shared until it ends, and that the pause of a type takes
/// exclusive once to wait for the claims that may not have seen it (ADR 0140): one per schema. It has two parts, a key
/// space of its own in PostgreSQL, so it is never that of a projection or of the migrations. A claim takes it before any
/// other lock, and a pause holds no other lock with it. It must not change, so that nodes of different versions lock
/// alike.
fn claims_lock(seed: u64) -> (i32, i32) {
    let hash = fnv64(seed, b"claims");
    ((hash >> 32) as i32, hash as i32)
}

/// The key of the advisory lock under which replaces and removals of types take turns ([`types_turn`]): one per schema, in
/// the key space of [`claims_lock`]. It must not change either.
fn types_lock(seed: u64) -> (i32, i32) {
    let hash = fnv64(seed, b"types");
    ((hash >> 32) as i32, hash as i32)
}

/// Whether a version of projection `name` above `version` is complete.
async fn projection_superseded(tx: &mut Tx, name: &str, version: u32) -> Result<bool, TxError> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM projections WHERE name = $1 AND version > $2 AND complete)")
        .bind(name)
        .bind(i64::from(version))
        .fetch_one(&mut *tx.c)
        .await?)
}

/// The error of a `COMMIT`: a full notification queue (SQLSTATE `54000`, raised at commit) is an unavailable store,
/// not refused data as other class-`54` errors of a statement are.
fn commit_error(e: sqlx::Error) -> TxError {
    if sql_state(&e).as_deref() == Some("54000") {
        return TxError::Store(StoreError::Unavailable(Box::new(e)));
    }
    TxError::Sql(e)
}

/// How a transaction ends: committed, or rolled back while still returning a result.
enum Done<T> {
    Commit(T),
    Rollback(T),
}

/// An error inside a transaction: from the database (maybe transient), or decided by the store.
enum TxError {
    Sql(sqlx::Error),
    Store(StoreError),
    /// The socket timeout elapsed.
    TimedOut,
    /// The transaction must run again, as after a deadlock: it found a write of another that came in between.
    Again(String),
}

impl TxError {
    fn into_store_error(self, socket_timeout: Duration) -> StoreError {
        match self {
            TxError::Sql(e) => map_error(e),
            TxError::Store(e) => e,
            TxError::Again(why) => {
                StoreError::unavailable(format!("{why}; the transaction ran {} times", TRANSACTION_RETRIES + 1))
            }
            TxError::TimedOut => StoreError::unavailable(format!(
                "A transaction took longer than the socket timeout of {socket_timeout:?}"
            )),
        }
    }
}

impl From<sqlx::Error> for TxError {
    fn from(e: sqlx::Error) -> Self {
        TxError::Sql(e)
    }
}

impl From<StoreError> for TxError {
    fn from(e: StoreError) -> Self {
        TxError::Store(e)
    }
}

type TxResult<T> = Result<Done<T>, TxError>;

fn invalid(message: impl Into<String>) -> TxError {
    TxError::Store(StoreError::Invalid(message.into()))
}

fn corrupt(message: impl Into<String>) -> TxError {
    TxError::Store(StoreError::Corrupt(message.into()))
}

/// `instant` as a lower bound PostgreSQL can hold: `timestamptz` starts in 4713 BC, so earlier instants (such as
/// `DateTime::MIN_UTC` for "since ever") become 0001-01-01, before which no store time lies.
pub(super) fn lower_bound(instant: Timestamp) -> Timestamp {
    const EARLIEST: Timestamp = match chrono::DateTime::from_timestamp(-62_135_596_800, 0) {
        Some(t) => t,
        None => panic!("0001-01-01 is representable"),
    };
    instant.max(EARLIEST)
}

/// An exclusive upper bound for strings starting with `prefix` under the `"C"` collation, so prefix filters can use a
/// B-tree range. Exact for canonical addresses, which are ASCII; `starts_with` keeps the filter exact anyway.
pub(super) fn upper_bound(prefix: &str) -> String {
    format!("{prefix}{}", char::MAX)
}

/// Adds the conditions of `filter` to `q`, a statement over `projection_rows`; each filter field through the GIN index
/// `projection_rows_filters` when the planner wants it.
fn push_rows_filter(q: &mut QueryBuilder<Postgres>, filter: &RowsFilter) {
    let of = |field: &str, value: &str| serde_json::json!({ field: value });
    for (field, values) in &filter.fields {
        // One value has a form of its own: the planner knows more of it than of an array.
        match values.first() {
            Some(value) if values.len() == 1 => q.push(" AND filters @> ").push_bind(of(field, value)),
            _ => {
                let values: Vec<Value> = values.iter().map(|value| of(field, value)).collect();
                q.push(" AND filters @> ANY (").push_bind(values).push(")")
            }
        };
    }
    let prefix = filter.prefix.as_str();
    if !prefix.is_empty() {
        q.push(" AND source >= ").push_bind(prefix.to_owned());
        q.push(" AND source < ").push_bind(upper_bound(prefix));
        q.push(" AND starts_with(source, ").push_bind(prefix.to_owned()).push(")");
    }
    if let Some(min) = filter.min_ord {
        q.push(" AND ord >= ").push_bind(min);
    }
    if let Some(max) = filter.max_ord {
        q.push(" AND ord <= ").push_bind(max);
    }
    if filter.reads_actors() {
        q.push(" AND EXISTS (SELECT 1 FROM actors a WHERE a.address = projection_rows.source");
        if !filter.labels.is_empty() {
            q.push(" AND a.labels @> ").push_bind(labels_json(&filter.labels));
        }
        if let Some(parent) = &filter.parent {
            q.push(" AND a.parent = ").push_bind(parent.to_string());
        }
        q.push(")");
    }
}

/// Starts a statement over the rows of `version` of projection `name`, up to the conditions: it selects `outer` from
/// the version's record and `inner` from its rows. One statement, so the record and the rows are of one snapshot: a
/// version without a record gives no row at all, one with a record and no matching rows one row of nulls.
fn rows_query(name: &str, version: u32, outer: &str, inner: impl FnOnce(&mut QueryBuilder<Postgres>)) -> RowsStatement {
    let mut q = QueryBuilder::new(format!("SELECT {outer} FROM projections p LEFT JOIN LATERAL (SELECT "));
    inner(&mut q);
    q.push(" FROM projection_rows WHERE name = ").push_bind(name.to_owned());
    q.push(" AND version = ").push_bind(i64::from(version));
    RowsStatement { q, name: name.to_owned(), version }
}

/// A statement that [`rows_query`] started.
struct RowsStatement {
    q: QueryBuilder<Postgres>,
    name: String,
    version: u32,
}

impl RowsStatement {
    /// The whole statement, for at most `limit` of the inner rows.
    fn limit(self, limit: usize) -> QueryBuilder<Postgres> {
        let Self { mut q, name, version } = self;
        q.push(" LIMIT ").push_bind(limit as i64).push(") r ON true WHERE p.name = ").push_bind(name);
        q.push(" AND p.version = ").push_bind(i64::from(version));
        q
    }
}

/// The statement of [`Backend::read_rows`]: a page after `after`, with one row more than `limit`. A first page has no
/// cursor condition: one behind `$4 IS NULL OR` is no index condition under a generic plan, and a later page would
/// filter from the start.
fn read_rows_query(
    name: &str,
    version: u32,
    filter: &RowsFilter,
    descending: bool,
    after: Option<(i64, String, String)>,
    limit: usize,
) -> QueryBuilder<Postgres> {
    let mut statement = rows_query(name, version, "r.source, r.key, r.ord, r.row", |q| {
        q.push("source, key, ord, row");
    });
    let q = &mut statement.q;
    push_rows_filter(q, filter);
    let (direction, past) = if descending { (" DESC", "<") } else { ("", ">") };
    if let Some((ord, source, key)) = after {
        q.push(format!(" AND (ord, source, key) {past} (")).push_bind(ord);
        q.push(", ").push_bind(source).push(", ").push_bind(key).push(")");
    }
    q.push(format!(" ORDER BY ord{direction}, source{direction}, key{direction}"));
    statement.limit(limit + 1)
}

/// The statement of [`Backend::count_rows`], with one group more than the most a count has: the values of the fields of
/// `by` as an array, and the count.
fn count_rows_query(name: &str, version: u32, filter: &RowsFilter, by: &[&str]) -> QueryBuilder<Postgres> {
    let mut statement = rows_query(name, version, "r.v, r.n", |q| {
        q.push("ARRAY[");
        let mut fields = q.separated(", ");
        for field in by {
            fields.push("filters ->> ").push_bind_unseparated((*field).to_owned()).push_unseparated("::text");
        }
        q.push("]::text[] AS v, count(*) AS n");
    });
    push_rows_filter(&mut statement.q, filter);
    statement.q.push(" GROUP BY 1");
    statement.limit(projection::MAX_GROUPS + 1)
}

// ---- SQL fragments ----
// `VISIBLE`: the outcome row is visible to reads (parameters: cutoff, now).
// `RETAINED`: the outcome row is within the dedup window or still visible (parameters: cutoff, now).

macro_rules! visible {
    ($cutoff:literal, $now:literal) => {
        concat!(
            "(CASE WHEN visible_until IS NULL THEN finished_at > $",
            $cutoff,
            " ELSE visible_until > $",
            $now,
            " END)"
        )
    };
}

macro_rules! retained {
    ($cutoff:literal, $now:literal) => {
        concat!("(finished_at > $", $cutoff, " OR visible_until > $", $now, ")")
    };
}

// `MESSAGE_COLUMNS`: the columns of `messages` that [`message`] reads, each after the table prefix (`""` or `"m."`).
// `OUTCOME_COLUMNS`: the columns of `outcomes` that [`outcome`] reads. Statements name their columns and never read
// with `*`, so a statement that a connection has prepared keeps working when a migration adds a column (ADR 0025).

macro_rules! message_columns {
    () => {
        message_columns!("")
    };
    ($p:literal) => {
        concat!(
            $p,
            "id, ",
            $p,
            "actor_address, ",
            $p,
            "seq, ",
            $p,
            "type, ",
            $p,
            "payload, ",
            $p,
            "sender, ",
            $p,
            "correlation_id, ",
            $p,
            "headers, ",
            $p,
            "deliver_at, ",
            $p,
            "attempt, ",
            $p,
            "failures, ",
            $p,
            "lost_claims, ",
            $p,
            "last_error, ",
            $p,
            "retry_policy, ",
            $p,
            "caused_by, ",
            $p,
            "retention_policy, ",
            $p,
            "notification"
        )
    };
}

macro_rules! outcome_columns {
    () => {
        "message_id, actor_address, status, error, finished_at, envelope, retried_by, dismissed_at, node, started_at"
    };
}

pub(super) const MESSAGE_COLUMNS: &str = message_columns!();
pub(super) const OUTCOME_COLUMNS: &str = outcome_columns!();

// ---- mapping ----

fn address(text: String) -> Result<ActorAddress, TxError> {
    ActorAddress::parse(&text).map_err(|e| corrupt(format!("stored address '{text}' is invalid: {e}")))
}

fn type_name(text: String) -> Result<TypeName, TxError> {
    TypeName::parse(&text).map_err(|e| corrupt(format!("stored type name '{text}' is invalid: {e}")))
}

fn message_id(text: String) -> Result<MessageId, TxError> {
    MessageId::new(text).map_err(|e| corrupt(e.to_string()))
}

fn type_def(row: &PgRow) -> Result<TypeDef, TxError> {
    let number = |column: &str| -> Result<u32, TxError> {
        let value: i32 = row.try_get(column)?;
        u32::try_from(value).map_err(|_| corrupt(format!("type {column} out of range: {value}")))
    };
    Ok(TypeDef {
        name: type_name(row.try_get("name")?)?,
        contract: row.try_get("contract")?,
        contract_hash: row.try_get("contract_hash")?,
        version: number("version")?,
        base_version: number("base_version")?,
    })
}

fn message(row: &PgRow) -> Result<Message, TxError> {
    let id: String = row.try_get("id")?;
    let source = format!("message {id}");
    Ok(Message {
        to: address(row.try_get("actor_address")?)?,
        from: row.try_get::<Option<String>, _>("sender")?.map(address).transpose()?,
        message_type: row.try_get("type")?,
        payload: row.try_get("payload")?,
        deliver_at: row.try_get("deliver_at")?,
        correlation_id: row.try_get("correlation_id")?,
        headers: support::headers_from_json(&row.try_get::<Value, _>("headers")?)?,
        seq: row.try_get("seq")?,
        attempt: row.try_get::<i32, _>("attempt")? as u32,
        failures: row.try_get::<i32, _>("failures")? as u32,
        lost_claims: row.try_get::<i32, _>("lost_claims")? as u32,
        last_error: row.try_get("last_error")?,
        notification: row.try_get("notification")?,
        // Tolerant: a policy this version cannot decode must not break claims; it reads as no policy.
        retry: row.try_get::<Option<Value>, _>("retry_policy")?.and_then(|v| RetryPolicy::from_stored(&v, &source)),
        caused_by: row.try_get::<Option<String>, _>("caused_by")?.map(message_id).transpose()?,
        retention: row
            .try_get::<Option<Value>, _>("retention_policy")?
            .and_then(|v| Retention::from_stored(&v, &source)),
        id: message_id(id)?,
    })
}

fn outcome_status(text: &str) -> Result<OutcomeStatus, TxError> {
    OutcomeStatus::from_wire_name(text).ok_or_else(|| corrupt(format!("unknown outcome status '{text}'")))
}

fn outcome(row: &PgRow) -> Result<OutcomeRecord, TxError> {
    Ok(OutcomeRecord {
        message_id: message_id(row.try_get("message_id")?)?,
        actor: address(row.try_get("actor_address")?)?,
        status: outcome_status(row.try_get("status")?)?,
        error: row.try_get("error")?,
        finished_at: row.try_get("finished_at")?,
        envelope: support::envelope_from_json(&row.try_get::<Value, _>("envelope")?)?,
        retried_by: row.try_get::<Option<String>, _>("retried_by")?.map(message_id).transpose()?,
        dismissed_at: row.try_get("dismissed_at")?,
        node: row.try_get::<Option<String>, _>("node")?.map(node_id).transpose()?,
        started_at: row.try_get("started_at")?,
    })
}

/// The columns of an actor snapshot, which [`actor_record`] decodes.
macro_rules! actor_columns {
    () => {
        "address, type, state, version, created_at, paused, parent, pinned_to, labels, last_turn_at"
    };
}

fn actor_record(row: &PgRow) -> Result<ActorRecord, TxError> {
    Ok(ActorRecord {
        address: address(row.try_get("address")?)?,
        state: row.try_get("state")?,
        version: row.try_get("version")?,
        created_at: row.try_get("created_at")?,
        paused: row.try_get("paused")?,
        parent: row.try_get::<Option<String>, _>("parent")?.map(address).transpose()?,
        pinned_to: row.try_get::<Option<String>, _>("pinned_to")?.map(node_id).transpose()?,
        labels: labels(row.try_get("labels")?)?,
        last_turn_at: row.try_get("last_turn_at")?,
    })
}

/// The life of an actor's row, whose columns are `life` and `created_at`.
fn life_of(row: &PgRow) -> Result<Life, TxError> {
    Ok(Life { id: row.try_get("life")?, created_at: row.try_get("created_at")? })
}

/// The stored labels of an actor (ADR 0098), an object of name to value.
fn labels(value: Value) -> Result<BTreeMap<String, String>, TxError> {
    serde_json::from_value(value).map_err(|e| corrupt(format!("labels are not an object of strings: {e}")))
}

/// `labels` as the `labels` column holds them.
fn labels_json(labels: &BTreeMap<String, String>) -> Value {
    serde_json::to_value(labels).expect("a map of strings is JSON")
}

fn node_id(text: String) -> Result<NodeId, TxError> {
    NodeId::new(text).map_err(|e| corrupt(e.to_string()))
}

fn node_record(row: &PgRow) -> Result<NodeRecord, TxError> {
    Ok(NodeRecord {
        id: node_id(row.try_get("id")?)?,
        hosted: support::hosted_from_json(&row.try_get::<Value, _>("hosted")?)?,
        started_at: row.try_get("started_at")?,
        last_seen: row.try_get("last_seen")?,
        hostname: row.try_get("hostname")?,
        cicada_version: row.try_get("cicada_version")?,
        label: row.try_get("label")?,
        settings: row.try_get::<Option<Value>, _>("settings")?.and_then(support::node_settings_from_json),
    })
}

fn worker_record(row: &PgRow) -> Result<WorkerRecord, TxError> {
    Ok(WorkerRecord {
        id: node_id(row.try_get("id")?)?,
        hosted: support::hosted_from_json(&row.try_get::<Value, _>("hosted")?)?,
        first_seen: row.try_get("first_seen")?,
        last_seen: row.try_get("last_seen")?,
        about: row.try_get::<Option<Value>, _>("about")?.and_then(support::worker_about_from_json),
    })
}

/// A row of the columns of [`RUNNING_TURN`].
fn running_turn(row: &PgRow) -> Result<RunningTurn, TxError> {
    Ok(RunningTurn {
        actor: address(row.try_get("address")?)?,
        message_id: message_id(row.try_get("lease_message")?)?,
        node: node_id(row.try_get("lease_owner")?)?,
        lease_until: row.try_get("lease_until")?,
        started_at: row.try_get("claimed_at")?,
        cancel_requested: row.try_get("cancel_requested")?,
    })
}

// ---- statements shared by several operations ----

/// The columns of a running turn; `cancel_requested` is true only for the current epoch.
const RUNNING_TURN: &str = "address, lease_message, lease_owner, lease_until, claimed_at,
    cancel_epoch IS NOT DISTINCT FROM epoch AS cancel_requested";

/// The registration of `name`.
async fn type_def_in(tx: &mut Tx, name: &TypeName) -> Result<Option<TypeDef>, TxError> {
    let row =
        sqlx::query("SELECT name, contract, contract_hash, version, base_version FROM actor_types WHERE name = $1")
            .bind(name.as_str())
            .fetch_optional(&mut *tx.c)
            .await?;
    row.as_ref().map(type_def).transpose()
}

/// How long a replace or a removal of a type holds up new creates at a time, while it waits for those under way.
const HOLDS_CREATES: Duration = Duration::from_secs(1);

/// How long it lets creates go on after that, before it holds them up again.
const LETS_CREATES_GO: Duration = Duration::from_secs(3);

/// How long the session of a replace or a removal may be silent between two statements before the server ends it. A node
/// that froze, or was cut off, holds the locks of [`lock_type`] no longer than this.
const SILENT_WITH_LOCKS: Duration = Duration::from_secs(5);

/// Waits until this is the only transaction that replaces or removes a type, and keeps it so until it ends. Before
/// [`lock_type`]: else several nodes that start would hold up the creates one after the other. A shorter limit on
/// silence than [`SILENT_WITH_LOCKS`] that the host has set stays.
async fn types_turn(tx: &mut Tx) -> Result<(), TxError> {
    let silent = "idle_in_transaction_session_timeout";
    sqlx::query(
        "SELECT set_config(name, $2, true) FROM pg_settings
         WHERE name = $1 AND setting::bigint NOT BETWEEN 1 AND $2::bigint",
    )
    .bind(silent)
    .bind(SILENT_WITH_LOCKS.as_millis().to_string())
    .execute(&mut *tx.c)
    .await?;
    let (high, low) = types_lock(tx.lock_seed);
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)").bind(high).bind(low).execute(&mut *tx.c).await?;
    Ok(())
}

/// The registration of `name`, with its row locked for a replace or a removal, in a [`types_turn`]: no create of the type is under way, and
/// a later one waits and then reads the row as this transaction leaves it.
///
/// Creates share the lock of the row, and one that comes later passes a writer that waits for it, so under a steady
/// stream of them the row alone is never free. The lock of a table has a queue: `EXCLUSIVE` conflicts with the
/// `ROW SHARE` that every `FOR KEY SHARE` takes on the table, so creates that come later, of any type, wait behind this
/// one until those under way have ended. Plain reads, such as those of a claim, go on.
///
/// A create under way can take long, or hang with its node. So this waits for the table for [`HOLDS_CREATES`], then for
/// the row alone for [`LETS_CREATES_GO`], and so on until it has one of them or the socket timeout ends it.
async fn lock_type(tx: &mut Tx, name: &TypeName) -> Result<Option<TypeDef>, TxError> {
    let table = format!(
        "SAVEPOINT creates; SET LOCAL lock_timeout = {}; LOCK TABLE actor_types IN EXCLUSIVE MODE",
        HOLDS_CREATES.as_millis()
    );
    // The limit of the whole statement: `lock_timeout` starts again for each create that the row's lock waits for.
    let row_alone =
        format!("ROLLBACK TO SAVEPOINT creates; SET LOCAL statement_timeout = {}", LETS_CREATES_GO.as_millis());
    loop {
        if in_time(sqlx::raw_sql(AssertSqlSafe(table.as_str())).execute(&mut *tx.c).await)?.is_none() {
            sqlx::raw_sql(AssertSqlSafe(row_alone.as_str())).execute(&mut *tx.c).await?;
        }
        // `FOR UPDATE`, as the update of a replace by itself does not conflict with `FOR KEY SHARE`: when the table is not
        // locked, a create would read the old contract beside it.
        let row = sqlx::query(
            "SELECT name, contract, contract_hash, version, base_version FROM actor_types WHERE name = $1 FOR UPDATE",
        )
        .bind(name.as_str())
        .fetch_optional(&mut *tx.c)
        .await;
        if let Some(row) = in_time(row)? {
            sqlx::raw_sql("SET LOCAL statement_timeout TO DEFAULT").execute(&mut *tx.c).await?;
            return row.as_ref().map(type_def).transpose();
        }
        sqlx::raw_sql("ROLLBACK TO SAVEPOINT creates; RELEASE SAVEPOINT creates").execute(&mut *tx.c).await?;
    }
}

async fn list_types_in(tx: &mut Tx) -> Result<Vec<TypeDef>, TxError> {
    let rows =
        sqlx::query("SELECT name, contract, contract_hash, version, base_version FROM actor_types ORDER BY name")
            .fetch_all(&mut *tx.c)
            .await?;
    rows.iter().map(type_def).collect()
}

async fn get_in(tx: &mut Tx, address: &str) -> Result<Option<ActorRecord>, TxError> {
    let row = sqlx::query(concat!("SELECT ", actor_columns!(), " FROM actors WHERE address = $1"))
        .bind(address)
        .fetch_optional(&mut *tx.c)
        .await?;
    row.as_ref().map(actor_record).transpose()
}

/// The page of the instances that pass `filter`, in URI order, after `cursor` when it lies at or past the prefix (which
/// is compared literally): the `columns` of at most `limit + 1` of them.
fn actors_page(
    columns: &str,
    filter: &ActorFilter,
    cursor: Option<&PageCursor>,
    limit: usize,
) -> QueryBuilder<Postgres> {
    let prefix = filter.prefix.as_str();
    let (lower_bound, op) = match cursor {
        Some(c) if c.0.as_str() >= prefix => (c.0.as_str(), ">"),
        _ => (prefix, ">="),
    };
    let mut q = QueryBuilder::new(format!("SELECT {columns} FROM actors WHERE address {op} "));
    q.push_bind(lower_bound.to_owned()).push(" AND address < ").push_bind(upper_bound(prefix));
    q.push(" AND starts_with(address, ").push_bind(prefix.to_owned()).push(")");
    // The labels as one object that the row's must contain, through the GIN index of migration 12; only with labels.
    if !filter.labels.is_empty() {
        q.push(" AND labels @> ").push_bind(labels_json(&filter.labels));
    }
    // A literal, as the planner cannot prove a parameter for the partial index `actors_paused`.
    match filter.paused {
        Some(true) => q.push(" AND paused"),
        Some(false) => q.push(" AND NOT paused"),
        None => &mut q,
    };
    q.push(" ORDER BY address LIMIT ").push_bind(limit as i64 + 1);
    q
}

/// Locks the instance's row for the rest of the transaction and returns its type, or `None` when absent.
async fn lock_actor(tx: &mut Tx, addr: &str) -> Result<Option<String>, TxError> {
    Ok(sqlx::query_scalar("SELECT type FROM actors WHERE address = $1 FOR UPDATE")
        .bind(addr)
        .fetch_optional(&mut *tx.c)
        .await?)
}

/// The state in which a message creates an instance of the type `name`, when it has one (ADR 0118). Holds the type's
/// registration in place until this transaction ends, as [`create_in`] does.
async fn first_state(tx: &mut Tx, name: &str) -> Result<Option<Value>, TxError> {
    let contract: Option<Value> = sqlx::query_scalar("SELECT contract FROM actor_types WHERE name = $1 FOR KEY SHARE")
        .bind(name)
        .fetch_optional(&mut *tx.c)
        .await?;
    Ok(contract.as_ref().and_then(support::first_state).cloned())
}

/// Locks the row of a message's target for the rest of the transaction and returns its type. An absent instance is
/// created first when its type has a first state, else this is `None`. Two transactions that create one instance take
/// turns: the second finds the row of the first. Runs before the transaction reads its clock; one that accepts no
/// message afterwards must roll back.
async fn lock_target(tx: &mut Tx, to: &ActorAddress) -> Result<Option<String>, TxError> {
    if let Some(t) = lock_actor(tx, to.as_str()).await? {
        return Ok(Some(t));
    }
    let Some(state) = first_state(tx, to.type_name().as_str()).await? else { return Ok(None) };
    let create = support::create_of_send(to, state);
    Ok(Some(create_and_lock(tx, &create, None, &create.labels).await?.0))
}

async fn create_in(
    tx: &mut Tx,
    address: &ActorAddress,
    state: &Value,
    pinned_to: Option<&NodeId>,
    labels: &BTreeMap<String, String>,
) -> Result<CreateResult, TxError> {
    // Holds the type's registration in place until this transaction ends, so that `remove_type` either sees the new
    // instance or runs before this create (then the registration is gone and this create is refused). `FOR KEY SHARE`
    // holds off the `FOR UPDATE` of a removal and of a registration, and not the pause of the type (ADR 0140).
    let registered: Option<i32> = sqlx::query_scalar("SELECT 1 FROM actor_types WHERE name = $1 FOR KEY SHARE")
        .bind(address.type_name().as_str())
        .fetch_optional(&mut *tx.c)
        .await?;
    if registered.is_none() {
        return Ok(CreateResult::NoSuchType);
    }
    loop {
        let now = tx.now().await?;
        let inserted = sqlx::query(
            "INSERT INTO actors (address, type, state, pinned_to, labels, created_at) VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (address) DO NOTHING",
        )
        .bind(address.as_str())
        .bind(address.type_name().as_str())
        .bind(state)
        .bind(pinned_to.map(NodeId::as_str))
        .bind(labels_json(labels))
        .bind(now)
        .execute(&mut *tx.c)
        .await?;
        if inserted.rows_affected() == 1 {
            tx.changes.add(address);
            return Ok(CreateResult::Created);
        }
        // The conflicting row is committed now (READ COMMITTED: the next statement sees it) unless it was deleted again
        // in the meantime; then try again.
        if let Some(existing) = get_in(tx, address.as_str()).await? {
            return Ok(CreateResult::Exists(existing));
        }
    }
}

/// Creates `create`'s instance with `parent` and `labels` unless it exists (idempotent) and locks its row; returns its
/// type, its parent, and whether the row is this transaction's own. Runs before the transaction reads its clock, so
/// `created_at` is taken from `clock_timestamp()` directly.
async fn create_and_lock(
    tx: &mut Tx,
    create: &ActorCreate,
    parent: Option<&str>,
    labels: &BTreeMap<String, String>,
) -> Result<(String, Option<String>, bool), TxError> {
    loop {
        let inserted = sqlx::query(
            "INSERT INTO actors (address, type, state, parent, pinned_to, labels, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, clock_timestamp()) ON CONFLICT (address) DO NOTHING",
        )
        .bind(create.address.as_str())
        .bind(create.address.type_name().as_str())
        .bind(&create.state)
        .bind(parent)
        .bind(create.pinned_to.as_ref().map(NodeId::as_str))
        .bind(labels_json(labels))
        .execute(&mut *tx.c)
        .await?
        .rows_affected()
            == 1;
        // Our own row, or the conflicting one once its transaction committed; absent only if it was deleted again.
        let row: Option<(String, Option<String>)> =
            sqlx::query_as("SELECT type, parent FROM actors WHERE address = $1 FOR UPDATE")
                .bind(create.address.as_str())
                .fetch_optional(&mut *tx.c)
                .await?;
        if let Some((t, parent)) = row {
            if inserted {
                tx.changes.add(&create.address);
            }
            return Ok((t, parent, inserted));
        }
    }
}

/// Locks the descendants of `root`, whose row the caller has locked, level by level (see the type's docs), and returns
/// `root` and every descendant in address order. A level leaves out the rows locked already, so the walk ends on
/// parent links that form a cycle.
async fn lock_tree(tx: &mut Tx, root: &str) -> Result<Vec<String>, TxError> {
    let mut locked = vec![root.to_owned()];
    let mut level = locked.clone();
    while !level.is_empty() {
        level = sqlx::query_scalar(
            "SELECT address FROM actors WHERE parent = ANY ($1) AND address <> ALL ($2) ORDER BY address FOR UPDATE",
        )
        .bind(&level)
        .bind(&locked)
        .fetch_all(&mut *tx.c)
        .await?;
        locked.extend(level.iter().cloned());
    }
    locked.sort_unstable();
    Ok(locked)
}

/// How many actors one statement of [`remove_tree`] covers, so that a large tree takes few round trips. It bounds the
/// actors of a part, not the pending messages in their mailboxes, which are held in memory together.
const TREE_PART: usize = 1_000;

/// Removes every instance of `tree`, whose rows the caller has locked, purges their mailboxes, removes the watches they
/// hold as watchers and their projection data; returns how many messages were purged. It takes a few statements per
/// [`TREE_PART`] actors and per pending message, never one per actor: a transaction has a time limit, and the way to
/// the server may be slow.
async fn remove_tree(tx: &mut Tx, tree: &[String]) -> Result<usize, TxError> {
    tx.remove_projection_data(tree).await?;
    let mut purged = 0;
    for part in tree.chunks(TREE_PART) {
        for addr in part {
            tx.changed(addr);
        }
        purged += purge_mailboxes(tx, part).await?;
        sqlx::query("DELETE FROM actors WHERE address = ANY ($1)").bind(part).execute(&mut *tx.c).await?;
    }
    sqlx::query("DELETE FROM watches WHERE watcher = ANY ($1)").bind(tree).execute(&mut *tx.c).await?;
    Ok(purged)
}

/// Locks the rows of `addresses` that exist, in address order, and returns their addresses.
async fn lock_rows(tx: &mut Tx, addresses: &[&str]) -> Result<Vec<String>, TxError> {
    Ok(sqlx::query_scalar("SELECT address FROM actors WHERE address = ANY ($1) ORDER BY address FOR UPDATE")
        .bind(addresses)
        .fetch_all(&mut *tx.c)
        .await?)
}

/// The watchers of the watches on `targets`, unlocked; the first reading of an event (see the type's docs).
async fn watchers_of(tx: &mut Tx, targets: &[String]) -> Result<Vec<String>, TxError> {
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar("SELECT DISTINCT watcher FROM watches WHERE target = ANY ($1)")
        .bind(targets)
        .fetch_all(&mut *tx.c)
        .await?)
}

/// Locks the watchers of the watches on `descendants` that `locked` does not hold yet, in address order, and adds
/// them to it: the watchers of a removed tree's descendants, after the tree.
async fn lock_watchers_of(tx: &mut Tx, descendants: &[String], locked: &mut HashSet<String>) -> Result<(), TxError> {
    let watchers = watchers_of(tx, descendants).await?;
    let new: Vec<&str> = watchers.iter().map(String::as_str).filter(|w| !locked.contains(*w)).collect();
    if !new.is_empty() {
        locked.extend(lock_rows(tx, &new).await?);
    }
    Ok(())
}

/// The watches of an event's targets, as `(target, watcher)`.
type EventWatches = Vec<(String, String)>;

/// Reads the watches on `targets` again, once every lock is held: a watcher that `locked` does not hold and whose row
/// exists set its watch in between, and the transaction runs again ([`TxError::Again`]); one whose row does not exist
/// is returned as gone.
async fn reread_watches(
    tx: &mut Tx,
    targets: &[String],
    locked: &HashSet<String>,
) -> Result<(EventWatches, HashSet<String>), TxError> {
    if targets.is_empty() {
        return Ok((Vec::new(), HashSet::new()));
    }
    let watches: EventWatches =
        sqlx::query_as("SELECT target, watcher FROM watches WHERE target = ANY ($1) ORDER BY target, watcher")
            .bind(targets)
            .fetch_all(&mut *tx.c)
            .await?;
    let mut gone = HashSet::new();
    for (_, watcher) in &watches {
        if locked.contains(watcher) || gone.contains(watcher) {
            continue;
        }
        let exists: Option<i32> = sqlx::query_scalar("SELECT 1 FROM actors WHERE address = $1")
            .bind(watcher)
            .fetch_optional(&mut *tx.c)
            .await?;
        if exists.is_some() {
            return Err(TxError::Again(format!("The watcher {watcher} set a watch while an event was written")));
        }
        gone.insert(watcher.clone());
    }
    Ok((watches, gone))
}

/// The notices of an event from the watches of its targets: the `Failed` of `failed` (a message that ends `failed`,
/// with its error) for the watchers of its failure, and a `Stopped` of each actor of `removed` for the watchers of its
/// address. A watcher the event removes gets nothing; a gone one gets nothing and loses its watches.
async fn notices(
    tx: &mut Tx,
    watches: &EventWatches,
    gone: &HashSet<String>,
    failed: Option<(&Message, &str, FailureCause)>,
    removed: Option<(&Removal<'_>, &[String])>,
) -> Result<Vec<Notice>, TxError> {
    let mut candidates: Vec<(ActorAddress, &str, bool)> = Vec::new();
    if let Some((message, _, _)) = failed {
        let targets = watch::failure_targets(&message.to);
        let watchers: BTreeSet<&str> =
            watches.iter().filter(|(t, _)| targets.contains(t)).map(|(_, w)| w.as_str()).collect();
        candidates.extend(watchers.into_iter().map(|w| (message.to.clone(), w, true)));
    }
    // Looked up by address: a large tree may have as many watches as actors.
    let tree: HashSet<&str> = removed.iter().flat_map(|(_, tree)| tree.iter().map(String::as_str)).collect();
    if let Some((_, removed)) = removed {
        let mut watchers: HashMap<&str, Vec<&str>> = HashMap::new();
        for (target, watcher) in watches {
            watchers.entry(target).or_default().push(watcher);
        }
        for actor in removed {
            let about = address(actor.clone())?;
            let of_actor = watchers.get(actor.as_str()).into_iter().flatten();
            candidates.extend(of_actor.map(|w| (about.clone(), *w, false)));
        }
    }
    let mut lost = Vec::new();
    let mut out = Vec::with_capacity(candidates.len());
    for (about, watcher, is_failure) in candidates {
        if tree.contains(watcher) {
            continue;
        }
        if gone.contains(watcher) {
            lost.push(watcher.to_owned());
            continue;
        }
        let watcher = address(watcher.to_owned())?;
        out.push(match (failed, removed) {
            (Some((message, error, cause)), _) if is_failure => Notice::failed(message, error, cause, &watcher),
            (_, Some((removal, _))) => removal.notice(&about, &watcher),
            _ => unreachable!("a candidate comes from the failure or the removal"),
        });
    }
    if !lost.is_empty() {
        sqlx::query("DELETE FROM watches WHERE watcher = ANY ($1)").bind(&lost).execute(&mut *tx.c).await?;
    }
    Ok(out)
}

/// Writes the notifications of `notices`, named after `event`, into the watchers' mailboxes, whose rows the caller has
/// locked, and wakes the nodes of their types; one whose id is in use is skipped.
async fn notify(tx: &mut Tx, event: &MessageId, notices: Vec<Notice>) -> Result<(), TxError> {
    for message in support::notifications(event, notices) {
        if is_id_in_use(tx, &message.id).await? {
            tracing::warn!("Skipping the notification {} for {}: its id is in use", message.id, message.to);
            continue;
        }
        if insert(tx, &message, true).await?.is_none() {
            // Taken since the check: the re-run skips it.
            return Err(TxError::Again(format!("The id of the notification {} was taken", message.id)));
        }
        tx.notify(message.to.type_name().as_str().to_owned());
    }
    Ok(())
}

async fn is_id_in_use(tx: &mut Tx, id: &MessageId) -> Result<bool, TxError> {
    let pending: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM messages WHERE id = $1").bind(id.as_str()).fetch_optional(&mut *tx.c).await?;
    if pending.is_some() {
        return Ok(true);
    }
    let (cutoff, now) = (tx.cutoff().await?, tx.now().await?);
    let finished: Option<i32> =
        sqlx::query_scalar(concat!("SELECT 1 FROM outcomes WHERE message_id = $1 AND ", retained!(2, 3)))
            .bind(id.as_str())
            .bind(cutoff)
            .bind(now)
            .fetch_optional(&mut *tx.c)
            .await?;
    Ok(finished.is_some())
}

/// Inserts `message` into the mailbox of its target, whose row the caller has locked, marked as a notification when
/// `notification`. Returns `None` when the id is in use; the caller must then roll back, because the message row may
/// already be written.
async fn insert(tx: &mut Tx, message: &OutgoingMessage, notification: bool) -> Result<Option<Message>, TxError> {
    let now = tx.now().await?;
    let deliver_at = message.delivery.resolve(now).map_err(|e| invalid(e.0))?;
    let seq: Option<i64> = sqlx::query_scalar(
        "INSERT INTO messages
            (id, actor_address, seq, type, payload, sender, correlation_id, headers, deliver_at, attempt, retry_policy,
             caused_by, retention_policy, notification)
         VALUES ($1, $2, nextval('message_seq'), $3, $4, $5, $6, $7, $8, 0, $9, $10, $11, $12)
         ON CONFLICT (id) DO NOTHING
         RETURNING seq",
    )
    .bind(message.id.as_str())
    .bind(message.to.as_str())
    .bind(&message.message_type)
    .bind(&message.payload)
    .bind(message.from.as_ref().map(|a| a.as_str()))
    .bind(&message.correlation_id)
    .bind(support::headers_to_json(&message.headers))
    .bind(deliver_at)
    .bind(message.retry.as_ref().map(RetryPolicy::to_json))
    .bind(message.caused_by.as_ref().map(|id| id.as_str()))
    .bind(message.retention.as_ref().map(Retention::to_json))
    .bind(notification)
    .fetch_optional(&mut *tx.c)
    .await?;
    let Some(seq) = seq else { return Ok(None) };
    // Checked after the insert: a concurrent commit or cancel that moved this id to `outcomes` has finished by now.
    let cutoff = tx.cutoff().await?;
    let in_use: Option<Option<bool>> =
        sqlx::query_scalar(concat!("SELECT ", retained!(1, 2), " FROM outcomes WHERE message_id = $3 FOR UPDATE"))
            .bind(cutoff)
            .bind(now)
            .bind(message.id.as_str())
            .fetch_optional(&mut *tx.c)
            .await?;
    if let Some(in_use) = in_use {
        if in_use == Some(true) {
            return Ok(None);
        }
        // expired, not yet swept
        sqlx::query("DELETE FROM outcomes WHERE message_id = $1").bind(message.id.as_str()).execute(&mut *tx.c).await?;
    }
    sqlx::query("UPDATE actors SET next_due_at = LEAST(next_due_at, $1) WHERE address = $2")
        .bind(deliver_at)
        .bind(message.to.as_str())
        .execute(&mut *tx.c)
        .await?;
    Ok(Some(message.clone().into_message(deliver_at, seq, notification)))
}

/// Enqueues `message` under the row lock of its target, which is created first when it is absent and its type has a
/// first state.
async fn enqueue_in(tx: &mut Tx, message: &OutgoingMessage) -> TxResult<EnqueueResult> {
    let Some(t) = lock_target(tx, &message.to).await? else {
        return commit(if is_id_in_use(tx, &message.id).await? {
            EnqueueResult::Duplicate(message.id.clone())
        } else {
            EnqueueResult::NoSuchInstance
        });
    };
    let Some(stored) = insert(tx, message, false).await? else {
        return Ok(Done::Rollback(EnqueueResult::Duplicate(message.id.clone())));
    };
    tx.notify(t);
    commit(EnqueueResult::Enqueued(stored))
}

async fn refresh_next_due(tx: &mut Tx, addr: &str) -> Result<(), TxError> {
    sqlx::query(
        "UPDATE actors SET next_due_at = (SELECT min(deliver_at) FROM messages WHERE actor_address = $1) WHERE address = $1",
    )
    .bind(addr)
    .execute(&mut *tx.c)
    .await?;
    Ok(())
}

async fn finish(
    tx: &mut Tx,
    message: &Message,
    status: OutcomeStatus,
    error: Option<&str>,
    ran: Option<&Ran>,
) -> Result<OutcomeRecord, TxError> {
    let (node, started_at) = (ran.map(|ran| ran.node.clone()), ran.and_then(|ran| ran.started_at));
    let now = tx.now().await?;
    let cutoff = tx.cutoff().await?;
    sqlx::query("DELETE FROM messages WHERE id = $1").bind(message.id.as_str()).execute(&mut *tx.c).await?;
    let removed = support::removed_at_once(message, status);
    let keep_last = support::keep_last(message, status);
    let envelope = if removed {
        support::envelope_to_json(&support::stripped(message))
    } else {
        support::envelope_to_json(message)
    };
    sqlx::query(
        "INSERT INTO outcomes
            (message_id, actor_address, status, error, finished_at, envelope, caused_by, visible_until, keep_last,
             keep_seq, stripped, node, started_at)
         VALUES ($1, $2, $3, $4, $5, $6, $10, $7, $8, CASE WHEN $8 THEN nextval('message_seq') END, $9, $11, $12)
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
    .bind(if removed { None } else { error })
    .bind(now)
    .bind(envelope)
    .bind(support::visible_until(message, status, now))
    .bind(keep_last.is_some())
    .bind(removed)
    .bind(message.caused_by.as_ref().map(MessageId::as_str))
    .bind(node.as_ref().map(NodeId::as_str))
    .bind(started_at)
    .execute(&mut *tx.c)
    .await?;
    if let Some(count) = keep_last {
        // Hide this instance's visible keep-last outcomes of this status beyond the newest `count`. The caller holds
        // the instance's row lock, so trims of one instance do not interleave. The hidden ones leave `outcomes_keep_last`
        // with their flag, so the next trim does not read them again.
        sqlx::query(concat!(
            "UPDATE outcomes SET visible_until = $1, keep_last = false
             WHERE message_id IN (
                 SELECT message_id FROM outcomes
                 WHERE actor_address = $2 AND status = $3 AND keep_last AND ",
            visible!(4, 1),
            " ORDER BY keep_seq DESC OFFSET $5
             )"
        ))
        .bind(now)
        .bind(message.to.as_str())
        .bind(status.wire_name())
        .bind(cutoff)
        .bind(count as i64)
        .execute(&mut *tx.c)
        .await?;
    }
    Ok(OutcomeRecord {
        message_id: message.id.clone(),
        actor: message.to.clone(),
        status,
        error: error.map(str::to_owned),
        finished_at: now,
        envelope: message.clone(),
        retried_by: None,
        dismissed_at: None,
        node,
        started_at,
    })
}

/// Gives `purged` to every pending message of the instances at `addresses`, whose rows the caller has locked, actor by
/// actor in the order of its mailbox; returns how many there were.
async fn purge_mailboxes(tx: &mut Tx, addresses: &[String]) -> Result<usize, TxError> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        message_columns!(),
        " FROM messages WHERE actor_address = ANY ($1) ORDER BY actor_address, deliver_at, seq"
    ))
    .bind(addresses)
    .fetch_all(&mut *tx.c)
    .await?;
    let pending = rows.iter().map(message).collect::<Result<Vec<_>, _>>()?;
    for m in &pending {
        finish(tx, m, OutcomeStatus::Purged, None, None).await?;
    }
    Ok(pending.len())
}

/// Locks the row of `addr` and gives `purged` to every pending message of it except the one being handled: `own`, the
/// message of the committing turn when its commit purges its own instance, or else the message of a valid lease.
/// Purging a message whose lease expired also voids that lease, so that the stale turn cannot commit. `None` when the
/// instance is absent.
async fn purge_in(tx: &mut Tx, addr: &str, own: Option<&str>) -> Result<Option<u64>, TxError> {
    let lease: Option<(Option<String>, Option<Timestamp>, Option<String>)> =
        sqlx::query_as("SELECT lease_owner, lease_until, lease_message FROM actors WHERE address = $1 FOR UPDATE")
            .bind(addr)
            .fetch_optional(&mut *tx.c)
            .await?;
    let Some((owner, until, lease_message)) = lease else {
        return Ok(None);
    };
    let now = tx.now().await?;
    let held = match own {
        Some(id) => Some(id.to_owned()),
        None if owner.is_some() && until.is_some_and(|until| until > now) => lease_message,
        None => None,
    };
    let rows = sqlx::query(concat!(
        "SELECT ",
        message_columns!(),
        " FROM messages WHERE actor_address = $1 ORDER BY deliver_at, seq"
    ))
    .bind(addr)
    .fetch_all(&mut *tx.c)
    .await?;
    let pending = rows.iter().map(message).collect::<Result<Vec<_>, _>>()?;
    let mut purged: u64 = 0;
    for m in pending.iter().filter(|m| held.as_deref() != Some(m.id.as_str())) {
        finish(tx, m, OutcomeStatus::Purged, None, None).await?;
        purged += 1;
    }
    if held.is_none() {
        // Void an expired lease whose message is gone, so that the stale turn cannot commit.
        sqlx::query(
            "UPDATE actors SET lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL
             WHERE address = $1",
        )
        .bind(addr)
        .execute(&mut *tx.c)
        .await?;
    }
    refresh_next_due(tx, addr).await?;
    Ok(Some(purged))
}

async fn live_outcome(tx: &mut Tx, id: &MessageId) -> Result<Option<OutcomeRecord>, TxError> {
    let (cutoff, now) = (tx.cutoff().await?, tx.now().await?);
    let row = sqlx::query(concat!(
        "SELECT ",
        outcome_columns!(),
        " FROM outcomes WHERE message_id = $1 AND ",
        visible!(2, 3)
    ))
    .bind(id.as_str())
    .bind(cutoff)
    .bind(now)
    .fetch_optional(&mut *tx.c)
    .await?;
    row.as_ref().map(outcome).transpose()
}

/// [`Backend::next_turns`] in one statement. The actors come by the primary key, the pending message from the mailbox
/// index, which has the messages of an actor in order. The newest outcome comes from the index of the outcomes of one
/// actor, walked from its end to the first of the type; of those that ended at that moment the one that was sent last.
/// It gives a row for each type of `ends`, in their order. Bind what is asked for as JSON, now, the cutoff and the
/// addresses, in a transaction of [`Access::Indexed`].
const NEXT_TURNS: &str = concat!(
    "SELECT a.address, a.version, a.paused,
        COALESCE(a.lease_owner IS NOT NULL AND a.lease_until > $2, false) AS running,
        w.deliver_at, w.failures, w.last_error, e.message_id, e.status, e.error, e.finished_at, e.retried
    FROM jsonb_to_recordset($1) AS asked(actor text, wakes text[], ends text[])
    JOIN actors a ON a.address = asked.actor AND a.address = ANY($4)
    LEFT JOIN LATERAL (
        SELECT m.deliver_at, m.failures, m.last_error FROM messages m
        WHERE m.actor_address = a.address AND m.type = ANY(asked.wakes)
        ORDER BY m.deliver_at, m.seq LIMIT 1
    ) w ON true
    LEFT JOIN LATERAL unnest(asked.ends) WITH ORDINALITY AS t(type, rank) ON w.deliver_at IS NULL
    LEFT JOIN LATERAL (
        SELECT message_id, status, error, finished_at, retried_by IS NOT NULL AS retried FROM outcomes
        WHERE actor_address = a.address AND envelope->>'type' = t.type AND ",
    visible!(3, 2),
    "       AND finished_at = (
                SELECT finished_at FROM outcomes
                WHERE actor_address = a.address AND finished_at >= a.created_at AND envelope->>'type' = t.type AND ",
    visible!(3, 2),
    "           ORDER BY finished_at DESC LIMIT 1)
        ORDER BY (envelope->>'seq')::bigint DESC LIMIT 1
    ) e ON true
    ORDER BY t.rank"
);

fn next_turn(row: &PgRow) -> Result<(ActorAddress, NextTurn), TxError> {
    let wake = match row.try_get::<Option<Timestamp>, _>("deliver_at")? {
        Some(deliver_at) => Some(PendingWake {
            deliver_at,
            failures: row.try_get::<i32, _>("failures")? as u32,
            last_error: row.try_get("last_error")?,
        }),
        None => None,
    };
    let ended = match row.try_get::<Option<String>, _>("message_id")? {
        Some(id) => Some(EndedWake {
            message: message_id(id)?,
            status: outcome_status(row.try_get("status")?)?,
            error: row.try_get("error")?,
            finished_at: row.try_get("finished_at")?,
            retried: row.try_get("retried")?,
        }),
        None => None,
    };
    let (version, paused, running) = (row.try_get("version")?, row.try_get("paused")?, row.try_get("running")?);
    Ok((address(row.try_get("address")?)?, NextTurn { version, paused, running, wake, ended }))
}

async fn status_in(tx: &mut Tx, id: &MessageId) -> Result<Option<MessageStatus>, TxError> {
    let now = tx.now().await?;
    let row = sqlx::query(concat!(
        "SELECT ",
        message_columns!("m."),
        ", a.lease_owner, a.lease_until, a.claimed_at FROM messages m
         LEFT JOIN actors a ON a.address = m.actor_address AND a.lease_message = m.id AND a.lease_owner IS NOT NULL
             AND a.lease_until > $1
         WHERE m.id = $2"
    ))
    .bind(now)
    .bind(id.as_str())
    .fetch_optional(&mut *tx.c)
    .await?;
    if let Some(row) = row {
        let message = message(&row)?;
        let owner: Option<String> = row.try_get("lease_owner")?;
        let until: Option<Timestamp> = row.try_get("lease_until")?;
        return Ok(Some(match (owner, until) {
            (Some(owner), Some(lease_until)) => MessageStatus::Running {
                message,
                node: NodeId::new(owner).map_err(|e| corrupt(e.to_string()))?,
                lease_until,
                started_at: row.try_get("claimed_at")?,
            },
            _ => MessageStatus::Pending(message),
        }));
    }
    Ok(live_outcome(tx, id).await?.map(MessageStatus::Finished))
}

fn commit<T>(value: T) -> TxResult<T> {
    Ok(Done::Commit(value))
}

impl PostgresStore {
    /// The page `query` asks for, of the visible outcomes.
    async fn outcome_page(&self, query: &OutcomesQuery) -> StoreResult<Page<OutcomeRecord>> {
        let limit = query.page_size();
        check_limit(limit)?;
        let after = query.cursor.as_ref().map(support::decode_outcome_cursor).transpose()?;
        transaction!(self, Access::Listing, |tx| -> Page<OutcomeRecord> {
            if query.bound().is_some() {
                tx.one_snapshot().await?;
            }
            let (cutoff, now) = (tx.cutoff().await?, tx.now().await?);
            let page = OutcomePage { query, cutoff, now, after: after.clone() };
            let rows = page.page(limit).build().fetch_all(&mut *tx.c).await?;
            let items = rows.iter().map(outcome).collect::<Result<Vec<_>, _>>()?;
            let mut edge = None;
            if let Some(bound) = query.bound().filter(|_| items.len() <= limit)
                && let Some(row) = page.edge(bound).build().fetch_optional(&mut *tx.c).await?
            {
                let id = message_id(row.try_get("message_id")?)?;
                edge = Some(support::outcome_cursor(row.try_get("finished_at")?, &id));
            }
            commit(support::page_within(items, limit, |o| support::outcome_cursor(o.finished_at, &o.message_id), edge))
        })
    }
}

#[async_trait]
impl Backend for PostgresStore {
    async fn now(&self) -> StoreResult<Timestamp> {
        transaction!(self, Access::Lookup, |tx| -> Timestamp { commit(tx.now().await?) })
    }

    // ---- type registry ----

    async fn register(&self, def: TypeDef) -> StoreResult<RegisterResult> {
        transaction!(self, Access::Write, |tx| -> RegisterResult {
            commit(Self::register_in(tx, &def, support::register_again).await?)
        })
    }

    async fn register_over(&self, def: TypeDef) -> StoreResult<RegisterResult> {
        transaction!(self, Access::Write, |tx| -> RegisterResult {
            commit(Self::register_in(tx, &def, support::register_over).await?)
        })
    }

    async fn list_types(&self) -> StoreResult<Vec<TypeDef>> {
        transaction!(self, Access::Lookup, |tx| -> Vec<TypeDef> { commit(list_types_in(tx).await?) })
    }

    // ---- state store ----

    async fn remove_type(&self, name: &TypeName) -> StoreResult<RemoveTypeResult> {
        let prefix = format!("{name}/");
        transaction!(self, Access::Write, |tx| -> RemoveTypeResult {
            // The lock makes this exclusive with `create`, which takes a key share lock on the row: a create that started
            // first is visible to the check below (a new statement, so a new snapshot), one that starts later waits and
            // then finds the type gone.
            types_turn(tx).await?;
            if lock_type(tx, name).await?.is_none() {
                return commit(RemoveTypeResult::Absent);
            }
            let used: Option<i32> = sqlx::query_scalar(
                "SELECT 1 FROM actors WHERE address >= $1 AND address < $2 AND starts_with(address, $1) LIMIT 1",
            )
            .bind(&prefix)
            .bind(upper_bound(&prefix))
            .fetch_optional(&mut *tx.c)
            .await?;
            if used.is_some() {
                return commit(RemoveTypeResult::InUse);
            }
            sqlx::query("DELETE FROM actor_types WHERE name = $1").bind(name.as_str()).execute(&mut *tx.c).await?;
            commit(RemoveTypeResult::Removed)
        })
    }

    async fn set_type_paused(&self, name: &TypeName, paused: bool) -> StoreResult<bool> {
        let found = transaction!(self, Access::Write, |tx| -> bool {
            let updated = sqlx::query("UPDATE actor_types SET paused = $1 WHERE name = $2")
                .bind(paused)
                .bind(name.as_str())
                .execute(&mut *tx.c)
                .await?;
            let found = updated.rows_affected() == 1;
            if found && !paused {
                tx.notify(name.as_str().to_owned());
            }
            commit(found)
        })?;
        if found && paused {
            // Every claim that starts from here on sees the pause. One that read the types before it still commits, so
            // wait for those. After the commit of the pause and not in its transaction: a claim that hangs does not
            // undo it, and no claim waits for the row of the type.
            transaction!(self, Access::Write, |tx| -> () {
                let (high, low) = claims_lock(tx.lock_seed);
                let limit = format!("SET LOCAL lock_timeout = {}", CLAIMS_UNDER_WAY.as_millis());
                sqlx::raw_sql(AssertSqlSafe(limit)).execute(&mut *tx.c).await?;
                let locked =
                    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)").bind(high).bind(low).execute(&mut *tx.c).await;
                match locked {
                    Ok(_) => commit(()),
                    Err(e) if sql_state(&e).as_deref() == Some(LOCK_TIMED_OUT) => {
                        Err(TxError::Store(StoreError::Unavailable(Box::new(ClaimUnderWay { name: name.clone() }))))
                    }
                    Err(e) => Err(e.into()),
                }
            })?;
        }
        Ok(found)
    }

    async fn paused_types(&self) -> StoreResult<BTreeSet<TypeName>> {
        transaction!(self, Access::Lookup, |tx| -> BTreeSet<TypeName> {
            let names: Vec<String> =
                sqlx::query_scalar("SELECT name FROM actor_types WHERE paused").fetch_all(&mut *tx.c).await?;
            commit(names.into_iter().map(type_name).collect::<Result<_, _>>()?)
        })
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
        transaction!(self, Access::Write, |tx| -> CreateResult {
            commit(create_in(tx, address, &state, pinned_to, labels).await?)
        })
    }

    async fn get(&self, address: &ActorAddress) -> StoreResult<Option<ActorRecord>> {
        transaction!(self, Access::Lookup, |tx| -> Option<ActorRecord> { commit(get_in(tx, address.as_str()).await?) })
    }

    async fn get_many(&self, addresses: &[ActorAddress]) -> StoreResult<Vec<ActorRecord>> {
        let addresses: Vec<&str> = addresses.iter().map(ActorAddress::as_str).collect();
        transaction!(self, Access::Lookup, |tx| -> Vec<ActorRecord> {
            let rows = sqlx::query(concat!("SELECT ", actor_columns!(), " FROM actors WHERE address = ANY($1)"))
                .bind(&addresses)
                .fetch_all(&mut *tx.c)
                .await?;
            commit(rows.iter().map(actor_record).collect::<Result<_, _>>()?)
        })
    }

    async fn next_turns(&self, asked: &[NextTurnOf]) -> StoreResult<BTreeMap<ActorAddress, NextTurn>> {
        transaction!(self, Access::Indexed, |tx| -> BTreeMap<ActorAddress, NextTurn> {
            let (cutoff, now) = (tx.cutoff().await?, tx.now().await?);
            let addresses: Vec<&str> = asked.iter().map(|of| of.actor.as_str()).collect();
            let query = sqlx::query(NEXT_TURNS).bind(support::next_turns_asked(asked)).bind(now).bind(cutoff);
            let rows = query.bind(addresses).fetch_all(&mut *tx.c).await?;
            commit(support::first_ends(rows.iter().map(next_turn).collect::<Result<_, _>>()?))
        })
    }

    async fn list(
        &self,
        filter: &ActorFilter,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<ActorAddress>> {
        check_limit(limit)?;
        transaction!(self, Access::Listing, |tx| -> Page<ActorAddress> {
            let addresses: Vec<String> =
                actors_page("address", filter, cursor, limit).build_query_scalar().fetch_all(&mut *tx.c).await?;
            let addresses = addresses.into_iter().map(address).collect::<Result<Vec<_>, _>>()?;
            commit(support::page_of(addresses, limit, |a| PageCursor(a.to_string())))
        })
    }

    async fn list_records(
        &self,
        filter: &ActorFilter,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<ActorRecord>> {
        check_limit(limit)?;
        transaction!(self, Access::Listing, |tx| -> Page<ActorRecord> {
            let rows = actors_page(actor_columns!(), filter, cursor, limit).build().fetch_all(&mut *tx.c).await?;
            let records = rows.iter().map(actor_record).collect::<Result<Vec<_>, _>>()?;
            commit(support::page_of(records, limit, |r: &ActorRecord| PageCursor(r.address.to_string())))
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
        transaction!(self, Access::Listing, |tx| -> Page<ActorAddress> {
            let rows: Vec<String> = sqlx::query_scalar(
                "SELECT address FROM actors WHERE parent = $1 AND address > $2 ORDER BY address LIMIT $3",
            )
            .bind(parent.as_str())
            .bind(after)
            .bind(limit as i64 + 1)
            .fetch_all(&mut *tx.c)
            .await?;
            let addresses = rows.into_iter().map(address).collect::<Result<Vec<_>, _>>()?;
            commit(support::page_of(addresses, limit, |a| PageCursor(a.to_string())))
        })
    }

    async fn delete(&self, address: &ActorAddress, event: &MessageId) -> StoreResult<DeleteResult> {
        transaction!(self, Access::Write, |tx| -> DeleteResult {
            // The watchers of the actor are read first and locked with it, in address order (see the type's docs).
            let root = vec![address.to_string()];
            let watchers = watchers_of(tx, &root).await?;
            let rows: Vec<&str> =
                std::iter::once(address.as_str()).chain(watchers.iter().map(String::as_str)).collect();
            let mut locked: HashSet<String> = lock_rows(tx, &rows).await?.into_iter().collect();
            if !locked.contains(address.as_str()) {
                return commit(DeleteResult::Absent);
            }
            let tree = lock_tree(tx, address.as_str()).await?;
            locked.extend(tree.iter().cloned());
            let descendants: Vec<String> = tree.iter().filter(|a| *a != address.as_str()).cloned().collect();
            lock_watchers_of(tx, &descendants, &mut locked).await?;
            let (watches, gone) = reread_watches(tx, &tree, &locked).await?;
            let removal = Removal::delete(address);
            let notices = notices(tx, &watches, &gone, None, Some((&removal, &tree))).await?;
            let purged = remove_tree(tx, &tree).await?;
            notify(tx, event, notices).await?;
            commit(DeleteResult::Deleted { purged })
        })
    }

    async fn replace_state(
        &self,
        address: &ActorAddress,
        state: Value,
        expected_version: i64,
    ) -> StoreResult<ReplaceStateResult> {
        transaction!(self, Access::Write, |tx| -> ReplaceStateResult {
            let row: Option<(i64, Option<String>, Option<Timestamp>, Option<String>)> = sqlx::query_as(
                "SELECT version, lease_owner, lease_until, lease_message FROM actors WHERE address = $1 FOR UPDATE",
            )
            .bind(address.as_str())
            .fetch_optional(&mut *tx.c)
            .await?;
            let Some((version, owner, until, claimed)) = row else {
                return commit(ReplaceStateResult::NoSuchInstance);
            };
            let now = tx.now().await?;
            if owner.is_some() && until.is_some_and(|until| until > now) {
                return commit(ReplaceStateResult::TurnRunning);
            }
            if version != expected_version {
                return commit(ReplaceStateResult::VersionChanged(version));
            }
            // A lease that ran out goes, so that its turn cannot commit over the new state, and its claim is lost
            // (ADR 0025).
            if let (Some(_), Some(lost)) = (owner, claimed) {
                sqlx::query("UPDATE messages SET lost_claims = lost_claims + 1 WHERE id = $1")
                    .bind(lost)
                    .execute(&mut *tx.c)
                    .await?;
            }
            let replaced = sqlx::query(concat!(
                "UPDATE actors SET state = $2, version = version + 1,
                     lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL
                 WHERE address = $1 RETURNING ",
                actor_columns!()
            ))
            .bind(address.as_str())
            .bind(&state)
            .fetch_one(&mut *tx.c)
            .await?;
            tx.changes.add(address);
            commit(ReplaceStateResult::Replaced(actor_record(&replaced)?))
        })
    }

    // ---- watches ----

    async fn watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> StoreResult<SetWatchResult> {
        transaction!(self, Access::Write, |tx| -> SetWatchResult {
            if lock_actor(tx, watcher.as_str()).await?.is_none() {
                return commit(SetWatchResult::NoSuchWatcher);
            }
            let inserted = sqlx::query(
                "INSERT INTO watches (target, watcher) VALUES ($1, $2) ON CONFLICT (target, watcher) DO NOTHING",
            )
            .bind(target.as_str())
            .bind(watcher.as_str())
            .execute(&mut *tx.c)
            .await?;
            commit(if inserted.rows_affected() == 1 { SetWatchResult::Created } else { SetWatchResult::Exists })
        })
    }

    async fn unwatch(&self, target: &WatchTarget, watcher: &ActorAddress) -> StoreResult<bool> {
        transaction!(self, Access::Write, |tx| -> bool {
            lock_actor(tx, watcher.as_str()).await?;
            let removed = sqlx::query("DELETE FROM watches WHERE target = $1 AND watcher = $2")
                .bind(target.as_str())
                .bind(watcher.as_str())
                .execute(&mut *tx.c)
                .await?;
            commit(removed.rows_affected() == 1)
        })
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
        let (after_target, after_watcher) = after.unzip();
        transaction!(self, Access::Listing, |tx| -> Page<Watch> {
            let rows: Vec<(String, String)> = sqlx::query_as(
                "SELECT target, watcher FROM watches
                 WHERE ($1::text IS NULL OR target = $1) AND ($2::text IS NULL OR watcher = $2)
                   AND ($3::text IS NULL OR (target, watcher) > ($3, $4))
                 ORDER BY target, watcher LIMIT $5",
            )
            .bind(target.map(WatchTarget::as_str))
            .bind(watcher.map(ActorAddress::as_str))
            .bind(after_target.as_deref())
            .bind(after_watcher.as_deref())
            .bind(limit as i64 + 1)
            .fetch_all(&mut *tx.c)
            .await?;
            let watches = rows.iter().map(|(t, w)| support::stored_watch(t, w)).collect::<Result<Vec<_>, _>>()?;
            commit(support::page_of(watches, limit, support::watch_cursor))
        })
    }

    // ---- mailbox ----

    async fn enqueue(&self, message: OutgoingMessage) -> StoreResult<EnqueueResult> {
        transaction!(self, Access::Write, |tx| -> EnqueueResult { enqueue_in(tx, &message).await })
    }

    async fn enqueue_retry(
        &self,
        original: &MessageId,
        copy: OutgoingMessage,
        unless: RetryUnless,
    ) -> StoreResult<Option<EnqueueResult>> {
        let unmarked = match unless {
            RetryUnless::Never => None,
            RetryUnless::Retried => Some("SELECT 1 FROM outcomes WHERE message_id = $1 AND retried_by IS NULL"),
            RetryUnless::Handled => {
                Some("SELECT 1 FROM outcomes WHERE message_id = $1 AND retried_by IS NULL AND dismissed_at IS NULL")
            }
        };
        transaction!(self, Access::Write, |tx| -> Option<EnqueueResult> {
            if let Some(unmarked) = unmarked {
                // The copy goes to the actor of the original, so its row lock makes concurrent retries take turns.
                let locked = lock_target(tx, &copy.to).await?.is_some();
                let unmarked: Option<i32> =
                    sqlx::query_scalar(unmarked).bind(original.as_str()).fetch_optional(&mut *tx.c).await?;
                if unmarked.is_none() {
                    return Ok(Done::Rollback(None)); // with the instance this created, if it did
                }
                // Without a row there was nothing to take turns on, also when the actor was created again by now.
                if !locked {
                    return commit(Some(EnqueueResult::NoSuchInstance));
                }
            }
            let done = enqueue_in(tx, &copy).await?;
            if let Done::Commit(EnqueueResult::Enqueued(copy)) = &done {
                sqlx::query("UPDATE outcomes SET retried_by = $1 WHERE message_id = $2")
                    .bind(copy.id.as_str())
                    .bind(original.as_str())
                    .execute(&mut *tx.c)
                    .await?;
            }
            Ok(match done {
                Done::Commit(result) => Done::Commit(Some(result)),
                Done::Rollback(result) => Done::Rollback(Some(result)),
            })
        })
    }

    async fn dismiss(&self, ids: &[MessageId]) -> StoreResult<u64> {
        let ids: Vec<&str> = ids.iter().map(MessageId::as_str).collect();
        transaction!(self, Access::Write, |tx| -> u64 {
            // The rows first, in the order of their ids, so that two dismissals cannot deadlock; then the clock.
            let failed: Vec<String> = sqlx::query_scalar(
                "SELECT message_id FROM outcomes
                 WHERE message_id = ANY ($1) AND status = 'failed' AND dismissed_at IS NULL
                 ORDER BY message_id FOR UPDATE",
            )
            .bind(&ids)
            .fetch_all(&mut *tx.c)
            .await?;
            if failed.is_empty() {
                return commit(0);
            }
            let (cutoff, now) = (tx.cutoff().await?, tx.now().await?);
            let dismissed = sqlx::query(concat!(
                "UPDATE outcomes SET dismissed_at = $3 WHERE message_id = ANY ($1) AND ",
                visible!(2, 3)
            ))
            .bind(&failed)
            .bind(cutoff)
            .bind(now)
            .execute(&mut *tx.c)
            .await?;
            commit(dismissed.rows_affected())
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
        let (names, hashes) = names_and_hashes(types);
        transaction!(self, Access::Write, |tx| -> Vec<Claim> {
            // SKIP LOCKED never waits, so reading the clock first is safe here.
            let now = tx.now_of_claim().await?;
            let candidates = sqlx::query(
                "SELECT address, type, state, version, CASE WHEN lease_owner IS NOT NULL THEN lease_message END AS lost
                 FROM actors
                 WHERE next_due_at <= $1 AND NOT paused AND type = ANY (ARRAY(
                       SELECT t.name FROM actor_types t, unnest($2::text[], $5::text[]) AS c (name, hash)
                       WHERE t.name = c.name AND t.contract_hash = c.hash AND NOT t.paused))
                   AND (pinned_to IS NULL OR pinned_to = $4)
                   AND (lease_owner IS NULL OR lease_until <= $1)
                 ORDER BY next_due_at
                 LIMIT $3
                 FOR UPDATE SKIP LOCKED",
            )
            .bind(now)
            .bind(&names)
            .bind(limit as i64)
            .bind(node.as_str())
            .bind(&hashes)
            .fetch_all(&mut *tx.c)
            .await?;
            let lease_until = time::truncate(time::add(now, ttl).map_err(|e| invalid(e.0))?);
            let mut claims = Vec::with_capacity(candidates.len());
            for candidate in &candidates {
                let addr: String = candidate.try_get("address")?;
                // A lease that ran out and that nothing cleared: its claim is lost (ADR 0025). The table holds only
                // pending messages, so a message that is gone counts nothing.
                if let Some(lost) = candidate.try_get::<Option<String>, _>("lost")? {
                    sqlx::query("UPDATE messages SET lost_claims = lost_claims + 1 WHERE id = $1")
                        .bind(lost)
                        .execute(&mut *tx.c)
                        .await?;
                }
                let head = sqlx::query(concat!(
                    "SELECT ",
                    message_columns!(),
                    " FROM messages WHERE actor_address = $1 ORDER BY deliver_at, seq LIMIT 1"
                ))
                .bind(&addr)
                .fetch_optional(&mut *tx.c)
                .await?;
                let head = head.as_ref().map(message).transpose()?;
                let Some(head) = head.filter(|h| h.deliver_at <= now) else {
                    return Err(corrupt(format!("next_due_at out of sync for {addr}")));
                };
                let claimed = Message { attempt: head.attempt + 1, ..head };
                sqlx::query("UPDATE messages SET attempt = $1 WHERE id = $2")
                    .bind(claimed.attempt as i32)
                    .bind(claimed.id.as_str())
                    .execute(&mut *tx.c)
                    .await?;
                let epoch: i64 = sqlx::query_scalar(
                    "UPDATE actors SET epoch = nextval('epoch_seq'), lease_owner = $1, lease_until = $2, lease_message = $3,
                         claimed_at = $5
                     WHERE address = $4 RETURNING epoch",
                )
                .bind(node.as_str())
                .bind(lease_until)
                .bind(claimed.id.as_str())
                .bind(&addr)
                .bind(now)
                .fetch_one(&mut *tx.c)
                .await?;
                claims.push(Claim {
                    actor: address(addr)?,
                    epoch,
                    message: claimed,
                    state: candidate.try_get("state")?,
                    version: candidate.try_get("version")?,
                    claimed_at: now,
                    lease_until,
                });
            }
            commit(claims)
        })
    }

    async fn renew(&self, address: &ActorAddress, epoch: i64, ttl: Duration) -> StoreResult<RenewResult> {
        transaction!(self, Access::Write, |tx| -> RenewResult {
            let held: Option<(Option<i64>, Option<Timestamp>)> = sqlx::query_as(
                "SELECT cancel_epoch, lease_until FROM actors
                 WHERE address = $1 AND epoch = $2 AND lease_owner IS NOT NULL FOR UPDATE",
            )
            .bind(address.as_str())
            .bind(epoch)
            .fetch_optional(&mut *tx.c)
            .await?;
            let Some((cancel_epoch, held_until)) = held else {
                return commit(RenewResult::LeaseLost);
            };
            let requested = time::truncate(time::add(tx.now().await?, ttl).map_err(|e| invalid(e.0))?);
            // Never shorter than the lease it holds, under the row lock (ADR 0037).
            let lease_until = held_until.map_or(requested, |held| held.max(requested));
            sqlx::query("UPDATE actors SET lease_until = $1 WHERE address = $2")
                .bind(lease_until)
                .bind(address.as_str())
                .execute(&mut *tx.c)
                .await?;
            commit(if cancel_epoch == Some(epoch) {
                RenewResult::CancelRequested(lease_until)
            } else {
                RenewResult::Renewed(lease_until)
            })
        })
    }

    async fn release(&self, address: &ActorAddress, epoch: i64) -> StoreResult<()> {
        transaction!(self, Access::Write, |tx| -> () {
            let t: Option<String> = sqlx::query_scalar(
                "UPDATE actors SET lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL
                 WHERE address = $1 AND epoch = $2 AND lease_owner IS NOT NULL
                 RETURNING type",
            )
            .bind(address.as_str())
            .bind(epoch)
            .fetch_optional(&mut *tx.c)
            .await?;
            if let Some(t) = t {
                tx.notify(t);
            }
            commit(())
        })
    }

    async fn next_due_at(&self, types: &BTreeMap<TypeName, String>, owner: &NodeId) -> StoreResult<Option<Timestamp>> {
        if types.is_empty() {
            return Ok(None);
        }
        let (names, hashes) = names_and_hashes(types);
        transaction!(self, Access::Lookup, |tx| -> Option<Timestamp> {
            let now = tx.now().await?;
            let at: Option<Timestamp> = sqlx::query_scalar(
                "SELECT min(CASE WHEN lease_owner IS NOT NULL AND lease_until > $1 THEN greatest(next_due_at, lease_until)
                                 ELSE next_due_at END)
                 FROM actors WHERE next_due_at IS NOT NULL AND NOT paused AND type = ANY (ARRAY(
                       SELECT t.name FROM actor_types t, unnest($2::text[], $4::text[]) AS c (name, hash)
                       WHERE t.name = c.name AND t.contract_hash = c.hash AND NOT t.paused))
                   AND (pinned_to IS NULL OR pinned_to = $3)",
            )
            .bind(now)
            .bind(&names)
            .bind(owner.as_str())
            .bind(&hashes)
            .fetch_one(&mut *tx.c)
            .await?;
            commit(at)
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
        transaction!(self, Access::Listing, |tx| -> Page<Message> {
            let rows = match after {
                None => {
                    sqlx::query(concat!(
                        "SELECT ",
                        message_columns!(),
                        " FROM messages WHERE actor_address = $1 ORDER BY deliver_at, seq LIMIT $2"
                    ))
                    .bind(address.as_str())
                    .bind(limit as i64 + 1)
                    .fetch_all(&mut *tx.c)
                    .await?
                }
                Some((at, seq)) => {
                    sqlx::query(concat!(
                        "SELECT ",
                        message_columns!(),
                        " FROM messages WHERE actor_address = $1 AND (deliver_at, seq) > ($2, $3)
                         ORDER BY deliver_at, seq LIMIT $4"
                    ))
                    .bind(address.as_str())
                    .bind(lower_bound(time::from_micros(at)))
                    .bind(seq)
                    .bind(limit as i64 + 1)
                    .fetch_all(&mut *tx.c)
                    .await?
                }
            };
            let messages = rows.iter().map(message).collect::<Result<Vec<_>, _>>()?;
            commit(support::page_of(messages, limit, support::mailbox_cursor))
        })
    }

    async fn list_pending(
        &self,
        filter: &MessageFilter,
        cursor: Option<&PageCursor>,
        limit: usize,
    ) -> StoreResult<Page<Message>> {
        check_limit(limit)?;
        let after = cursor.map(|cursor| PendingAfter::decode(cursor, filter.overdue)).transpose()?;
        transaction!(self, Access::Listing, |tx| -> Page<Message> {
            if filter.bound().is_some() {
                tx.one_snapshot().await?;
            }
            let page = PendingPage { filter, now: tx.now().await?, after: after.clone() };
            let rows = page.page(limit).build().fetch_all(&mut *tx.c).await?;
            let items = rows.iter().map(message).collect::<Result<Vec<_>, _>>()?;
            let cursor = if filter.overdue { support::overdue_cursor } else { support::pending_cursor };
            let mut edge = None;
            if let Some(bound) = filter.bound().filter(|_| items.len() <= limit)
                && let Some(row) = page.edge(bound).build().fetch_optional(&mut *tx.c).await?
            {
                let at = time::to_micros(row.try_get("at")?);
                let address: String = row.try_get("address")?;
                edge = Some(support::pending_edge(at, row.try_get("seq")?, &address, filter.overdue));
            }
            commit(support::page_within(items, limit, cursor, edge))
        })
    }

    async fn cancel(&self, id: &MessageId) -> StoreResult<CancelResult> {
        transaction!(self, Access::Write, |tx| -> CancelResult {
            let addr: Option<String> = sqlx::query_scalar("SELECT actor_address FROM messages WHERE id = $1")
                .bind(id.as_str())
                .fetch_optional(&mut *tx.c)
                .await?;
            let t = match &addr {
                Some(addr) => lock_actor(tx, addr).await?,
                None => None,
            };
            // Read again under the instance lock: the message may have left the mailbox in the meantime.
            let row = match t {
                Some(_) => {
                    sqlx::query(concat!("SELECT ", message_columns!(), " FROM messages WHERE id = $1"))
                        .bind(id.as_str())
                        .fetch_optional(&mut *tx.c)
                        .await?
                }
                None => None,
            };
            let (Some(t), Some(row)) = (t, row) else {
                return commit(match live_outcome(tx, id).await? {
                    Some(o) => CancelResult::AlreadyFinished(o),
                    None => CancelResult::NotFound,
                });
            };
            let message = message(&row)?;
            let lease: Option<Option<Timestamp>> = sqlx::query_scalar(
                "SELECT lease_until FROM actors WHERE address = $1 AND lease_message = $2 AND lease_owner IS NOT NULL",
            )
            .bind(message.to.as_str())
            .bind(id.as_str())
            .fetch_optional(&mut *tx.c)
            .await?;
            if let Some(lease_until) = lease {
                let now = tx.now().await?;
                if lease_until.is_some_and(|until| until > now) {
                    return commit(CancelResult::Running);
                }
                // Void the expired lease so that the stale turn cannot commit.
                sqlx::query(
                    "UPDATE actors SET lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL
                     WHERE address = $1",
                )
                .bind(message.to.as_str())
                .execute(&mut *tx.c)
                .await?;
            }
            let outcome = finish(tx, &message, OutcomeStatus::Cancelled, None, None).await?;
            refresh_next_due(tx, message.to.as_str()).await?;
            if lease.is_some() {
                tx.notify(t);
            }
            commit(CancelResult::Cancelled(outcome))
        })
    }

    async fn deliver_now(&self, id: &MessageId) -> StoreResult<DeliverNowResult> {
        transaction!(self, Access::Write, |tx| -> DeliverNowResult {
            let addr: Option<String> = sqlx::query_scalar("SELECT actor_address FROM messages WHERE id = $1")
                .bind(id.as_str())
                .fetch_optional(&mut *tx.c)
                .await?;
            let t = match &addr {
                Some(addr) => lock_actor(tx, addr).await?,
                None => None,
            };
            // Read again under the instance lock: the message may have left the mailbox in the meantime.
            let row = match t {
                Some(_) => {
                    sqlx::query(concat!("SELECT ", message_columns!(), " FROM messages WHERE id = $1"))
                        .bind(id.as_str())
                        .fetch_optional(&mut *tx.c)
                        .await?
                }
                None => None,
            };
            let (Some(t), Some(row)) = (t, row) else {
                return commit(match live_outcome(tx, id).await? {
                    Some(o) => DeliverNowResult::AlreadyFinished(o),
                    None => DeliverNowResult::NotFound,
                });
            };
            let message = message(&row)?;
            let now = tx.now().await?;
            let running: Option<i32> = sqlx::query_scalar(
                "SELECT 1 FROM actors WHERE address = $1 AND lease_message = $2 AND lease_owner IS NOT NULL
                   AND lease_until > $3",
            )
            .bind(message.to.as_str())
            .bind(id.as_str())
            .bind(now)
            .fetch_optional(&mut *tx.c)
            .await?;
            if running.is_some() {
                return commit(DeliverNowResult::Running);
            }
            let seq: i64 = sqlx::query_scalar(
                "UPDATE messages SET deliver_at = $1, seq = nextval('message_seq') WHERE id = $2 RETURNING seq",
            )
            .bind(now)
            .bind(id.as_str())
            .fetch_one(&mut *tx.c)
            .await?;
            refresh_next_due(tx, message.to.as_str()).await?;
            tx.notify(t);
            commit(DeliverNowResult::Delivered(Message { deliver_at: now, seq, ..message }))
        })
    }

    async fn set_paused(&self, address: &ActorAddress, paused: bool) -> StoreResult<bool> {
        transaction!(self, Access::Write, |tx| -> bool {
            let t: Option<String> =
                sqlx::query_scalar("UPDATE actors SET paused = $1 WHERE address = $2 RETURNING type")
                    .bind(paused)
                    .bind(address.as_str())
                    .fetch_optional(&mut *tx.c)
                    .await?;
            if t.is_some() {
                tx.changes.add(address);
            }
            if let (Some(t), false) = (&t, paused) {
                tx.notify(t.clone());
            }
            commit(t.is_some())
        })
    }

    async fn set_paused_many(
        &self,
        selection: &ActorSelection,
        paused: bool,
        limit: usize,
    ) -> StoreResult<(u64, bool)> {
        check_limit(limit)?;
        transaction!(self, Access::WriteListed, |tx| -> (u64, bool) {
            let mut select = match selection {
                ActorSelection::Matching(filter) => {
                    actors_page("address, type", &filter.clone().paused(!paused), None, limit)
                }
                ActorSelection::Addresses(addresses) => {
                    let mut q = QueryBuilder::new("SELECT address, type FROM actors WHERE address = ANY (");
                    q.push_bind(addresses.iter().map(ActorAddress::to_string).collect::<Vec<_>>());
                    q.push(") AND paused = ").push_bind(!paused);
                    q.push(" ORDER BY address LIMIT ").push_bind(limit as i64 + 1);
                    q
                }
            };
            // The locks are taken in address order, as those of a commit. A row that another transaction changed
            // meanwhile is checked again, and does not count for the limit when it has the wanted flag by then.
            select.push(" FOR UPDATE");
            let mut found: Vec<(String, String)> = select.build_query_as().fetch_all(&mut *tx.c).await?;
            let more = found.len() > limit;
            found.truncate(limit);
            let addresses: Vec<&str> = found.iter().map(|(address, _)| address.as_str()).collect();
            sqlx::query("UPDATE actors SET paused = $1 WHERE address = ANY ($2)")
                .bind(paused)
                .bind(&addresses)
                .execute(&mut *tx.c)
                .await?;
            for (address, t) in &found {
                tx.changed(address);
                if !paused {
                    tx.notify(t.clone());
                }
            }
            commit((found.len() as u64, more))
        })
    }

    async fn purge(&self, address: &ActorAddress) -> StoreResult<Option<u64>> {
        transaction!(self, Access::Write, |tx| -> Option<u64> { commit(purge_in(tx, address.as_str(), None).await?) })
    }

    async fn status(&self, id: &MessageId) -> StoreResult<Option<MessageStatus>> {
        transaction!(self, Access::Lookup, |tx| -> Option<MessageStatus> { commit(status_in(tx, id).await?) })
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
        transaction!(self, Access::Listing, |tx| -> Page<MessageStatus> {
            let (cutoff, now) = (tx.cutoff().await?, tx.now().await?);
            // The ids first, from the pending messages and the visible outcomes; then each one's status.
            let ids: Vec<String> = sqlx::query_scalar(concat!(
                "SELECT id FROM (
                     SELECT id FROM messages WHERE caused_by = $1 AND id > $2
                     UNION
                     SELECT message_id FROM outcomes WHERE caused_by = $1 AND message_id > $2 AND ",
                visible!(3, 4),
                ") AS caused ORDER BY id LIMIT $5"
            ))
            .bind(id.as_str())
            .bind(after)
            .bind(cutoff)
            .bind(now)
            .bind(limit as i64 + 1)
            .fetch_all(&mut *tx.c)
            .await?;
            let ids = ids.into_iter().map(message_id).collect::<Result<Vec<_>, _>>()?;
            let page = support::page_of(ids, limit, |id| PageCursor(id.to_string()));
            tx.keep_plans().await?;
            let mut items = Vec::with_capacity(page.items.len());
            for id in &page.items {
                items.extend(status_in(tx, id).await?);
            }
            commit(Page::new(items, page.next))
        })
    }

    async fn stats(&self, prefix: &str) -> StoreResult<StoreStats> {
        transaction!(self, Access::Listing, |tx| -> StoreStats {
            let (cutoff, now) = (tx.cutoff().await?, tx.now().await?);
            let upper = upper_bound(prefix);
            let mut types: BTreeMap<TypeName, TypeStats> = BTreeMap::new();
            // Each count from an index of its own, by the type in the address: a row of `actors` has the state in it.
            for (which, count) in [
                ("", (|t| &mut t.actors) as fn(&mut TypeStats) -> &mut u64),
                (" AND paused", |t| &mut t.paused),
                (" AND lease_owner IS NOT NULL AND lease_until > $4", |t| &mut t.running),
            ] {
                let sql = format!(
                    "SELECT split_part(address, '/', 1), count(*) FROM actors
                     WHERE address >= $1 AND address < $2 AND starts_with(address, $3){which} GROUP BY 1"
                );
                let mut query = sqlx::query_as(AssertSqlSafe(sql)).bind(prefix).bind(&upper).bind(prefix);
                if which.contains("$4") {
                    query = query.bind(now);
                }
                let rows: Vec<(String, i64)> = query.fetch_all(&mut *tx.c).await?;
                for (name, n) in rows {
                    *count(types.entry(type_name(name)?).or_default()) = n as u64;
                }
            }
            let messages: Vec<(String, i64, i64, Option<Timestamp>)> = sqlx::query_as(
                "SELECT split_part(actor_address, '/', 1), count(*), count(*) FILTER (WHERE deliver_at <= $4),
                     min(deliver_at) FILTER (WHERE deliver_at <= $4)
                 FROM messages
                 WHERE actor_address >= $1 AND actor_address < $2 AND starts_with(actor_address, $3) GROUP BY 1",
            )
            .bind(prefix)
            .bind(&upper)
            .bind(prefix)
            .bind(now)
            .fetch_all(&mut *tx.c)
            .await?;
            for (name, pending, due, oldest_due) in messages {
                let counts = types.entry(type_name(name)?).or_default();
                (counts.pending, counts.due) = (pending as u64, due as u64);
                counts.oldest_due = oldest_due.map(time::truncate);
            }
            let failures: Vec<(String, i64, i64)> = sqlx::query_as(concat!(
                "SELECT split_part(actor_address, '/', 1), count(*),
                     count(*) FILTER (WHERE retried_by IS NULL AND dismissed_at IS NULL)
                 FROM outcomes WHERE status = 'failed'
                 AND actor_address >= $1 AND actor_address < $2 AND starts_with(actor_address, $3) AND ",
                visible!(4, 5),
                " GROUP BY 1"
            ))
            .bind(prefix)
            .bind(&upper)
            .bind(prefix)
            .bind(cutoff)
            .bind(now)
            .fetch_all(&mut *tx.c)
            .await?;
            for (name, failed, open) in failures {
                let counts = types.entry(type_name(name)?).or_default();
                (counts.failed, counts.open_failed) = (failed as u64, open as u64);
            }
            commit(StoreStats::of(types))
        })
    }

    async fn sweep_expired(&self) -> StoreResult<u64> {
        let removed = self.sweep(REMOVE_EXPIRED).await?;
        // Hidden records lose their content (the minimal record stays for dedup).
        self.sweep(STRIP_HIDDEN).await?;
        Ok(removed)
    }

    // ---- nodes and running turns ----

    async fn projection_source(&self, address: &ActorAddress) -> StoreResult<Option<(ActorRecord, Life)>> {
        transaction!(self, Access::Lookup, |tx| -> Option<(ActorRecord, Life)> {
            let row = sqlx::query(concat!("SELECT ", actor_columns!(), ", life FROM actors WHERE address = $1"))
                .bind(address.as_str())
                .fetch_optional(&mut *tx.c)
                .await?;
            commit(row.map(|row| Ok::<_, TxError>((actor_record(&row)?, life_of(&row)?))).transpose()?)
        })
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
        let rows = &rows;
        transaction!(self, Access::Write, |tx| -> ReplaceResult {
            // The name's shared lock, then the source's exclusive one, always in this order (ADR 0102). The actor's
            // row is not locked: claims skip locked rows, and a commit would wait for this write.
            tx.lock_name(name, true).await?;
            tx.lock_sources(&[source.as_str()]).await?;
            if projection_superseded(tx, name, version).await? {
                return commit(ReplaceResult::Superseded);
            }
            let actor = sqlx::query("SELECT life, created_at, version FROM actors WHERE address = $1")
                .bind(source.as_str())
                .fetch_optional(&mut *tx.c)
                .await?;
            let Some(actor) = actor else {
                return commit(ReplaceResult::Gone);
            };
            if life_of(&actor)? != life || version_of_source > actor.try_get::<i64, _>("version")? {
                return commit(ReplaceResult::Stale);
            }
            let v = i64::from(version);
            // An older snapshot of this life than the last one written is stale; an older one than the actor's is not.
            let written: Option<i64> = sqlx::query_scalar(
                "SELECT source_version FROM projection_sources
                 WHERE name = $1 AND version = $2 AND source = $3 AND source_life = $4 AND source_created_at = $5",
            )
            .bind(name)
            .bind(v)
            .bind(source.as_str())
            .bind(life.id)
            .bind(life.created_at)
            .fetch_optional(&mut *tx.c)
            .await?;
            if written.is_some_and(|written| version_of_source < written) {
                return commit(ReplaceResult::Stale);
            }
            // One statement with arrays: 10,000 rows of single parameters pass the 65,535 of a statement.
            let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
            let ords: Vec<i64> = rows.iter().map(|r| r.ord).collect();
            let filters: Vec<Value> = rows.iter().map(|r| projection::filters_json(&r.filters)).collect();
            let values: Vec<&Value> = rows.iter().map(|r| &r.row).collect();
            if let Some(before) = written {
                // PostgreSQL compares: a `jsonb` writes a number such as 1e2 in its own way.
                let same: bool = sqlx::query_scalar(
                    "SELECT count(*) = cardinality($4::text[])
                         AND count(*) = count(*) FILTER (WHERE p.ord = t.o AND p.filters = t.f AND p.row = t.r)
                     FROM projection_rows p
                     LEFT JOIN unnest($4::text[], $5::bigint[], $6::jsonb[], $7::jsonb[]) AS t(k, o, f, r) ON t.k = p.key
                     WHERE p.name = $1 AND p.version = $2 AND p.source = $3",
                )
                .bind(name)
                .bind(v)
                .bind(source.as_str())
                .bind(&keys)
                .bind(&ords)
                .bind(&filters)
                .bind(&values)
                .fetch_one(&mut *tx.c)
                .await?;
                if same {
                    if before < version_of_source {
                        sqlx::query(
                            "UPDATE projection_sources SET source_version = $4
                             WHERE name = $1 AND version = $2 AND source = $3",
                        )
                        .bind(name)
                        .bind(v)
                        .bind(source.as_str())
                        .bind(version_of_source)
                        .execute(&mut *tx.c)
                        .await?;
                    }
                    return commit(ReplaceResult::Unchanged { before });
                }
            }
            let now = tx.now().await?;
            sqlx::query(
                "INSERT INTO projections (name, version, complete, created_at) VALUES ($1, $2, false, $3)
                 ON CONFLICT (name, version) DO NOTHING",
            )
            .bind(name)
            .bind(v)
            .bind(now)
            .execute(&mut *tx.c)
            .await?;
            sqlx::query(
                "INSERT INTO projection_sources
                     (name, version, source, source_life, source_created_at, source_version)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (name, version, source)
                 DO UPDATE SET source_life = excluded.source_life,
                     source_created_at = excluded.source_created_at,
                     source_version = excluded.source_version",
            )
            .bind(name)
            .bind(v)
            .bind(source.as_str())
            .bind(life.id)
            .bind(life.created_at)
            .bind(version_of_source)
            .execute(&mut *tx.c)
            .await?;
            sqlx::query("DELETE FROM projection_rows WHERE name = $1 AND version = $2 AND source = $3")
                .bind(name)
                .bind(v)
                .bind(source.as_str())
                .execute(&mut *tx.c)
                .await?;
            sqlx::query(
                "INSERT INTO projection_rows (name, version, source, key, ord, filters, row)
                 SELECT $1, $2, $3, k, o, f, r FROM unnest($4::text[], $5::bigint[], $6::jsonb[], $7::jsonb[])
                     AS t(k, o, f, r)",
            )
            .bind(name)
            .bind(v)
            .bind(source.as_str())
            .bind(&keys)
            .bind(&ords)
            .bind(&filters)
            .bind(&values)
            .execute(&mut *tx.c)
            .await?;
            commit(ReplaceResult::Replaced)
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
        let types: Vec<&str> = types.iter().map(TypeName::as_str).collect();
        let after = cursor.map_or("", |c| c.0.as_str());
        let types = &types;
        transaction!(self, Access::Listing, |tx| -> Page<Behind> {
            let rows: Vec<(String, i64)> = sqlx::query_as(
                "SELECT a.address, a.version FROM actors a
                 LEFT JOIN projection_sources s ON s.name = $1 AND s.version = $2 AND s.source = a.address
                 WHERE a.type = ANY ($3) AND a.address > $4
                     AND (s.source IS NULL OR s.source_life <> a.life OR s.source_created_at <> a.created_at
                         OR s.source_version <> a.version)
                 ORDER BY a.address LIMIT $5",
            )
            .bind(name)
            .bind(i64::from(version))
            .bind(types)
            .bind(after)
            .bind(limit as i64 + 1)
            .fetch_all(&mut *tx.c)
            .await?;
            let items = rows
                .into_iter()
                .map(|(a, version)| Ok(Behind { address: address(a)?, version }))
                .collect::<Result<Vec<_>, TxError>>()?;
            commit(support::page_of(items, limit, |b| PageCursor(b.address.to_string())))
        })
    }

    async fn projection_types(&self, name: &str, types: &BTreeSet<TypeName>) -> StoreResult<BTreeSet<TypeName>> {
        let names: Vec<&str> = types.iter().map(TypeName::as_str).collect();
        let names = &names;
        transaction!(self, Access::Listing, |tx| -> BTreeSet<TypeName> {
            // `0` is the character after `/`. By the version and the source: a step in the primary key for each version.
            let handled: Vec<String> = sqlx::query_scalar(
                r#"SELECT t.name FROM unnest($2::text[]) AS t (name) WHERE EXISTS (
                     SELECT 1 FROM projection_sources s
                     WHERE s.name = $1 AND s.version = ANY (ARRAY(SELECT version FROM projections WHERE name = $1))
                         AND s.source > (t.name || '/') COLLATE "C" AND s.source < (t.name || '0') COLLATE "C")"#,
            )
            .bind(name)
            .bind(names)
            .fetch_all(&mut *tx.c)
            .await?;
            commit(types.iter().filter(|t| handled.iter().any(|h| h == t.as_str())).cloned().collect())
        })
    }

    async fn complete_projection(&self, name: &str, version: u32) -> StoreResult<CompleteResult> {
        transaction!(self, Access::Write, |tx| -> CompleteResult {
            tx.lock_name(name, false).await?;
            if projection_superseded(tx, name, version).await? {
                return commit(CompleteResult::Superseded);
            }
            let now = tx.now().await?;
            let v = i64::from(version);
            sqlx::query(
                "INSERT INTO projections (name, version, complete, created_at) VALUES ($1, $2, true, $3)
                 ON CONFLICT (name, version) DO UPDATE SET complete = true",
            )
            .bind(name)
            .bind(v)
            .bind(now)
            .execute(&mut *tx.c)
            .await?;
            // The rows, then the handled snapshots, as an actor's delete removes them; a deadlock with one is re-run.
            for sql in [
                "DELETE FROM projection_rows WHERE name = $1 AND version < $2",
                "DELETE FROM projection_sources WHERE name = $1 AND version < $2",
                "DELETE FROM projections WHERE name = $1 AND version < $2",
            ] {
                sqlx::query(sql).bind(name).bind(v).execute(&mut *tx.c).await?;
            }
            commit(CompleteResult::Completed)
        })
    }

    async fn stored_projections(&self) -> StoreResult<Vec<StoredProjection>> {
        transaction!(self, Access::Lookup, |tx| -> Vec<StoredProjection> {
            let rows: Vec<(String, i64, bool, Timestamp)> =
                sqlx::query_as("SELECT name, version, complete, created_at FROM projections ORDER BY name, version")
                    .fetch_all(&mut *tx.c)
                    .await?;
            let versions = rows
                .into_iter()
                .map(|(name, version, complete, created_at)| {
                    let version =
                        u32::try_from(version).map_err(|_| corrupt(format!("projection version {version}")))?;
                    let created_at = time::truncate(created_at);
                    Ok((name, StoredProjectionVersion { version, complete, created_at }))
                })
                .collect::<Result<Vec<_>, TxError>>()?;
            commit(StoredProjection::group(versions))
        })
    }

    async fn projection_versions(&self, name: &str) -> StoreResult<Vec<ProjectionVersion>> {
        transaction!(self, Access::Lookup, |tx| -> Vec<ProjectionVersion> {
            let rows: Vec<(i64, bool)> =
                sqlx::query_as("SELECT version, complete FROM projections WHERE name = $1 ORDER BY version")
                    .bind(name)
                    .fetch_all(&mut *tx.c)
                    .await?;
            let versions = rows
                .into_iter()
                .map(|(version, complete)| {
                    let version =
                        u32::try_from(version).map_err(|_| corrupt(format!("projection version {version}")))?;
                    Ok(ProjectionVersion { version, complete })
                })
                .collect::<Result<Vec<_>, TxError>>()?;
            commit(versions)
        })
    }

    async fn remove_projection(&self, name: &str) -> StoreResult<RemoveResult> {
        transaction!(self, Access::Write, |tx| -> RemoveResult {
            tx.lock_name(name, false).await?;
            // The rows, then the handled snapshots, as a completion and an actor's delete remove them; a deadlock with
            // the latter, which takes the source stripes instead, is re-run.
            for sql in ["DELETE FROM projection_rows WHERE name = $1", "DELETE FROM projection_sources WHERE name = $1"]
            {
                sqlx::query(sql).bind(name).execute(&mut *tx.c).await?;
            }
            let removed = sqlx::query("DELETE FROM projections WHERE name = $1").bind(name).execute(&mut *tx.c).await?;
            let versions = removed.rows_affected();
            commit(if versions == 0 { RemoveResult::Absent } else { RemoveResult::Removed { versions } })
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
        let after = &after;
        transaction!(self, Access::Listing, |tx| -> ReadRows {
            let mut query = read_rows_query(name, version, filter, descending, after.clone(), limit);
            let rows: Vec<(Option<String>, Option<String>, Option<i64>, Option<Value>)> =
                query.build_query_as().fetch_all(&mut *tx.c).await?;
            if rows.is_empty() {
                return commit(ReadRows::Superseded);
            }
            let mut items = Vec::with_capacity(rows.len());
            for row in rows {
                if let (Some(source), Some(key), Some(ord), Some(row)) = row {
                    items.push(StoredRow { source: address(source)?, key, ord, row });
                }
            }
            commit(ReadRows::Rows(support::page_of(items, limit, projection::row_cursor)))
        })
    }

    async fn count_rows(&self, name: &str, version: u32, filter: &RowsFilter, by: &[&str]) -> StoreResult<CountRows> {
        transaction!(self, Access::Listing, |tx| -> CountRows {
            let rows: Vec<(Option<Vec<Option<String>>>, Option<i64>)> =
                count_rows_query(name, version, filter, by).build_query_as().fetch_all(&mut *tx.c).await?;
            if rows.is_empty() {
                return commit(CountRows::Superseded);
            }
            let group =
                |(values, count): (Option<Vec<_>>, Option<i64>)| Some(Group { values: values?, count: count? as u64 });
            commit(projection::count_of(rows.into_iter().filter_map(group).collect())?)
        })
    }

    async fn heartbeat_node(&self, id: &NodeId, hosted: &BTreeSet<TypeName>, details: &NodeDetails) -> StoreResult<()> {
        transaction!(self, Access::Write, |tx| -> () {
            let now = tx.now().await?;
            sqlx::query(
                "INSERT INTO nodes (id, hosted, started_at, last_seen, hostname, cicada_version, label, settings)
                 VALUES ($1, $2, $3, $3, $4, $5, $6, $7)
                 ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen,
                   hostname = excluded.hostname, cicada_version = excluded.cicada_version, label = excluded.label,
                   settings = excluded.settings",
            )
            .bind(id.as_str())
            .bind(support::hosted_to_json(hosted))
            .bind(now)
            .bind(details.hostname.as_deref())
            .bind(details.cicada_version.as_deref())
            .bind(details.label.as_deref())
            .bind(details.settings.as_ref().map(support::node_settings_to_json))
            .execute(&mut *tx.c)
            .await?;
            sqlx::query("DELETE FROM nodes WHERE last_seen < $1")
                .bind(time::sub(now, support::NODE_ROW_KEPT))
                .execute(&mut *tx.c)
                .await?;
            commit(())
        })
    }

    async fn list_nodes(&self) -> StoreResult<Vec<NodeRecord>> {
        transaction!(self, Access::Lookup, |tx| -> Vec<NodeRecord> {
            let rows = sqlx::query(
                "SELECT id, hosted, started_at, last_seen, hostname, cicada_version, label, settings
                 FROM nodes ORDER BY id",
            )
            .fetch_all(&mut *tx.c)
            .await?;
            commit(rows.iter().map(node_record).collect::<Result<Vec<_>, _>>()?)
        })
    }

    async fn remove_node(&self, id: &NodeId) -> StoreResult<()> {
        transaction!(self, Access::Write, |tx| -> () {
            sqlx::query("DELETE FROM nodes WHERE id = $1").bind(id.as_str()).execute(&mut *tx.c).await?;
            commit(())
        })
    }

    async fn record_worker(
        &self,
        id: &NodeId,
        hosted: &BTreeSet<TypeName>,
        about: Option<&WorkerAbout>,
    ) -> StoreResult<()> {
        transaction!(self, Access::Write, |tx| -> () {
            let now = tx.now().await?;
            sqlx::query(
                "INSERT INTO workers (id, hosted, first_seen, last_seen, about) VALUES ($1, $2, $3, $3, $4)
                 ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen,
                   about = excluded.about",
            )
            .bind(id.as_str())
            .bind(support::hosted_to_json(hosted))
            .bind(now)
            .bind(about.map(support::worker_about_to_json))
            .execute(&mut *tx.c)
            .await?;
            sqlx::query(
                "DELETE FROM workers WHERE last_seen < $1 AND NOT EXISTS (SELECT 1 FROM actors
                   WHERE lease_owner = workers.id AND lease_until > $2)",
            )
            .bind(time::sub(now, support::WORKER_ROW_KEPT))
            .bind(now)
            .execute(&mut *tx.c)
            .await?;
            commit(())
        })
    }

    async fn list_workers(&self) -> StoreResult<Vec<WorkerRecord>> {
        transaction!(self, Access::Lookup, |tx| -> Vec<WorkerRecord> {
            let rows = sqlx::query("SELECT id, hosted, first_seen, last_seen, about FROM workers ORDER BY id")
                .fetch_all(&mut *tx.c)
                .await?;
            commit(rows.iter().map(worker_record).collect::<Result<Vec<_>, _>>()?)
        })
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
             WHERE lease_owner IS NOT NULL AND lease_until > $1 AND address >= $2 AND address < $3
               AND starts_with(address, $2) AND address > $4 AND ($5::text IS NULL OR lease_owner = $5)
             ORDER BY address LIMIT $6"
        );
        transaction!(self, Access::Listing, |tx| -> Page<RunningTurn> {
            let now = tx.now().await?;
            let rows = sqlx::query(AssertSqlSafe(sql.clone()))
                .bind(now)
                .bind(prefix)
                .bind(upper_bound(prefix))
                .bind(after)
                .bind(node.map(NodeId::as_str))
                .bind(limit as i64 + 1)
                .fetch_all(&mut *tx.c)
                .await?;
            let turns = rows.iter().map(running_turn).collect::<Result<Vec<_>, _>>()?;
            commit(support::page_of(turns, limit, |t| PageCursor(t.actor.to_string())))
        })
    }

    async fn running_turn(&self, address: &ActorAddress) -> StoreResult<Option<RunningTurn>> {
        let sql = format!(
            "SELECT {RUNNING_TURN} FROM actors WHERE address = $1 AND lease_owner IS NOT NULL AND lease_until > $2"
        );
        transaction!(self, Access::Lookup, |tx| -> Option<RunningTurn> {
            let now = tx.now().await?;
            let row = sqlx::query(AssertSqlSafe(sql.clone()))
                .bind(address.as_str())
                .bind(now)
                .fetch_optional(&mut *tx.c)
                .await?;
            commit(row.as_ref().map(running_turn).transpose()?)
        })
    }

    async fn request_cancel(&self, address: &ActorAddress) -> StoreResult<bool> {
        transaction!(self, Access::Write, |tx| -> bool {
            if lock_actor(tx, address.as_str()).await?.is_none() {
                return commit(false);
            }
            let now = tx.now().await?;
            let updated = sqlx::query(
                "UPDATE actors SET cancel_epoch = epoch WHERE address = $1 AND lease_owner IS NOT NULL AND lease_until > $2",
            )
            .bind(address.as_str())
            .bind(now)
            .execute(&mut *tx.c)
            .await?;
            commit(updated.rows_affected() == 1)
        })
    }

    // ---- commit ----

    async fn commit(&self, request: CommitRequest) -> StoreResult<CommitResult> {
        support::check_creates(&request.creates)?;
        support::check_controls(&request.address, &request.controls)?;
        support::check_watches(&request.watches)?;
        let r = &request;
        transaction!(self, Access::Write, |tx| -> CommitResult {
            if r.cancels.contains(&r.message_id) {
                return Err(invalid(format!("A turn cannot cancel its own message {}", r.message_id)));
            }
            // The watchers of the actors of an event (a failure, a stop, the deletes) are read first, to be locked with
            // the rest.
            let failing = matches!(r.outcome, TurnOutcome::Failed(_));
            let stopping = matches!(r.state, StateChange::Stop);
            let deletes: BTreeSet<&str> = r.deletes().map(ActorAddress::as_str).collect();
            let mut first_targets = if failing { watch::failure_targets(&r.address) } else { Vec::new() };
            if stopping && !failing {
                first_targets.push(r.address.to_string());
            }
            first_targets.extend(deletes.iter().map(|a| (*a).to_owned()));
            let watchers = watchers_of(tx, &first_targets).await?;
            // Lock every instance this commit touches, in address order, so that concurrent commits cannot deadlock.
            // The targets of `watch_existing` are among them: their lock decides whether they are there (ADR 0063).
            let existing = support::existing_targets(&r.watches);
            let touched: BTreeSet<&str> = std::iter::once(r.address.as_str())
                .chain(r.creates.iter().map(|c| c.address.as_str()))
                .chain(r.sends.iter().map(|s| s.to.as_str()))
                .chain(r.controls.iter().map(|c| c.actor.as_str()))
                .chain(watchers.iter().map(String::as_str))
                .chain(existing.iter().map(|a| a.as_str()))
                .collect();
            let touched: Vec<&str> = touched.into_iter().collect();
            let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
                "SELECT address, type, parent FROM actors WHERE address = ANY ($1) ORDER BY address FOR UPDATE",
            )
            .bind(&touched)
            .fetch_all(&mut *tx.c)
            .await?;
            let mut types = HashMap::new();
            let mut parents = HashMap::new();
            let mut locked = HashSet::new();
            for (address, t, parent) in rows {
                locked.insert(address.clone());
                types.insert(address.clone(), t);
                parents.insert(address, parent);
            }
            // A target of `watch_existing` is there when this lock found its row, before the creates insert theirs: a
            // delete by another transaction committed before it, or waits for it and then finds the watch.
            let absent: HashSet<&ActorAddress> =
                existing.into_iter().filter(|a| !locked.contains(a.as_str())).collect();
            let held: Option<(Option<String>, String, Option<Timestamp>)> = sqlx::query_as(
                "SELECT lease_message, lease_owner, claimed_at FROM actors
                 WHERE address = $1 AND epoch = $2 AND lease_owner IS NOT NULL",
            )
            .bind(r.address.as_str())
            .bind(r.epoch)
            .fetch_optional(&mut *tx.c)
            .await?;
            let Some((Some(claimed), owner, started_at)) = held else { return commit(CommitResult::LeaseLost) };
            let ran = Ran::by(node_id(owner)?, started_at, r.cause);
            if claimed != r.message_id.as_str() {
                return Err(invalid(format!(
                    "Message {} is not the message claimed under epoch {}",
                    r.message_id, r.epoch
                )));
            }

            // Hold the registrations of every created instance's type in place until this transaction ends, so that
            // `remove_type` either sees the new instances or runs first and this commit is rejected. Before the clock
            // is read, like every other lock.
            let mut created_types: Vec<&str> = r.creates.iter().map(|c| c.address.type_name().as_str()).collect();
            created_types.sort_unstable();
            created_types.dedup();
            if !created_types.is_empty() {
                let registered: Vec<String> = sqlx::query_scalar(
                    "SELECT name FROM actor_types WHERE name = ANY ($1) ORDER BY name FOR KEY SHARE",
                )
                .bind(&created_types)
                .fetch_all(&mut *tx.c)
                .await?;
                if registered.len() < created_types.len() {
                    let missing = r
                        .creates
                        .iter()
                        .find(|c| !registered.iter().any(|name| name == c.address.type_name().as_str()))
                        .map(|c| c.address.clone())
                        .expect("a created type is missing");
                    return Ok(Done::Rollback(CommitResult::Rejected(format!(
                        "Create of {missing}: its type is not registered"
                    ))));
                }
            }
            // A delete of an ancestor would remove this instance. Its ancestors stay while its row is locked: removing
            // one removes it too.
            if !deletes.is_empty() {
                let named: Vec<&str> = deletes.iter().copied().collect();
                let ancestors: Vec<String> = sqlx::query_scalar(
                    "WITH RECURSIVE up (address) AS (
                         SELECT parent FROM actors WHERE address = $1
                         UNION
                         SELECT actors.parent FROM actors JOIN up ON actors.address = up.address
                     )
                     SELECT address FROM up WHERE address = ANY ($2)",
                )
                .bind(r.address.as_str())
                .bind(&named)
                .fetch_all(&mut *tx.c)
                .await?;
                if let Some(ancestor) = r.deletes().find(|d| ancestors.iter().any(|a| a == d.as_str())) {
                    let reason = support::ancestor_delete_reason(ancestor, &r.address);
                    return Ok(Done::Rollback(CommitResult::Rejected(reason)));
                }
            }
            // The labels of each create, a child's merged with this instance's locked row (ADR 0098), whether it exists
            // or not. The creates of one address agree on them.
            let own = if r.creates.iter().any(|c| c.child) {
                let stored: Value = sqlx::query_scalar("SELECT labels FROM actors WHERE address = $1")
                    .bind(r.address.as_str())
                    .fetch_one(&mut *tx.c)
                    .await?;
                labels(stored)?
            } else {
                BTreeMap::new()
            };
            let mut create_labels: HashMap<&str, BTreeMap<String, String>> = HashMap::new();
            for create in &r.creates {
                match support::create_labels(create, &own) {
                    Ok(labels) => create_labels.insert(create.address.as_str(), labels),
                    Err(reason) => return Ok(Done::Rollback(CommitResult::Rejected(reason))),
                };
            }

            // 3. deletes: the tree of each actor a delete names that is there, locked level by level after the rows
            // above, before the clock is read.
            let mut deleted: BTreeSet<String> = BTreeSet::new();
            for target in &deletes {
                if locked.contains(*target) && !deleted.contains(*target) {
                    deleted.extend(lock_tree(tx, target).await?);
                }
            }
            // A send to an instance that is not there after the deletes creates it, when its type has a first state.
            let mut of_sends: Vec<ActorCreate> = Vec::new();
            for send in &r.sends {
                let to = send.to.as_str();
                if (!types.contains_key(to) || deleted.contains(to))
                    && !r.creates.iter().chain(&of_sends).any(|c| c.address == send.to)
                    && let Some(state) = first_state(tx, send.to.type_name().as_str()).await?
                {
                    create_labels.insert(to, BTreeMap::new());
                    of_sends.push(support::create_of_send(&send.to, state));
                }
            }
            let all_creates: Vec<&ActorCreate> = r.creates.iter().chain(&of_sends).collect();
            // 4. creates: an instance that did not exist when locking is inserted and locked now, *before* the clock is
            // read. A concurrent transaction creating (and enqueueing to) the same instance is thus waited for here, so
            // the clock reading below follows it and our sends cannot sort before its messages. For an address that
            // the commit also deletes, the row this inserts is its own: it is the create, and nothing is removed. A
            // row that another caller created in between is locked now, removed with its tree and created again below.
            let mut creates = all_creates.clone();
            creates.sort_by(|a, b| a.address.as_str().cmp(b.address.as_str()));
            for create in creates {
                let at = create.address.as_str();
                if !types.contains_key(at) {
                    let parent = create.child.then_some(r.address.as_str());
                    let (t, parent, inserted) = create_and_lock(tx, create, parent, &create_labels[at]).await?;
                    locked.insert(at.to_owned());
                    types.insert(at.to_owned(), t);
                    parents.insert(at.to_owned(), parent);
                    if !inserted && deletes.contains(at) {
                        deleted.extend(lock_tree(tx, at).await?);
                    }
                }
            }
            locked.extend(deleted.iter().cloned());
            // A child create never takes over an instance: one that exists after the deletes with another parent or
            // none rejects the commit. Only this commit can create a child of its own instance, whose lock it holds.
            let foreign =
                r.creates.iter().filter(|c| c.child && !deleted.contains(c.address.as_str())).find(|c| {
                    parents.get(c.address.as_str()).cloned().flatten().as_deref() != Some(r.address.as_str())
                });
            if let Some(create) = foreign {
                return Ok(Done::Rollback(CommitResult::Rejected(support::foreign_child_reason(
                    &create.address,
                    &r.address,
                ))));
            }
            // A stop removes the tree as it is after the deletes and the creates, locked now, before the clock is read:
            // the children this commit creates are in it, also those it creates again after a delete; what the deletes
            // remove is not, also when this commit creates it again as an independent instance.
            let tree: Vec<String> = match r.state {
                StateChange::Stop => {
                    let mut tree: BTreeSet<String> =
                        lock_tree(tx, r.address.as_str()).await?.into_iter().filter(|a| !deleted.contains(a)).collect();
                    let again = r.creates.iter().filter(|c| c.child && deleted.contains(c.address.as_str()));
                    tree.extend(again.map(|c| c.address.to_string()));
                    tree.into_iter().collect()
                }
                _ => Vec::new(),
            };
            locked.extend(tree.iter().cloned());
            // Every removed actor. The watchers of those whose watchers were not read first are locked after the trees.
            let removed: Vec<String> =
                deleted.iter().chain(&tree).cloned().collect::<BTreeSet<_>>().into_iter().collect();
            let later: Vec<String> = removed.iter().filter(|a| !first_targets.contains(a)).cloned().collect();
            lock_watchers_of(tx, &later, &mut locked).await?;
            // The turn's watches, in the order of its calls, under this instance's lock; an existing one of an absent
            // actor is a Stopped and removes the pair. Then the watches of the event are read again.
            let mut absent_notices = Vec::new();
            for change in &r.watches {
                if let WatchTarget::Actor(actor) = &change.target
                    && change.existing
                    && absent.contains(actor)
                {
                    sqlx::query("DELETE FROM watches WHERE target = $1 AND watcher = $2")
                        .bind(actor.as_str())
                        .bind(r.address.as_str())
                        .execute(&mut *tx.c)
                        .await?;
                    absent_notices.push(Notice::absent(actor, &r.address, &r.message_id));
                    continue;
                }
                let sql = if change.set {
                    "INSERT INTO watches (target, watcher) VALUES ($1, $2) ON CONFLICT (target, watcher) DO NOTHING"
                } else {
                    "DELETE FROM watches WHERE target = $1 AND watcher = $2"
                };
                sqlx::query(sql).bind(change.target.as_str()).bind(r.address.as_str()).execute(&mut *tx.c).await?;
            }
            let mut event_targets = if failing { watch::failure_targets(&r.address) } else { Vec::new() };
            let more: Vec<String> = removed.iter().filter(|a| !event_targets.contains(a)).cloned().collect();
            event_targets.extend(more);
            let (watches, gone) = reread_watches(tx, &event_targets, &locked).await?;

            // Validate before applying the rest (S2); a rejection rolls back the creates and leaves the lease as it is.
            let mut send_ids = HashSet::new();
            for send in &r.sends {
                let to = send.to.as_str();
                let created = all_creates.iter().any(|c| c.address == send.to);
                if !types.contains_key(to) || (deleted.contains(to) && !created) {
                    return Ok(Done::Rollback(CommitResult::Rejected(format!("Send to absent instance {}", send.to))));
                }
                if !send_ids.insert(&send.id) || send.id == r.message_id || is_id_in_use(tx, &send.id).await? {
                    return Ok(Done::Rollback(CommitResult::Rejected(format!(
                        "Message id {} is already in use",
                        send.id
                    ))));
                }
            }

            // 1. outcome, or back to pending
            let row = sqlx::query(concat!("SELECT ", message_columns!(), " FROM messages WHERE id = $1"))
                .bind(r.message_id.as_str())
                .fetch_optional(&mut *tx.c)
                .await?
                .ok_or_else(|| corrupt(format!("the claimed message {} is not pending", r.message_id)))?;
            let claimed_message = message(&row)?;
            let failed = match &r.outcome {
                TurnOutcome::Failed(error) if !claimed_message.notification => {
                    Some((&claimed_message, error.as_str(), r.cause))
                }
                _ => None,
            };
            match &r.outcome {
                TurnOutcome::Rescheduled { delivery, error } => {
                    let deliver_at = delivery.resolve(tx.now().await?).map_err(|e| invalid(e.0))?;
                    sqlx::query(
                        "UPDATE messages SET deliver_at = $1, seq = nextval('message_seq'), failures = failures + 1,
                             last_error = $2
                         WHERE id = $3",
                    )
                    .bind(deliver_at)
                    .bind(error)
                    .bind(r.message_id.as_str())
                    .execute(&mut *tx.c)
                    .await?;
                }
                outcome => {
                    let status = outcome.status().expect("a final outcome has a status");
                    finish(tx, &claimed_message, status, outcome.error(), ran.as_ref()).await?;
                }
            }
            // 2. cancels: only this instance's pending messages, whose row lock we hold (next_due_at is refreshed below)
            let mut cancelled = Vec::new();
            let mut seen = HashSet::new();
            for id in r.cancels.iter().filter(|id| seen.insert(*id)) {
                let row = sqlx::query(concat!(
                    "SELECT ",
                    message_columns!(),
                    " FROM messages WHERE id = $1 AND actor_address = $2"
                ))
                .bind(id.as_str())
                .bind(r.address.as_str())
                .fetch_optional(&mut *tx.c)
                .await?;
                if let Some(row) = row {
                    finish(tx, &message(&row)?, OutcomeStatus::Cancelled, None, None).await?;
                    cancelled.push(id.clone());
                }
            }
            // 3. deletes, and 4. the creates of what they remove. An instance that is removed and created again keeps
            // its row, which starts a new life: its mailbox is purged, its watches as a watcher and its projection
            // data go and every column is set as a create sets it. A transaction that waits for the row's lock then
            // finds the new life, where a deleted row would be skipped while the inserted one is not yet visible to it.
            // The stripes of every actor the commit removes, a stop's included, are locked first, in ascending order.
            tx.lock_sources(&removed).await?;
            let mut again: Vec<&ActorCreate> = Vec::new();
            for create in all_creates.iter().filter(|c| deleted.contains(c.address.as_str())) {
                if !again.iter().any(|c| c.address == create.address) {
                    again.push(create);
                }
            }
            let removed_rows: Vec<String> =
                deleted.iter().filter(|a| !again.iter().any(|c| c.address.as_str() == a.as_str())).cloned().collect();
            remove_tree(tx, &removed_rows).await?;
            for create in again {
                let at = create.address.as_str();
                tx.changes.add(&create.address);
                let row = [at.to_owned()];
                tx.remove_projection_data(&row).await?;
                purge_mailboxes(tx, &row).await?;
                sqlx::query("DELETE FROM watches WHERE watcher = $1").bind(at).execute(&mut *tx.c).await?;
                let now = tx.now().await?;
                sqlx::query(
                    "UPDATE actors SET state = $2, version = 0, epoch = 0, lease_owner = NULL, lease_until = NULL,
                         lease_message = NULL, claimed_at = NULL, cancel_epoch = NULL, paused = false,
                         next_due_at = NULL, parent = $3, created_at = $4, pinned_to = $5, labels = $6,
                         last_turn_at = NULL, life = DEFAULT
                     WHERE address = $1",
                )
                .bind(at)
                .bind(&create.state)
                .bind(create.child.then_some(r.address.as_str()))
                .bind(now)
                .bind(create.pinned_to.as_ref().map(NodeId::as_str))
                .bind(labels_json(&create_labels[at]))
                .execute(&mut *tx.c)
                .await?;
            }
            // 5. purges and 6. pauses and resumes, of the rows this commit holds; a resume wakes the nodes of the type
            for target in support::purges(&r.controls).into_iter().filter(|t| locked.contains(t.as_str())) {
                let own = (*target == r.address).then_some(r.message_id.as_str());
                purge_in(tx, target.as_str(), own).await?;
            }
            for (target, paused) in support::pauses(&r.controls) {
                if !locked.contains(target.as_str()) {
                    continue;
                }
                let t: Option<String> =
                    sqlx::query_scalar("UPDATE actors SET paused = $1 WHERE address = $2 RETURNING type")
                        .bind(paused)
                        .bind(target.as_str())
                        .fetch_optional(&mut *tx.c)
                        .await?;
                if t.is_some() {
                    tx.changes.add(target);
                }
                if let (Some(t), false) = (t, paused) {
                    tx.notify(t);
                }
            }
            // 7. sends
            let mut sent = Vec::with_capacity(r.sends.len());
            for send in &r.sends {
                // A concurrent enqueue may have taken the id since the check above: undo everything.
                let Some(stored) = insert(tx, send, false).await? else {
                    return Ok(Done::Rollback(CommitResult::Rejected(format!(
                        "Message id {} is already in use",
                        send.id
                    ))));
                };
                tx.notify(types[send.to.as_str()].clone());
                sent.push(stored);
            }
            // The marks in the order of the ids, as `dismiss` takes the rows.
            for (original, copy) in &r.retried {
                sqlx::query("UPDATE outcomes SET retried_by = $1 WHERE message_id = $2 AND status = 'failed'")
                    .bind(copy.as_str())
                    .bind(original.as_str())
                    .execute(&mut *tx.c)
                    .await?;
            }
            // 8. state, 9. release, 10. the notifications of the event
            let removal = Removal::of_commit(&r.address, &r.message_id, &r.controls, stopping);
            let removals = (!removed.is_empty()).then_some((&removal, &removed[..]));
            let mut notices = notices(tx, &watches, &gone, failed, removals).await?;
            if !stopping {
                notices.extend(absent_notices);
            }
            match &r.state {
                StateChange::Unchanged => {}
                StateChange::NewState(state) => {
                    sqlx::query("UPDATE actors SET state = $1, version = version + 1 WHERE address = $2")
                        .bind(state)
                        .bind(r.address.as_str())
                        .execute(&mut *tx.c)
                        .await?;
                    tx.changes.add(&r.address);
                }
                StateChange::Stop => {
                    let version: i64 = sqlx::query_scalar("SELECT version FROM actors WHERE address = $1")
                        .bind(r.address.as_str())
                        .fetch_one(&mut *tx.c)
                        .await?;
                    remove_tree(tx, &tree).await?;
                    notify(tx, &r.event, notices).await?;
                    return commit(CommitResult::Committed { version, sent, cancelled });
                }
            }
            refresh_next_due(tx, r.address.as_str()).await?;
            // The release records the turn's time: the commit's store time, the `finished_at` of its outcome.
            let now = tx.now().await?;
            let (version, has_more): (i64, bool) = sqlx::query_as(
                "UPDATE actors SET lease_owner = NULL, lease_until = NULL, lease_message = NULL, claimed_at = NULL,
                     last_turn_at = $2
                 WHERE address = $1
                 RETURNING version, next_due_at IS NOT NULL",
            )
            .bind(r.address.as_str())
            .bind(now)
            .fetch_one(&mut *tx.c)
            .await?;
            if has_more {
                tx.notify(types[r.address.as_str()].clone());
            }
            notify(tx, &r.event, notices).await?;
            commit(CommitResult::Committed { version, sent, cancelled })
        })
    }

    fn kind(&self) -> &'static str {
        "postgres"
    }

    fn retention(&self) -> Duration {
        self.retention
    }

    fn pool_size(&self) -> Option<u32> {
        Some(self.pool_size)
    }

    // ---- wake-ups ----

    /// Yields when a `NOTIFY` for one of `types` arrives on this store's channel (from any node, including this one),
    /// and whenever the listener has its `LISTEN` (again): notifications sent while it had none are lost. Change hints
    /// (`@…` payloads) do not wake. The first call starts the shared listener connection; the stream ends when the
    /// store is closed.
    fn wake_ups(&self, types: &BTreeSet<TypeName>) -> Option<BoxStream<'static, ()>> {
        let names: Arc<HashSet<String>> = Arc::new(types.iter().map(|t| t.as_str().to_owned()).collect());
        let Some((receiver, _)) = self.hub.subscribe() else { return Some(futures::stream::empty().boxed()) };
        self.listener.start();
        Some(
            futures::stream::unfold(receiver, move |mut receiver| {
                let names = names.clone();
                async move {
                    loop {
                        match receiver.recv().await {
                            Ok(HubItem::Up) => return Some(((), receiver)),
                            Ok(HubItem::WakeUp(name)) if names.contains(&*name) => return Some(((), receiver)),
                            Ok(_) => continue,
                            // Missed some: one of them may have been ours.
                            Err(RecvError::Lagged(_)) => return Some(((), receiver)),
                            Err(RecvError::Closed) => return None,
                        }
                    }
                }
            })
            .boxed(),
        )
    }

    /// The hub of this store's change hints; starts the shared listener, whose `LISTEN` brings the hub up.
    fn changes(&self) -> Arc<ChangeHub> {
        self.listener.start();
        self.hub.clone()
    }

    /// Closes the listener and the connection pool. Every call first stops admission, before it awaits: an
    /// idempotent prefix that each caller runs, so none skips it because another set the flag first. Then the callers
    /// take turns at the cleanup gate: the first that gets there joins the aborted listener task and waits for the
    /// borrowed connections of the main pool while closing its idle ones. A cancelled caller leaves the rest, and the
    /// unjoined task, to the next one; nothing runs on its behalf in the meantime.
    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        #[cfg(test)]
        self.close_after_flag.hit();
        self.hub.close();
        self.listener.request_stop();
        // sqlx 0.9's `Pool::close` marks the pool closed when it is called, before its future is polled: no new
        // acquisition, no maintenance, and returned connections are closed. The gate below awaits a second call.
        drop(self.pool.close());
        let mut closing = self.closing.lock().await;
        if closing.done {
            return;
        }
        if closing.listener.is_none() {
            closing.listener = self.listener.take_task();
        }
        if let Some(task) = closing.listener.as_mut() {
            // By reference: a cancelled caller leaves the handle for the next one.
            let _ = task.await;
            closing.listener = None;
        }
        self.pool.close().await;
        closing.done = true;
    }
}

#[cfg(test)]
#[path = "read_tests.rs"]
mod read_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancelling_an_open_transaction_discards_the_connection_and_clean_transactions_reuse_it() {
        let db = crate::tests::postgres::common::test_db!("tx");
        let store = db.open_with(PostgresOptions { max_pool_size: 1, ..db.config() }).await;
        db.sql(&format!("CREATE TABLE {}.writes (id integer)", db.schema)).await;

        // Drop the caller after the INSERT, before the transaction macro gets to end it.
        let inserted = tokio::sync::Notify::new();
        let write = async {
            transaction!(&store, Access::Write, |tx| -> () {
                sqlx::query("INSERT INTO writes VALUES (1)").execute(&mut *tx.c).await?;
                inserted.notify_one();
                std::future::pending().await
            })
        };
        tokio::select! {
            () = inserted.notified() => {}
            result = write => panic!("write returned before cancellation: {result:?}"),
        }

        // If the pool returned the open transaction, this COMMIT would also commit the first write.
        let pid = async {
            transaction!(&store, Access::Write, |tx| -> i32 {
                let pid = sqlx::query_scalar("INSERT INTO writes VALUES (2) RETURNING pg_backend_pid()")
                    .fetch_one(&mut *tx.c)
                    .await?;
                Ok(Done::Commit(pid))
            })
        }
        .await
        .unwrap();
        store.now().await.unwrap();
        assert_eq!(sqlx::query_scalar::<_, i32>("SELECT pg_backend_pid()").fetch_one(store.pool()).await.unwrap(), pid);
        let rows = sqlx::query_scalar::<_, i32>(AssertSqlSafe(format!("SELECT id FROM {}.writes", db.schema)))
            .fetch_all(&mut db.connect().await)
            .await
            .unwrap();
        assert_eq!(rows, vec![2]);
        db.cleanup().await;
    }

    fn refused(url: &str) -> String {
        match connect_options(url) {
            Err(StoreError::Invalid(message)) => message,
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn the_keys_of_projection_locks_are_stable_and_apart() {
        // Fixed values: other ones would split the locks between node versions.
        let seed = lock_seed("public");
        assert_eq!(projection_lock(seed, LockKind::Name, "orders.list"), -3_680_585_522_247_069_426);
        assert_eq!(source_stripe("orders/a"), 136);
        assert_eq!(projection_lock(seed, LockKind::Source, "136"), 6_721_497_194_331_526_003);
        assert!((0..10_000).all(|i| source_stripe(&format!("t/{i}")) < STRIPES));
        for value in ["a", "orders/a", ""] {
            assert_eq!(projection_lock(seed, LockKind::Name, value) & 1, 0, "a name's key is even");
            assert_eq!(projection_lock(seed, LockKind::Source, value) & 1, 1, "a source's key is odd");
        }
        assert_ne!(projection_lock(lock_seed("other"), LockKind::Name, "orders.list"), -3_680_585_522_247_069_426);
    }

    /// The contract of `pg` in `version`.
    fn versioned(version: u32) -> TypeDef {
        let mut def = crate::tests::conformance::type_def(&TypeName::parse("pg").unwrap(), &format!("v{version}"));
        def.version = version;
        def
    }

    /// A transaction of `store` that has its turn to replace a type.
    async fn in_turn(store: &PostgresStore) -> Tx {
        let Ok(mut tx) = store.begin(Access::Write).await else { panic!("no transaction") };
        assert!(types_turn(&mut tx).await.is_ok());
        tx
    }

    /// A node that froze, or was cut off, while it held the locks of a registration: the server ends its session, and the
    /// creates and registrations of others go on. A shorter limit that the host has set stays.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_registration_that_goes_silent_with_its_locks_holds_up_others_for_seconds() {
        let db = crate::tests::postgres::common::test_db!("silent");
        let (frozen, store) = (db.open().await, db.open().await);
        store.register(versioned(1)).await.unwrap();
        let mut silent = in_turn(&frozen).await;
        assert!(matches!(lock_type(&mut silent, &versioned(1).name).await, Ok(Some(_))));

        let address = ActorAddress::parse("pg/a").unwrap();
        let others =
            async { tokio::join!(store.create(&address, serde_json::json!({}), None), store.register(versioned(2))) };
        let (created, registered) =
            tokio::time::timeout(Duration::from_secs(20), others).await.expect("the others go on");
        assert!(matches!(created, Ok(CreateResult::Created)), "{created:?}");
        assert!(matches!(registered, Ok(RegisterResult::Replaced { .. })), "{registered:?}");
        drop(silent);

        for (set, kept) in [("0", "5s"), ("2s", "2s"), ("1min", "5s")] {
            let sign = if db.url.contains('?') { '&' } else { '?' };
            let url = format!("{}{sign}options=-c%20idle_in_transaction_session_timeout={set}", db.url);
            let host = PostgresStore::connect(&url, db.config()).await.unwrap();
            let mut tx = in_turn(&host).await;
            let limit: String =
                sqlx::query_scalar("SHOW idle_in_transaction_session_timeout").fetch_one(&mut *tx.c).await.unwrap();
            assert_eq!(limit, kept, "with {set} of the host");
            drop(tx);
            host.close().await;
        }
        db.cleanup().await;
    }

    /// Nodes that start with one new contract: once the first has registered it, the others wait for no create.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_node_whose_contract_was_registered_while_it_waited_locks_nothing() {
        let db = crate::tests::postgres::common::test_db!("same");
        let (first, store) = (db.open().await, db.open().await);
        store.register(versioned(1)).await.unwrap();
        let mut create = db.connect().await;
        let lock = format!("BEGIN; SELECT 1 FROM {}.actor_types FOR KEY SHARE", db.schema);
        sqlx::raw_sql(AssertSqlSafe(lock)).execute(&mut create).await.unwrap();

        let mut tx = in_turn(&first).await;
        let (high, low) = types_lock(tx.lock_seed);
        let others: Vec<_> = (0..3)
            .map(|_| {
                let store = store.clone();
                tokio::spawn(async move { store.register(versioned(2)).await })
            })
            .collect();
        tokio::time::timeout(Duration::from_secs(4), async {
            let waiting =
                "SELECT count(*) FROM pg_locks WHERE NOT granted AND classid = $1::int4::oid AND objid = $2::int4::oid";
            while sqlx::query_scalar::<_, i64>(waiting).bind(high).bind(low).fetch_one(&mut *tx.c).await.unwrap() < 3 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the others wait for their turn");
        // Not through `lock_type`, as the create is still under way.
        sqlx::raw_sql("UPDATE actor_types SET contract_hash = 'v2', version = 2; COMMIT")
            .execute(&mut *tx.c)
            .await
            .unwrap();
        let registered = tokio::time::timeout(Duration::from_secs(10), futures::future::join_all(others)).await;
        for registered in registered.expect("they wait for no create") {
            assert!(matches!(registered.unwrap(), Ok(RegisterResult::Registered(_))));
        }
        drop((tx, create)); // the cleanup waits for both
        db.cleanup().await;
    }

    #[test]
    fn the_keys_of_the_locks_of_claims_and_of_types_are_stable_and_one_per_schema() {
        // Fixed values: with other ones a pause would not wait for the claims of a node of another version.
        assert_eq!(claims_lock(lock_seed("public")), (-924_519_818, -1_229_201_763));
        assert_ne!(claims_lock(lock_seed("other")), claims_lock(lock_seed("public")));
        assert_eq!(types_lock(lock_seed("public")), (-845_179_203, 1_514_895_617));
        assert_ne!(types_lock(lock_seed("other")), types_lock(lock_seed("public")));
    }

    #[test]
    fn a_postgres_url_yields_its_location_and_user() {
        let options = connect_options(" postgres://app:s3cr%40t@db.example:6543/orders?sslmode=require ").unwrap();
        assert_eq!(options.get_host(), "db.example");
        assert_eq!(options.get_port(), 6543);
        assert_eq!(options.get_username(), "app");
        assert_eq!(options.get_database(), Some("orders"));
        assert_eq!(connect_options("postgresql://actors@localhost/actors").unwrap().get_username(), "actors");
    }

    #[test]
    fn a_refused_url_is_never_echoed() {
        let urls = [
            "mysql://app:secret@db.example/actors",
            "jdbc:postgresql://db.example/actors?user=app&password=secret",
            "db.example/secret",
            "postgres://app:secret@db.example:notaport/actors",
            "postgres://db.example:notaport/actors?password=secret",
            "postgres://app:secret@db.example/actors?sslmode=secret",
            "postgres://app:secret@[db.example/actors",
        ];
        for url in urls {
            let message = refused(url);
            assert!(!message.contains("secret"), "{url}: {message}");
            assert!(!message.contains("db.example"), "{url}: {message}");
        }
    }
}
