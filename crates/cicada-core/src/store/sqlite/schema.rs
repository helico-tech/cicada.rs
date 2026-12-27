//! The SQLite schema: the tables of the architecture plus a `sequences` table for the store-wide `seq` and epoch
//! counters and the store clock's high-water mark. All instants are INTEGER microseconds since the epoch; JSON values
//! are TEXT.
//!
//! The schema is versioned with `PRAGMA user_version` and is at version 28: opening a store applies every missing
//! migration in one transaction and refuses a database written by a newer version. A database without a version is set
//! up only when it has no tables; one with tables belongs to another program and is refused (ADR 0017). Migrations are
//! additive so that nodes of the previous version keep working during a rolling deploy, with five exceptions, after
//! which every old node is stopped before the first new one starts: migration 2 makes `actors.state` required, so a
//! node of version 1 that writes an actor without a state fails; migration 3 removes every registration and rewrites
//! `%3A` to `:` in addresses, and the contracts that nodes register again are not those of version 2 (ADR 0021);
//! migration 4 adds `actors.parent`, and a node of version 3 that keeps running deletes or stops a parent without its
//! children, which then stay behind (ADR 0019); migration 5 adds the watches and the mark on a message, and a node of
//! version 4 that keeps running writes no notification for a message that fails there and leaves the watches of an
//! actor it removes behind (ADR 0023); migration 6 adds the count of lost claims, and a node of version 5 that keeps
//! running counts no lost claim, so its claims escape the claim limit (ADR 0025). A node of the previous version that
//! opens the migrated database refuses it. From version 6 on the store names the columns it reads: a statement that
//! reads with `*` and that sqlx has prepared crashes its worker once a column was added, so a later migration that only
//! adds a column with a default can now be additive again. Migration 7 is: it adds the nullable details of a node
//! (ADR 0048), a node of version 6 that keeps running writes its row without them and leaves another writer's details
//! in place, and it cannot open the migrated database, so it cannot restart. Migration 8 adds the pin of an actor
//! (ADR 0052) and is not safe with old nodes: a node of version 7 that keeps running claims pinned actors whatever their
//! pin, so every old node is stopped before the migration. Migration 9 is additive: it adds the table of workers
//! (ADR 0084), which a node of version 8 never reads or writes. Migration 10 is additive: it adds the nullable time of
//! an actor's last turn (ADR 0094); a node of version 9 that keeps running inserts actors without it and commits without
//! setting it, so its turns leave the time as it was, and it cannot open the migrated database. Migration 11 is additive:
//! it adds the labels of an actor (ADR 0098); a node of version 10 that keeps running inserts actors without labels, so
//! a child it creates inherits none, and it cannot open the migrated database. Migration 12 is additive: it is empty,
//! as SQLite filters by labels without an index, and keeps a schema version naming the same migrations on both stores;
//! a node of version 11 cannot open the migrated database. Migration 13 is additive: it adds the version and the base
//! version of a type (ADR 0100), 1 and 0 for every registered type; a node of version 12 that keeps running registers
//! and claims as before, as it does not check the registered hash in its claims, and it cannot open the migrated
//! database. Migration 14 is additive: it adds the tables of projections (ADR 0102), which a node of version 13 never
//! reads or writes; but it deletes an actor without its projection data, whose rows then stay until a higher version
//! of the projection completes, so every node runs schema 14 before any node declares a projection. Migration 15 is
//! additive: it adds the mark of a retried outcome; an operator's retry through a node of version 14 that keeps running
//! sets no mark, so a later retry by filter sends that message again. Migration 16 is additive: it adds an index on the
//! outcomes of an actor, which a node of version 15 never uses. Migration 17 is additive: it replaces the index of the
//! hidden outcomes by one without the stripped ones, which the sweep of a node of version 16 uses as well.
//! Migration 18 is additive: it adds the number of an actor's life (ADR 0102); a node of version 17 that keeps running
//! inserts actors with the number 0 and tells two lives apart by the creation time only when it writes projection rows.
//! Migration 19 is additive: it adds the nullable settings of a node (ADR 0127), as migration 7 adds its details.
//! Migrations 20 to 25 are additive (ADR 0130): 20 adds the mark of a dismissed failure, 21 the index of the open
//! failures, 22 the start of a turn, 23 the node that ran a message and since when, and 24 and 25 the indexes of the
//! correlation id. A node of version 19 that keeps running writes its outcomes without a node and a start. While nodes
//! older than 0.42.0 still run, a turn that such a node claimed has no start, or the start of an earlier turn of that
//! actor; from the moment that every node is on 0.42.0, each turn that starts has its own. The indexes are built inside
//! the migration's transaction, so every write waits until they are done. Migration 26 is additive: it adds the index
//! of the paused actors (ADR 0137), which a node of version 25 never uses. Migration 27 is additive: it adds what a worker
//! says about itself (ADR 0139); a node of version 26 that keeps running writes a worker's row without it, and leaves
//! what another node wrote. Migration 28 is additive: it adds the pause of a type (ADR 0140), which the claims of a node
//! of version 27 that keeps running do not read. Start the new nodes before stopping the old ones.
//!
//! A statement of a migration that violates a constraint (`SQLITE_CONSTRAINT`, such as two old addresses that become
//! one in migration 3) fails the open with [`StoreError::Invalid`], which names the version it could not reach and
//! holds SQLite's message: trying again cannot help. Every other error, such as a database that is locked, is
//! [`StoreError::Unavailable`]. Either way the transaction is rolled back and the database stays at its version.
//!
//! SQLite keeps the text of every `CREATE` in `sqlite_master`, so the statement texts are part of the schema.

use std::path::Path;

use crate::store::{StoreError, StoreResult};
use sqlx::{Row, SqliteConnection};

use crate::store::sqlite::conn::{Conn, Mode, db_error};

/// Ordered migrations; index + 1 is the version. Never edit one, append a new one.
const MIGRATIONS: &[&[&str]] = &[
    // 1: the schema. The `clock` sequence is the store clock's high-water mark (microseconds). A message records its
    // failures (it is rescheduled in place), the sender's retry and retention policies (JSON, null for none) and the
    // message whose turn sent it (`caused_by`, indexed; an outcome keeps it in its own column). An outcome is visible until `visible_until` (null: for the store
    // retention), `keep_last` outcomes are trimmed per instance and status in `keep_seq` order (from the store-wide
    // sequence), and `stripped` marks a hidden record whose content the sweep dropped. `actors.cancel_epoch` is the epoch
    // an operator asked to cancel (only that turn), and a paused actor is left out of `actors_due` and `claim_due`.
    // `nodes` is display only: one row per node, with hosted types as a JSON array.
    &[
        "CREATE TABLE actor_types (
    name          TEXT PRIMARY KEY,
    contract      TEXT NOT NULL,
    contract_hash TEXT NOT NULL
)",
        "CREATE TABLE actors (
    address       TEXT PRIMARY KEY,
    type          TEXT NOT NULL,
    state         TEXT,
    version       INTEGER NOT NULL DEFAULT 0,
    epoch         INTEGER NOT NULL DEFAULT 0,
    lease_owner   TEXT,
    lease_until   INTEGER,
    lease_message TEXT,
    cancel_epoch  INTEGER,
    paused        INTEGER NOT NULL DEFAULT 0,
    next_due_at   INTEGER,
    created_at    INTEGER NOT NULL
)",
        // The claim scan: unpaused instances with a pending message. Claims and `next_due_at` state `paused = 0` literally,
        // so SQLite can prove this partial index applies.
        "CREATE INDEX actors_due ON actors (type, next_due_at) WHERE next_due_at IS NOT NULL AND paused = 0",
        // The running turns listing.
        "CREATE INDEX actors_running ON actors (address) WHERE lease_owner IS NOT NULL",
        "CREATE TABLE messages (
    id               TEXT PRIMARY KEY,
    actor_address    TEXT NOT NULL,
    seq              INTEGER NOT NULL UNIQUE,
    type             TEXT NOT NULL,
    payload          TEXT NOT NULL,
    sender           TEXT,
    correlation_id   TEXT,
    headers          TEXT NOT NULL,
    deliver_at       INTEGER NOT NULL,
    attempt          INTEGER NOT NULL DEFAULT 0,
    failures         INTEGER NOT NULL DEFAULT 0,
    last_error       TEXT,
    retry_policy     TEXT,
    caused_by        TEXT,
    retention_policy TEXT
)",
        "CREATE INDEX messages_mailbox ON messages (actor_address, deliver_at, seq)",
        "CREATE INDEX messages_caused_by ON messages (caused_by) WHERE caused_by IS NOT NULL",
        "CREATE TABLE outcomes (
    message_id    TEXT PRIMARY KEY,
    actor_address TEXT NOT NULL,
    status        TEXT NOT NULL,
    error         TEXT,
    finished_at   INTEGER NOT NULL,
    envelope      TEXT NOT NULL,
    caused_by     TEXT,
    visible_until INTEGER,
    keep_last     INTEGER NOT NULL DEFAULT 0,
    keep_seq      INTEGER,
    stripped      INTEGER NOT NULL DEFAULT 0
)",
        // The outcomes listing: by time (`outcomes_finished`), and by status and time (`outcomes_failures`).
        "CREATE INDEX outcomes_failures ON outcomes (status, finished_at, message_id)",
        "CREATE INDEX outcomes_finished ON outcomes (finished_at, message_id)",
        "CREATE INDEX outcomes_caused_by ON outcomes (caused_by) WHERE caused_by IS NOT NULL",
        "CREATE INDEX outcomes_keep_last ON outcomes (actor_address, status, keep_seq) WHERE keep_last = 1",
        "CREATE INDEX outcomes_visible_until ON outcomes (visible_until) WHERE visible_until IS NOT NULL",
        "CREATE TABLE nodes (
    id         TEXT PRIMARY KEY,
    hosted     TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    last_seen  INTEGER NOT NULL
)",
        "CREATE TABLE sequences (name TEXT PRIMARY KEY, value INTEGER NOT NULL)",
        "INSERT INTO sequences (name, value) VALUES ('seq', 0), ('epoch', 0), ('clock', 0)",
    ],
    // 2: every actor has a state (ADR 0018). A state that is absent or JSON null becomes `{}`. A registration whose
    // contract has no state schema (a stateless type) is removed, so that a node hosting the type registers it again
    // with its new contract. `actors.state` becomes NOT NULL: SQLite cannot add that to a column, so the table is
    // rebuilt with the same columns and its indexes are created again. Not additive (see the module docs).
    &[
        "UPDATE actors SET state = '{}' WHERE state IS NULL OR json_type(state) = 'null'",
        "DELETE FROM actor_types WHERE json_extract(contract, '$.state') IS NULL",
        "CREATE TABLE actors_v2 (
    address       TEXT PRIMARY KEY,
    type          TEXT NOT NULL,
    state         TEXT NOT NULL,
    version       INTEGER NOT NULL DEFAULT 0,
    epoch         INTEGER NOT NULL DEFAULT 0,
    lease_owner   TEXT,
    lease_until   INTEGER,
    lease_message TEXT,
    cancel_epoch  INTEGER,
    paused        INTEGER NOT NULL DEFAULT 0,
    next_due_at   INTEGER,
    created_at    INTEGER NOT NULL
)",
        "INSERT INTO actors_v2 (address, type, state, version, epoch, lease_owner, lease_until, lease_message, cancel_epoch,
    paused, next_due_at, created_at)
SELECT address, type, state, version, epoch, lease_owner, lease_until, lease_message, cancel_epoch, paused, next_due_at,
    created_at FROM actors",
        "DROP TABLE actors",
        "ALTER TABLE actors_v2 RENAME TO actors",
        "CREATE INDEX actors_due ON actors (type, next_due_at) WHERE next_due_at IS NOT NULL AND paused = 0",
        "CREATE INDEX actors_running ON actors (address) WHERE lease_owner IS NOT NULL",
    ],
    // 3: a key is one name (ADR 0021). Key fields leave every contract, so every hash changes: every registration is
    // removed, and a node that hosts a type registers it again when it starts. A `:` in a name is written as it is, so
    // `%3A` becomes `:` in the address columns that SQL matches on; the other stored addresses are read through
    // `ActorAddress::parse`, which writes the new spelling. Two old addresses that become one fail the migration on
    // the primary key of `actors`. Not additive (see the module docs).
    &[
        "DELETE FROM actor_types",
        "UPDATE actors SET address = replace(address, '%3A', ':') WHERE instr(address, '%3A') > 0",
        "UPDATE messages SET actor_address = replace(actor_address, '%3A', ':') WHERE instr(actor_address, '%3A') > 0",
        "UPDATE outcomes SET actor_address = replace(actor_address, '%3A', ':') WHERE instr(actor_address, '%3A') > 0",
    ],
    // 4: child actors (ADR 0019). `parent` is the instance whose commit created this one as a child, null for an
    // independent one, so every existing actor is independent. No foreign key: the store removes a tree itself, as
    // every removed mailbox needs its `purged` outcomes. `actors_parent` serves the listing of children and the walk
    // of a removal. Not additive (see the module docs).
    &[
        "ALTER TABLE actors ADD COLUMN parent TEXT",
        "CREATE INDEX actors_parent ON actors (parent, address) WHERE parent IS NOT NULL",
    ],
    // 5: watches (ADR 0018, ADR 0023). A watch is the pair of a target (an address, a type prefix or `*`) and a
    // watcher; the primary key serves the lookup of the watchers of an event, `watches_watcher` the listing by watcher
    // and the removal of a watcher's watches. No foreign keys, as elsewhere. `messages.notification` marks a message
    // the store wrote as a notification; every existing message is none, and an outcome keeps the mark in its
    // envelope, where an older envelope without it reads as none. Not additive (see the module docs).
    &[
        "CREATE TABLE watches (
    target  TEXT NOT NULL,
    watcher TEXT NOT NULL,
    PRIMARY KEY (target, watcher)
)",
        "CREATE INDEX watches_watcher ON watches (watcher, target)",
        "ALTER TABLE messages ADD COLUMN notification INTEGER NOT NULL DEFAULT 0",
    ],
    // 6: the claim limit (ADR 0025). `messages.lost_claims` counts the claims of a message that another claim replaced
    // although their turn neither committed nor gave the lease back; the claim that replaces such a lease adds 1. Every
    // existing message has none, and an outcome keeps the count in its envelope, where an older envelope without it
    // reads as 0. Not additive (see the module docs).
    &["ALTER TABLE messages ADD COLUMN lost_claims INTEGER NOT NULL DEFAULT 0"],
    // 7: node details (ADR 0048). The host name, core version and label a node's heartbeat writes; existing rows and
    // the rows of a node of version 6 have none. Additive (see the module docs).
    &[
        "ALTER TABLE nodes ADD COLUMN hostname TEXT",
        "ALTER TABLE nodes ADD COLUMN cicada_version TEXT",
        "ALTER TABLE nodes ADD COLUMN label TEXT",
    ],
    // 8: placement (ADR 0052). `actors.pinned_to` is the only claim owner that may claim the instance, null for any;
    // every existing actor is unpinned. `actors_pinned_due` serves the claim scan and `next_due_at` of one owner next to
    // `actors_due`. Not additive: a node of version 7 that keeps running ignores pins (see the module docs).
    &[
        "ALTER TABLE actors ADD COLUMN pinned_to TEXT",
        "CREATE INDEX actors_pinned_due ON actors (pinned_to, type, next_due_at) WHERE next_due_at IS NOT NULL AND paused = 0",
    ],
    // 9: workers (ADR 0084). Display only: one row per worker id that sent an accepted lease request, with its hosted
    // types as a JSON array, apart from `nodes`. Additive (see the module docs).
    &["CREATE TABLE workers (
    id         TEXT PRIMARY KEY,
    hosted     TEXT NOT NULL,
    first_seen INTEGER NOT NULL,
    last_seen  INTEGER NOT NULL
)"],
    // 10: the time of an actor's last turn (ADR 0094). `actors.last_turn_at` is the store time of the latest commit of a
    // turn of the instance, null before the first; nothing is filled in, so every existing actor has none until its
    // next turn. No index: nothing queries by it. Additive (see the module docs).
    &["ALTER TABLE actors ADD COLUMN last_turn_at INTEGER"],
    // 11: labels (ADR 0098). `actors.labels` is a JSON object of label name to value, set at the create and never
    // changed; every existing actor has none. No index: nothing filters by it yet. Additive (see the module docs).
    &["ALTER TABLE actors ADD COLUMN labels TEXT NOT NULL DEFAULT '{}'"],
    // 12: nothing. PostgreSQL adds the index of the label filter here; SQLite scans the prefix range of a listing and
    // tests each label with `json_extract`, so a schema version names the same migrations on both stores. Additive.
    &[],
    // 13: a version per type (ADR 0100). `actor_types.version` and `actor_types.base_version`; every registered type
    // reads as version 1 and base version 0, which its contract and hash already are. Additive (see the module docs).
    &[
        "ALTER TABLE actor_types ADD COLUMN version INTEGER NOT NULL DEFAULT 1",
        "ALTER TABLE actor_types ADD COLUMN base_version INTEGER NOT NULL DEFAULT 0",
    ],
    // 14: projections (ADR 0102). `projections` records each version of a projection and whether it is complete;
    // `projection_sources` the snapshot (creation time and version) a version handled of each source actor, indexed by
    // source for the removal with an actor; `projection_rows` the rows, by source and key, indexed in read order and by
    // source. Filter fields are a JSON object, tested with `json_extract`. Additive (see the module docs), but a node
    // of version 13 deletes actors without their projection data, so every node runs schema 14 before any node
    // declares a projection.
    &[
        "CREATE TABLE projections (
    name       TEXT NOT NULL,
    version    INTEGER NOT NULL,
    complete   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (name, version)
)",
        "CREATE TABLE projection_sources (
    name              TEXT NOT NULL,
    version           INTEGER NOT NULL,
    source            TEXT NOT NULL,
    source_created_at INTEGER NOT NULL,
    source_version    INTEGER NOT NULL,
    PRIMARY KEY (name, version, source)
)",
        "CREATE INDEX projection_sources_source ON projection_sources (source)",
        "CREATE TABLE projection_rows (
    name    TEXT NOT NULL,
    version INTEGER NOT NULL,
    source  TEXT NOT NULL,
    key     TEXT NOT NULL,
    ord     INTEGER NOT NULL,
    filters TEXT NOT NULL,
    row     TEXT NOT NULL,
    PRIMARY KEY (name, version, source, key)
)",
        "CREATE INDEX projection_rows_order ON projection_rows (name, version, ord, source, key)",
        "CREATE INDEX projection_rows_source ON projection_rows (source)",
    ],
    // 15: the mark of a retried outcome. `outcomes.retried_by` is the id of the latest copy an operator's retry sent,
    // null for none. An outcome whose copy the store still holds, hidden or not, gets it here; no other message has a
    // failed or cancelled one as its cause. No index: a retry by filter reads the failed outcomes in order. Additive
    // (see the module docs).
    &[
        "ALTER TABLE outcomes ADD COLUMN retried_by TEXT",
        "UPDATE outcomes SET retried_by = coalesce(
    (SELECT min(m.id) FROM messages m WHERE m.caused_by = outcomes.message_id),
    (SELECT min(o.message_id) FROM outcomes o WHERE o.caused_by = outcomes.message_id))
WHERE status IN ('failed', 'cancelled') AND message_id IN (
    SELECT caused_by FROM messages WHERE caused_by IS NOT NULL
    UNION SELECT caused_by FROM outcomes WHERE caused_by IS NOT NULL)",
    ],
    // 16: the outcomes of one actor. `outcomes_by_actor` serves the listing for an address; the other indexes of the
    // listing go by time, over the outcomes of every actor. Additive (see the module docs).
    &["CREATE INDEX outcomes_by_actor ON outcomes (actor_address, finished_at, message_id)"],
    // 17: the outcomes to strip. `outcomes_to_strip` replaces `outcomes_visible_until`, which only the strip of a sweep
    // read: an outcome leaves it once it is stripped, so a sweep does not walk over those again. The strip states
    // `stripped = 0` literally, so SQLite can prove this partial index applies. Additive (see the module docs).
    &[
        "DROP INDEX outcomes_visible_until",
        "CREATE INDEX outcomes_to_strip ON outcomes (visible_until) WHERE stripped = 0 AND visible_until IS NOT NULL",
    ],
    // 18: the life of an actor (ADR 0102). `actors.life` is a number of the sequence `life` that no other life gets;
    // `projection_sources.source_life` is the life a version handled. Every existing actor has 0, and so has what was
    // handled of it, so nothing is made again. Additive (see the module docs).
    &[
        "INSERT INTO sequences (name, value) VALUES ('life', 0)",
        "ALTER TABLE actors ADD COLUMN life INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE projection_sources ADD COLUMN source_life INTEGER NOT NULL DEFAULT 0",
    ],
    // 19: node settings (ADR 0127). `nodes.settings` is the JSON object that a node's heartbeat writes; existing rows and
    // the rows of a node of version 18 have none. Additive (see the module docs).
    &["ALTER TABLE nodes ADD COLUMN settings TEXT"],
    // 20: the mark of a dismissed failure (ADR 0130). `outcomes.dismissed_at` is the time at which an operator dismissed
    // a failure, null for none. Additive (see the module docs).
    &["ALTER TABLE outcomes ADD COLUMN dismissed_at INTEGER"],
    // 21: the open failures (ADR 0130). `outcomes_open` holds the failures that were neither retried nor dismissed, in
    // the order of the listing. A statement states these conditions literally, so SQLite can prove this partial index
    // applies. Additive (see the module docs).
    &["CREATE INDEX outcomes_open ON outcomes (finished_at, message_id)
    WHERE status = 'failed' AND retried_by IS NULL AND dismissed_at IS NULL"],
    // 22 and 23: which node ran a message, and since when (ADR 0130). A claim writes `actors.claimed_at`, which goes
    // with the lease; the commit writes it and the owner of the lease to the outcome of the turn's message. Null for an
    // outcome that no turn ended, and for every row before. Additive (see the module docs).
    &["ALTER TABLE actors ADD COLUMN claimed_at INTEGER"],
    &[
        "ALTER TABLE outcomes ADD COLUMN node TEXT",
        "ALTER TABLE outcomes ADD COLUMN started_at INTEGER",
    ],
    // 24 and 25: the messages of one correlation id (ADR 0130). A stripped outcome has none, so it is not in the index.
    // A statement states the expression and the condition literally. Additive (see the module docs).
    &["CREATE INDEX messages_correlation_id ON messages (correlation_id) WHERE correlation_id IS NOT NULL"],
    &["CREATE INDEX outcomes_correlation_id ON outcomes (json_extract(envelope, '$.correlationId'))
    WHERE json_extract(envelope, '$.correlationId') IS NOT NULL"],
    // 26: the paused actors (ADR 0137), in the order of the listing, which states the pause literally. Additive (see the
    // module docs).
    &["CREATE INDEX actors_paused ON actors (address) WHERE paused = 1"],
    // 27: what a worker says about itself (ADR 0139), the JSON object of its lease request; existing rows and the rows of
    // nodes that do not write it have none. Additive (see the module docs).
    &["ALTER TABLE workers ADD COLUMN about TEXT"],
    // 28: the pause of a type (ADR 0140); no existing type is paused. A claim reads it beside the registered hash.
    // Additive (see the module docs).
    &["ALTER TABLE actor_types ADD COLUMN paused INTEGER NOT NULL DEFAULT 0"],
];

/// The schema version this code writes.
pub const VERSION: i64 = MIGRATIONS.len() as i64;

/// Applies every missing migration in one write transaction; refuses a database written by a newer version, and one
/// at `path` without a version that already holds tables.
pub(crate) async fn migrate(conn: &mut Conn, path: &Path) -> StoreResult<()> {
    conn.begin(Mode::Write).await.map_err(db_error)?;
    let result = apply(conn.raw(), path).await;
    conn.end(result).await
}

async fn apply(c: &mut SqliteConnection, path: &Path) -> StoreResult<()> {
    apply_up_to(c, path, VERSION).await
}

/// Applies the migrations up to `target`; [`apply`] with every migration.
async fn apply_up_to(c: &mut SqliteConnection, path: &Path, target: i64) -> StoreResult<()> {
    let current: i64 = sqlx::query("PRAGMA user_version").fetch_one(&mut *c).await.map_err(db_error)?.get(0);
    if current > VERSION {
        return Err(StoreError::Invalid(format!(
            "Database schema version {current} is newer than supported ({VERSION})"
        )));
    }
    if current == 0 {
        // SQLite's own tables (`sqlite_sequence`, `sqlite_stat1`) do not count.
        let foreign: Option<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND substr(name, 1, 7) <> 'sqlite_' LIMIT 1",
        )
        .fetch_optional(&mut *c)
        .await
        .map_err(db_error)?;
        if foreign.is_some() {
            return Err(StoreError::Invalid(format!(
                "Database {} is not a cicada store: it holds other tables",
                path.display()
            )));
        }
    }
    if current < target {
        for (version, statements) in (current + 1..).zip(&MIGRATIONS[current as usize..target as usize]) {
            for statement in *statements {
                sqlx::raw_sql(*statement).execute(&mut *c).await.map_err(|e| migration_error(version, e))?;
            }
        }
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("PRAGMA user_version = {target}")))
            .execute(&mut *c)
            .await
            .map_err(db_error)?;
    }
    Ok(())
}

/// The error of a statement of migration `version`: a violated constraint (`SQLITE_CONSTRAINT`, 19, with its extended
/// codes) is [`StoreError::Invalid`], as the data stops the migration and trying again cannot help; anything else is
/// [`db_error`].
fn migration_error(version: i64, e: sqlx::Error) -> StoreError {
    match e.as_database_error() {
        Some(d) if d.code().and_then(|code| code.parse::<i32>().ok()).is_some_and(|code| code & 0xFF == 19) => {
            StoreError::Invalid(format!("The database cannot be migrated to schema version {version}: {}", d.message()))
        }
        _ => db_error(e),
    }
}

/// Sets up the database at `path` as a store of schema version `version` would have: the migrations up to it, in one
/// transaction. For tests of an upgrade.
#[cfg(test)]
pub(crate) async fn migrate_to(path: &Path, version: i64) -> StoreResult<()> {
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(path).create_if_missing(true);
    let mut conn = Conn::connect(&options).await?;
    conn.begin(Mode::Write).await.map_err(db_error)?;
    let result = apply_up_to(conn.raw(), path, version).await;
    let result = conn.end(result).await;
    conn.close().await;
    result
}
