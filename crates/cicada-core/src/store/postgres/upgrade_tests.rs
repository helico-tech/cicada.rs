//! The upgrades from schema versions 1 to 9: a schema built with the migrations of that version, rows written
//! with SQL as a node of that version left them, then opened by this version. And rows that only a hand can write: two
//! actors that name each other as parent, a watch whose watcher is gone. Skipped when `CICADA_PG_URL` is unset.

use std::collections::hash_map::RandomState;
use std::future::Future;
use std::hash::{BuildHasher, Hasher};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::actor::contract_of;
use crate::prelude::*;
use crate::store::{
    Backend, CommitRequest, CommitResult, DeleteResult, EnqueueResult, MessageFilter, MessageStatus, NodeId,
    OutcomeRecord, OutcomeStatus, OutcomesQuery, OutgoingMessage, SetWatchResult, Store, StoreError, TurnOutcome,
    support,
};
use crate::time;
use crate::watch::WatchTarget;
use futures::FutureExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{AssertSqlSafe, Connection, Execute, PgConnection};

use crate::store::postgres::listing::OutcomePage;
use crate::store::postgres::schema::{self, quote};
use crate::store::postgres::store::STRIP_HIDDEN;
use crate::store::postgres::{PostgresOptions, PostgresStore};
use crate::tests::conformance::{OLD_EPOCH, older_claims_have_no_start};

static SCHEMAS: AtomicU32 = AtomicU32::new(0);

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

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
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

/// The contract of `NotesActor` as version 2 registered it: with the fields of its key, so with another hash.
fn v2_notes_contract() -> String {
    let mut contract = contract_of::<NotesActor>().unwrap().to_json();
    contract["key"] = json!(["name"]);
    contract.to_string()
}

/// The query of the upgrade note in `CHANGELOG.md` (0.6.0) that finds two keys that become one name.
const FIND_PAIRS: &str = "SELECT replace(address, '%3A', ':') AS address, count(*) AS actors FROM {s}.actors
    GROUP BY replace(address, '%3A', ':') HAVING count(*) > 1";

/// A fresh schema of an older schema version in the test database.
struct Old {
    url: String,
    name: String,
}

impl Old {
    async fn connect(url: &str) -> PgConnection {
        crate::tests::postgres::connect::connect(url).await.expect("test database reachable")
    }

    /// Runs `test` on a fresh schema of `version` and drops the schema afterwards, also when `test` fails.
    async fn run<F: Future<Output = ()>>(version: i32, test: impl FnOnce(Old) -> F) {
        let Some(url) = std::env::var("CICADA_PG_URL").ok().filter(|u| !u.trim().is_empty()) else {
            eprintln!("CICADA_PG_URL is unset: skipping a PostgreSQL test");
            return;
        };
        let _running = crate::tests::postgres::common::permit().await;
        let random = RandomState::new().build_hasher().finish() & 0xFF_FFFF;
        let n = SCHEMAS.fetch_add(1, Ordering::SeqCst);
        let name = format!("upgrade_{}_{n}_{random:06x}", std::process::id());
        let mut c = Self::connect(&url).await;
        schema::migrate_to(&mut c, &name, version).await.unwrap();
        let result = AssertUnwindSafe(test(Old { url: url.clone(), name: name.clone() })).catch_unwind().await;
        sqlx::raw_sql(AssertSqlSafe(format!("DROP SCHEMA {} CASCADE", quote(&name)))).execute(&mut c).await.unwrap();
        c.close().await.unwrap();
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }

    /// Runs `sql` with `{s}` replaced by the quoted schema.
    async fn exec(&self, sql: &str) -> Result<(), String> {
        let mut c = Self::connect(&self.url).await;
        let result = sqlx::raw_sql(AssertSqlSafe(sql.replace("{s}", &quote(&self.name))))
            .execute(&mut c)
            .await
            .map(drop)
            .map_err(|e| e.to_string());
        c.close().await.unwrap();
        result
    }

    /// The first column of every row of `sql`, as text; `{s}` is replaced by the quoted schema.
    async fn texts(&self, sql: &str) -> Vec<String> {
        let mut c = Self::connect(&self.url).await;
        let sql = format!("SELECT x::text FROM ({}) AS q (x)", sql.replace("{s}", &quote(&self.name)));
        let rows = sqlx::query_scalar(AssertSqlSafe(sql)).fetch_all(&mut c).await.unwrap();
        c.close().await.unwrap();
        rows
    }

    async fn version(&self) -> i32 {
        let mut c = Self::connect(&self.url).await;
        let sql = format!("SELECT max(version) FROM {}.cicada_schema_version", quote(&self.name));
        let version = sqlx::query_scalar(AssertSqlSafe(sql)).fetch_one(&mut c).await.unwrap();
        c.close().await.unwrap();
        version
    }

    /// Opens the store, or gives its refusal, for a test that expects one; the others use [`Self::open`].
    async fn try_open(&self) -> Result<PostgresStore, crate::store::StoreError> {
        let config = PostgresOptions { schema: self.name.clone(), max_pool_size: 2, ..Default::default() };
        crate::tests::postgres::connect::retrying(|| PostgresStore::connect(&self.url, config.clone())).await
    }

    async fn open(&self) -> PostgresStore {
        self.try_open().await.expect("the store opens")
    }
}

fn address(text: &str) -> ActorAddress {
    ActorAddress::parse(text).unwrap()
}

#[tokio::test]
async fn instances_with_and_without_a_state() {
    Old::run(1, async |db| {
        assert_eq!(db.version().await, 1);
        db.exec(
            r#"INSERT INTO {s}.actor_types (name, contract, contract_hash)
                VALUES ('x', '{"type":"x","key":["id"],"state":{"type":"object"},"messages":{}}', 'sha256:x');
               INSERT INTO {s}.actors (address, type, state, version, created_at) VALUES
                ('x/none', 'x', NULL, 0, now()), ('x/null', 'x', 'null', 0, now()), ('x/n', 'x', '{"n":1}', 4, now())"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        for (key, state, version) in [("none", json!({}), 0), ("null", json!({}), 0), ("n", json!({"n": 1}), 4)] {
            let record = store.get(&address(&format!("x/{key}"))).await.unwrap().unwrap();
            assert_eq!((record.state, record.version), (state, version), "x/{key}");
        }
        store.close().await;
        assert_eq!(db.version().await, schema::VERSION);
    })
    .await;
}

#[tokio::test]
async fn the_store_refuses_a_missing_state() {
    Old::run(1, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actor_types (name, contract, contract_hash)
                VALUES ('x', '{"type":"x","key":["id"],"state":{},"messages":{}}', 'sha256:x')"#,
        )
        .await
        .unwrap();
        db.open().await.close().await;
        for sql in [
            "INSERT INTO {s}.actors (address, type, state, created_at) VALUES ('x/a', 'x', NULL, now())",
            "INSERT INTO {s}.actors (address, type, created_at) VALUES ('x/b', 'x', now())",
        ] {
            let error = db.exec(sql).await.unwrap_err();
            assert!(error.contains(r#"null value in column "state""#), "{sql}: {error}");
        }
    })
    .await;
}

#[tokio::test]
async fn every_registration_is_removed_and_every_actor_and_message_kept() {
    for version in [1, 2] {
        Old::run(version, async |db| {
            db.exec(&format!(
                r#"INSERT INTO {{s}}.actor_types (name, contract, contract_hash) VALUES
                    ('notes', '{}', 'sha256:v2'),
                    ('stateless', '{{"type":"stateless","key":[],"state":null,"messages":{{}}}}', 'sha256:s');
                   INSERT INTO {{s}}.actors (address, type, state, created_at) VALUES ('notes/a', 'notes', '{{}}', now());
                   INSERT INTO {{s}}.messages (id, actor_address, seq, type, payload, headers, deliver_at)
                    VALUES ('m1', 'notes/a', 1, 'Note', '{{"text":"x"}}', '{{}}', now())"#,
                v2_notes_contract()
            ))
            .await
            .unwrap();

            let store = db.open().await;
            assert!(store.list_types().await.unwrap().is_empty(), "from version {version}");
            assert!(store.get(&address("notes/a")).await.unwrap().is_some(), "from version {version}");
            assert_eq!(store.pending(&address("notes/a"), None, 10).await.unwrap().items.len(), 1);
            store.close().await;
        })
        .await;
    }
}

/// Scenario: An old literal colon.
#[tokio::test]
async fn an_old_literal_colon() {
    Old::run(2, async |db| {
        let earlier = OutgoingMessage::new(address("notes/a:b"), "Note", json!({"text": "first"}))
            .into_message(time::from_micros(0), 1, false);
        let mut envelope = support::envelope_to_json(&earlier);
        envelope["to"] = json!("notes/a%3Ab");
        db.exec(&format!(
            r#"INSERT INTO {{s}}.actor_types (name, contract, contract_hash) VALUES ('notes', '{contract}', 'sha256:v2');
               INSERT INTO {{s}}.actors (address, type, state, next_due_at, created_at)
                VALUES ('notes/a%3Ab', 'notes', '{{}}', now(), now());
               INSERT INTO {{s}}.messages (id, actor_address, seq, type, payload, headers, deliver_at)
                VALUES ('m2', 'notes/a%3Ab', 2, 'Note', '{{"text":"later"}}', '{{}}', now());
               SELECT setval('{{s}}.message_seq', 2);
               INSERT INTO {{s}}.outcomes (message_id, actor_address, status, finished_at, envelope)
                VALUES ('{id}', 'notes/a%3Ab', 'done', now(), '{envelope}')"#,
            contract = v2_notes_contract(),
            id = earlier.id,
        ))
        .await
        .unwrap();

        let store = Arc::new(db.open().await);
        let moved = address("notes/a:b");
        assert_eq!(store.get(&moved).await.unwrap().unwrap().address.as_str(), "notes/a:b");
        let mailbox = store.pending(&moved, None, 10).await.unwrap().items;
        assert_eq!(mailbox.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m2"]);
        let of_moved = OutcomesQuery::new().prefix("notes/a:b").since(time::from_micros(0)).limit(10);
        let outcomes = store.outcomes(&of_moved).await.unwrap().items;
        let found: Vec<_> = outcomes.iter().map(|o| (&o.message_id, o.actor.as_str())).collect();
        assert_eq!(found, [(&earlier.id, "notes/a:b")]);
        assert_eq!(outcomes[0].envelope.to, moved);
        for column in
            ["SELECT address FROM {s}.actors", "SELECT actor_address FROM {s}.messages", "SELECT actor_address FROM {s}.outcomes"]
        {
            assert_eq!(db.texts(column).await, ["notes/a:b"], "{column}");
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
    })
    .await;
}

/// Scenario: A sender with a literal colon.
#[tokio::test]
async fn a_sender_with_a_literal_colon() {
    Old::run(2, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, created_at) VALUES ('notes/x', 'notes', '{}', now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, sender, headers, deliver_at)
                VALUES ('m1', 'notes/x', 1, 'Note', '{"text":"x"}', 'notes/a%3Ab', '{}', now())"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        match store.status(&MessageId::new("m1").unwrap()).await.unwrap() {
            Some(MessageStatus::Pending(message)) => assert_eq!(message.from, Some(address("notes/a:b"))),
            other => panic!("not pending: {other:?}"),
        }
        assert_eq!(db.texts("SELECT sender FROM {s}.messages").await, ["notes/a%3Ab"], "the column is left alone");
        store.close().await;
    })
    .await;
}

/// Scenario: Two keys that become one name.
#[tokio::test]
async fn two_keys_that_become_one_name() {
    Old::run(2, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, created_at)
                VALUES ('pairs/a%3Ab:c', 'pairs', '{}', now()), ('pairs/a:b%3Ac', 'pairs', '{}', now())"#,
        )
        .await
        .unwrap();
        assert_eq!(db.texts(FIND_PAIRS).await, ["pairs/a:b:c"], "the query of the upgrade note finds the pair");

        let Err(error) = db.try_open().await else { panic!("the open succeeded") };
        let StoreError::Invalid(message) = &error else { panic!("not an invalid store: {error:?}") };
        assert!(message.starts_with("The database cannot be migrated to schema version 3: "), "{message}");
        assert!(message.contains("actors_pkey"), "{message}");
        assert_eq!(db.version().await, 2);
        assert_eq!(
            db.texts("SELECT address FROM {s}.actors ORDER BY address").await,
            ["pairs/a%3Ab:c", "pairs/a:b%3Ac"]
        );
    })
    .await;
}

/// Scenario: A database of schema version 3 is opened.
#[tokio::test]
async fn a_database_of_schema_version_3_is_opened_and_its_actors_have_no_parent() {
    Old::run(3, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, next_due_at, created_at)
                VALUES ('notes/a', 'notes', '{"texts":["kept"]}', now(), now()), ('notes/b', 'notes', '{}', NULL, now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, headers, deliver_at)
                VALUES ('m1', 'notes/a', 1, 'Note', '{"text":"x"}', '{}', now());
               SELECT setval('{s}.message_seq', 1)"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        for key in ["a", "b"] {
            let record = store.get(&address(&format!("notes/{key}"))).await.unwrap().expect("still there");
            assert_eq!(record.parent, None, "notes/{key}");
        }
        assert_eq!(store.get(&address("notes/a")).await.unwrap().unwrap().state, json!({"texts": ["kept"]}));
        assert_eq!(store.pending(&address("notes/a"), None, 10).await.unwrap().items.len(), 1);
        assert!(store.children(&address("notes/a"), None, 10).await.unwrap().items.is_empty());
        // Every actor is independent: deleting one leaves the other.
        let deleted = store.delete(&address("notes/a"), &MessageId::random()).await.unwrap();
        assert_eq!(deleted, DeleteResult::Deleted { purged: 1 });
        assert!(store.get(&address("notes/b")).await.unwrap().is_some());
        store.close().await;
    })
    .await;
}

/// Scenario: A database of schema version 4 is opened.
#[tokio::test]
async fn a_database_of_schema_version_4_is_opened_and_nothing_in_it_is_a_notification() {
    Old::run(4, async |db| {
        // An outcome as version 4 kept it: its envelope has no mark.
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, next_due_at, created_at)
                VALUES ('notes/a', 'notes', '{}', now(), now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, headers, deliver_at)
                VALUES ('m1', 'notes/a', 1, 'Note', '{"text":"x"}', '{}', now());
               INSERT INTO {s}.outcomes (message_id, actor_address, status, finished_at, envelope)
                VALUES ('m0', 'notes/a', 'done', now(), '{"id": "m0", "to": "notes/a", "from": null, "type": "Note",
                    "payload": {}, "deliverAt": "2026-01-01T00:00:00Z", "correlationId": null, "headers": {},
                    "seq": 0, "attempt": 1}');
               SELECT setval('{s}.message_seq', 1)"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let pending = store.pending(&address("notes/a"), None, 10).await.unwrap().items;
        assert_eq!(pending.len(), 1, "the message is still there");
        assert!(!pending[0].notification);
        let outcome = expect_finished(store.status(&MessageId::new("m0").unwrap()).await.unwrap());
        assert!(!outcome.envelope.notification, "the outcome is still there and not a notification");
        assert!(store.watches(None, None, None, 10).await.unwrap().items.is_empty(), "no watch is stored");
        store.close().await;
    })
    .await;
}

/// Scenario: A database of schema version 5 is opened.
#[tokio::test]
async fn a_database_of_schema_version_5_is_opened_and_no_message_has_a_lost_claim() {
    Old::run(5, async |db| {
        // An outcome as version 5 kept it: its envelope has no count.
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, next_due_at, created_at)
                VALUES ('notes/a', 'notes', '{}', now(), now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, headers, deliver_at, attempt)
                VALUES ('m1', 'notes/a', 1, 'Note', '{"text":"x"}', '{}', now(), 7);
               INSERT INTO {s}.outcomes (message_id, actor_address, status, finished_at, envelope)
                VALUES ('m0', 'notes/a', 'done', now(), '{"id": "m0", "to": "notes/a", "from": null, "type": "Note",
                    "payload": {}, "deliverAt": "2026-01-01T00:00:00Z", "correlationId": null, "headers": {},
                    "seq": 0, "attempt": 3, "notification": false}');
               SELECT setval('{s}.message_seq', 1)"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let pending = store.pending(&address("notes/a"), None, 10).await.unwrap().items;
        assert_eq!(pending.len(), 1, "the message is still there");
        assert_eq!((pending[0].attempt, pending[0].lost_claims), (7, 0));
        let outcome = expect_finished(store.status(&MessageId::new("m0").unwrap()).await.unwrap());
        assert_eq!((outcome.envelope.attempt, outcome.envelope.lost_claims), (3, 0), "the outcome reads as none");
        store.close().await;
    })
    .await;
}

/// The node statements of a node of schema version 6, as it prepared them: the read and the heartbeat, with their
/// column lists.
const V6_LIST_NODES: &str = "SELECT id, hosted, started_at, last_seen FROM nodes ORDER BY id";
const V6_HEARTBEAT: &str = "INSERT INTO nodes (id, hosted, started_at, last_seen) VALUES ($1, $2, $3, $3)
                 ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen";

/// Runs the node statements of version 6 on `c`: a heartbeat of `id`, then the read; the ids it read.
async fn v6_node_statements(c: &mut PgConnection, id: &str) -> Vec<String> {
    sqlx::query(V6_HEARTBEAT).bind(id).bind(json!(["notes"])).bind(chrono::Utc::now()).execute(&mut *c).await.unwrap();
    let rows = sqlx::query(V6_LIST_NODES).fetch_all(&mut *c).await.unwrap();
    rows.iter().map(|r| sqlx::Row::get::<String, _>(r, "id")).collect()
}

/// Scenarios: Upgrade an existing node table; A running old connection survives the additive migration.
#[tokio::test]
async fn a_database_of_schema_version_6_keeps_its_nodes_and_its_running_old_nodes() {
    Old::run(6, async |db| {
        db.exec(
            r#"INSERT INTO {s}.nodes (id, hosted, started_at, last_seen) VALUES ('kept', '["notes"]', now(), now())"#,
        )
        .await
        .unwrap();
        // A node of version 6 that keeps running: its connection has prepared its node statements.
        let mut old = Old::connect(&db.url).await;
        sqlx::raw_sql(AssertSqlSafe(format!("SET search_path TO {}", quote(&db.name))))
            .execute(&mut old)
            .await
            .unwrap();
        assert_eq!(v6_node_statements(&mut old, "old").await, ["kept", "old"]);

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let rows = store.list_nodes().await.unwrap();
        assert_eq!(rows.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["kept", "old"]);
        assert!(rows.iter().all(|n| (&n.hostname, &n.cicada_version, &n.label) == (&None, &None, &None)), "{rows:?}");
        let details = crate::store::NodeDetails {
            hostname: Some("new-host".into()),
            cicada_version: Some("0.19.0".into()),
            label: Some("new".into()),
            settings: None,
        };
        store.heartbeat_node(&NodeId::new("old").unwrap(), &Default::default(), &details).await.unwrap();

        // The old connection's prepared statements still run: an update leaves the details of the new writer, an
        // insert has none.
        assert_eq!(v6_node_statements(&mut old, "old").await, ["kept", "old"]);
        assert_eq!(v6_node_statements(&mut old, "older").await, ["kept", "old", "older"]);
        old.close().await.unwrap();
        let rows = store.list_nodes().await.unwrap();
        let by_id = |id: &str| rows.iter().find(|n| n.id.as_str() == id).unwrap().clone();
        assert_eq!(by_id("old").hostname.as_deref(), Some("new-host"), "an old update keeps the details");
        assert_eq!(by_id("old").label.as_deref(), Some("new"));
        assert_eq!((by_id("older").hostname, by_id("older").label), (None, None), "an old insert has none");
        // A new heartbeat replaces them, clearing the absent ones.
        store.heartbeat_node(&NodeId::new("old").unwrap(), &Default::default(), &Default::default()).await.unwrap();
        let old_row = store.list_nodes().await.unwrap().into_iter().find(|n| n.id.as_str() == "old").unwrap();
        assert_eq!((old_row.hostname, old_row.cicada_version, old_row.label), (None, None, None));
        store.close().await;
    })
    .await;
}

/// Scenario: Upgrade an existing store (ADR 0052): state, parent, epoch and mailbox survive, every actor is unpinned,
/// so every owner claims it, and the placement index sits next to `actors_due`.
#[tokio::test]
async fn a_database_of_schema_version_7_is_opened_and_its_actors_are_unpinned() {
    Old::run(7, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actor_types (name, contract, contract_hash) VALUES ('notes', '{}', 'sha256:notes');
               INSERT INTO {s}.actors (address, type, state, version, epoch, parent, next_due_at, created_at)
                VALUES ('notes/p', 'notes', '{}', 0, 0, NULL, NULL, now()),
                       ('notes/a', 'notes', '{"texts":["kept"]}', 3, 9, 'notes/p', now(), now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, headers, deliver_at, attempt)
                VALUES ('m1', 'notes/a', 1, 'Note', '{"text":"x"}', '{}', now(), 2);
               SELECT setval('{s}.message_seq', 1)"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let record = store.get(&address("notes/a")).await.unwrap().expect("kept");
        assert_eq!(record.state, json!({"texts": ["kept"]}));
        assert_eq!((record.version, record.parent, record.pinned_to), (3, Some(address("notes/p")), None));
        let pending = store.pending(&address("notes/a"), None, 10).await.unwrap().items;
        assert_eq!(pending.iter().map(|m| (m.id.as_str(), m.attempt)).collect::<Vec<_>>(), [("m1", 2)]);
        let types = crate::tests::registered(&store, [crate::address::TypeName::parse("notes").unwrap()]).await;
        let anyone = NodeId::new("anyone").unwrap();
        assert!(store.next_due_at(&types, &anyone).await.unwrap().is_some(), "due for any owner");
        let claims = store.claim_due(&types, &anyone, std::time::Duration::from_secs(30), 10).await.unwrap();
        assert_eq!(claims.len(), 1, "an unpinned actor is claimed by any owner");
        let indexes = db
            .texts(&format!(
                "SELECT indexname FROM pg_indexes WHERE schemaname = '{}' AND tablename = 'actors' \
                 AND indexname IN ('actors_due', 'actors_pinned_due') ORDER BY indexname",
                db.name
            ))
            .await;
        store.close().await;
        assert_eq!(indexes, ["actors_due", "actors_pinned_due"]);
    })
    .await;
}

/// Scenario: Upgrade to the worker table (ADR 0084): the node rows stay, the worker table starts empty and is apart.
#[tokio::test]
async fn a_database_of_schema_version_8_keeps_its_nodes_and_gets_an_empty_worker_table() {
    Old::run(8, async |db| {
        db.exec(
            r#"INSERT INTO {s}.nodes (id, hosted, started_at, last_seen, hostname, cicada_version, label)
                VALUES ('kept', '["notes"]', now(), now(), 'host', '0.28.0', 'old')"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let nodes = store.list_nodes().await.unwrap();
        assert_eq!(
            nodes.iter().map(|n| (n.id.as_str(), n.label.as_deref())).collect::<Vec<_>>(),
            [("kept", Some("old"))]
        );
        assert!(store.list_workers().await.unwrap().is_empty());
        let types = std::collections::BTreeSet::from([crate::address::TypeName::parse("notes").unwrap()]);
        store.record_worker(&NodeId::new("w").unwrap(), &types, None).await.unwrap();
        let workers = store.list_workers().await.unwrap();
        let after = store.list_nodes().await.unwrap();
        store.close().await;
        assert_eq!(workers.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["w"]);
        assert_eq!(after, nodes, "a worker record leaves the node rows");
    })
    .await;
}

/// Scenario: Upgrade an existing store to the time of the last turn (ADR 0094): an actor whose message has a `done`
/// outcome keeps its state, version and mailbox and has no last turn time until its next committed turn.
#[tokio::test]
async fn a_database_of_schema_version_9_is_opened_and_its_actors_have_no_last_turn() {
    Old::run(9, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actor_types (name, contract, contract_hash) VALUES ('notes', '{}', 'sha256:notes');
               INSERT INTO {s}.actors (address, type, state, version, epoch, next_due_at, created_at)
                VALUES ('notes/a', 'notes', '{"texts":["kept"]}', 3, 9, now(), now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, headers, deliver_at)
                VALUES ('m1', 'notes/a', 1, 'Note', '{"text":"x"}', '{}', now());
               INSERT INTO {s}.outcomes (message_id, actor_address, status, finished_at, envelope)
                VALUES ('m0', 'notes/a', 'done', now(), '{"id": "m0", "to": "notes/a", "from": null, "type": "Note",
                    "payload": {}, "deliverAt": "2026-01-01T00:00:00Z", "correlationId": null, "headers": {},
                    "seq": 0, "attempt": 1}');
               SELECT setval('{s}.message_seq', 1);
               SELECT setval('{s}.epoch_seq', 9)"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let a = address("notes/a");
        let record = store.get(&a).await.unwrap().expect("kept");
        assert_eq!((record.state, record.version, record.last_turn_at), (json!({"texts": ["kept"]}), 3, None));
        assert_eq!(store.list_records(&"notes/".into(), None, 10).await.unwrap().items[0].last_turn_at, None);
        let pending = store.pending(&a, None, 10).await.unwrap().items;
        assert_eq!(pending.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m1"], "the mailbox is kept");
        let types = crate::tests::registered(&store, [a.type_name().clone()]).await;
        let node = NodeId::new("n").unwrap();
        let claim = store.claim_due(&types, &node, std::time::Duration::from_secs(30), 10).await.unwrap().remove(0);
        let done = CommitRequest::new(a.clone(), claim.epoch, claim.message.id.clone(), TurnOutcome::Done);
        assert!(matches!(store.commit(done).await.unwrap(), CommitResult::Committed { .. }));
        let finished = match store.status(&claim.message.id).await.unwrap() {
            Some(MessageStatus::Finished(outcome)) => outcome.finished_at,
            other => panic!("expected an outcome, got {other:?}"),
        };
        let last = store.get(&a).await.unwrap().expect("kept").last_turn_at;
        store.close().await;
        assert_eq!(last, Some(finished), "the next turn sets it");
    })
    .await;
}

/// Scenario: Upgrade an existing store to labels (ADR 0098): an actor made before has none, keeps its state, version
/// and mailbox, and a child its next turn creates has only its own labels.
#[tokio::test]
async fn a_database_of_schema_version_10_is_opened_and_its_actors_have_no_labels() {
    Old::run(10, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, version, epoch, next_due_at, created_at)
                VALUES ('notes/a', 'notes', '{"texts":["kept"]}', 3, 9, now(), now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, headers, deliver_at)
                VALUES ('m1', 'notes/a', 1, 'Note', '{"text":"x"}', '{}', now());
               SELECT setval('{s}.message_seq', 1);
               SELECT setval('{s}.epoch_seq', 9)"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let a = address("notes/a");
        let record = store.get(&a).await.unwrap().expect("kept");
        assert_eq!((record.state, record.version), (json!({"texts": ["kept"]}), 3));
        assert!(record.labels.is_empty(), "an actor made before has none");
        assert!(store.list_records(&"notes/".into(), None, 10).await.unwrap().items[0].labels.is_empty());
        store.register(contract_of::<NotesActor>().unwrap().to_type_def()).await.unwrap();
        let types = crate::tests::registered(&store, [a.type_name().clone()]).await;
        let node = NodeId::new("n").unwrap();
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
        let labels = store.get(&child).await.unwrap().expect("created").labels;
        store.close().await;
        assert_eq!(labels, own, "only its own");
    })
    .await;
}

/// Migration 12 adds the index of the label filter: a database of schema version 11 opens at 12, has the index, and a
/// listing finds an actor made before by its labels.
#[tokio::test]
async fn a_database_of_schema_version_11_is_opened_and_its_actors_are_listed_by_labels() {
    Old::run(11, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, version, epoch, next_due_at, created_at, labels)
                VALUES ('notes/a', 'notes', '{}', 1, 1, now(), now(), '{"repo":"monorepo","finding":"f1"}'),
                       ('notes/b', 'notes', '{}', 1, 2, now(), now(), '{"repo":"monorepo"}'),
                       ('notes/c', 'notes', '{}', 1, 3, now(), now(), '{}')"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let index =
            format!("SELECT indexname FROM pg_indexes WHERE schemaname = '{}' AND tablename = 'actors'", db.name);
        assert!(db.texts(&index).await.contains(&"actors_labels".to_owned()), "the index of the label filter");
        let filter = crate::store::ActorFilter::new().label("repo", "monorepo").label("finding", "f1");
        assert_eq!(store.list(&filter, None, 10).await.unwrap().items, [address("notes/a")]);
        let repo = crate::store::ActorFilter::prefix("notes/").label("repo", "monorepo");
        let listed: Vec<_> =
            store.list_records(&repo, None, 10).await.unwrap().items.into_iter().map(|r| r.address).collect();
        assert_eq!(listed, [address("notes/a"), address("notes/b")]);
        assert_eq!(store.list(&"notes/".into(), None, 10).await.unwrap().items.len(), 3, "without labels, all");
        store.close().await;
    })
    .await;
}

/// Migration 13 adds the versions of a type (ADR 0100): a database of schema version 12 opens at 13, its registered
/// types read as version 1 and base version 0 with their hashes, a node of version 1 still claims their actors, and a
/// higher version replaces a registration.
#[tokio::test]
async fn a_database_of_schema_version_12_is_opened_and_its_types_are_at_version_1() {
    Old::run(12, async |db| {
        let contract = contract_of::<NotesActor>().unwrap();
        db.exec(&format!(
            r#"INSERT INTO {{s}}.actor_types (name, contract, contract_hash) VALUES ('notes', '{}', '{}');
               INSERT INTO {{s}}.actors (address, type, state, version, epoch, next_due_at, created_at)
                VALUES ('notes/a', 'notes', '{{}}', 1, 1, now(), now());
               INSERT INTO {{s}}.messages (id, actor_address, seq, type, payload, headers, deliver_at)
                VALUES ('m1', 'notes/a', 1, 'Note', '{{"text":"x"}}', '{{}}', now());
               SELECT setval('{{s}}.message_seq', 1)"#,
            contract.to_json(),
            contract.hash()
        ))
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        assert_eq!(store.list_types().await.unwrap(), [contract.to_type_def()]);
        let types = std::collections::BTreeMap::from([(contract.type_name().clone(), contract.hash().to_owned())]);
        let node = NodeId::new("n").unwrap();
        assert!(store.next_due_at(&types, &node).await.unwrap().is_some());
        let claim = store.claim_due(&types, &node, std::time::Duration::from_secs(30), 10).await.unwrap().remove(0);
        assert_eq!(claim.message.id.as_str(), "m1");
        let newer = contract.versioned(2, 0).to_type_def();
        let replaced = store.register(newer.clone()).await.unwrap();
        let types = store.list_types().await.unwrap();
        store.close().await;
        assert!(matches!(replaced, crate::store::RegisterResult::Replaced { .. }), "{replaced:?}");
        assert_eq!(types, [newer]);
    })
    .await;
}

/// Migration 14 adds the tables of projections (ADR 0102): a database of schema version 13 opens at 14 with the three
/// tables and their indexes, an actor made before gets rows, and its delete removes them.
#[tokio::test]
async fn a_database_of_schema_version_13_is_opened_and_its_actors_get_projection_rows() {
    Old::run(13, async |db| {
        db.exec(
            "INSERT INTO {s}.actors (address, type, state, version, epoch, created_at)
                VALUES ('notes/a', 'notes', '{}', 2, 1, '2026-01-01T00:00:00Z')",
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let indexes = format!(
            "SELECT indexname FROM pg_indexes WHERE schemaname = '{}' AND tablename LIKE 'projection%' ORDER BY 1",
            db.name
        );
        assert_eq!(
            db.texts(&indexes).await,
            [
                "projection_rows_filters",
                "projection_rows_order",
                "projection_rows_pkey",
                "projection_rows_source",
                "projection_sources_pkey",
                "projection_sources_source",
                "projections_pkey",
            ]
        );

        use crate::store::projection::{ProjectionRow, ReadRows, ReplaceResult};
        let a = address("notes/a");
        let (_, life) = store.projection_source(&a).await.unwrap().expect("made before");
        let row = ProjectionRow { key: "k".into(), ord: 1, filters: Default::default(), row: json!({"n": 1}) };
        let replaced = store.replace_rows("notes.list", 1, &a, life, 2, vec![row]).await.unwrap();
        let read = store.read_rows("notes.list", 1, &Default::default(), false, None, 10).await.unwrap();
        store.delete(&a, &crate::store::MessageId::new("delete").unwrap()).await.unwrap();
        let left = db.texts("SELECT count(*) FROM {s}.projection_rows").await;
        let handled = db.texts("SELECT count(*) FROM {s}.projection_sources").await;
        store.close().await;
        assert_eq!(replaced, ReplaceResult::Replaced);
        assert!(matches!(&read, ReadRows::Rows(page) if page.items.len() == 1), "{read:?}");
        assert_eq!((left, handled), (vec!["0".to_owned()], vec!["0".to_owned()]));
    })
    .await;
}

/// Migration 15 adds the mark of a retried outcome: a database of schema version 14 (0.40.2) opens at 15 with its
/// outcomes, and a failure whose copy the store still holds, also hidden, counts as retried.
#[tokio::test]
async fn a_database_of_schema_version_14_is_opened_and_its_retried_failures_are_marked() {
    Old::run(14, async |db| {
        // The copy of `hidden` ended done and is kept only for dedup; `sent` came from the turn of `done`.
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, version, epoch, next_due_at, created_at)
                VALUES ('notes/a', 'notes', '{}', 1, 1, now(), now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, headers, deliver_at, caused_by)
                VALUES ('waiting-copy', 'notes/a', 9, 'Note', '{}', '{}', now(), 'waiting');
               INSERT INTO {s}.outcomes
                (message_id, actor_address, status, finished_at, envelope, caused_by, visible_until)
                SELECT id, 'notes/a', status, now(), jsonb_build_object('id', id, 'to', 'notes/a', 'type', 'Note',
                       'payload', '{}'::jsonb, 'deliverAt', '2026-01-01T00:00:00Z', 'seq', 1), caused_by, hidden
                FROM (VALUES ('waiting', 'failed', NULL, NULL), ('hidden', 'failed', NULL, NULL),
                             ('hidden-copy', 'done', 'hidden', '2026-01-01T00:00:00Z'::timestamptz),
                             ('open', 'failed', NULL, NULL), ('done', 'done', NULL, NULL),
                             ('sent', 'failed', 'done', NULL)) AS o (id, status, caused_by, hidden)"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let kept = store
            .outcomes(&OutcomesQuery::new().prefix("notes/").since(time::from_micros(0)).limit(10))
            .await
            .unwrap()
            .items;
        let left = store
            .outcomes(&OutcomesQuery::new().prefix("notes/").status(OutcomeStatus::Failed).handled(false))
            .await
            .unwrap()
            .items;
        store.close().await;
        assert_eq!(kept.len(), 5, "every visible outcome is kept: {kept:?}");
        let marks = "SELECT message_id || '=' || retried_by FROM {s}.outcomes WHERE retried_by IS NOT NULL ORDER BY 1";
        assert_eq!(db.texts(marks).await, ["hidden=hidden-copy", "waiting=waiting-copy"]);
        let mut left: Vec<_> = left.iter().map(|o| o.message_id.as_str()).collect();
        left.sort();
        assert_eq!(left, ["open", "sent"]);
    })
    .await;
}

fn expect_finished(status: Option<MessageStatus>) -> OutcomeRecord {
    match status {
        Some(MessageStatus::Finished(outcome)) => outcome,
        other => panic!("expected an outcome, got {other:?}"),
    }
}

/// Scenario: A watcher that is gone.
#[tokio::test]
async fn a_watcher_whose_row_was_removed_by_hand_is_skipped_and_its_watch_removed() {
    Old::run(schema::VERSION, async |db| {
        let store = db.open().await;
        store.register(contract_of::<NotesActor>().unwrap().to_type_def()).await.unwrap();
        let (x, w) = (address("notes/x"), address("notes/w"));
        for a in [&x, &w] {
            store.create(a, json!({}), None).await.unwrap();
        }
        assert_eq!(store.watch(&WatchTarget::Actor(x.clone()), &w).await.unwrap(), SetWatchResult::Created);
        db.exec("DELETE FROM {s}.actors WHERE address = 'notes/w'").await.unwrap();

        let sent = match store.enqueue(OutgoingMessage::new(x.clone(), "Note", json!({"text": "t"}))).await.unwrap() {
            EnqueueResult::Enqueued(m) => m,
            other => panic!("{other:?}"),
        };
        let types = crate::tests::registered(&store, [x.type_name().clone()]).await;
        let node = NodeId::new("n").unwrap();
        let claim = store.claim_due(&types, &node, std::time::Duration::from_secs(30), 10).await.unwrap().remove(0);
        let failure =
            CommitRequest::new(x.clone(), claim.epoch, claim.message.id.clone(), TurnOutcome::Failed("boom".into()));
        assert!(matches!(store.commit(failure).await.unwrap(), CommitResult::Committed { .. }), "the commit succeeds");
        assert_eq!(expect_finished(store.status(&sent.id).await.unwrap()).status, OutcomeStatus::Failed);
        assert!(store.watches(None, None, None, 10).await.unwrap().items.is_empty(), "the watch is removed");
        assert_eq!(db.texts("SELECT count(*) FROM {s}.messages").await, ["0"], "nothing was written");
        store.close().await;
    })
    .await;
}

/// Scenario: Two rows that name each other.
#[tokio::test]
async fn a_delete_ends_on_two_rows_that_name_each_other() {
    Old::run(schema::VERSION, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, parent, created_at)
                VALUES ('notes/a', 'notes', '{}', 'notes/b', now()), ('notes/b', 'notes', '{}', 'notes/a', now()),
                       ('notes/c', 'notes', '{}', 'notes/b', now()), ('notes/other', 'notes', '{}', NULL, now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, headers, deliver_at)
                VALUES ('m1', 'notes/b', 1, 'Note', '{}', '{}', now()), ('m2', 'notes/c', 2, 'Note', '{}', '{}', now());
               SELECT setval('{s}.message_seq', 2)"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(
            store.delete(&address("notes/a"), &MessageId::random()).await.unwrap(),
            DeleteResult::Deleted { purged: 2 }
        );
        assert_eq!(db.texts("SELECT address FROM {s}.actors ORDER BY address").await, ["notes/other"]);
        store.close().await;
    })
    .await;
}

/// Migration 16 adds the index of one actor's outcomes: a database of schema version 14 (0.40.2) opens at 16 with its
/// outcomes, and the listing for an actor with few of the many outcomes reads them through the index.
#[tokio::test]
async fn a_database_of_schema_version_14_is_opened_and_the_outcomes_of_one_actor_are_listed() {
    Old::run(14, async |db| {
        db.exec(
            r#"INSERT INTO {s}.outcomes (message_id, actor_address, status, finished_at, envelope)
                SELECT id, actor, 'done', now() - n * interval '1 second', jsonb_build_object('id', id, 'to', actor,
                       'type', 'Note', 'payload', '{}'::jsonb, 'deliverAt', '2026-01-01T00:00:00Z', 'seq', 1)
                FROM (SELECT n, 'm' || n AS id, CASE WHEN n % 10000 = 0 THEN 'notes/quiet'
                       WHEN n % 40 = 0 THEN 'notes/busy' ELSE 'notes/' || n % 50 END
                      FROM generate_series(1, 20000) AS n) AS o (n, id, actor)"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        assert_eq!(db.texts("SELECT count(*) FROM {s}.outcomes").await, ["20000"], "every outcome is kept");
        let since = time::from_micros(0);
        let listed =
            store.outcomes(&OutcomesQuery::new().prefix("notes/quiet").since(since).limit(10)).await.unwrap().items;
        store.close().await;
        assert_eq!(listed.iter().map(|o| o.message_id.as_str()).collect::<Vec<_>>(), ["m20000", "m10000"]);

        let mut c = Old::connect(&db.url).await;
        let s = quote(&db.name);
        sqlx::raw_sql(AssertSqlSafe(format!("SET search_path TO {s}; ANALYZE outcomes")))
            .execute(&mut c)
            .await
            .unwrap();
        let now = chrono::Utc::now();
        let middle: chrono::DateTime<chrono::Utc> =
            sqlx::query_scalar("SELECT finished_at FROM outcomes WHERE message_id = 'm10040'")
                .fetch_one(&mut c)
                .await
                .unwrap();
        let pages = [("quiet", false), ("busy", false), ("busy", true)];
        for ((actor, later), newest_first) in pages.into_iter().flat_map(|page| [(page, false), (page, true)]) {
            for one_actor in [true, false] {
                let prefix = format!("notes/{actor}");
                let query = match one_actor {
                    true => OutcomesQuery::new().address(&address(&prefix)),
                    false => OutcomesQuery::new().prefix(&prefix),
                };
                let query = OutcomesQuery { newest_first, ..query };
                let after = later.then(|| (time::to_micros(middle), "m10040".to_owned()));
                let page = OutcomePage { query: &query, cutoff: now - chrono::TimeDelta::days(7), now, after };
                let mut page = page.page(10);
                let mut built = page.build();
                let arguments = built.take_arguments().unwrap().unwrap();
                let explain = AssertSqlSafe(format!("EXPLAIN (ANALYZE, COSTS OFF) {}", built.sql().as_str()));
                let plan: Vec<String> = sqlx::query_scalar_with(explain, arguments).fetch_all(&mut c).await.unwrap();
                // The busy actor's page comes from the index in order: nothing reads its other rows to sort them.
                let rows = if actor == "busy" { "rows=11" } else { "rows=2" };
                let read = plan.iter().find(|step| step.contains("outcomes_by_actor"));
                assert!(read.is_some_and(|step| step.contains(rows)), "{prefix} {newest_first}: {plan:#?}");
                // A later page starts at its place in the index, and does not read the rows before it.
                assert!(!plan.iter().any(|s| s.contains("Rows Removed")), "{prefix} {newest_first}: {plan:#?}");
                // The planner may sort the two rows of the quiet one.
                if one_actor && actor == "busy" {
                    assert!(!plan.iter().any(|step| step.contains("Sort")), "{newest_first}: {plan:#?}");
                }
            }
        }
        c.close().await.unwrap();
    })
    .await;
}

/// Migration 17 replaces the index of the strip: a database of schema version 14 (0.40.2) opens at 17, and a sweep
/// strips the hidden outcome it holds through an index without the ones that are stripped already.
#[tokio::test]
async fn a_database_of_schema_version_14_is_opened_and_a_sweep_skips_what_it_stripped() {
    Old::run(14, async |db| {
        db.exec(
            r#"INSERT INTO {s}.outcomes
                (message_id, actor_address, status, error, finished_at, envelope, visible_until, stripped)
                SELECT 'm' || n, 'notes/a', 'done', 'an error', now() - interval '1 hour', '{"payload": 1}',
                       CASE n WHEN 1 THEN NULL WHEN 2 THEN now() + interval '1 day' ELSE now() - interval '1 hour' END,
                       n > 3
                FROM generate_series(1, 20000) AS n"#,
        )
        .await
        .unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        assert_eq!(store.sweep_expired().await.unwrap(), 0, "nothing is past the retention");
        store.close().await;
        let touched = "SELECT message_id FROM {s}.outcomes WHERE error IS NULL";
        assert_eq!(db.texts(touched).await, ["m3"], "only the hidden one that was not stripped before");
        assert_eq!(db.texts("SELECT count(*) FROM {s}.outcomes WHERE stripped").await, ["19998"]);

        let mut c = Old::connect(&db.url).await;
        let s = quote(&db.name);
        // It rules out a bitmap scan followed by a sort: that uses the new index as well, and the planner may choose
        // it, but only the scan in the order of the index has the name that the assertion looks for.
        sqlx::raw_sql(AssertSqlSafe(format!("SET search_path TO {s}; SET enable_sort = off; ANALYZE outcomes")))
            .execute(&mut c)
            .await
            .unwrap();
        let now = chrono::Utc::now();
        let plan: Vec<String> = sqlx::query_scalar(AssertSqlSafe(format!("EXPLAIN {STRIP_HIDDEN}")))
            .bind(now - chrono::TimeDelta::days(7))
            .bind(now)
            .bind(time::from_micros(0))
            .bind(5000_i64)
            .fetch_all(&mut c)
            .await
            .unwrap();
        c.close().await.unwrap();
        assert!(plan.iter().any(|step| step.contains("Index Scan using outcomes_to_strip")), "{plan:#?}");
        let old = "SELECT indexname FROM pg_indexes WHERE indexname = 'outcomes_visible_until' AND schemaname = ";
        assert!(db.texts(&format!("{old}'{}'", db.name)).await.is_empty(), "the old index is gone");
    })
    .await;
}

/// Migration 18 adds the life of an actor (ADR 0102): a database of schema version 17 opens at 18 with nothing to
/// project again, and the statements of a node of version 17 that still runs keep working. What it inserts has a life of
/// its own, a restart in place there is another life by its creation time, and what it projected is made once more.
#[tokio::test]
async fn a_database_of_schema_version_17_is_opened_and_its_actors_keep_their_projection_rows() {
    use crate::store::projection::{Life, ProjectionRow, ReplaceResult};
    Old::run(17, async |db| {
        db.exec(
            "INSERT INTO {s}.actor_types (name, contract, contract_hash) VALUES ('notes', '{}', 'h');
             INSERT INTO {s}.actors (address, type, state, version, created_at)
                VALUES ('notes/a', 'notes', '{}', 2, '2026-01-01T00:00:00Z');
             INSERT INTO {s}.projections (name, version, complete, created_at) VALUES ('notes.list', 1, true, now());
             INSERT INTO {s}.projection_sources (name, version, source, source_created_at, source_version)
                VALUES ('notes.list', 1, 'notes/a', '2026-01-01T00:00:00Z', 2)",
        )
        .await
        .unwrap();
        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let types = std::collections::BTreeSet::from([crate::address::TypeName::parse("notes").unwrap()]);
        let behind = async || -> Vec<String> {
            let page = store.projection_lag("notes.list", 1, &types, None, 10).await.unwrap();
            page.items.iter().map(|b| b.address.to_string()).collect()
        };
        let life = async |actor: &str| store.projection_source(&address(actor)).await.unwrap().expect("exists").1;
        let write = async |actor: &str, life: Life, version: i64| {
            let row = ProjectionRow { key: "k".into(), ord: 1, filters: Default::default(), row: json!({}) };
            store.replace_rows("notes.list", 1, &address(actor), life, version, vec![row]).await.unwrap()
        };
        assert_eq!(behind().await, [""; 0], "an upgrade makes no row again");
        let before = life("notes/a").await;
        assert_eq!(before.id, 0);

        // The same actor deleted and created again by a new node, at the same creation time.
        store.delete(&address("notes/a"), &crate::store::MessageId::new("delete").unwrap()).await.unwrap();
        store.create(&address("notes/a"), json!({}), None).await.unwrap();
        db.exec("UPDATE {s}.actors SET created_at = '2026-01-01T00:00:00Z'").await.unwrap();
        assert_eq!(write("notes/a", before, 0).await, ReplaceResult::Stale);
        assert_eq!(write("notes/a", life("notes/a").await, 0).await, ReplaceResult::Replaced);

        // An old node inserts several actors in one statement and projects one of them.
        db.exec(
            "INSERT INTO {s}.actors (address, type, state, created_at)
                SELECT 'notes/' || k, 'notes', '{}', '2026-01-01T00:00:00Z' FROM unnest(ARRAY['b', 'c', 'd']) AS k;
             INSERT INTO {s}.projection_sources (name, version, source, source_created_at, source_version)
                VALUES ('notes.list', 1, 'notes/b', '2026-01-01T00:00:00Z', 0)",
        )
        .await
        .unwrap();
        let lives =
            [life("notes/a").await.id, life("notes/b").await.id, life("notes/c").await.id, life("notes/d").await.id];
        assert_eq!(std::collections::BTreeSet::from(lives).len(), 4, "{lives:?}");
        assert!(!lives.contains(&0), "{lives:?}");
        assert_eq!(behind().await, ["notes/b", "notes/c", "notes/d"], "a new node makes the rows of b once more");
        for actor in ["notes/b", "notes/c", "notes/d"] {
            assert_eq!(write(actor, life(actor).await, 0).await, ReplaceResult::Replaced);
        }
        assert_eq!(behind().await, [""; 0]);

        // An old node restarts an actor in its row, without the number.
        let old = life("notes/c").await;
        db.exec(
            "UPDATE {s}.actors SET version = 0, created_at = '2026-01-02T00:00:00Z' WHERE address = 'notes/c';
             DELETE FROM {s}.projection_sources WHERE source = 'notes/c'",
        )
        .await
        .unwrap();
        assert_eq!(life("notes/c").await.id, old.id);
        assert_eq!(write("notes/c", old, 0).await, ReplaceResult::Stale);
        assert_eq!(behind().await, ["notes/c"]);
        store.close().await;
    })
    .await;
}

/// Migration 19 adds the settings of a node (ADR 0127): the row of a node of schema version 18 has none, and that node's
/// heartbeat keeps working. Settings in a form this version does not read are none too, and hide no other node.
#[tokio::test]
async fn a_database_of_schema_version_18_keeps_its_nodes_which_have_no_settings() {
    const V18_HEARTBEAT: &str = r#"INSERT INTO {s}.nodes
        (id, hosted, started_at, last_seen, hostname, cicada_version, label)
        VALUES ('old', '["notes"]', now(), now(), 'host', '0.41.0', 'old')
        ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen,
          hostname = excluded.hostname, cicada_version = excluded.cicada_version, label = excluded.label"#;
    Old::run(18, async |db| {
        db.exec(V18_HEARTBEAT).await.unwrap();
        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let settings = crate::ActorSystem::builder(crate::Store::memory()).build().settings();
        let details = crate::store::NodeDetails { settings: Some(settings.clone()), ..Default::default() };
        store.heartbeat_node(&NodeId::new("new").unwrap(), &Default::default(), &details).await.unwrap();
        db.exec(V18_HEARTBEAT).await.unwrap();
        db.exec(
            r#"INSERT INTO {s}.nodes (id, hosted, started_at, last_seen, settings)
                VALUES ('other', '[]', now(), now(), '{"store": 1}')"#,
        )
        .await
        .unwrap();
        let nodes = store.list_nodes().await.unwrap();
        store.close().await;
        assert_eq!(
            nodes.into_iter().map(|n| (n.id.to_string(), n.settings)).collect::<Vec<_>>(),
            [("new".into(), Some(settings)), ("old".into(), None), ("other".into(), None)]
        );
    })
    .await;
}

/// Migrations 20 to 25 add the marks, the node and the start of an outcome, the start of a turn and the indexes of the
/// correlation id (ADR 0130). The rows of a node of schema version 19 have no value in the new columns: their failures
/// are open, but the retried one, and the statements of such a node keep working. The indexes find what was there.
#[tokio::test]
async fn a_database_of_schema_version_19_is_opened_and_its_outcomes_are_found_by_the_new_filters() {
    // As a node of version 19 ends a message, and claims an actor.
    const V19_OUTCOME: &str = r#"INSERT INTO {s}.outcomes
        (message_id, actor_address, status, error, finished_at, envelope, retried_by)
        VALUES ('ID', 'notes/a', 'failed', 'boom', now(),
            '{"id": "ID", "to": "notes/a", "type": "Note", "payload": {}, "correlationId": "req-1",
              "deliverAt": "2026-01-01T00:00:00Z", "seq": 1}', RETRIED)
        ON CONFLICT (message_id) DO UPDATE SET status = excluded.status, error = excluded.error,
          finished_at = excluded.finished_at, envelope = excluded.envelope, retried_by = NULL"#;
    const V19_CLAIM: &str = "UPDATE {s}.actors SET epoch = epoch + 1, lease_owner = 'old', lease_message = 'p1',
        lease_until = now() + interval '1 hour' WHERE address = 'notes/a'";
    let outcome = |id: &str, retried: &str| V19_OUTCOME.replace("ID", id).replace("RETRIED", retried);
    Old::run(19, async |db| {
        db.exec(
            r#"INSERT INTO {s}.actors (address, type, state, created_at, next_due_at)
                VALUES ('notes/a', 'notes', '{}', now(), now());
               INSERT INTO {s}.messages (id, actor_address, seq, type, payload, headers, correlation_id, deliver_at)
                VALUES ('p1', 'notes/a', 1, 'Note', '{}', '{}', 'req-1', now())"#,
        )
        .await
        .unwrap();
        db.exec(&outcome("m1", "NULL")).await.unwrap();
        db.exec(&outcome("m2", "'copy'")).await.unwrap();

        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        db.exec(&outcome("m3", "NULL")).await.unwrap();
        db.exec(V19_CLAIM).await.unwrap();
        let open = OutcomesQuery::new().status(OutcomeStatus::Failed).handled(false);
        let listed = store.outcomes(&open).await.unwrap().items;
        assert_eq!(listed.iter().map(|o| o.message_id.as_str()).collect::<Vec<_>>(), ["m1", "m3"]);
        assert!(listed.iter().all(|o| (&o.node, o.started_at, o.dismissed_at) == (&None, None, None)));
        let request = store.outcomes(&OutcomesQuery::new().correlation_id("req-1")).await.unwrap().items;
        assert_eq!(request.len(), 3);
        let pending = store.list_pending(&MessageFilter::new().correlation_id("req-1"), None, 10).await.unwrap().items;
        assert_eq!(pending.len(), 1);
        assert_eq!(store.running_turn(&address("notes/a")).await.unwrap().expect("it runs").started_at, None);
        store.close().await;
    })
    .await;
}

/// Migration 26 adds the index of the paused actors (ADR 0137), with those that were paused before, and a node of
/// schema version 25 that keeps running keeps it current.
#[tokio::test]
async fn a_database_of_schema_version_25_is_opened_and_its_paused_actors_are_listed() {
    Old::run(25, async |db| {
        db.exec(
            "INSERT INTO {s}.actors (address, type, state, created_at, paused)
                VALUES ('notes/a', 'notes', '{}', now(), false), ('notes/b', 'notes', '{}', now(), true),
                    ('notes/c', 'notes', '{}', now(), false)",
        )
        .await
        .unwrap();
        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let paused = crate::store::ActorFilter::new().paused(true);
        assert_eq!(store.list(&paused, None, 10).await.unwrap().items, [address("notes/b")]);
        db.exec("UPDATE {s}.actors SET paused = true WHERE address = 'notes/c'").await.unwrap();
        assert_eq!(store.list(&paused, None, 10).await.unwrap().items, [address("notes/b"), address("notes/c")]);
        assert_eq!(store.stats("").await.unwrap().paused, 2);
        store.close().await;
    })
    .await;
}

/// Nodes of 0.41.0 claim turns beside new ones, with the statement of that version.
#[tokio::test]
async fn a_turn_that_a_node_of_schema_version_19_claims_has_no_start_of_an_earlier_one() {
    const V19_CLAIM: &str = "UPDATE {s}.actors SET epoch = EPOCH, lease_owner = 'old',
        lease_until = now() + interval '1 hour', lease_message =
            (SELECT id FROM {s}.messages WHERE actor_address = address ORDER BY deliver_at, seq LIMIT 1)
        WHERE address = 'ADDRESS'";
    Old::run(19, async |db| {
        let store = db.open().await;
        older_claims_have_no_start(&store, async |actor| {
            let claim = V19_CLAIM.replace("EPOCH", &OLD_EPOCH.to_string()).replace("ADDRESS", actor.as_str());
            db.exec(&claim).await.unwrap();
        })
        .await;
        store.close().await;
    })
    .await;
}

/// The one migration that holds up the reads of `outcomes` is over before an index on that table builds.
#[test]
fn a_migration_that_builds_an_index_of_adr_0130_changes_no_table() {
    for (version, statements) in (1..).zip(schema::MIGRATIONS).skip(19) {
        let builds = statements.iter().any(|sql| sql.starts_with("CREATE INDEX"));
        assert!(!builds || statements.len() == 1, "migration {version} does more than build one index");
    }
}

/// Migration 27 adds what a worker says about itself (ADR 0139): the row of a node of schema version 26 has nothing, and
/// that node's record keeps working. A form that this version does not read is nothing too, and hides no other worker.
#[tokio::test]
async fn a_database_of_schema_version_26_keeps_its_workers_which_say_nothing_about_themselves() {
    const V26_RECORD: &str = "INSERT INTO {s}.workers (id, hosted, first_seen, last_seen)
        VALUES ('old', '[]', now(), now())
        ON CONFLICT (id) DO UPDATE SET hosted = excluded.hosted, last_seen = excluded.last_seen";
    Old::run(26, async |db| {
        db.exec(V26_RECORD).await.unwrap();
        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        let about = crate::runtime::WorkerAbout { label: Some("scans".into()), ..Default::default() };
        store.record_worker(&NodeId::new("new").unwrap(), &Default::default(), Some(&about)).await.unwrap();
        db.exec(V26_RECORD).await.unwrap();
        db.exec(
            r#"INSERT INTO {s}.workers (id, hosted, first_seen, last_seen, about)
                VALUES ('other', '[]', now(), now(), '{"label": 1}')"#,
        )
        .await
        .unwrap();
        let workers = store.list_workers().await.unwrap();
        store.close().await;
        assert_eq!(
            workers.into_iter().map(|w| (w.id.to_string(), w.about)).collect::<Vec<_>>(),
            [("new".into(), Some(about)), ("old".into(), None), ("other".into(), None)]
        );
    })
    .await;
}

/// Migration 28 adds the pause of a type (ADR 0140): a type of schema version 27 is not paused, and a contract that a
/// node of that version replaces keeps the pause.
#[tokio::test]
async fn a_database_of_schema_version_27_has_no_paused_type_and_an_older_node_keeps_a_pause() {
    Old::run(27, async |db| {
        db.exec("INSERT INTO {s}.actor_types (name, contract, contract_hash) VALUES ('notes', '{}', 'h1')")
            .await
            .unwrap();
        let store = db.open().await;
        assert_eq!(db.version().await, schema::VERSION);
        assert!(store.paused_types().await.unwrap().is_empty());
        let notes = crate::address::TypeName::parse("notes").unwrap();
        assert!(store.set_type_paused(&notes, true).await.unwrap());
        db.exec("UPDATE {s}.actor_types SET contract_hash = 'h2', version = 2 WHERE name = 'notes'").await.unwrap();
        assert_eq!(store.paused_types().await.unwrap(), [notes].into());
        store.close().await;
    })
    .await;
}

/// An upgrade from schema version 14 (0.40.2) while a node of it commits a turn: the commit holds `actors` and then
/// reads `outcomes`. Migrations 15 to 17 lock `outcomes` and migration 18 locks `actors`, so they run in two
/// transactions: in one, the upgrade and the commit would wait for each other.
#[tokio::test]
async fn an_upgrade_from_schema_version_14_does_not_deadlock_with_a_commit_under_way() {
    Old::run(14, async |db| {
        db.exec("INSERT INTO {s}.actors (address, type, state, created_at) VALUES ('notes/a', 'notes', '{}', now())")
            .await
            .unwrap();
        let mut commit = Old::connect(&db.url).await;
        let run = |sql: &str| AssertSqlSafe(sql.replace("{s}", &quote(&db.name)));
        sqlx::raw_sql(run("BEGIN; SELECT 1 FROM {s}.actors FOR UPDATE")).execute(&mut commit).await.unwrap();
        let waiting = format!(
            "SELECT count(*) FROM pg_locks WHERE NOT granted AND relation = '{}.actors'::regclass",
            quote(&db.name)
        );
        let under_way = async {
            while db.texts(&waiting).await == ["0"] {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            let read = sqlx::raw_sql(run("SELECT count(*) FROM {s}.outcomes; COMMIT")).execute(&mut commit).await;
            read.map(drop).map_err(|e| e.to_string())
        };
        let (opened, committed) = tokio::join!(db.try_open(), under_way);
        commit.close().await.unwrap();
        assert_eq!(committed, Ok(()));
        opened.expect("the upgrade waits for the commit").close().await;
        assert_eq!(db.version().await, schema::VERSION);
    })
    .await;
}

/// An upgrade beside a read that takes `outcomes` and then `actors`, as the listing of what a message caused does. A
/// migration that locks both tables would hold `actors` while it waits for `outcomes`, so migrations 22 and 23 have one
/// each.
#[tokio::test]
async fn the_columns_of_adr_0130_do_not_deadlock_with_a_read_under_way() {
    Old::run(21, async |db| {
        let mut read = Old::connect(&db.url).await;
        let run = |sql: &str| AssertSqlSafe(sql.replace("{s}", &quote(&db.name)));
        sqlx::raw_sql(run("BEGIN; SELECT count(*) FROM {s}.outcomes")).execute(&mut read).await.unwrap();
        let waiting = format!(
            "SELECT count(*) FROM pg_locks WHERE NOT granted AND relation = '{}.outcomes'::regclass",
            quote(&db.name)
        );
        let under_way = async {
            while db.texts(&waiting).await == ["0"] {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            let rest = sqlx::raw_sql(run("SELECT count(*) FROM {s}.actors; COMMIT")).execute(&mut read).await;
            rest.map(drop).map_err(|e| e.to_string())
        };
        let (opened, done) = tokio::join!(db.try_open(), under_way);
        read.close().await.unwrap();
        assert_eq!(done, Ok(()));
        opened.expect("the upgrade waits for the read").close().await;
        assert_eq!(db.version().await, schema::VERSION);
    })
    .await;
}
