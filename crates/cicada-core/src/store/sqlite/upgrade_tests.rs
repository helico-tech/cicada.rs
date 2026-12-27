//! The upgrades from schema versions 1 to 9: a database built with the migrations of that version, rows written with
//! SQL as a node of that version left them, then opened by this version. And rows that only a hand can write: two
//! actors that name each other as parent, a watch whose watcher is gone.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::actor::contract_of;
use crate::prelude::*;
use crate::retry::{Backoff, RetryPolicy};
use crate::runtime::{RetryResult, SendResult};
use crate::store::{
    Backend, CommitRequest, CommitResult, DeleteResult, MessageFilter, MessageStatus, OutcomeStatus, OutcomesQuery,
    OutgoingMessage, SetWatchResult, Store, StoreError, TurnOutcome, support,
};
use crate::time;
use crate::watch::WatchTarget;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{AssertSqlSafe, Connection, Row, SqliteConnection};

use crate::store::sqlite::store::STRIP_HIDDEN;
use crate::store::sqlite::{SqliteOptions, SqliteStore, schema};
use crate::tests::conformance::{OLD_EPOCH, older_claims_have_no_start};

/// type `maintenance.cleanup`, key `_`: stateless in version 1, `NoState` now.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Cleanup;

impl ActorRef for Cleanup {
    const TYPE: &'static str = "maintenance.cleanup";
    type Message = CleanupMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CleanupMsg {
    Run,
}

struct CleanupActor;

impl Actor for CleanupActor {
    type Ref = Cleanup;
    type State = NoState;

    async fn handle(&self, _: &mut Turn<Self>, _: CleanupMsg) -> HandlerResult {
        Ok(())
    }
}

/// type `notes`, a type with state; its names held a literal colon as `%3A` before version 3.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Notes {
    name: String,
}

impl ActorRef for Notes {
    const TYPE: &'static str = "notes";
    type Message = NotesMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum NotesMsg {
    Note { text: String },
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
struct NotesState {
    #[serde(default)]
    texts: Vec<String>,
}

struct NotesActor;

impl Actor for NotesActor {
    type Ref = Notes;
    type State = NotesState;

    async fn handle(&self, turn: &mut Turn<Self>, message: NotesMsg) -> HandlerResult {
        let NotesMsg::Note { text } = message;
        turn.state_mut().texts.push(text);
        Ok(())
    }
}

/// type `maker`: its turn creates a note.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Maker {
    name: String,
}

impl ActorRef for Maker {
    const TYPE: &'static str = "maker";
    type Message = MakerMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum MakerMsg {
    MakeNote { name: String },
}

struct MakerActor;

impl Actor for MakerActor {
    type Ref = Maker;
    type State = NoState;

    async fn handle(&self, turn: &mut Turn<Self>, message: MakerMsg) -> HandlerResult {
        let MakerMsg::MakeNote { name } = message;
        turn.create(&Notes { name }, &NotesState::default())?;
        Ok(())
    }
}

/// A database file of schema version `version` in a temporary directory.
struct Db {
    _dir: tempfile::TempDir,
    file: PathBuf,
}

impl Db {
    async fn at_version(version: i64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("actors.db");
        schema::migrate_to(&file, version).await.unwrap();
        Self { _dir: dir, file }
    }

    async fn raw(file: &Path) -> SqliteConnection {
        SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(file)).await.unwrap()
    }

    /// Runs `sql` with `binds` (text values, in order) on a raw connection.
    async fn exec(&self, sql: &str, binds: &[&str]) -> Result<(), String> {
        let mut c = Self::raw(&self.file).await;
        let mut query = sqlx::query(AssertSqlSafe(sql.to_owned()));
        for bind in binds {
            query = query.bind(*bind);
        }
        let result = query.execute(&mut c).await.map(drop).map_err(|e| e.to_string());
        c.close().await.unwrap();
        result
    }

    async fn texts(file: &Path, sql: &str) -> Vec<String> {
        let mut c = Self::raw(file).await;
        let rows = sqlx::query(AssertSqlSafe(sql.to_owned())).fetch_all(&mut c).await.unwrap();
        c.close().await.unwrap();
        rows.iter().map(|r| r.try_get::<String, _>(0).unwrap_or_else(|_| r.get::<i64, _>(0).to_string())).collect()
    }

    async fn open(&self) -> Arc<SqliteStore> {
        Arc::new(SqliteStore::open(&self.file, SqliteOptions::default()).await.unwrap())
    }
}

fn address(text: &str) -> ActorAddress {
    ActorAddress::parse(text).unwrap()
}

/// The contract of `CleanupActor` as version 1 registered it: no state schema.
fn stateless_contract() -> String {
    let mut contract = contract_of::<CleanupActor>().unwrap().to_json();
    contract["state"] = Value::Null;
    contract.to_string()
}

/// The contract of `A` as version 2 registered it: with the fields of its key, so with another hash.
fn v2_contract<A: Actor>() -> String {
    let mut contract = contract_of::<A>().unwrap().to_json();
    contract["key"] = json!(["name"]);
    contract.to_string()
}

const REGISTER: &str = "INSERT INTO actor_types (name, contract, contract_hash) VALUES (?, ?, ?)";

/// The query of the upgrade note in `CHANGELOG.md` (0.6.0) that finds two keys that become one name.
const FIND_PAIRS: &str = "SELECT replace(address, '%3A', ':') AS address, count(*) AS actors FROM actors
    GROUP BY replace(address, '%3A', ':') HAVING count(*) > 1";

/// Store now, in microseconds, as text for a bind.
fn now_micros() -> String {
    time::to_micros(chrono::Utc::now()).to_string()
}

#[tokio::test]
async fn instances_with_and_without_a_state() {
    let db = Db::at_version(1).await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, ["1"]);
    db.exec(REGISTER, &["x", r#"{"type":"x","key":["id"],"state":{"type":"object"},"messages":{}}"#, "sha256:x"])
        .await
        .unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, version, created_at) VALUES
            ('x/none', 'x', NULL, 0, 0), ('x/null', 'x', 'null', 0, 0), ('x/n', 'x', '{\"n\":1}', 4, 0)",
        &[],
    )
    .await
    .unwrap();

    let store = db.open().await;
    for (key, state, version) in [("none", json!({}), 0), ("null", json!({}), 0), ("n", json!({"n": 1}), 4)] {
        let record = store.get(&address(&format!("x/{key}"))).await.unwrap().unwrap();
        assert_eq!((record.state, record.version), (state, version), "x/{key}");
    }
    store.close().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
}

#[tokio::test]
async fn the_store_refuses_a_missing_state() {
    let db = Db::at_version(1).await;
    db.exec(REGISTER, &["x", r#"{"type":"x","key":["id"],"state":{},"messages":{}}"#, "sha256:x"]).await.unwrap();
    db.open().await.close().await;
    for sql in [
        "INSERT INTO actors (address, type, state, created_at) VALUES ('x/a', 'x', NULL, 0)",
        "INSERT INTO actors (address, type, created_at) VALUES ('x/b', 'x', 0)",
    ] {
        let error = db.exec(sql, &[]).await.unwrap_err();
        assert!(error.contains("NOT NULL constraint failed: actors.state"), "{sql}: {error}");
    }
}

#[tokio::test]
async fn every_registration_is_removed_and_every_actor_and_message_kept() {
    for version in [1, 2] {
        let db = Db::at_version(version).await;
        db.exec(REGISTER, &["notes", &v2_contract::<NotesActor>(), "sha256:v2"]).await.unwrap();
        db.exec(REGISTER, &["stateless", r#"{"type":"stateless","key":[],"state":null,"messages":{}}"#, "sha256:s"])
            .await
            .unwrap();
        db.exec("INSERT INTO actors (address, type, state, created_at) VALUES ('notes/a', 'notes', '{}', 0)", &[])
            .await
            .unwrap();
        db.exec(
            "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
                VALUES ('m1', 'notes/a', 1, 'Note', '{\"text\":\"x\"}', '{}', 0)",
            &[],
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert!(store.list_types().await.unwrap().is_empty(), "from version {version}");
        assert!(store.get(&address("notes/a")).await.unwrap().is_some(), "from version {version}");
        assert_eq!(store.pending(&address("notes/a"), None, 10).await.unwrap().items.len(), 1);
        store.close().await;
    }
}

/// Scenario: An old literal colon.
#[tokio::test]
async fn an_old_literal_colon() {
    let db = Db::at_version(2).await;
    db.exec(REGISTER, &["notes", &v2_contract::<NotesActor>(), "sha256:v2"]).await.unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, next_due_at, created_at) VALUES ('notes/a%3Ab', 'notes', '{}', 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m2', 'notes/a%3Ab', 2, 'Note', '{\"text\":\"later\"}', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    let earlier = OutgoingMessage::new(address("notes/a:b"), "Note", json!({"text": "first"})).into_message(
        time::from_micros(0),
        1,
        false,
    );
    let mut envelope = support::envelope_to_json(&earlier);
    envelope["to"] = json!("notes/a%3Ab");
    db.exec(
        "INSERT INTO outcomes (message_id, actor_address, status, finished_at, envelope) VALUES (?, 'notes/a%3Ab', 'done', ?, ?)",
        &[earlier.id.as_str(), &now_micros(), &envelope.to_string()],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 2 WHERE name = 'seq'", &[]).await.unwrap();

    let store = db.open().await;
    let moved = address("notes/a:b");
    assert_eq!(store.get(&moved).await.unwrap().unwrap().address.as_str(), "notes/a:b");
    let mailbox = store.pending(&moved, None, 10).await.unwrap().items;
    assert_eq!(mailbox.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m2"]);
    let outcomes = store
        .outcomes(&OutcomesQuery::new().prefix("notes/a:b").since(time::from_micros(0)).limit(10))
        .await
        .unwrap()
        .items;
    assert_eq!(
        outcomes.iter().map(|o| (&o.message_id, o.actor.as_str())).collect::<Vec<_>>(),
        [(&earlier.id, "notes/a:b")]
    );
    assert_eq!(outcomes[0].envelope.to, moved);
    for column in
        ["SELECT address FROM actors", "SELECT actor_address FROM messages", "SELECT actor_address FROM outcomes"]
    {
        assert_eq!(Db::texts(&db.file, column).await, ["notes/a:b"], "{column}");
    }

    let system = ActorSystem::builder(Store::from_backend(store.clone())).host(NotesActor).build();
    system.initialize().await.expect("the node starts");
    assert_eq!(system.run_due_turns(10).await.unwrap(), 1);
    match system.status(&MessageId::new("m2").unwrap()).await.unwrap() {
        Some(MessageStatus::Finished(outcome)) => assert_eq!(outcome.status, OutcomeStatus::Done, "{outcome:?}"),
        other => panic!("not handled: {other:?}"),
    }
    assert_eq!(system.get_actor(&moved).await.unwrap().unwrap().state, json!({"texts": ["later"]}));
    system.stop().await;
    store.close().await;
}

/// Scenario: A sender with a literal colon.
#[tokio::test]
async fn a_sender_with_a_literal_colon() {
    let db = Db::at_version(2).await;
    db.exec("INSERT INTO actors (address, type, state, created_at) VALUES ('notes/x', 'notes', '{}', 0)", &[])
        .await
        .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, sender, headers, deliver_at)
            VALUES ('m1', 'notes/x', 1, 'Note', '{\"text\":\"x\"}', 'notes/a%3Ab', '{}', 0)",
        &[],
    )
    .await
    .unwrap();

    let store = db.open().await;
    match store.status(&MessageId::new("m1").unwrap()).await.unwrap() {
        Some(MessageStatus::Pending(message)) => assert_eq!(message.from, Some(address("notes/a:b"))),
        other => panic!("not pending: {other:?}"),
    }
    assert_eq!(Db::texts(&db.file, "SELECT sender FROM messages").await, ["notes/a%3Ab"], "the column is left alone");
    store.close().await;
}

/// Scenario: Two keys that become one name.
#[tokio::test]
async fn two_keys_that_become_one_name() {
    let db = Db::at_version(2).await;
    db.exec(
        "INSERT INTO actors (address, type, state, created_at)
            VALUES ('pairs/a%3Ab:c', 'pairs', '{}', 0), ('pairs/a:b%3Ac', 'pairs', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    assert_eq!(Db::texts(&db.file, FIND_PAIRS).await, ["pairs/a:b:c"], "the query of the upgrade note finds the pair");

    let Err(error) = SqliteStore::open(&db.file, SqliteOptions::default()).await else { panic!("the open succeeded") };
    let StoreError::Invalid(message) = &error else { panic!("not an invalid store: {error:?}") };
    assert!(message.starts_with("The database cannot be migrated to schema version 3: "), "{message}");
    assert!(message.contains("UNIQUE constraint failed: actors.address"), "{message}");
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, ["2"]);
    assert_eq!(
        Db::texts(&db.file, "SELECT address FROM actors ORDER BY address").await,
        ["pairs/a%3Ab:c", "pairs/a:b%3Ac"]
    );
}

/// Scenario: A database that is locked while it is migrated.
#[tokio::test]
async fn a_database_that_is_locked_while_it_is_migrated_is_unavailable_and_migrated_later() {
    let db = Db::at_version(2).await;
    let mut writer = Db::raw(&db.file).await;
    sqlx::raw_sql("BEGIN IMMEDIATE").execute(&mut writer).await.unwrap();
    let options = || SqliteOptions { busy_timeout: std::time::Duration::from_millis(20), ..SqliteOptions::default() };
    let Err(error) = SqliteStore::open(&db.file, options()).await else { panic!("the open succeeded") };
    assert!(error.is_unavailable(), "{error:?}");
    sqlx::raw_sql("ROLLBACK").execute(&mut writer).await.unwrap();
    writer.close().await.unwrap();
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, ["2"]);

    SqliteStore::open(&db.file, options()).await.expect("the lock is gone").close().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
}

#[tokio::test]
async fn the_indexes_of_sqlite_survive() {
    let indexes = "SELECT name || ': ' || sql FROM sqlite_master
        WHERE type = 'index' AND tbl_name = 'actors' AND sql IS NOT NULL ORDER BY name";
    let db = Db::at_version(1).await;
    db.exec(REGISTER, &["x", r#"{"type":"x","key":["id"],"state":{},"messages":{}}"#, "sha256:x"]).await.unwrap();
    db.exec("INSERT INTO actors (address, type, state, next_due_at, created_at) VALUES ('x/a', 'x', NULL, 5, 0)", &[])
        .await
        .unwrap();
    db.open().await.close().await;

    let migrated = Db::texts(&db.file, indexes).await;
    assert_eq!(
        migrated,
        [
            "actors_due: CREATE INDEX actors_due ON actors (type, next_due_at) WHERE next_due_at IS NOT NULL AND paused = 0",
            "actors_parent: CREATE INDEX actors_parent ON actors (parent, address) WHERE parent IS NOT NULL",
            "actors_paused: CREATE INDEX actors_paused ON actors (address) WHERE paused = 1",
            "actors_pinned_due: CREATE INDEX actors_pinned_due ON actors (pinned_to, type, next_due_at) WHERE next_due_at IS NOT NULL AND paused = 0",
            "actors_running: CREATE INDEX actors_running ON actors (address) WHERE lease_owner IS NOT NULL",
        ]
    );
    let fresh = tempfile::tempdir().unwrap();
    let file = fresh.path().join("actors.db");
    SqliteStore::open(&file, SqliteOptions::default()).await.unwrap().close().await;
    assert_eq!(migrated, Db::texts(&file, indexes).await, "as a new database has");
    let columns = "SELECT name || ' ' || type || ' ' || \"notnull\" FROM pragma_table_info('actors') ORDER BY cid";
    assert_eq!(Db::texts(&db.file, columns).await, Db::texts(&file, columns).await);
}

/// Scenario: A database of schema version 3 is opened.
#[tokio::test]
async fn a_database_of_schema_version_3_is_opened_and_its_actors_have_no_parent() {
    let db = Db::at_version(3).await;
    db.exec(REGISTER, &["notes", &contract_of::<NotesActor>().unwrap().to_json().to_string(), "sha256:notes"])
        .await
        .unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, next_due_at, created_at)
            VALUES ('notes/a', 'notes', '{\"texts\":[\"kept\"]}', 0, 0), ('notes/b', 'notes', '{}', NULL, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m1', 'notes/a', 1, 'Note', '{\"text\":\"x\"}', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    for key in ["a", "b"] {
        let record = store.get(&address(&format!("notes/{key}"))).await.unwrap().expect("still there");
        assert_eq!(record.parent, None, "notes/{key}");
    }
    assert_eq!(store.get(&address("notes/a")).await.unwrap().unwrap().state, json!({"texts": ["kept"]}));
    assert_eq!(store.pending(&address("notes/a"), None, 10).await.unwrap().items.len(), 1);
    assert!(store.children(&address("notes/a"), None, 10).await.unwrap().items.is_empty());
    // Every actor is independent: deleting one leaves the other.
    assert_eq!(
        store.delete(&address("notes/a"), &MessageId::random()).await.unwrap(),
        DeleteResult::Deleted { purged: 1 }
    );
    assert!(store.get(&address("notes/b")).await.unwrap().is_some());
    store.close().await;
}

/// Scenario: A database of schema version 4 is opened.
#[tokio::test]
async fn a_database_of_schema_version_4_is_opened_and_nothing_in_it_is_a_notification() {
    let db = Db::at_version(4).await;
    db.exec(REGISTER, &["notes", &contract_of::<NotesActor>().unwrap().to_json().to_string(), "sha256:notes"])
        .await
        .unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, next_due_at, created_at) VALUES ('notes/a', 'notes', '{}', 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m1', 'notes/a', 1, 'Note', '{\"text\":\"x\"}', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    // An outcome as version 4 kept it: its envelope has no mark.
    let envelope = json!({"id": "m0", "to": "notes/a", "from": null, "type": "Note", "payload": {}, "deliverAt":
        "2026-01-01T00:00:00Z", "correlationId": null, "headers": {}, "seq": 0, "attempt": 1});
    db.exec(
        "INSERT INTO outcomes (message_id, actor_address, status, finished_at, envelope)
            VALUES ('m0', 'notes/a', 'done', ?, ?)",
        &[&now_micros(), &envelope.to_string()],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let pending = store.pending(&address("notes/a"), None, 10).await.unwrap().items;
    assert_eq!(pending.len(), 1, "the message is still there");
    assert!(!pending[0].notification);
    let outcome = expect_finished(store.status(&MessageId::new("m0").unwrap()).await.unwrap());
    assert!(!outcome.envelope.notification, "the outcome is still there and not a notification");
    assert!(store.watches(None, None, None, 10).await.unwrap().items.is_empty(), "no watch is stored");
    store.close().await;
}

/// Scenario: A database of schema version 5 is opened.
#[tokio::test]
async fn a_database_of_schema_version_5_is_opened_and_no_message_has_a_lost_claim() {
    let db = Db::at_version(5).await;
    db.exec(REGISTER, &["notes", &contract_of::<NotesActor>().unwrap().to_json().to_string(), "sha256:notes"])
        .await
        .unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, next_due_at, created_at) VALUES ('notes/a', 'notes', '{}', 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at, attempt)
            VALUES ('m1', 'notes/a', 1, 'Note', '{\"text\":\"x\"}', '{}', 0, 7)",
        &[],
    )
    .await
    .unwrap();
    // An outcome as version 5 kept it: its envelope has no count.
    let envelope = json!({"id": "m0", "to": "notes/a", "from": null, "type": "Note", "payload": {}, "deliverAt":
        "2026-01-01T00:00:00Z", "correlationId": null, "headers": {}, "seq": 0, "attempt": 3, "notification": false});
    db.exec(
        "INSERT INTO outcomes (message_id, actor_address, status, finished_at, envelope)
            VALUES ('m0', 'notes/a', 'done', ?, ?)",
        &[&now_micros(), &envelope.to_string()],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let pending = store.pending(&address("notes/a"), None, 10).await.unwrap().items;
    assert_eq!(pending.len(), 1, "the message is still there");
    assert_eq!((pending[0].attempt, pending[0].lost_claims), (7, 0));
    let outcome = expect_finished(store.status(&MessageId::new("m0").unwrap()).await.unwrap());
    assert_eq!((outcome.envelope.attempt, outcome.envelope.lost_claims), (3, 0), "the outcome reads as none");
    store.close().await;
}

/// The node statements of a node of schema version 6, as it prepared them: the read and the heartbeat, with their
/// column lists.
const V6_LIST_NODES: &str = "SELECT id, hosted, started_at, last_seen FROM nodes ORDER BY id";
const V6_HEARTBEAT: &str = "INSERT INTO nodes (id, hosted, started_at, last_seen) VALUES (?, ?, ?, ?)
                     ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen";

/// Runs the node statements of version 6 on `c`: a heartbeat of `id`, then the read; the ids it read.
async fn v6_node_statements(c: &mut SqliteConnection, id: &str) -> Vec<String> {
    let now: i64 = now_micros().parse().unwrap();
    sqlx::query(V6_HEARTBEAT).bind(id).bind("[\"notes\"]").bind(now).bind(now).execute(&mut *c).await.unwrap();
    let rows = sqlx::query(V6_LIST_NODES).fetch_all(&mut *c).await.unwrap();
    rows.iter().map(|r| r.get::<String, _>("id")).collect()
}

/// Scenarios: Upgrade an existing node table; A running old connection survives the additive migration.
#[tokio::test]
async fn a_database_of_schema_version_6_keeps_its_nodes_and_its_running_old_nodes() {
    let db = Db::at_version(6).await;
    db.exec(
        "INSERT INTO nodes (id, hosted, started_at, last_seen) VALUES ('kept', '[\"notes\"]', ?, ?)",
        &[&now_micros(), &now_micros()],
    )
    .await
    .unwrap();
    // A node of version 6 that keeps running: its connection has prepared its node statements.
    let mut old = Db::raw(&db.file).await;
    assert_eq!(v6_node_statements(&mut old, "old").await, ["kept", "old"]);

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let rows = store.list_nodes().await.unwrap();
    assert_eq!(rows.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["kept", "old"]);
    assert!(rows.iter().all(|n| (&n.hostname, &n.cicada_version, &n.label) == (&None, &None, &None)), "{rows:?}");
    let details = crate::store::NodeDetails {
        hostname: Some("new-host".into()),
        cicada_version: Some("0.19.0".into()),
        label: Some("new".into()),
        settings: None,
    };
    store.heartbeat_node(&crate::store::NodeId::new("old").unwrap(), &Default::default(), &details).await.unwrap();

    // The old connection's prepared statements still run: an update leaves the details of the new writer, an insert
    // has none.
    assert_eq!(v6_node_statements(&mut old, "old").await, ["kept", "old"]);
    assert_eq!(v6_node_statements(&mut old, "older").await, ["kept", "old", "older"]);
    old.close().await.unwrap();
    let rows = store.list_nodes().await.unwrap();
    let by_id = |id: &str| rows.iter().find(|n| n.id.as_str() == id).unwrap().clone();
    assert_eq!(by_id("old").hostname.as_deref(), Some("new-host"), "an old update keeps the details");
    assert_eq!(by_id("old").label.as_deref(), Some("new"));
    assert_eq!((by_id("older").hostname, by_id("older").label), (None, None), "an old insert has none");
    // A new heartbeat replaces them, clearing the absent ones.
    store
        .heartbeat_node(&crate::store::NodeId::new("old").unwrap(), &Default::default(), &Default::default())
        .await
        .unwrap();
    let old_row = store.list_nodes().await.unwrap().into_iter().find(|n| n.id.as_str() == "old").unwrap();
    assert_eq!((old_row.hostname, old_row.cicada_version, old_row.label), (None, None, None));
    store.close().await;
}

/// Scenario: Upgrade an existing store (ADR 0052): state, parent, epoch and mailbox survive, and every actor is
/// unpinned, so every owner claims it.
#[tokio::test]
async fn a_database_of_schema_version_7_is_opened_and_its_actors_are_unpinned() {
    let db = Db::at_version(7).await;
    db.exec(REGISTER, &["notes", &contract_of::<NotesActor>().unwrap().to_json().to_string(), "sha256:notes"])
        .await
        .unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, version, epoch, parent, next_due_at, created_at)
            VALUES ('notes/p', 'notes', '{}', 0, 0, NULL, NULL, 0),
                   ('notes/a', 'notes', '{\"texts\":[\"kept\"]}', 3, 9, 'notes/p', 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at, attempt)
            VALUES ('m1', 'notes/a', 1, 'Note', '{\"text\":\"x\"}', '{}', 0, 2)",
        &[],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();
    db.exec("UPDATE sequences SET value = 9 WHERE name = 'epoch'", &[]).await.unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let record = store.get(&address("notes/a")).await.unwrap().expect("kept");
    assert_eq!(record.state, json!({"texts": ["kept"]}));
    assert_eq!((record.version, record.parent, record.pinned_to), (3, Some(address("notes/p")), None));
    let pending = store.pending(&address("notes/a"), None, 10).await.unwrap().items;
    assert_eq!(pending.iter().map(|m| (m.id.as_str(), m.attempt)).collect::<Vec<_>>(), [("m1", 2)]);
    let types = crate::tests::registered(&*store, [crate::address::TypeName::parse("notes").unwrap()]).await;
    let anyone = crate::store::NodeId::new("anyone").unwrap();
    assert!(store.next_due_at(&types, &anyone).await.unwrap().is_some(), "due for any owner");
    let claims = store.claim_due(&types, &anyone, std::time::Duration::from_secs(30), 10).await.unwrap();
    assert_eq!(claims.len(), 1, "an unpinned actor is claimed by any owner");
    assert!(claims[0].epoch > 9, "epochs keep growing");
    store.close().await;
}

/// Scenario: Upgrade to the worker table (ADR 0084): the node rows stay, the worker table starts empty and is apart.
#[tokio::test]
async fn a_database_of_schema_version_8_keeps_its_nodes_and_gets_an_empty_worker_table() {
    let db = Db::at_version(8).await;
    db.exec(
        "INSERT INTO nodes (id, hosted, started_at, last_seen, hostname, cicada_version, label)
            VALUES ('kept', '[\"notes\"]', ?, ?, 'host', '0.28.0', 'old')",
        &[&now_micros(), &now_micros()],
    )
    .await
    .unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let nodes = store.list_nodes().await.unwrap();
    assert_eq!(nodes.iter().map(|n| (n.id.as_str(), n.label.as_deref())).collect::<Vec<_>>(), [("kept", Some("old"))]);
    assert!(store.list_workers().await.unwrap().is_empty());
    let types = std::collections::BTreeSet::from([crate::address::TypeName::parse("notes").unwrap()]);
    store.record_worker(&crate::store::NodeId::new("w").unwrap(), &types, None).await.unwrap();
    assert_eq!(store.list_workers().await.unwrap().iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["w"]);
    assert_eq!(store.list_nodes().await.unwrap(), nodes, "a worker record leaves the node rows");
    store.close().await;
}

/// Scenario: Upgrade an existing store to the time of the last turn (ADR 0094): an actor whose message has a `done`
/// outcome keeps its state, version and mailbox and has no last turn time until its next committed turn.
#[tokio::test]
async fn a_database_of_schema_version_9_is_opened_and_its_actors_have_no_last_turn() {
    let db = Db::at_version(9).await;
    db.exec(REGISTER, &["notes", &contract_of::<NotesActor>().unwrap().to_json().to_string(), "sha256:notes"])
        .await
        .unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, version, epoch, next_due_at, created_at)
            VALUES ('notes/a', 'notes', '{\"texts\":[\"kept\"]}', 3, 9, 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m1', 'notes/a', 1, 'Note', '{\"text\":\"x\"}', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    let envelope = json!({"id": "m0", "to": "notes/a", "from": null, "type": "Note", "payload": {}, "deliverAt":
        "2026-01-01T00:00:00Z", "correlationId": null, "headers": {}, "seq": 0, "attempt": 1});
    db.exec(
        "INSERT INTO outcomes (message_id, actor_address, status, finished_at, envelope)
            VALUES ('m0', 'notes/a', 'done', ?, ?)",
        &[&now_micros(), &envelope.to_string()],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();
    db.exec("UPDATE sequences SET value = 9 WHERE name = 'epoch'", &[]).await.unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let a = address("notes/a");
    let record = store.get(&a).await.unwrap().expect("kept");
    assert_eq!((record.state, record.version, record.last_turn_at), (json!({"texts": ["kept"]}), 3, None));
    assert_eq!(store.list_records(&"notes/".into(), None, 10).await.unwrap().items[0].last_turn_at, None);
    let pending = store.pending(&a, None, 10).await.unwrap().items;
    assert_eq!(pending.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m1"], "the mailbox is kept");
    let types = crate::tests::registered(&*store, [a.type_name().clone()]).await;
    let node = crate::store::NodeId::new("n").unwrap();
    let claim = store.claim_due(&types, &node, std::time::Duration::from_secs(30), 10).await.unwrap().remove(0);
    let done = CommitRequest::new(a.clone(), claim.epoch, claim.message.id.clone(), TurnOutcome::Done);
    assert!(matches!(store.commit(done).await.unwrap(), CommitResult::Committed { .. }));
    let finished = expect_finished(store.status(&claim.message.id).await.unwrap()).finished_at;
    assert_eq!(store.get(&a).await.unwrap().expect("kept").last_turn_at, Some(finished), "the next turn sets it");
    store.close().await;
}

/// Scenario: Upgrade an existing store to labels (ADR 0098): an actor made before has none, keeps its state, version
/// and mailbox, and a child its next turn creates has only its own labels.
#[tokio::test]
async fn a_database_of_schema_version_10_is_opened_and_its_actors_have_no_labels() {
    let db = Db::at_version(10).await;
    db.exec(REGISTER, &["notes", &contract_of::<NotesActor>().unwrap().to_json().to_string(), "sha256:notes"])
        .await
        .unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, version, epoch, next_due_at, created_at)
            VALUES ('notes/a', 'notes', '{\"texts\":[\"kept\"]}', 3, 9, 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m1', 'notes/a', 1, 'Note', '{\"text\":\"x\"}', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();
    db.exec("UPDATE sequences SET value = 9 WHERE name = 'epoch'", &[]).await.unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let a = address("notes/a");
    let record = store.get(&a).await.unwrap().expect("kept");
    assert_eq!((record.state, record.version), (json!({"texts": ["kept"]}), 3));
    assert!(record.labels.is_empty(), "an actor made before has none");
    assert!(store.list_records(&"notes/".into(), None, 10).await.unwrap().items[0].labels.is_empty());
    let types = crate::tests::registered(&*store, [a.type_name().clone()]).await;
    let node = crate::store::NodeId::new("n").unwrap();
    let claim = store.claim_due(&types, &node, std::time::Duration::from_secs(30), 10).await.unwrap().remove(0);
    assert_eq!(claim.message.id.as_str(), "m1", "the mailbox is kept");
    let own = std::collections::BTreeMap::from([("kind".to_owned(), "child".to_owned())]);
    let child = address("notes/c");
    let mut done = CommitRequest::new(a.clone(), claim.epoch, claim.message.id.clone(), TurnOutcome::Done);
    done.creates = vec![crate::store::ActorCreate {
        address: child.clone(),
        state: json!({}),
        child: true,
        pinned_to: None,
        labels: own.clone(),
    }];
    assert!(matches!(store.commit(done).await.unwrap(), CommitResult::Committed { .. }));
    assert_eq!(store.get(&child).await.unwrap().expect("created").labels, own, "only its own");
    store.close().await;
}

/// Migration 12 is empty on SQLite: a database of schema version 11 opens at 12, and a listing finds an actor made
/// before by its labels.
#[tokio::test]
async fn a_database_of_schema_version_11_is_opened_and_its_actors_are_listed_by_labels() {
    let db = Db::at_version(11).await;
    db.exec(
        r#"INSERT INTO actors (address, type, state, version, epoch, next_due_at, created_at, labels)
            VALUES ('notes/a', 'notes', '{}', 1, 1, 0, 0, '{"repo":"monorepo","finding":"f1"}'),
                   ('notes/b', 'notes', '{}', 1, 2, 0, 0, '{"repo":"monorepo"}'),
                   ('notes/c', 'notes', '{}', 1, 3, 0, 0, '{}')"#,
        &[],
    )
    .await
    .unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let filter = crate::store::ActorFilter::new().label("repo", "monorepo").label("finding", "f1");
    assert_eq!(store.list(&filter, None, 10).await.unwrap().items, [address("notes/a")]);
    let repo = crate::store::ActorFilter::prefix("notes/").label("repo", "monorepo");
    let listed: Vec<_> =
        store.list_records(&repo, None, 10).await.unwrap().items.into_iter().map(|r| r.address).collect();
    assert_eq!(listed, [address("notes/a"), address("notes/b")]);
    assert_eq!(store.list(&"notes/".into(), None, 10).await.unwrap().items.len(), 3, "without labels, all");
    store.close().await;
}

/// Migration 13 adds the versions of a type (ADR 0100): a database of schema version 12 opens at 13, its registered
/// types read as version 1 and base version 0 with their hashes, a node of version 1 still claims their actors, and a
/// higher version replaces a registration.
#[tokio::test]
async fn a_database_of_schema_version_12_is_opened_and_its_types_are_at_version_1() {
    let db = Db::at_version(12).await;
    let contract = contract_of::<NotesActor>().unwrap();
    db.exec(REGISTER, &["notes", &contract.to_json().to_string(), contract.hash()]).await.unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, version, epoch, next_due_at, created_at) \
         VALUES ('notes/a', 'notes', '{}', 1, 1, 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        r#"INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m1', 'notes/a', 1, 'Note', '{"text":"x"}', '{}', 0)"#,
        &[],
    )
    .await
    .unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    assert_eq!(store.list_types().await.unwrap(), [contract.to_type_def()]);
    let types = std::collections::BTreeMap::from([(contract.type_name().clone(), contract.hash().to_owned())]);
    let node = crate::store::NodeId::new("n").unwrap();
    assert!(store.next_due_at(&types, &node).await.unwrap().is_some());
    let claim = store.claim_due(&types, &node, std::time::Duration::from_secs(30), 10).await.unwrap().remove(0);
    assert_eq!(claim.message.id.as_str(), "m1");
    let newer = contract.versioned(2, 0).to_type_def();
    assert!(matches!(store.register(newer.clone()).await.unwrap(), crate::store::RegisterResult::Replaced { .. }));
    assert_eq!(store.list_types().await.unwrap(), [newer]);
    store.close().await;
}

/// Migration 14 adds the tables of projections (ADR 0102): a database of schema version 13 opens at 14 with the three
/// tables and the indexes a new database has, an actor made before gets rows, and its delete removes them.
#[tokio::test]
async fn a_database_of_schema_version_13_is_opened_and_its_actors_get_projection_rows() {
    let db = Db::at_version(13).await;
    db.exec(
        "INSERT INTO actors (address, type, state, version, epoch, created_at) \
         VALUES ('notes/a', 'notes', '{}', 2, 1, 7)",
        &[],
    )
    .await
    .unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let indexes = "SELECT name || ': ' || sql FROM sqlite_master
        WHERE type IN ('table', 'index') AND tbl_name LIKE 'projection%' AND sql IS NOT NULL ORDER BY name";
    let fresh = tempfile::tempdir().unwrap();
    let file = fresh.path().join("actors.db");
    SqliteStore::open(&file, SqliteOptions::default()).await.unwrap().close().await;
    let migrated = Db::texts(&db.file, indexes).await;
    assert_eq!(migrated.len(), 6, "three tables and three indexes: {migrated:?}");
    assert_eq!(migrated, Db::texts(&file, indexes).await, "as a new database has");

    use crate::store::projection::{ProjectionRow, ReadRows, ReplaceResult};
    let a = address("notes/a");
    let row = ProjectionRow { key: "k".into(), ord: 1, filters: Default::default(), row: json!({"n": 1}) };
    let (_, life) = store.projection_source(&a).await.unwrap().expect("made before");
    let replaced = store.replace_rows("notes.list", 1, &a, life, 2, vec![row]).await.unwrap();
    assert_eq!(replaced, ReplaceResult::Replaced);
    let read = store.read_rows("notes.list", 1, &Default::default(), false, None, 10).await.unwrap();
    assert!(matches!(&read, ReadRows::Rows(page) if page.items.len() == 1), "{read:?}");
    store.delete(&a, &crate::store::MessageId::new("delete").unwrap()).await.unwrap();
    assert_eq!(Db::texts(&db.file, "SELECT count(*) FROM projection_rows").await, ["0"]);
    assert_eq!(Db::texts(&db.file, "SELECT count(*) FROM projection_sources").await, ["0"]);
    store.close().await;
}

fn expect_finished(status: Option<MessageStatus>) -> crate::store::OutcomeRecord {
    match status {
        Some(MessageStatus::Finished(outcome)) => outcome,
        other => panic!("expected an outcome, got {other:?}"),
    }
}

/// Scenario: A watcher that is gone.
#[tokio::test]
async fn a_watcher_whose_row_was_removed_by_hand_is_skipped_and_its_watch_removed() {
    let db = Db::at_version(schema::VERSION).await;
    db.exec(REGISTER, &["notes", &contract_of::<NotesActor>().unwrap().to_json().to_string(), "sha256:notes"])
        .await
        .unwrap();
    let store = db.open().await;
    let (x, w) = (address("notes/x"), address("notes/w"));
    for a in [&x, &w] {
        store.create(a, json!({}), None).await.unwrap();
    }
    assert_eq!(store.watch(&WatchTarget::Actor(x.clone()), &w).await.unwrap(), SetWatchResult::Created);
    db.exec("DELETE FROM actors WHERE address = 'notes/w'", &[]).await.unwrap();

    let sent = match store.enqueue(OutgoingMessage::new(x.clone(), "Note", json!({"text": "t"}))).await.unwrap() {
        crate::store::EnqueueResult::Enqueued(m) => m,
        other => panic!("{other:?}"),
    };
    let types = crate::tests::registered(&*store, [x.type_name().clone()]).await;
    let claim = store
        .claim_due(&types, &crate::store::NodeId::new("n").unwrap(), std::time::Duration::from_secs(30), 10)
        .await
        .unwrap()
        .remove(0);
    let failure =
        CommitRequest::new(x.clone(), claim.epoch, claim.message.id.clone(), TurnOutcome::Failed("boom".into()));
    assert!(matches!(store.commit(failure).await.unwrap(), CommitResult::Committed { .. }), "the commit succeeds");
    assert_eq!(expect_finished(store.status(&sent.id).await.unwrap()).status, OutcomeStatus::Failed);
    assert!(store.watches(None, None, None, 10).await.unwrap().items.is_empty(), "the watch is removed");
    assert_eq!(Db::texts(&db.file, "SELECT count(*) FROM messages").await, ["0"], "nothing was written");
    store.close().await;
}

/// Scenario: Two rows that name each other.
#[tokio::test]
async fn a_delete_ends_on_two_rows_that_name_each_other() {
    let db = Db::at_version(schema::VERSION).await;
    db.exec(
        "INSERT INTO actors (address, type, state, parent, created_at)
            VALUES ('notes/a', 'notes', '{}', 'notes/b', 0), ('notes/b', 'notes', '{}', 'notes/a', 0),
                   ('notes/c', 'notes', '{}', 'notes/b', 0), ('notes/other', 'notes', '{}', NULL, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m1', 'notes/b', 1, 'Note', '{}', '{}', 0), ('m2', 'notes/c', 2, 'Note', '{}', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 2 WHERE name = 'seq'", &[]).await.unwrap();

    let store = db.open().await;
    assert_eq!(
        store.delete(&address("notes/a"), &MessageId::random()).await.unwrap(),
        DeleteResult::Deleted { purged: 2 }
    );
    assert_eq!(Db::texts(&db.file, "SELECT address FROM actors ORDER BY address").await, ["notes/other"]);
    store.close().await;
}

#[tokio::test]
async fn a_stateless_type_is_upgraded_in_place() {
    let db = Db::at_version(1).await;
    db.exec(REGISTER, &["maintenance.cleanup", &stateless_contract(), "sha256:stateless"]).await.unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, next_due_at, created_at)
            VALUES ('maintenance.cleanup/_', 'maintenance.cleanup', NULL, 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m1', 'maintenance.cleanup/_', 1, 'Run', '{}', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();

    let store = db.open().await;
    let system = ActorSystem::builder(Store::from_backend(store.clone())).host(CleanupActor).build();
    system.initialize().await.expect("the node starts");
    let types = store.list_types().await.unwrap();
    assert_eq!(types.len(), 1);
    assert_eq!(types[0].contract_hash, contract_of::<CleanupActor>().unwrap().hash());
    assert_eq!(types[0].contract["state"]["title"], "NoState");
    assert_eq!(system.get_actor(&Cleanup.address().unwrap()).await.unwrap().unwrap().state, json!({}));

    assert_eq!(system.run_due_turns(10).await.unwrap(), 1);
    match system.status(&MessageId::new("m1").unwrap()).await.unwrap() {
        Some(MessageStatus::Finished(outcome)) => assert_eq!(outcome.status, OutcomeStatus::Done, "{outcome:?}"),
        other => panic!("not handled: {other:?}"),
    }
    system.stop().await;
    store.close().await;
}

/// Scenario: A type with state is upgraded in place.
#[tokio::test]
async fn a_type_with_state_is_upgraded_in_place() {
    let db = Db::at_version(2).await;
    db.exec(REGISTER, &["notes", &v2_contract::<NotesActor>(), "sha256:v2"]).await.unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, version, next_due_at, created_at)
            VALUES ('notes/n', 'notes', '{\"texts\":[\"kept\"]}', 3, 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m1', 'notes/n', 1, 'Note', '{\"text\":\"new\"}', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();

    let store = db.open().await;
    let system = ActorSystem::builder(Store::from_backend(store.clone())).host(NotesActor).build();
    system.initialize().await.expect("the node starts");
    let types = store.list_types().await.unwrap();
    assert_eq!(types.len(), 1);
    assert_eq!(types[0].contract_hash, contract_of::<NotesActor>().unwrap().hash());
    assert!(types[0].contract.get("key").is_none(), "{}", types[0].contract);
    let n = address("notes/n");
    assert_eq!(system.get_actor(&n).await.unwrap().unwrap().state, json!({"texts": ["kept"]}));

    assert_eq!(system.run_due_turns(10).await.unwrap(), 1);
    match system.status(&MessageId::new("m1").unwrap()).await.unwrap() {
        Some(MessageStatus::Finished(outcome)) => assert_eq!(outcome.status, OutcomeStatus::Done, "{outcome:?}"),
        other => panic!("not handled: {other:?}"),
    }
    assert_eq!(system.get_actor(&n).await.unwrap().unwrap().state, json!({"texts": ["kept", "new"]}));
    system.stop().await;
    store.close().await;
}

/// Scenario: A turn creates an actor of a type that is not registered yet.
#[tokio::test]
async fn a_turn_creates_an_actor_of_a_type_that_is_not_registered_yet() {
    let db = Db::at_version(2).await;
    db.exec(REGISTER, &["maker", &v2_contract::<MakerActor>(), "sha256:v2-maker"]).await.unwrap();
    db.exec(REGISTER, &["notes", &v2_contract::<NotesActor>(), "sha256:v2-notes"]).await.unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, next_due_at, created_at) VALUES ('maker/m', 'maker', '{}', 0, 0)",
        &[],
    )
    .await
    .unwrap();
    let retry = RetryPolicy::new(5, Backoff::fixed(std::time::Duration::from_secs(1)).unwrap()).unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at, retry_policy)
            VALUES ('m1', 'maker/m', 1, 'MakeNote', '{\"name\":\"n\"}', '{}', 0, ?)",
        &[&retry.to_json().to_string()],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();

    // Only the maker is hosted: `notes` stays unregistered until a node that hosts it starts.
    let store = db.open().await;
    let system = ActorSystem::builder(Store::from_backend(store.clone())).host(MakerActor).build();
    system.initialize().await.expect("the node starts");
    assert_eq!(system.run_due_turns(10).await.unwrap(), 1);
    match system.status(&MessageId::new("m1").unwrap()).await.unwrap() {
        Some(MessageStatus::Finished(outcome)) => {
            assert_eq!(outcome.status, OutcomeStatus::Failed);
            assert!(outcome.error.as_deref().unwrap().contains("notes/n: its type is not registered"), "{outcome:?}");
            assert_eq!(outcome.envelope.attempt, 1, "no retry");
        }
        other => panic!("not failed: {other:?}"),
    }
    assert_eq!(store.get(&address("notes/n")).await.unwrap(), None);
    system.stop().await;
    store.close().await;
}

/// Scenario: A type that no node hosts any more.
#[tokio::test]
async fn a_type_that_no_node_hosts_any_more() {
    let db = Db::at_version(2).await;
    db.exec(REGISTER, &["gone", &v2_contract::<NotesActor>().replace("\"notes\"", "\"gone\""), "sha256:gone"])
        .await
        .unwrap();
    db.exec("INSERT INTO actors (address, type, state, created_at) VALUES ('gone/a', 'gone', '{\"n\":1}', 0)", &[])
        .await
        .unwrap();

    let store = db.open().await;
    let system = ActorSystem::builder(Store::from_backend(store.clone())).host(CleanupActor).build();
    system.initialize().await.expect("the node starts");
    let names: Vec<String> = system.types().await.unwrap().iter().map(|t| t.name().to_string()).collect();
    assert_eq!(names, ["maintenance.cleanup"], "gone is not registered");
    let gone = address("gone/a");
    assert_eq!(system.get_actor(&gone).await.unwrap().unwrap().state, json!({"n": 1}));
    assert!(matches!(system.delete_actor(&gone).await.unwrap(), DeleteResult::Deleted { .. }));
    assert_eq!(system.get_actor(&gone).await.unwrap(), None);
    system.stop().await;
    store.close().await;
}

/// Scenarios: The type is not registered; A retry while the type is not registered.
#[tokio::test]
async fn a_send_to_an_actor_whose_type_is_not_registered_answers_no_such_type_and_a_retry_is_accepted() {
    let db = Db::at_version(2).await;
    db.exec(REGISTER, &["notes", &v2_contract::<NotesActor>(), "sha256:v2-notes"]).await.unwrap();
    db.exec(
        "INSERT INTO actors (address, type, state, next_due_at, created_at) VALUES ('notes/a', 'notes', '{}', 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at)
            VALUES ('m1', 'notes/a', 1, 'Nope', '{}', '{}', 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec("UPDATE sequences SET value = 1 WHERE name = 'seq'", &[]).await.unwrap();

    // The upgrade removed the registration of `notes` and kept its actor.
    let store = db.open().await;
    let sender = ActorSystem::builder(Store::from_backend(store.clone())).build();
    let notes = address("notes/a");
    let note = || json!({"text": "x"});
    assert_eq!(
        sender.send_message(&notes, "Note", note(), SendOptions::new()).await.unwrap(),
        SendResult::NoSuchType,
        "the actor exists, its type is what is missing"
    );

    // A node that hosts `notes` registers it and fails `m1`; then the registration is gone again, as after the upgrade.
    let hosting = ActorSystem::builder(Store::from_backend(store.clone())).host(NotesActor).build();
    hosting.initialize().await.unwrap();
    assert_eq!(hosting.run_due_turns(10).await.unwrap(), 1);
    let m1 = MessageId::new("m1").unwrap();
    assert!(
        matches!(sender.status(&m1).await.unwrap(), Some(MessageStatus::Finished(o)) if o.status == OutcomeStatus::Failed)
    );
    hosting.stop().await;
    db.exec("DELETE FROM actor_types", &[]).await.unwrap();
    assert_eq!(sender.send_message(&notes, "Note", note(), SendOptions::new()).await.unwrap(), SendResult::NoSuchType);

    // A retry is no send: it is accepted and waits in the mailbox.
    let retried = match sender.retry_message(&m1).await.unwrap() {
        RetryResult::Accepted(m) => m,
        other => panic!("{other:?}"),
    };
    let pending = store.pending(&notes, None, 10).await.unwrap().items;
    assert_eq!(pending.iter().map(|m| &m.id).collect::<Vec<_>>(), [&retried.id]);
    sender.stop().await;
    store.close().await;
}

/// Migration 15 adds the mark of a retried outcome: a database of schema version 14 (0.40.2) opens at 15 with its
/// outcomes, and a failure whose copy the store still holds, also hidden, counts as retried.
#[tokio::test]
async fn a_database_of_schema_version_14_is_opened_and_its_retried_failures_are_marked() {
    let db = Db::at_version(14).await;
    db.exec(
        "INSERT INTO actors (address, type, state, version, epoch, next_due_at, created_at)
            VALUES ('notes/a', 'notes', '{}', 1, 1, 0, 0)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, deliver_at, caused_by)
            VALUES ('waiting-copy', 'notes/a', 9, 'Note', '{}', '{}', 0, 'waiting')",
        &[],
    )
    .await
    .unwrap();
    // The copy of `hidden` ended done and is kept only for dedup; `sent` came from the turn of `done`.
    for (id, status, caused_by, visible_until) in [
        ("waiting", "failed", None, None),
        ("hidden", "failed", None, None),
        ("hidden-copy", "done", Some("hidden"), Some("0")),
        ("open", "failed", None, None),
        ("done", "done", None, None),
        ("sent", "failed", Some("done"), None),
    ] {
        let message = OutgoingMessage {
            id: crate::store::MessageId::new(id).unwrap(),
            ..OutgoingMessage::new(address("notes/a"), "Note", json!({}))
        };
        let envelope = support::envelope_to_json(&message.into_message(time::from_micros(0), 1, false));
        db.exec(
            "INSERT INTO outcomes (message_id, actor_address, status, finished_at, envelope, caused_by, visible_until)
                VALUES (?, 'notes/a', ?, ?, ?, nullif(?, ''), CAST(nullif(?, '') AS INTEGER))",
            &[
                id,
                status,
                &now_micros(),
                &envelope.to_string(),
                caused_by.unwrap_or_default(),
                visible_until.unwrap_or_default(),
            ],
        )
        .await
        .unwrap();
    }

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let kept = store
        .outcomes(&OutcomesQuery::new().prefix("notes/").since(time::from_micros(0)).limit(10))
        .await
        .unwrap()
        .items;
    assert_eq!(kept.len(), 5, "every visible outcome is kept: {kept:?}");
    let marks = "SELECT message_id || '=' || retried_by FROM outcomes WHERE retried_by IS NOT NULL ORDER BY 1";
    assert_eq!(Db::texts(&db.file, marks).await, ["hidden=hidden-copy", "waiting=waiting-copy"]);
    let left = store
        .outcomes(&OutcomesQuery::new().prefix("notes/").status(OutcomeStatus::Failed).handled(false))
        .await
        .unwrap()
        .items;
    let mut left: Vec<_> = left.iter().map(|o| o.message_id.as_str()).collect();
    left.sort();
    assert_eq!(left, ["open", "sent"]);
    store.close().await;
}

/// Migration 16 adds the index of one actor's outcomes: a database of schema version 14 (0.40.2) opens at 16 and lists
/// the outcomes it had, also those its node hid with a keep-last policy and left flagged.
#[tokio::test]
async fn a_database_of_schema_version_14_is_opened_and_the_outcomes_of_one_actor_are_listed() {
    let db = Db::at_version(14).await;
    for (id, actor, visible_until) in
        [("m1", "notes/a", "0"), ("m2", "notes/a", ""), ("m3", "notes/ab", ""), ("m4", "notes/b", "")]
    {
        let message = OutgoingMessage {
            id: crate::store::MessageId::new(id).unwrap(),
            ..OutgoingMessage::new(address(actor), "Note", json!({}))
        };
        let envelope = support::envelope_to_json(&message.into_message(time::from_micros(0), 1, false));
        db.exec(
            "INSERT INTO outcomes
                (message_id, actor_address, status, finished_at, envelope, visible_until, keep_last, keep_seq)
                VALUES (?, ?, 'done', ?, ?, CAST(nullif(?, '') AS INTEGER), 1, 1)",
            &[id, actor, &now_micros(), &envelope.to_string(), visible_until],
        )
        .await
        .unwrap();
    }

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let index = "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'outcomes_by_actor'";
    assert_eq!(Db::texts(&db.file, index).await, ["outcomes_by_actor"]);
    assert_eq!(Db::texts(&db.file, "SELECT count(*) FROM outcomes").await, ["4"], "every outcome is kept");
    let listed = store
        .outcomes(&OutcomesQuery::new().prefix("notes/a").since(time::from_micros(0)).limit(10))
        .await
        .unwrap()
        .items;
    assert_eq!(listed.iter().map(|o| o.message_id.as_str()).collect::<Vec<_>>(), ["m2", "m3"]);
    store.close().await;
}

/// Migration 17 replaces the index of the strip: a database of schema version 14 (0.40.2) opens at 17, and a sweep
/// strips the hidden outcome it holds through an index without the ones that are stripped already.
#[tokio::test]
async fn a_database_of_schema_version_14_is_opened_and_a_sweep_skips_what_it_stripped() {
    let db = Db::at_version(14).await;
    let (now, hour) = (now_micros(), 3_600_000_000_i64);
    db.exec(
        &format!(
            "INSERT INTO outcomes
                (message_id, actor_address, status, error, finished_at, envelope, visible_until, stripped)
                VALUES ('kept', 'notes/a', 'done', 'an error', {now}, '{{}}', NULL, 0),
                       ('visible', 'notes/a', 'done', 'an error', {now}, '{{}}', {now} + {hour}, 0),
                       ('hidden', 'notes/a', 'done', 'an error', {now}, '{{}}', {now} - {hour}, 0),
                       ('stripped', 'notes/a', 'done', 'an error', {now}, '{{}}', {now} - {hour}, 1)"
        ),
        &[],
    )
    .await
    .unwrap();

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    assert_eq!(store.sweep_expired().await.unwrap(), 0, "nothing is past the retention");
    store.close().await;
    let touched = "SELECT message_id FROM outcomes WHERE error IS NULL";
    assert_eq!(Db::texts(&db.file, touched).await, ["hidden"], "only the hidden one that was not stripped before");
    let stripped = "SELECT message_id FROM outcomes WHERE stripped = 1 ORDER BY message_id";
    assert_eq!(Db::texts(&db.file, stripped).await, ["hidden", "stripped"]);

    let mut c = Db::raw(&db.file).await;
    let mut plans = Vec::new();
    for sql in [STRIP_HIDDEN.find, STRIP_HIDDEN.apply] {
        let rows = sqlx::query(AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}"))).fetch_all(&mut c).await.unwrap();
        plans.push(rows.iter().map(|row| row.get::<String, _>("detail")).collect::<Vec<_>>());
    }
    c.close().await.unwrap();
    assert_eq!(plans[0], ["SEARCH outcomes USING INDEX outcomes_to_strip (visible_until>? AND visible_until<?)"]);
    assert!(plans[1][0].ends_with("(message_id=?)"), "a part is changed by its ids: {plans:?}");
    let old = "SELECT name FROM sqlite_master WHERE name = 'outcomes_visible_until'";
    assert!(Db::texts(&db.file, old).await.is_empty(), "the old index is gone");
}

/// Migration 18 adds the life of an actor (ADR 0102): a database of schema version 17 opens at 18 with nothing to
/// project again, and the statements of a node of version 17 that still runs keep working. What it inserts has the
/// number 0, so two lives it makes differ by their creation time, and what it projected is made once more.
#[tokio::test]
async fn a_database_of_schema_version_17_is_opened_and_its_actors_keep_their_projection_rows() {
    use crate::store::projection::{Life, ProjectionRow, ReplaceResult};
    const HANDLED: &str = "INSERT INTO projection_sources (name, version, source, source_created_at, source_version)
        VALUES ('notes.list', 1, ?, 7, 2)";
    let db = Db::at_version(17).await;
    for sql in [
        "INSERT INTO actor_types (name, contract, contract_hash) VALUES ('notes', '{}', 'h')",
        "INSERT INTO actors (address, type, state, version, created_at) VALUES ('notes/a', 'notes', '{}', 2, 7)",
        "INSERT INTO projections (name, version, complete, created_at) VALUES ('notes.list', 1, 1, 7)",
    ] {
        db.exec(sql, &[]).await.unwrap();
    }
    db.exec(HANDLED, &["notes/a"]).await.unwrap();
    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let types = std::collections::BTreeSet::from([crate::address::TypeName::parse("notes").unwrap()]);
    let behind = async || -> Vec<String> {
        let page = store.projection_lag("notes.list", 1, &types, None, 10).await.unwrap();
        page.items.iter().map(|b| b.address.to_string()).collect()
    };
    let life = async |actor: &str| store.projection_source(&address(actor)).await.unwrap().expect("exists").1;
    let write = async |actor: &str, life: Life| {
        let row = ProjectionRow { key: "k".into(), ord: 1, filters: Default::default(), row: json!({}) };
        store.replace_rows("notes.list", 1, &address(actor), life, 0, vec![row]).await.unwrap()
    };
    assert_eq!(behind().await, [""; 0], "an upgrade makes no row again");
    let before = life("notes/a").await;
    assert_eq!(before.id, 0);

    // The same actor deleted and created again by a new node, at the same creation time.
    store.delete(&address("notes/a"), &crate::store::MessageId::new("delete").unwrap()).await.unwrap();
    store.create(&address("notes/a"), json!({}), None).await.unwrap();
    db.exec("UPDATE actors SET created_at = 7", &[]).await.unwrap();
    assert!(life("notes/a").await.id > 0);
    assert_eq!(write("notes/a", before).await, ReplaceResult::Stale);
    assert_eq!(write("notes/a", life("notes/a").await).await, ReplaceResult::Replaced);

    // An old node projects that new life: a new node makes its rows once more.
    db.exec("DELETE FROM projection_sources", &[]).await.unwrap();
    db.exec(&HANDLED.replace("7, 2)", "7, 0)"), &["notes/a"]).await.unwrap();
    assert_eq!(behind().await, ["notes/a"]);
    assert_eq!(write("notes/a", life("notes/a").await).await, ReplaceResult::Replaced);

    // An old node creates an actor, deletes it and creates it again.
    let insert = "INSERT INTO actors (address, type, state, created_at) VALUES ('notes/b', 'notes', '{}', ";
    db.exec(&format!("{insert} 8)"), &[]).await.unwrap();
    let old = life("notes/b").await;
    db.exec("DELETE FROM actors WHERE address = 'notes/b'", &[]).await.unwrap();
    db.exec(&format!("{insert} 9)"), &[]).await.unwrap();
    assert_eq!((old.id, life("notes/b").await.id), (0, 0));
    assert_eq!(write("notes/b", old).await, ReplaceResult::Stale);
    assert_eq!(behind().await, ["notes/b"]);
    store.close().await;
}

/// Migration 19 adds the settings of a node (ADR 0127): the row of a node of schema version 18 has none, and that node's
/// heartbeat keeps working. Settings in a form this version does not read are none too, and hide no other node.
#[tokio::test]
async fn a_database_of_schema_version_18_keeps_its_nodes_which_have_no_settings() {
    const V18_HEARTBEAT: &str = "INSERT INTO nodes (id, hosted, started_at, last_seen, hostname, cicada_version, label)
        VALUES ('old', '[\"notes\"]', ?, ?, 'host', '0.41.0', 'old')
        ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen,
          hostname = excluded.hostname, cicada_version = excluded.cicada_version, label = excluded.label";
    let db = Db::at_version(18).await;
    db.exec(V18_HEARTBEAT, &[&now_micros(), &now_micros()]).await.unwrap();
    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let settings = crate::ActorSystem::builder(crate::Store::memory()).build().settings();
    let details = crate::store::NodeDetails { settings: Some(settings.clone()), ..Default::default() };
    store.heartbeat_node(&crate::store::NodeId::new("new").unwrap(), &Default::default(), &details).await.unwrap();
    db.exec(V18_HEARTBEAT, &[&now_micros(), &now_micros()]).await.unwrap();
    let insert = "INSERT INTO nodes (id, hosted, started_at, last_seen, settings) VALUES (?, '[]', ?, ?, ?)";
    for (id, text) in [("other", "{\"store\": 1}"), ("text", "no JSON")] {
        db.exec(insert, &[id, &now_micros(), &now_micros(), text]).await.unwrap();
    }
    let nodes = store.list_nodes().await.unwrap();
    store.close().await;
    assert_eq!(
        nodes.into_iter().map(|n| (n.id.to_string(), n.settings)).collect::<Vec<_>>(),
        [("new".into(), Some(settings)), ("old".into(), None), ("other".into(), None), ("text".into(), None)]
    );
}

/// Migrations 20 to 25 add the marks, the node and the start of an outcome, the start of a turn and the indexes of the
/// correlation id (ADR 0130). The rows of a node of schema version 19 have no value in the new columns: their failures
/// are open, but the retried one, and the statements of such a node keep working. The indexes find what was there.
#[tokio::test]
async fn a_database_of_schema_version_19_is_opened_and_its_outcomes_are_found_by_the_new_filters() {
    // As a node of version 19 ends a message, and claims an actor.
    const V19_OUTCOME: &str = "INSERT INTO outcomes
        (message_id, actor_address, status, error, finished_at, envelope, retried_by)
        VALUES (?, 'notes/a', 'failed', 'boom', ?, ?, nullif(?, ''))
        ON CONFLICT (message_id) DO UPDATE SET status = excluded.status, error = excluded.error,
          finished_at = excluded.finished_at, envelope = excluded.envelope, retried_by = NULL";
    const V19_CLAIM: &str = "UPDATE actors SET epoch = epoch + 1, lease_owner = 'old', lease_message = 'p1',
        lease_until = CAST(? AS INTEGER) + 3600000000 WHERE address = 'notes/a'";
    let db = Db::at_version(19).await;
    let outcome = async |id: &str, retried: &str| {
        let message = OutgoingMessage {
            id: crate::store::MessageId::new(id).unwrap(),
            correlation_id: Some("req-1".into()),
            ..OutgoingMessage::new(address("notes/a"), "Note", json!({}))
        };
        let envelope = support::envelope_to_json(&message.into_message(time::from_micros(0), 1, false));
        db.exec(V19_OUTCOME, &[id, &now_micros(), &envelope.to_string(), retried]).await.unwrap();
    };
    db.exec(
        "INSERT INTO actors (address, type, state, created_at, next_due_at) VALUES ('notes/a', 'notes', '{}', 1, 1)",
        &[],
    )
    .await
    .unwrap();
    db.exec(
        "INSERT INTO messages (id, actor_address, seq, type, payload, headers, correlation_id, deliver_at)
            VALUES ('p1', 'notes/a', 1, 'Note', '{}', '{}', 'req-1', 1)",
        &[],
    )
    .await
    .unwrap();
    outcome("m1", "").await;
    outcome("m2", "copy").await;

    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    outcome("m3", "").await;
    db.exec(V19_CLAIM, &[&now_micros()]).await.unwrap();
    let open = OutcomesQuery::new().status(OutcomeStatus::Failed).handled(false);
    let listed = store.outcomes(&open).await.unwrap().items;
    assert_eq!(listed.iter().map(|o| o.message_id.as_str()).collect::<Vec<_>>(), ["m1", "m3"]);
    assert!(listed.iter().all(|o| (&o.node, o.started_at, o.dismissed_at) == (&None, None, None)));
    let request = store.outcomes(&OutcomesQuery::new().correlation_id("req-1")).await.unwrap().items;
    assert_eq!(request.len(), 3);
    let pending = MessageFilter::new().correlation_id("req-1");
    assert_eq!(store.list_pending(&pending, None, 10).await.unwrap().items.len(), 1);
    assert_eq!(store.running_turn(&address("notes/a")).await.unwrap().expect("it runs").started_at, None);
    store.close().await;
}

/// Migration 26 adds the index of the paused actors (ADR 0137), with those that were paused before, and a node of
/// schema version 25 that keeps running keeps it current.
#[tokio::test]
async fn a_database_of_schema_version_25_is_opened_and_its_paused_actors_are_listed() {
    let db = Db::at_version(25).await;
    let insert = "INSERT INTO actors (address, type, state, created_at, paused) VALUES (?, 'notes', '{}', 1, ?)";
    for (address, paused) in [("notes/a", "0"), ("notes/b", "1"), ("notes/c", "0")] {
        db.exec(insert, &[address, paused]).await.unwrap();
    }
    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let paused = crate::store::ActorFilter::new().paused(true);
    assert_eq!(store.list(&paused, None, 10).await.unwrap().items, [address("notes/b")]);
    db.exec("UPDATE actors SET paused = 1 WHERE address = ?", &["notes/c"]).await.unwrap();
    assert_eq!(store.list(&paused, None, 10).await.unwrap().items, [address("notes/b"), address("notes/c")]);
    assert_eq!(store.stats("").await.unwrap().paused, 2);
    store.close().await;
}

/// Migration 27 adds what a worker says about itself (ADR 0139): the row of a node of schema version 26 has nothing, and
/// that node's record keeps working. A form that this version does not read is nothing too, and hides no other worker.
#[tokio::test]
async fn a_database_of_schema_version_26_keeps_its_workers_which_say_nothing_about_themselves() {
    const V26_RECORD: &str = "INSERT INTO workers (id, hosted, first_seen, last_seen) VALUES ('old', '[]', ?, ?)
        ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen";
    let db = Db::at_version(26).await;
    db.exec(V26_RECORD, &[&now_micros(), &now_micros()]).await.unwrap();
    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    let about = crate::runtime::WorkerAbout { label: Some("scans".into()), ..Default::default() };
    let new = crate::store::NodeId::new("new").unwrap();
    store.record_worker(&new, &Default::default(), Some(&about)).await.unwrap();
    db.exec(V26_RECORD, &[&now_micros(), &now_micros()]).await.unwrap();
    let insert = "INSERT INTO workers (id, hosted, first_seen, last_seen, about) VALUES (?, '[]', ?, ?, ?)";
    for (id, text) in
        [("other", "{\"label\": 1}"), ("text", "no JSON"), ("newer", "{\"label\": \"scans\", \"gpu\": 1}")]
    {
        db.exec(insert, &[id, &now_micros(), &now_micros(), text]).await.unwrap();
    }
    let workers = store.list_workers().await.unwrap();
    store.close().await;
    assert_eq!(
        workers.into_iter().map(|w| (w.id.to_string(), w.about)).collect::<Vec<_>>(),
        [
            ("new".into(), Some(about.clone())),
            ("newer".into(), Some(about)),
            ("old".into(), None),
            ("other".into(), None),
            ("text".into(), None)
        ]
    );
}

/// Migration 28 adds the pause of a type (ADR 0140): a type of schema version 27 is not paused, and a contract that a
/// node of that version replaces keeps the pause.
#[tokio::test]
async fn a_database_of_schema_version_27_has_no_paused_type_and_an_older_node_keeps_a_pause() {
    let db = Db::at_version(27).await;
    db.exec(REGISTER, &["notes", "{}", "h1"]).await.unwrap();
    let store = db.open().await;
    assert_eq!(Db::texts(&db.file, "PRAGMA user_version").await, [schema::VERSION.to_string()]);
    assert!(store.paused_types().await.unwrap().is_empty());
    let notes = crate::address::TypeName::parse("notes").unwrap();
    assert!(store.set_type_paused(&notes, true).await.unwrap());
    db.exec("UPDATE actor_types SET contract = '{}', contract_hash = 'h2', version = 2 WHERE name = ?", &["notes"])
        .await
        .unwrap();
    assert_eq!(store.paused_types().await.unwrap(), [notes].into());
    store.close().await;
}

/// Nodes of 0.41.0 claim turns beside new ones, with the statement of that version.
#[tokio::test]
async fn a_turn_that_a_node_of_schema_version_19_claims_has_no_start_of_an_earlier_one() {
    const V19_CLAIM: &str = "UPDATE actors SET epoch = CAST(? AS INTEGER), lease_owner = 'old',
        lease_until = CAST(? AS INTEGER) + 3600000000, lease_message =
            (SELECT id FROM messages WHERE actor_address = address ORDER BY deliver_at, seq LIMIT 1)
        WHERE address = ?";
    let db = Db::at_version(19).await;
    let store = db.open().await;
    older_claims_have_no_start(&*store, async |actor| {
        db.exec(V19_CLAIM, &[&OLD_EPOCH.to_string(), &now_micros(), actor.as_str()]).await.unwrap();
    })
    .await;
    store.close().await;
}
