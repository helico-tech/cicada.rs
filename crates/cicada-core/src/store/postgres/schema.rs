//! The PostgreSQL schema and its versioned migrations; the schema is at version 28.
//!
//! The tables of the architecture (`actor_types`, `actors`, `messages`, `outcomes`, `nodes`, `workers`) plus two
//! sequences: `message_seq` for the store-wide `seq` of a message, and `epoch_seq` for the epoch of a claim and the number
//! of an actor's life. JSON values are `jsonb`, instants `timestamptz` (microsecond precision, the store's precision).
//! Keys and addresses use the `"C"` collation, so ordering and keyset paging are by code point, as in every other
//! backend, and prefix ranges can use the B-tree indexes.
//!
//! Migrations are applied by [`migrate`] on store start: idempotent, serialised between concurrently starting nodes
//! by a transaction-scoped advisory lock, and recorded in `cicada_schema_version`. A database written by a newer version
//! is refused. When the schema is already current, start runs no DDL at all, so a node may connect as a user without
//! `CREATE` privileges once the schema was migrated by one that has them.
//!
//! Migrations are additive so that nodes of the previous version keep working during a rolling deploy, with five
//! exceptions, after which every old node is stopped before the first new one starts: migration 2 makes `actors.state`
//! required, so a node of version 1 that writes an actor without a state fails; migration 3 removes every registration
//! and rewrites `%3A` to `:` in addresses, and the contracts that nodes register again are not those of version 2 (ADR
//! 0021); migration 4 adds `actors.parent`, and a node of version 3 that keeps running deletes or stops a parent
//! without its children, which then stay behind (ADR 0019); migration 5 adds the watches and the mark on a message, and
//! a node of version 4 that keeps running writes no notification for a message that fails there and leaves the watches
//! of an actor it removes behind (ADR 0023); migration 6 adds the count of lost claims, and a node of version 5 that
//! keeps running counts no lost claim, and its statements that read with `*` fail on the changed table, as a prepared
//! statement must not change its result type (ADR 0025). A node of the previous version that opens the migrated
//! database refuses it. From version 6 on the store names the columns it reads, so a later migration that only adds a
//! column with a default can be additive again. Migration 7 is: it adds the nullable details of a node (ADR 0048), a
//! node of version 6 that keeps running writes its row without them and leaves another writer's details in place, and
//! it cannot open the migrated database, so it cannot restart. Migration 8 adds the pin of an actor (ADR 0052) and is
//! not safe with old nodes: a node of version 7 that keeps running claims pinned actors whatever their pin, so every
//! old node is stopped before the migration. Migration 9 is additive: it adds the table of workers (ADR 0084), which a
//! node of version 8 never reads or writes. Migration 10 is additive: it adds the nullable time of an actor's last turn
//! (ADR 0094); a node of version 9 that keeps running inserts actors without it and commits without setting it, so its
//! turns leave the time as it was, and it cannot open the migrated database. Its restart of an actor in one commit
//! resets the row in place without this column, so that new life keeps the old life's time. Migration 11 is additive:
//! it adds the labels of an actor (ADR 0098); a node of version 10 that keeps running inserts actors without labels, so
//! a child it creates inherits none, and it cannot open the migrated database. Its restart of an actor in one commit
//! resets the row in place without this column, so that new life keeps the old life's labels. Migration 12 is additive:
//! it adds a GIN index on the labels of an actor, for the listings that filter by labels; a node of version 11 that
//! keeps running never uses it, and it cannot open the migrated database. `CREATE INDEX` runs inside the migration's
//! transaction, not `CONCURRENTLY`, so it holds writes to `actors` while it builds, one pass over the table. Migration
//! 13 is additive: it adds the version and the base version of a type (ADR 0100), 1 and 0 for every registered type; a
//! node of version 12 that keeps running registers and claims as before, as it does not check the registered hash in
//! its claims, and it cannot open the migrated database. Migration 14 is additive: it adds the tables of projections
//! (ADR 0102), which a node of version 13 never reads or writes; but it deletes an actor without its projection data,
//! whose rows then stay until a higher version of the projection completes, so every node runs schema 14 before any
//! node declares a projection. Migration 15 is additive: it adds the mark of a retried outcome; an operator's retry
//! through a node of version 14 that keeps running sets no mark, so a later retry by filter sends that message again.
//! It adds the column and fills the marks in within one transaction, so `outcomes` is locked (`ACCESS EXCLUSIVE`) until
//! that commits: every read, send and commit of a running node that touches the table waits, and fails as unavailable
//! after its socket timeout. The upgrade guide says what to do with a large table. Migration 16 is additive: it adds
//! an index on the outcomes of an actor, which a node of version 15 never uses, and holds writes to `outcomes` while it
//! builds. Migration 17 is additive: it replaces the index of the hidden outcomes by one without the stripped ones,
//! which the sweep of a node of version 16 uses as well, and locks `outcomes` like migration 15. Migration 18 is
//! additive: it adds the number of an actor's life (ADR 0102) in a transaction of its own, and locks `actors` and
//! `projection_sources` for a moment, as it rewrites neither. A node of version 17 that keeps running inserts actors
//! with a number of their own, by the default of the column, but its restart of an actor in one commit keeps the number
//! of the old life, and it tells two lives apart by the creation time only when it writes projection rows. It adds no
//! table and no sequence, so a user without `CREATE` needs no new grant. Migration 19 is additive: it adds the nullable
//! settings of a node (ADR 0127), as migration 7 adds its details, and locks only `nodes`, for a moment. Migrations 20
//! to 25 are additive (ADR 0130): 20 adds the mark of a dismissed failure, 21 the index of the open failures, 22 the
//! start of a turn, 23 the node that ran a message and since when, and 24 and 25 the indexes of the correlation id, on
//! `messages` and on `outcomes`. Migrations 20, 22 and 23 rewrite nothing and lock their one table (`ACCESS EXCLUSIVE`)
//! for a moment. The others hold the writes to their table, not its reads, until the index has read it once; a write of
//! a running node that waits longer than its socket timeout fails as unavailable, as at migration 15. A node of version
//! 19 that keeps running writes its outcomes without a node and a start. While nodes older than 0.42.0 still run, a
//! turn that such a node claimed has no start, or the start of an earlier turn of that actor; from the moment that
//! every node is on 0.42.0, each turn that starts has its own. Migration 26 is additive: it adds the index of the
//! paused actors (ADR 0137), which a node of version 25 never uses, and holds writes to `actors` while it builds.
//! Migration 27 is additive: it adds what a worker says about itself (ADR 0139), and locks only `workers`, for a moment; a
//! node of version 26 that keeps running writes a worker's row without it, and leaves what another node wrote.
//! Migration 28 is additive: it adds the pause of a type (ADR 0140), which the claims of a node of version 27 that keeps
//! running do not read, and locks only `actor_types`, for a moment. Start the new nodes before stopping the old ones.
//!
//! A statement of a migration that violates a constraint (SQLSTATE class `23`, such as two old addresses that become one
//! in migration 3) fails with [`StoreError::Invalid`], which names the version it could not reach and holds
//! PostgreSQL's message: trying again cannot help. Every other error keeps its mapping: a lost connection, a deadlock
//! and a missing privilege (`42501`) stay [`StoreError::Unavailable`], so a node without `CREATE` privileges that
//! starts before the one that migrates gets through once the schema is migrated. Either way the transaction is rolled
//! back: the schema stays at its version, or at the last one that was applied, and the next start goes on from there.

use crate::store::StoreError;
use sqlx::{AssertSqlSafe, Connection, PgConnection};

use crate::store::postgres::error::{map_error, sql_state};

/// Ordered migrations; index + 1 is the version. `{s}` is replaced by the quoted schema name. Never edit one.
pub(super) const MIGRATIONS: &[&[&str]] = &[
    // 1: the schema. A message records its failures (it is rescheduled in place), the sender's retry and retention
    // policies (null for none) and the message whose turn sent it (`caused_by`, indexed; an outcome keeps it in its own
    // column). An outcome is visible until
    // `visible_until` (null: for the store retention), `keep_last` outcomes are trimmed per instance and status in
    // `keep_seq` order (from `message_seq`), and `stripped` marks a hidden record whose content the sweep dropped.
    // `actors.cancel_epoch` is the epoch an operator asked to cancel, and a paused actor is left out of `actors_due`.
    // `nodes` is display only: one row per node, with hosted types as a JSON array.
    &[
        r#"CREATE TABLE {s}.actor_types (
            name          text COLLATE "C" PRIMARY KEY,
            contract      jsonb NOT NULL,
            contract_hash text NOT NULL
        )"#,
        r#"CREATE TABLE {s}.actors (
            address       text COLLATE "C" PRIMARY KEY,
            type          text COLLATE "C" NOT NULL,
            state         jsonb,
            version       bigint NOT NULL DEFAULT 0,
            epoch         bigint NOT NULL DEFAULT 0,
            lease_owner   text,
            lease_until   timestamptz,
            lease_message text COLLATE "C",
            cancel_epoch  bigint,
            paused        boolean NOT NULL DEFAULT false,
            next_due_at   timestamptz,
            created_at    timestamptz NOT NULL
        )"#,
        // The claim scan: unpaused instances with a pending message, in due order.
        "CREATE INDEX actors_due ON {s}.actors (next_due_at, type) WHERE next_due_at IS NOT NULL AND NOT paused",
        // The running turns listing.
        "CREATE INDEX actors_running ON {s}.actors (address) WHERE lease_owner IS NOT NULL",
        r#"CREATE TABLE {s}.messages (
            id               text COLLATE "C" PRIMARY KEY,
            actor_address    text COLLATE "C" NOT NULL,
            seq              bigint NOT NULL,
            type             text NOT NULL,
            payload          jsonb NOT NULL,
            sender           text,
            correlation_id   text,
            headers          jsonb NOT NULL,
            deliver_at       timestamptz NOT NULL,
            attempt          integer NOT NULL DEFAULT 0,
            failures         integer NOT NULL DEFAULT 0,
            last_error       text,
            retry_policy     jsonb,
            caused_by        text COLLATE "C",
            retention_policy jsonb
        )"#,
        "CREATE INDEX messages_mailbox ON {s}.messages (actor_address, deliver_at, seq)",
        "CREATE INDEX messages_caused_by ON {s}.messages (caused_by) WHERE caused_by IS NOT NULL",
        r#"CREATE TABLE {s}.outcomes (
            message_id    text COLLATE "C" PRIMARY KEY,
            actor_address text COLLATE "C" NOT NULL,
            status        text NOT NULL,
            error         text,
            finished_at   timestamptz NOT NULL,
            envelope      jsonb NOT NULL,
            caused_by     text COLLATE "C",
            visible_until timestamptz,
            keep_last     boolean NOT NULL DEFAULT false,
            keep_seq      bigint,
            stripped      boolean NOT NULL DEFAULT false
        )"#,
        // The outcomes listing without a status, and the retention sweep.
        "CREATE INDEX outcomes_finished ON {s}.outcomes (finished_at, message_id)",
        // Failed outcomes: by time across all instances, and by address prefix.
        "CREATE INDEX outcomes_failures ON {s}.outcomes (finished_at, message_id) WHERE status = 'failed'",
        "CREATE INDEX outcomes_failures_by_actor ON {s}.outcomes (actor_address, finished_at) WHERE status = 'failed'",
        "CREATE INDEX outcomes_caused_by ON {s}.outcomes (caused_by) WHERE caused_by IS NOT NULL",
        "CREATE INDEX outcomes_keep_last ON {s}.outcomes (actor_address, status, keep_seq) WHERE keep_last",
        "CREATE INDEX outcomes_visible_until ON {s}.outcomes (visible_until) WHERE visible_until IS NOT NULL",
        r#"CREATE TABLE {s}.nodes (
            id         text COLLATE "C" PRIMARY KEY,
            hosted     jsonb NOT NULL,
            started_at timestamptz NOT NULL,
            last_seen  timestamptz NOT NULL
        )"#,
        "CREATE SEQUENCE {s}.message_seq",
        "CREATE SEQUENCE {s}.epoch_seq",
    ],
    // 2: every actor has a state (ADR 0018). A state that is absent or JSON null becomes `{}`; a registration whose
    // contract has no state schema (a stateless type) is removed, so that a node hosting the type registers it again
    // with its new contract; `actors.state` becomes NOT NULL. Not additive (see the module docs).
    &[
        "UPDATE {s}.actors SET state = '{}'::jsonb WHERE state IS NULL OR state = 'null'::jsonb",
        "DELETE FROM {s}.actor_types WHERE contract->'state' IS NULL OR contract->'state' = 'null'::jsonb",
        "ALTER TABLE {s}.actors ALTER COLUMN state SET NOT NULL",
    ],
    // 3: a key is one name (ADR 0021). Key fields leave every contract, so every hash changes: every registration is
    // removed, and a node that hosts a type registers it again when it starts. A `:` in a name is written as it is, so
    // `%3A` becomes `:` in the address columns that SQL matches on; the other stored addresses are read through
    // `ActorAddress::parse`, which writes the new spelling. Two old addresses that become one fail the migration on
    // the primary key of `actors`. Not additive (see the module docs).
    &[
        "DELETE FROM {s}.actor_types",
        "UPDATE {s}.actors SET address = replace(address, '%3A', ':') WHERE strpos(address, '%3A') > 0",
        "UPDATE {s}.messages SET actor_address = replace(actor_address, '%3A', ':') WHERE strpos(actor_address, '%3A') > 0",
        "UPDATE {s}.outcomes SET actor_address = replace(actor_address, '%3A', ':') WHERE strpos(actor_address, '%3A') > 0",
    ],
    // 4: child actors (ADR 0019). `parent` is the instance whose commit created this one as a child, null for an
    // independent one, so every existing actor is independent. No foreign key: the store removes a tree itself, as
    // every removed mailbox needs its `purged` outcomes. `actors_parent` serves the listing of children and the walk
    // of a removal. Not additive (see the module docs).
    &[
        r#"ALTER TABLE {s}.actors ADD COLUMN parent text COLLATE "C""#,
        "CREATE INDEX actors_parent ON {s}.actors (parent, address) WHERE parent IS NOT NULL",
    ],
    // 5: watches (ADR 0018, ADR 0023). A watch is the pair of a target (an address, a type prefix or `*`) and a
    // watcher; the primary key serves the lookup of the watchers of an event, `watches_watcher` the listing by watcher
    // and the removal of a watcher's watches. No foreign keys, as elsewhere. `messages.notification` marks a message
    // the store wrote as a notification; every existing message is none, and an outcome keeps the mark in its
    // envelope, where an older envelope without it reads as none. Not additive (see the module docs).
    &[
        r#"CREATE TABLE {s}.watches (
            target  text COLLATE "C" NOT NULL,
            watcher text COLLATE "C" NOT NULL,
            PRIMARY KEY (target, watcher)
        )"#,
        "CREATE INDEX watches_watcher ON {s}.watches (watcher, target)",
        "ALTER TABLE {s}.messages ADD COLUMN notification boolean NOT NULL DEFAULT false",
    ],
    // 6: the claim limit (ADR 0025). `messages.lost_claims` counts the claims of a message that another claim replaced
    // although their turn neither committed nor gave the lease back; the claim that replaces such a lease adds 1. Every
    // existing message has none, and an outcome keeps the count in its envelope, where an older envelope without it
    // reads as 0. Not additive (see the module docs).
    &["ALTER TABLE {s}.messages ADD COLUMN lost_claims integer NOT NULL DEFAULT 0"],
    // 7: node details (ADR 0048). The host name, core version and label a node's heartbeat writes; existing rows and
    // the rows of a node of version 6 have none. Additive (see the module docs).
    &[
        "ALTER TABLE {s}.nodes ADD COLUMN hostname text",
        "ALTER TABLE {s}.nodes ADD COLUMN cicada_version text",
        "ALTER TABLE {s}.nodes ADD COLUMN label text",
    ],
    // 8: placement (ADR 0052). `actors.pinned_to` is the only claim owner that may claim the instance, null for any;
    // every existing actor is unpinned. `actors_pinned_due` serves the claim scan and `next_due_at` of one owner next to
    // `actors_due`. Not additive: a node of version 7 that keeps running ignores pins (see the module docs).
    &[
        r#"ALTER TABLE {s}.actors ADD COLUMN pinned_to text COLLATE "C""#,
        "CREATE INDEX actors_pinned_due ON {s}.actors (pinned_to, type, next_due_at) WHERE next_due_at IS NOT NULL AND NOT paused",
    ],
    // 9: workers (ADR 0084). Display only: one row per worker id that sent an accepted lease request, with its hosted
    // types as a JSON array, apart from `nodes`. Additive (see the module docs).
    &[r#"CREATE TABLE {s}.workers (
            id         text COLLATE "C" PRIMARY KEY,
            hosted     jsonb NOT NULL,
            first_seen timestamptz NOT NULL,
            last_seen  timestamptz NOT NULL
        )"#],
    // 10: the time of an actor's last turn (ADR 0094). `actors.last_turn_at` is the store time of the latest commit of a
    // turn of the instance, null before the first; nothing is filled in, so every existing actor has none until its
    // next turn. No index: nothing queries by it. Additive (see the module docs).
    &["ALTER TABLE {s}.actors ADD COLUMN last_turn_at timestamptz"],
    // 11: labels (ADR 0098). `actors.labels` is an object of label name to value, set at the create and never changed;
    // every existing actor has none. No index: nothing filters by it yet. Additive (see the module docs).
    &["ALTER TABLE {s}.actors ADD COLUMN labels jsonb NOT NULL DEFAULT '{}'"],
    // 12: the index of the label filter. The listings of actors that filter by labels test `labels @> $n::jsonb`,
    // which this index serves. It holds writes to `actors` while it builds. Additive (see the module docs).
    &["CREATE INDEX actors_labels ON {s}.actors USING gin (labels jsonb_path_ops)"],
    // 13: a version per type (ADR 0100). `actor_types.version` and `actor_types.base_version`; every registered type
    // reads as version 1 and base version 0, which its contract and hash already are. Additive (see the module docs).
    &[
        "ALTER TABLE {s}.actor_types ADD COLUMN version integer NOT NULL DEFAULT 1",
        "ALTER TABLE {s}.actor_types ADD COLUMN base_version integer NOT NULL DEFAULT 0",
    ],
    // 14: projections (ADR 0102). `projections` records each version of a projection and whether it is complete;
    // `projection_sources` the snapshot (creation time and version) a version handled of each source actor, indexed by
    // source for the removal with an actor; `projection_rows` the rows, by source and key, indexed in read order and by
    // source, and its filter fields by a GIN index as the labels. Names, sources and keys sort by code point. Additive
    // (see the module docs), but a node of version 13 deletes actors without their projection data, so every node runs
    // schema 14 before any node declares a projection.
    &[
        r#"CREATE TABLE {s}.projections (
            name       text COLLATE "C" NOT NULL,
            version    bigint NOT NULL,
            complete   boolean NOT NULL DEFAULT false,
            created_at timestamptz NOT NULL,
            PRIMARY KEY (name, version)
        )"#,
        r#"CREATE TABLE {s}.projection_sources (
            name              text COLLATE "C" NOT NULL,
            version           bigint NOT NULL,
            source            text COLLATE "C" NOT NULL,
            source_created_at timestamptz NOT NULL,
            source_version    bigint NOT NULL,
            PRIMARY KEY (name, version, source)
        )"#,
        "CREATE INDEX projection_sources_source ON {s}.projection_sources (source)",
        r#"CREATE TABLE {s}.projection_rows (
            name    text COLLATE "C" NOT NULL,
            version bigint NOT NULL,
            source  text COLLATE "C" NOT NULL,
            key     text COLLATE "C" NOT NULL,
            ord     bigint NOT NULL,
            filters jsonb NOT NULL,
            row     jsonb NOT NULL,
            PRIMARY KEY (name, version, source, key)
        )"#,
        "CREATE INDEX projection_rows_order ON {s}.projection_rows (name, version, ord, source, key)",
        "CREATE INDEX projection_rows_source ON {s}.projection_rows (source)",
        "CREATE INDEX projection_rows_filters ON {s}.projection_rows USING gin (filters jsonb_path_ops)",
    ],
    // 15: the mark of a retried outcome. `outcomes.retried_by` is the id of the latest copy an operator's retry sent,
    // null for none. An outcome whose copy the store still holds, hidden or not, gets it here; no other message has a
    // failed or cancelled one as its cause. No index: a retry by filter reads the failed outcomes in order. Additive
    // (see the module docs).
    &[
        r#"ALTER TABLE {s}.outcomes ADD COLUMN retried_by text COLLATE "C""#,
        "UPDATE {s}.outcomes SET retried_by = coalesce(
    (SELECT min(m.id) FROM {s}.messages m WHERE m.caused_by = outcomes.message_id),
    (SELECT min(o.message_id) FROM {s}.outcomes o WHERE o.caused_by = outcomes.message_id))
WHERE status IN ('failed', 'cancelled') AND message_id IN (
    SELECT caused_by FROM {s}.messages WHERE caused_by IS NOT NULL
    UNION SELECT caused_by FROM {s}.outcomes WHERE caused_by IS NOT NULL)",
    ],
    // 16: the outcomes of one actor. `outcomes_by_actor` serves the listing for an address; the other indexes of the
    // listing go by time, over the outcomes of every actor. It holds writes to `outcomes` while it builds. Additive
    // (see the module docs).
    &["CREATE INDEX outcomes_by_actor ON {s}.outcomes (actor_address, finished_at, message_id)"],
    // 17: the outcomes to strip. `outcomes_to_strip` replaces `outcomes_visible_until`, which only the strip of a sweep
    // read: an outcome leaves it once it is stripped, so a sweep does not walk over those again. It locks `outcomes`
    // until it commits. Additive (see the module docs).
    &[
        "DROP INDEX {s}.outcomes_visible_until",
        "CREATE INDEX outcomes_to_strip ON {s}.outcomes (visible_until)
            WHERE NOT stripped AND visible_until IS NOT NULL",
    ],
    // 18: the life of an actor (ADR 0102). `actors.life` is a number that no other life gets, by the default of the
    // column, so also for an actor that a node of version 17 inserts. It comes from `epoch_seq`, whose numbers only have
    // to go up: a new sequence would need a grant that a user of rows alone does not have. `source_life` in
    // `projection_sources` is the life a version handled. Every existing actor has 0, and so has what was handled of it,
    // so nothing is made again. The default is set after the column was added: with it, the table would be rewritten.
    // Additive (see the module docs).
    &[
        "ALTER TABLE {s}.actors ADD COLUMN life bigint NOT NULL DEFAULT 0",
        "ALTER TABLE {s}.actors ALTER COLUMN life SET DEFAULT nextval('{s}.epoch_seq')",
        "ALTER TABLE {s}.projection_sources ADD COLUMN source_life bigint NOT NULL DEFAULT 0",
    ],
    // 19: node settings (ADR 0127). `nodes.settings` is the object that a node's heartbeat writes; existing rows and the
    // rows of a node of version 18 have none. Additive (see the module docs).
    &["ALTER TABLE {s}.nodes ADD COLUMN settings jsonb"],
    // 20: the mark of a dismissed failure (ADR 0130). `outcomes.dismissed_at` is the time at which an operator dismissed
    // a failure, null for none. It locks `outcomes` for a moment. Additive (see the module docs).
    &["ALTER TABLE {s}.outcomes ADD COLUMN dismissed_at timestamptz"],
    // 21: the open failures (ADR 0130). `outcomes_open` holds the failures that were neither retried nor dismissed, in
    // the order of the listing. A statement states the status as a literal, as the planner cannot prove a parameter. It
    // holds writes to `outcomes` while it builds; in a migration of its own, as one that also adds the column would lock
    // out the reads for as long. Additive (see the module docs).
    &["CREATE INDEX outcomes_open ON {s}.outcomes (finished_at, message_id)
        WHERE status = 'failed' AND retried_by IS NULL AND dismissed_at IS NULL"],
    // 22 and 23: which node ran a message, and since when (ADR 0130). A claim writes `actors.claimed_at`, which goes
    // with the lease; the commit writes it and the owner of the lease to the outcome of the turn's message. Null for an
    // outcome that no turn ended, and for every row before. Each locks its table for a moment; a migration that locks
    // both can deadlock with a read that takes them in the other order. Additive (see the module docs).
    &["ALTER TABLE {s}.actors ADD COLUMN claimed_at timestamptz"],
    &[
        r#"ALTER TABLE {s}.outcomes ADD COLUMN node text COLLATE "C""#,
        "ALTER TABLE {s}.outcomes ADD COLUMN started_at timestamptz",
    ],
    // 24 and 25: the messages of one correlation id (ADR 0130), by a digest of the id: a B-tree refuses an entry of
    // more than about 2700 bytes, and with it the send or the commit, and an id may have 1000 characters of 4 bytes. A
    // statement compares the digest and the id, as two ids can share a digest. No hash index: it takes quadratic time
    // in the rows of one id, and a chain of messages shares one. A stripped outcome has no correlation id, so it is not
    // in the index. Each holds writes to its table while it builds. Additive (see the module docs).
    &["CREATE INDEX messages_correlation_id ON {s}.messages (hashtextextended(correlation_id, 0))
        WHERE correlation_id IS NOT NULL"],
    &["CREATE INDEX outcomes_correlation_id ON {s}.outcomes (hashtextextended(envelope->>'correlationId', 0))
        WHERE envelope->>'correlationId' IS NOT NULL"],
    // 26: the paused actors (ADR 0137), in the order of the listing, which states the pause as a literal. It holds
    // writes to `actors` while it builds. Additive (see the module docs).
    &["CREATE INDEX actors_paused ON {s}.actors (address) WHERE paused"],
    // 27: what a worker says about itself (ADR 0139), the object of its lease request; existing rows and the rows of
    // nodes that do not write it have none. Additive (see the module docs).
    &["ALTER TABLE {s}.workers ADD COLUMN about jsonb"],
    // 28: the pause of a type (ADR 0140); no existing type is paused. A claim reads it beside the registered hash.
    // Additive (see the module docs).
    &["ALTER TABLE {s}.actor_types ADD COLUMN paused boolean NOT NULL DEFAULT false"],
];

/// The schema version this code writes.
pub const VERSION: i32 = MIGRATIONS.len() as i32;

/// The oldest major version of PostgreSQL that the store runs on: the listings set `plan_cache_mode` (ADR 0131).
const OLDEST_SERVER: u32 = 12;

/// Refuses a server older than [`OLDEST_SERVER`]. `version` is the number that the server told at the connect, such as
/// 170005; a server that told none that can be read passes.
fn check_server(version: Option<u32>) -> Result<(), StoreError> {
    let Some(version) = version.filter(|version| version / 10_000 < OLDEST_SERVER) else {
        return Ok(());
    };
    let (major, minor, patch) = (version / 10_000, version / 100 % 100, version % 100);
    // Before version 10 the major version had two parts.
    let found = if major >= 10 { format!("{major}.{patch}") } else { format!("{major}.{minor}.{patch}") };
    Err(StoreError::Invalid(format!(
        "The server runs PostgreSQL {found}, and the store needs PostgreSQL {OLDEST_SERVER} or later; nothing was changed"
    )))
}

/// Creates `schema` if needed and applies every missing migration on `c`, those up to version 17 in one
/// transaction and each later one in its own: 15 to 17, 20 and 23 lock `outcomes`, and 18 and 22 lock `actors`, so in
/// one transaction they and a commit of a running node, which goes from `actors` to `outcomes`, would wait for each
/// other.
/// And a lock that keeps out the reads (`ALTER TABLE`) then ends before the next index builds.
/// Fails with [`StoreError::Invalid`] when the database was migrated by a newer version, and before it reads or writes
/// anything when the server is older than [`OLDEST_SERVER`].
pub(crate) async fn migrate(c: &mut PgConnection, schema: &str) -> Result<(), StoreError> {
    check_server(c.server_version_num())?;
    if current_version(c, schema).await? == Some(VERSION) {
        return Ok(());
    }
    for target in 17..=VERSION {
        migrate_up_to(c, schema, target).await?;
    }
    Ok(())
}

/// Applies the missing migrations up to `target`, in one transaction.
async fn migrate_up_to(c: &mut PgConnection, schema: &str, target: i32) -> Result<(), StoreError> {
    let s = quote(schema);
    let mut tx = c.begin().await.map_err(map_error)?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(lock_key(schema))
        .execute(&mut *tx)
        .await
        .map_err(map_error)?;
    ddl(&mut tx, &format!("CREATE SCHEMA IF NOT EXISTS {s}")).await?;
    ddl(
        &mut tx,
        &format!(
            "CREATE TABLE IF NOT EXISTS {s}.cicada_schema_version \
             (version integer PRIMARY KEY, applied_at timestamptz NOT NULL DEFAULT clock_timestamp())"
        ),
    )
    .await?;
    let current: i32 =
        sqlx::query_scalar(AssertSqlSafe(format!("SELECT coalesce(max(version), 0) FROM {s}.cicada_schema_version")))
            .fetch_one(&mut *tx)
            .await
            .map_err(map_error)?;
    if current > VERSION {
        return Err(StoreError::Invalid(format!(
            "Database schema version {current} is newer than supported ({VERSION})"
        )));
    }
    for version in current + 1..=target {
        for statement in MIGRATIONS[version as usize - 1] {
            sqlx::raw_sql(AssertSqlSafe(statement.replace("{s}", &s)))
                .execute(&mut *tx)
                .await
                .map_err(|e| migration_error(version, e))?;
        }
        sqlx::query(AssertSqlSafe(format!("INSERT INTO {s}.cicada_schema_version (version) VALUES ($1)")))
            .bind(version)
            .execute(&mut *tx)
            .await
            .map_err(map_error)?;
    }
    tx.commit().await.map_err(map_error)
}

/// Sets up `schema` as a store of schema version `version` would have: the migrations up to it. For tests of an
/// upgrade.
#[cfg(test)]
pub(crate) async fn migrate_to(c: &mut PgConnection, schema: &str, version: i32) -> Result<(), StoreError> {
    migrate_up_to(c, schema, version).await
}

/// The error of a statement of migration `version`: a violated constraint (SQLSTATE class `23`) is
/// [`StoreError::Invalid`], as the data stops the migration and trying again cannot help; anything else is
/// [`map_error`].
fn migration_error(version: i32, e: sqlx::Error) -> StoreError {
    match &e {
        sqlx::Error::Database(db) if sql_state(&e).is_some_and(|state| state.starts_with("23")) => StoreError::Invalid(
            format!("The database cannot be migrated to schema version {version}: {}", db.message()),
        ),
        _ => map_error(e),
    }
}

async fn ddl(c: &mut PgConnection, statement: &str) -> Result<(), StoreError> {
    sqlx::raw_sql(AssertSqlSafe(statement.to_owned())).execute(c).await.map_err(map_error)?;
    Ok(())
}

/// The recorded schema version, or `None` when `schema` has no version table yet. Reads only.
async fn current_version(c: &mut PgConnection, schema: &str) -> Result<Option<i32>, StoreError> {
    let table = format!("{}.cicada_schema_version", quote(schema));
    let mut tx = c.begin().await.map_err(map_error)?;
    let exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(&table)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_error)?;
    let version = if exists {
        Some(
            sqlx::query_scalar(AssertSqlSafe(format!("SELECT coalesce(max(version), 0) FROM {table}")))
                .fetch_one(&mut *tx)
                .await
                .map_err(map_error)?,
        )
    } else {
        None
    };
    tx.commit().await.map_err(map_error)?;
    Ok(version)
}

/// Quotes a validated schema identifier.
pub(crate) fn quote(schema: &str) -> String {
    format!("\"{schema}\"")
}

/// Advisory lock key for migrations of `schema`: a fixed namespace in the high bits, a hash of the name below. It must
/// not change, so that nodes of different versions starting together serialise on the same lock.
fn lock_key(schema: &str) -> i64 {
    (0x4349_4341_i64 << 32) | i64::from(name_hash(schema))
}

/// The 32-bit FNV-1a hash of the name's bytes.
fn name_hash(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5, |h, byte| (h ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_key_is_stable() {
        // Fixed values: other ones would split the lock between node versions.
        assert_eq!(name_hash(""), 0x811c_9dc5);
        assert_eq!(name_hash("public"), 0xcc90_9380);
        assert_eq!(lock_key(""), 0x4349_4341_811c_9dc5);
        assert_eq!(lock_key("public"), 0x4349_4341_cc90_9380);
    }

    #[test]
    fn a_server_older_than_postgresql_12_is_refused_with_both_versions() {
        for (version, found) in [(110_022, "11.22"), (110_000, "11.0"), (100_023, "10.23"), (90_624, "9.6.24")] {
            let refused = check_server(Some(version)).unwrap_err();
            assert!(matches!(refused, StoreError::Invalid(_)), "{refused:?}");
            let message = refused.to_string();
            assert!(message.contains(&format!("PostgreSQL {found},")), "{message}");
            assert!(message.contains("PostgreSQL 12 or later"), "{message}");
        }
        for version in [Some(120_000), Some(120_022), Some(170_005), Some(180_000), None] {
            assert!(check_server(version).is_ok(), "{version:?}");
        }
    }

    #[test]
    fn the_schema_is_at_version_28() {
        assert_eq!(VERSION, 28);
    }
}
