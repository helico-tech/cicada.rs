//! PostgreSQL-specific behaviour beyond the conformance suite: schema migration, clock, wake-ups, configuration.

use super::common::test_db;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use crate::address::{ActorAddress, TypeName};
use crate::retention::{Keep, Retention};
use crate::store::postgres::{PostgresOptions, PostgresStore, schema};
use crate::store::{
    ActorCreate, Backend, ClaimUnderWay, CommitRequest, CommitResult, CreateResult, Delivery, EnqueueResult,
    MessageFilter, NodeId, OutcomeStatus, OutcomesQuery, OutgoingMessage, RegisterResult, RemoveTypeResult,
    RetryUnless, StoreError, TurnOutcome,
};
use crate::time;
use futures::StreamExt;
use futures::future::join_all;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::timeout;

fn type_name() -> TypeName {
    TypeName::parse("pg").unwrap()
}

fn other() -> TypeName {
    TypeName::parse("pg-other").unwrap()
}

fn addr(text: &str) -> ActorAddress {
    ActorAddress::parse(text).unwrap()
}

fn types(t: TypeName) -> BTreeMap<TypeName, String> {
    crate::tests::hashed([t], "test")
}

async fn schema_versions(db: &super::common::TestDb) -> Vec<i32> {
    let mut c = db.connect().await;
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT version FROM \"{}\".cicada_schema_version ORDER BY version",
        db.schema
    )))
    .fetch_all(&mut c)
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_starts_on_a_new_schema_migrate_it_exactly_once() {
    let db = test_db!("s");
    join_all((0..6).map(|_| db.open())).await;
    assert_eq!(schema_versions(&db).await, (1..=schema::VERSION).collect::<Vec<_>>());
    db.open().await.close().await; // and again on an existing schema
    assert_eq!(schema_versions(&db).await, (1..=schema::VERSION).collect::<Vec<_>>());
    db.cleanup().await;
}

/// The index of the correlation id takes every id that a message may have, also one of 4000 bytes, which a B-tree
/// of the id itself would refuse: the send, the commit that sends it on and the commit that ends it.
#[tokio::test(flavor = "multi_thread")]
async fn a_correlation_id_of_1000_characters_of_4_bytes_commits_a_turn() {
    let db = test_db!("s");
    let store = db.open().await;
    store.register(crate::tests::conformance::type_def(&type_name(), "test")).await.unwrap();
    let actor = addr("pg/a");
    store.create(&actor, json!({}), None).await.unwrap();
    // Each character another one, so that the database cannot store it compressed below the limit.
    let id: String = (0..1000).map(|n| char::from_u32(0x1F000 + n * 7 % 2000 + 0x10000 * (n % 3)).unwrap()).collect();
    assert_eq!(id.len(), 4000);
    let message = || OutgoingMessage {
        correlation_id: Some(id.clone()),
        ..OutgoingMessage::new(actor.clone(), "Msg", json!({}))
    };
    assert!(matches!(store.enqueue(message()).await.unwrap(), EnqueueResult::Enqueued(_)));
    let node = NodeId::new("n").unwrap();
    let mut ended = Vec::new();
    for error in [None, Some("boom")] {
        let claim = store.claim_due(&types(type_name()), &node, Duration::from_secs(60), 1).await.unwrap().remove(0);
        let outcome = error.map_or(TurnOutcome::Done, |error: &str| TurnOutcome::Failed(error.into()));
        let mut request = CommitRequest::new(actor.clone(), claim.epoch, claim.message.id.clone(), outcome);
        if error.is_none() {
            request.sends = vec![message()];
        }
        let result = store.commit(request).await.unwrap();
        assert!(matches!(result, CommitResult::Committed { .. }), "{result:?}");
        ended.push(claim.message.id);
        let pending = MessageFilter::new().correlation_id(&id);
        assert_eq!(store.list_pending(&pending, None, 10).await.unwrap().items.len(), usize::from(error.is_none()));
    }
    let listed = store.outcomes(&OutcomesQuery::new().correlation_id(&id)).await.unwrap().items;
    assert_eq!(listed.into_iter().map(|o| o.message_id).collect::<Vec<_>>(), ended);
    db.cleanup().await;
}

/// The index of the correlation id holds a digest. These two ids have the same one, and each finds only its own.
#[tokio::test(flavor = "multi_thread")]
async fn two_correlation_ids_with_one_digest_stay_apart() {
    const IDS: [&str; 2] = ["collision-a-0123456789ab", "c00000084943ftlU_JAoG;Fp"];
    let db = test_db!("s");
    let store = db.open().await;
    let same = "SELECT hashtextextended($1, 0) = hashtextextended($2, 0)";
    let same: Result<bool, _> =
        sqlx::query_scalar(same).bind(IDS[0]).bind(IDS[1]).fetch_one(&mut db.connect().await).await;
    assert!(same.unwrap(), "the ids no longer have one digest, so this test shows nothing");
    store.register(crate::tests::conformance::type_def(&type_name(), "test")).await.unwrap();
    let actor = addr("pg/a");
    store.create(&actor, json!({}), None).await.unwrap();
    let mut sent = Vec::new();
    for id in IDS {
        let message = OutgoingMessage::new(actor.clone(), "Msg", json!({}));
        let message = OutgoingMessage { correlation_id: Some(id.into()), ..message };
        sent.push(message.id.clone());
        assert!(matches!(store.enqueue(message).await.unwrap(), EnqueueResult::Enqueued(_)));
    }
    for (id, message) in IDS.iter().zip(&sent) {
        let pending = store.list_pending(&MessageFilter::new().correlation_id(*id), None, 10).await.unwrap().items;
        assert_eq!(pending.iter().map(|m| &m.id).collect::<Vec<_>>(), [message]);
    }
    assert_eq!(store.purge(&actor).await.unwrap(), Some(2));
    for (id, message) in IDS.iter().zip(&sent) {
        let ended = store.outcomes(&OutcomesQuery::new().correlation_id(*id)).await.unwrap().items;
        assert_eq!(ended.iter().map(|o| &o.message_id).collect::<Vec<_>>(), [message]);
    }
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_a_schema_written_by_a_newer_version() {
    let db = test_db!("s");
    db.open().await.close().await;
    db.sql(&format!("INSERT INTO \"{}\".cicada_schema_version (version) VALUES (999)", db.schema)).await;
    match super::connect::retrying(|| PostgresStore::connect(&db.url, db.config())).await {
        Err(StoreError::Invalid(message)) => assert!(message.contains("newer"), "{message}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn connections_stay_on_the_stores_schema_across_read_only_and_rolled_back_transactions() {
    let db = test_db!("s");
    let setup = db.open().await;
    let a = addr("pg/a");
    setup.register(crate::tests::conformance::type_def(a.type_name(), "test")).await.unwrap();
    setup.create(&a, json!({}), None).await.unwrap();
    let EnqueueResult::Enqueued(m) = setup.enqueue(OutgoingMessage::new(a.clone(), "T", json!(1))).await.unwrap()
    else {
        panic!("enqueued")
    };
    // Concurrent operations force the pools to open fresh connections whose first transaction is read-only, or rolls
    // back (a duplicate enqueue); every connection must still see the store's schema afterwards.
    let read_only_first = db.open().await;
    let rollback_first = db.open().await;
    for _ in 0..3 {
        for found in join_all((0..8).map(|_| read_only_first.get(&a))).await {
            assert!(found.unwrap().is_some());
        }
        let duplicate = || {
            let mut again = OutgoingMessage::new(a.clone(), "T", json!(1));
            again.id = m.id.clone();
            rollback_first.enqueue(again)
        };
        for result in join_all((0..8).map(|_| duplicate())).await {
            assert_eq!(result.unwrap(), EnqueueResult::Duplicate(m.id.clone()));
        }
        for found in join_all((0..8).map(|_| rollback_first.get(&a))).await {
            assert!(found.unwrap().is_some());
        }
    }
    db.cleanup().await;
}

#[tokio::test]
async fn invalid_settings_are_refused_before_connecting() {
    let invalid = |config: PostgresOptions| async move {
        matches!(PostgresStore::connect("postgres://nowhere.invalid/db", config).await, Err(StoreError::Invalid(_)))
    };
    assert!(invalid(PostgresOptions::for_schema("Robert'); DROP TABLE students;--")).await);
    assert!(invalid(PostgresOptions { max_pool_size: 0, ..Default::default() }).await);
    assert!(matches!(
        PostgresStore::connect("mysql://u:secret@db/x", PostgresOptions::default()).await,
        Err(StoreError::Invalid(m)) if !m.contains("secret")
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_keeps_the_application_name_of_the_url() {
    let db = test_db!("w");
    let url = format!("{}{}application_name=custom-app", db.url, if db.url.contains('?') { '&' } else { '?' });
    let store = super::common::open_store(&url, db.config()).await.unwrap();
    store.now().await.unwrap();
    let mut c = db.connect().await;
    let names: Vec<String> =
        sqlx::query_scalar("SELECT application_name FROM pg_stat_activity WHERE application_name = 'custom-app'")
            .fetch_all(&mut c)
            .await
            .unwrap();
    assert!(!names.is_empty(), "the URL's application name reaches the connections");
    store.close().await;
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_store_clock_is_the_database_clock() {
    let db = test_db!("s");
    let store = db.open().await;
    let mut c = db.connect().await;
    let db_now = async |c: &mut sqlx::PgConnection| -> time::Timestamp {
        sqlx::query_scalar("SELECT clock_timestamp()").fetch_one(c).await.unwrap()
    };
    let before = db_now(&mut c).await;
    let now = store.now().await.unwrap();
    let after = db_now(&mut c).await;
    assert!(time::truncate(before) <= now && now <= after, "{before} <= {now} <= {after}");
    assert_eq!(now, time::truncate(now), "microsecond precision");
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_store_refuses_operations() {
    let db = test_db!("s");
    let store = db.open().await;
    store.close().await;
    store.close().await; // idempotent
    match store.now().await {
        Err(e @ StoreError::Unavailable(_)) => assert!(e.to_string().contains("Store is closed"), "{e}"),
        other => panic!("expected unavailable, got {other:?}"),
    }
    db.cleanup().await;
}

/// Collects `store`'s wake-ups for `t` into a channel.
fn collect_wake_ups(store: &PostgresStore, t: TypeName) -> (mpsc::UnboundedReceiver<()>, tokio::task::JoinHandle<()>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let mut wake_ups = store.wake_ups(&BTreeSet::from([t])).expect("the PostgreSQL store has wake-ups");
    let collector = tokio::spawn(async move {
        while wake_ups.next().await.is_some() {
            if sender.send(()).is_err() {
                break;
            }
        }
    });
    (receiver, collector)
}

async fn wait_listening(store: &PostgresStore) {
    super::common::eventually(Duration::from_secs(10), "the listener listens", || async { store.is_listening() }).await;
}

async fn none_within(receiver: &mut mpsc::UnboundedReceiver<()>, wait: Duration) -> bool {
    timeout(wait, receiver.recv()).await.is_err()
}

async fn some_within(receiver: &mut mpsc::UnboundedReceiver<()>, wait: Duration) -> bool {
    matches!(timeout(wait, receiver.recv()).await, Ok(Some(())))
}

#[tokio::test(flavor = "multi_thread")]
async fn wake_ups_follow_enqueues_sends_and_releases_of_the_requested_types_on_any_node() {
    let db = test_db!("s");
    let listening = db.open().await;
    let writer = db.open().await;
    let (mut received, collector) = collect_wake_ups(&listening, type_name());
    wait_listening(&listening).await;
    assert!(
        some_within(&mut received, Duration::from_secs(10)).await,
        "the first LISTEN wakes: what came before is lost"
    );
    let short = Duration::from_millis(300);
    let long = Duration::from_secs(2);

    let a = addr("pg/a");
    let b = addr("pg-other/b");
    writer.register(crate::tests::conformance::type_def(a.type_name(), "test")).await.unwrap();
    writer.create(&a, json!({}), None).await.unwrap();
    writer.register(crate::tests::conformance::type_def(b.type_name(), "test")).await.unwrap();
    writer.create(&b, json!({}), None).await.unwrap();
    assert!(none_within(&mut received, short).await, "creates do not notify");

    // An enqueue on another node.
    assert!(matches!(
        writer.enqueue(OutgoingMessage::new(a.clone(), "T", json!(1))).await,
        Ok(EnqueueResult::Enqueued(_))
    ));
    assert!(some_within(&mut received, long).await, "enqueue notifies");

    // Another type is filtered out.
    assert!(matches!(
        writer.enqueue(OutgoingMessage::new(b.clone(), "T", json!(1))).await,
        Ok(EnqueueResult::Enqueued(_))
    ));
    assert!(none_within(&mut received, short).await, "other types are filtered");

    // A release makes the message claimable again.
    let node = NodeId::new("w").unwrap();
    let ttl = Duration::from_secs(10);
    let claim = writer.claim_due(&types(type_name()), &node, ttl, 1).await.unwrap().remove(0);
    writer.release(&claim.actor, claim.epoch).await.unwrap();
    assert!(some_within(&mut received, long).await, "release notifies");

    // A commit's sends notify their targets' types.
    let claim_b = writer.claim_due(&types(other()), &node, ttl, 1).await.unwrap().remove(0);
    let mut commit = CommitRequest::new(claim_b.actor, claim_b.epoch, claim_b.message.id, TurnOutcome::Done);
    commit.sends = vec![OutgoingMessage::new(a.clone(), "Reply", json!(2))];
    assert!(matches!(writer.commit(commit).await, Ok(CommitResult::Committed { .. })));
    assert!(some_within(&mut received, long).await, "a commit's send notifies");

    // A rolled-back (rejected) commit does not.
    let claim_a = writer.claim_due(&types(type_name()), &node, ttl, 1).await.unwrap().remove(0);
    while received.try_recv().is_ok() {} // drain wake-ups of the steps above
    let mut commit = CommitRequest::new(claim_a.actor, claim_a.epoch, claim_a.message.id, TurnOutcome::Done);
    commit.sends =
        vec![OutgoingMessage::new(a.clone(), "Self", json!(3)), OutgoingMessage::new(addr("pg/absent"), "T", json!(4))];
    assert!(matches!(writer.commit(commit).await, Ok(CommitResult::Rejected(_))));
    assert!(none_within(&mut received, short).await, "rejected commits do not notify");
    collector.abort();
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_wake_up_listener_reconnects_after_losing_its_connection() {
    let db = test_db!("s");
    let config = db.config();
    let listening = db.open().await;
    let writer = db.open().await;
    let (mut received, collector) = collect_wake_ups(&listening, type_name());
    wait_listening(&listening).await;
    assert!(
        some_within(&mut received, Duration::from_secs(10)).await,
        "the first LISTEN wakes: what came before is lost"
    );

    // Kill the listener's backend, as a database restart or a network failure would. Only this test's listener: it
    // is the one that listens on this test's channel.
    let mut c = db.connect().await;
    let killed: Vec<bool> = sqlx::query_scalar(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
         WHERE application_name = 'cicada-listener' AND query LIKE '%' || $1 || '%'",
    )
    .bind(config.effective_channel())
    .fetch_all(&mut c)
    .await
    .unwrap();
    assert_eq!(killed, vec![true], "one listener backend terminated");
    // The reconnect itself signals a wake-up (notifications may have been missed meanwhile).
    assert!(some_within(&mut received, Duration::from_secs(10)).await, "reconnect wakes");
    wait_listening(&listening).await;

    let a = addr("pg/a");
    writer.register(crate::tests::conformance::type_def(a.type_name(), "test")).await.unwrap();
    writer.create(&a, json!({}), None).await.unwrap();
    writer.enqueue(OutgoingMessage::new(a, "T", json!(1))).await.unwrap();
    assert!(some_within(&mut received, Duration::from_secs(2)).await, "notifications arrive after reconnecting");
    collector.abort();
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_record_is_minimal_without_payload_headers_correlation_id_or_errors() {
    // S10: a hidden record only keeps its id in use. The store never returns it, so its content is read from the table.
    let db = test_db!("s");
    let store = db.open().await;
    let a = addr("pg/a");
    store.register(crate::tests::conformance::type_def(a.type_name(), "test")).await.unwrap();
    store.create(&a, json!({}), None).await.unwrap();
    let node = NodeId::new("n").unwrap();
    // The first record is removed as soon as it fails; the second is hidden a moment later and stripped by the sweep.
    let hide_later = Retention { done: None, failed: Some(Keep::For { age: Duration::from_millis(1) }) };
    let mut ids = Vec::new();
    for retention in [Retention::REMOVE_ON_FAILED, hide_later] {
        let message = OutgoingMessage {
            correlation_id: Some("corr".into()),
            headers: [("h".to_owned(), "v".to_owned())].into(),
            retention: Some(retention),
            ..OutgoingMessage::new(a.clone(), "M", json!({"secret": 1}))
        };
        let EnqueueResult::Enqueued(m) = store.enqueue(message).await.unwrap() else { panic!("enqueued") };
        let outcomes = [
            TurnOutcome::Rescheduled { delivery: Delivery::Now, error: "again".into() },
            TurnOutcome::Failed("boom".into()),
        ];
        for outcome in outcomes {
            let claim =
                store.claim_due(&types(type_name()), &node, Duration::from_secs(30), 1).await.unwrap().remove(0);
            let result = store.commit(CommitRequest::new(a.clone(), claim.epoch, m.id.clone(), outcome)).await.unwrap();
            assert!(matches!(result, CommitResult::Committed { .. }));
        }
        ids.push(m.id);
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(store.sweep_expired().await.unwrap(), 0, "both records stay for the dedup window");
    let mut c = db.connect().await;
    for id in &ids {
        let (error, stripped, envelope): (Option<String>, bool, serde_json::Value) =
            sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "SELECT error, stripped, envelope FROM \"{}\".outcomes WHERE message_id = $1",
                db.schema
            )))
            .bind(id.as_str())
            .fetch_one(&mut c)
            .await
            .expect("the minimal record");
        assert_eq!((error, stripped), (None, true), "no error, marked as stripped");
        assert_eq!(envelope["payload"], json!(null));
        assert_eq!(envelope["headers"], json!({}));
        assert_eq!(envelope["correlationId"], json!(null));
        assert_eq!(envelope["lastError"], json!(null));
        assert_eq!((&envelope["type"], &envelope["to"]), (&json!("M"), &json!(a.as_str())), "type and target stay");
    }
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resume_by_a_commit_wakes_the_nodes_of_the_type_and_a_pause_does_not() {
    use crate::store::{Control, ControlEffect};
    let db = test_db!("s");
    let listening = db.open().await;
    let writer = db.open().await;
    let (mut received, collector) = collect_wake_ups(&listening, type_name());
    wait_listening(&listening).await;
    assert!(
        some_within(&mut received, Duration::from_secs(10)).await,
        "the first LISTEN wakes: what came before is lost"
    );
    let short = Duration::from_millis(300);
    let long = Duration::from_secs(2);
    let a = addr("pg/a");
    let b = addr("pg-other/b");
    writer.register(crate::tests::conformance::type_def(a.type_name(), "test")).await.unwrap();
    writer.create(&a, json!({}), None).await.unwrap();
    writer.register(crate::tests::conformance::type_def(b.type_name(), "test")).await.unwrap();
    writer.create(&b, json!({}), None).await.unwrap();
    assert!(writer.set_paused(&a, true).await.unwrap());
    assert!(matches!(
        writer.enqueue(OutgoingMessage::new(a.clone(), "T", json!(1))).await,
        Ok(EnqueueResult::Enqueued(_))
    ));
    assert!(some_within(&mut received, long).await, "enqueue notifies");
    while received.try_recv().is_ok() {}
    let node = NodeId::new("w").unwrap();
    let ttl = Duration::from_secs(10);
    let absent = addr("pg/absent");
    let steps = [
        (ControlEffect::Pause, a.clone(), false, "a pause by a commit does not notify"),
        (ControlEffect::Resume, absent, false, "a resume of an actor that is not there does not notify"),
        (ControlEffect::Resume, a.clone(), true, "a resume by a commit notifies"),
    ];
    for (effect, actor, notifies, what) in steps {
        assert!(matches!(
            writer.enqueue(OutgoingMessage::new(b.clone(), "T", json!(1))).await,
            Ok(EnqueueResult::Enqueued(_))
        ));
        let claim_b = writer.claim_due(&types(other()), &node, ttl, 1).await.unwrap().remove(0);
        let mut commit = CommitRequest::new(claim_b.actor, claim_b.epoch, claim_b.message.id, TurnOutcome::Done);
        commit.controls = vec![Control { effect, actor }];
        assert!(matches!(writer.commit(commit).await, Ok(CommitResult::Committed { .. })));
        if notifies {
            assert!(some_within(&mut received, long).await, "{what}");
        } else {
            assert!(none_within(&mut received, short).await, "{what}");
        }
    }
    collector.abort();
    db.cleanup().await;
}

/// Scenario: A column is added under an open store on PostgreSQL. With one connection, every statement of the second
/// round runs on the connection that prepared it in the first.
#[tokio::test(flavor = "multi_thread")]
async fn a_store_that_is_open_keeps_working_when_a_column_is_added_to_every_table() {
    use crate::tests::added_column::{ADDED_COLUMN, operations};

    let db = test_db!("col");
    let store = db.open_with(PostgresOptions { max_pool_size: 1, ..db.config() }).await;
    operations(&*store, "1").await;
    let mut c = db.connect().await;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables WHERE table_schema = $1 ORDER BY table_name",
    )
    .bind(&db.schema)
    .fetch_all(&mut c)
    .await
    .unwrap();
    assert!(tables.len() >= 6, "{tables:?}");
    for table in &tables {
        db.sql(&format!("ALTER TABLE \"{}\".\"{table}\" ADD COLUMN {ADDED_COLUMN}", db.schema)).await;
    }
    operations(&*store, "2").await;
    db.cleanup().await;
}

/// A delete of a tree of 40,000 actors holds the advisory locks of at most 256 stripes of sources (ADR 0102), so it
/// succeeds where one lock per actor runs PostgreSQL's shared lock table out of memory (`53200`, `out of shared
/// memory`) on a default server (100 connections; it failed there before the stripes). On any server it counts the
/// advisory locks the deleting transaction holds. The delete removes the projection data of its actors.
#[tokio::test(flavor = "multi_thread")]
async fn a_delete_of_a_tree_of_40000_actors_takes_a_bounded_number_of_locks() {
    use crate::store::MessageId;
    use crate::store::projection::{ProjectionRow, ReplaceResult};

    let db = test_db!("tree");
    let store = db.open().await;
    let root = addr("pg/root");
    store.register(crate::tests::conformance::type_def(root.type_name(), "test")).await.unwrap();
    store.create(&root, json!({}), None).await.unwrap();
    db.sql(&format!(
        "INSERT INTO \"{}\".actors (address, type, state, created_at, parent)
         SELECT 'pg/c' || g, 'pg', '{{}}', now(), 'pg/root' FROM generate_series(1, 40000) AS g",
        db.schema
    ))
    .await;
    let child = addr("pg/c7");
    let (_, life) = store.projection_source(&child).await.unwrap().expect("inserted");
    let row = ProjectionRow { key: "k".into(), ord: 1, filters: Default::default(), row: json!({}) };
    let replaced = store.replace_rows("pg.list", 1, &child, life, 0, vec![row]).await.unwrap();
    assert_eq!(replaced, ReplaceResult::Replaced);

    // A probe holds the lock of the child's row, so the delete waits on it after it took its stripes, and counts the
    // advisory locks of the transaction it blocks: a regression to one lock per actor fails here on any server.
    let mut probe = db.connect().await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; SELECT 1 FROM \"{}\".projection_rows WHERE source = 'pg/c7' FOR UPDATE",
        db.schema
    )))
    .execute(&mut probe)
    .await
    .unwrap();
    let mut deleting = {
        let store = store.clone();
        let root = root.clone();
        tokio::spawn(async move { store.delete(&root, &MessageId::new("delete-root").unwrap()).await })
    };
    // A fresh read of `pg_stat_activity` at each poll, inside the probe's transaction, so the delete may run on any
    // connection of the pool (projection-store, code review 3).
    let probe_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut probe).await.unwrap();
    let waiting = wait_blocked(&mut probe, probe_pid, &mut deleting).await;
    let locks: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND granted AND pid = $1")
            .bind(waiting)
            .fetch_one(&mut probe)
            .await
            .unwrap();
    sqlx::raw_sql("COMMIT").execute(&mut probe).await.unwrap();
    assert!((1..=256).contains(&locks), "the delete holds {locks} advisory locks");
    let deleted = deleting.await.unwrap();
    assert!(matches!(deleted, Ok(crate::store::DeleteResult::Deleted { .. })), "{deleted:?}");
    let mut c = db.connect().await;
    let left: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT (SELECT count(*) FROM \"{0}\".actors) + (SELECT count(*) FROM \"{0}\".projection_rows)
             + (SELECT count(*) FROM \"{0}\".projection_sources)",
        db.schema
    )))
    .fetch_one(&mut c)
    .await
    .unwrap();
    assert_eq!(left, 0, "the actors and their projection data are gone");
    db.cleanup().await;
}

/// Removing a tree, by a delete and by a turn that stops its root, takes a number of round trips to PostgreSQL that does
/// not grow with every actor, also when the root watches them all, so a large tree goes over a slow way to the server
/// too. Each pending message in the tree still ends `purged`, in whichever part of the tree its actor is, and a delete
/// returns their number.
#[tokio::test(flavor = "multi_thread")]
async fn removing_a_tree_takes_few_round_trips_and_purges_the_pending_messages_of_all_its_actors() {
    use super::common::RoundTrips;
    use crate::store::{DeleteResult, MessageId, OutcomeStatus, StateChange};
    use crate::tests::conformance::outcome_record;

    const CHILDREN: usize = 5_000;
    const MOST: usize = 100;
    let db = test_db!("trips");
    let trips = RoundTrips::to(&db.url).await;
    let store = super::common::open_store(&trips.url, db.config()).await.unwrap();
    store.register(crate::tests::conformance::type_def(&type_name(), "test")).await.unwrap();
    for stops in [false, true] {
        let root = addr("pg/root");
        store.create(&root, json!({}), None).await.unwrap();
        db.sql(&format!(
            "INSERT INTO \"{}\".actors (address, type, state, created_at, parent)
             SELECT 'pg/c' || g, 'pg', '{{}}', now(), 'pg/root' FROM generate_series(1, {CHILDREN}) AS g",
            db.schema
        ))
        .await;
        db.sql(&format!(
            "INSERT INTO \"{}\".watches (target, watcher)
             SELECT 'pg/c' || g, 'pg/root' FROM generate_series(1, {CHILDREN}) AS g",
            db.schema
        ))
        .await;
        let turn = OutgoingMessage::new(root.clone(), "T", json!(0));
        let handled = turn.id.clone();
        store.enqueue(turn).await.unwrap();
        // The first and the last child in address order, one in between, and two messages for one of them.
        let mut pending = Vec::new();
        for to in ["pg/c1", "pg/c3000", "pg/c3000", "pg/c999"] {
            let mut message = OutgoingMessage::new(addr(to), "T", json!(1));
            message.delivery = Delivery::After(Duration::from_secs(3600));
            pending.push((message.id.clone(), addr(to)));
            assert!(matches!(store.enqueue(message).await.unwrap(), EnqueueResult::Enqueued(_)));
        }
        let node = NodeId::new("n").unwrap();
        let claim = store.claim_due(&types(type_name()), &node, Duration::from_secs(60), 1).await.unwrap().remove(0);
        assert_eq!(claim.message.id, handled);

        let before = trips.count();
        if stops {
            let mut stop = CommitRequest::new(root.clone(), claim.epoch, handled.clone(), TurnOutcome::Done);
            stop.state = StateChange::Stop;
            assert!(matches!(store.commit(stop).await.unwrap(), CommitResult::Committed { .. }));
        } else {
            let deleted = store.delete(&root, &MessageId::random()).await.unwrap();
            assert_eq!(deleted, DeleteResult::Deleted { purged: pending.len() + 1 }, "with the root's own message");
        }
        let took = trips.count() - before;
        assert!((1..=MOST).contains(&took), "{took} round trips for {CHILDREN} children (stops: {stops})");

        for (id, to) in &pending {
            let outcome = outcome_record(&store, id).await.expect("an outcome");
            assert_eq!((outcome.status, &outcome.actor), (OutcomeStatus::Purged, to));
        }
        let mut c = db.connect().await;
        let left: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT (SELECT count(*) FROM \"{0}\".actors) + (SELECT count(*) FROM \"{0}\".messages)
                 + (SELECT count(*) FROM \"{0}\".watches)",
            db.schema
        )))
        .fetch_one(&mut c)
        .await
        .unwrap();
        assert_eq!(left, 0, "the actors, their messages and their watches are gone (stops: {stops})");
    }
    store.close().await;
    db.cleanup().await;
}

/// The backends that `pid` blocks now, read by `probe`: `pg_stat_activity` keeps one snapshot per transaction, so the
/// snapshot is cleared first.
async fn blocked_by(probe: &mut sqlx::PgConnection, pid: i32) -> Vec<i32> {
    sqlx::query("SELECT pg_stat_clear_snapshot()").execute(&mut *probe).await.unwrap();
    sqlx::query_scalar("SELECT pid FROM pg_stat_activity WHERE $1 = ANY (pg_blocking_pids(pid))")
        .bind(pid)
        .fetch_all(probe)
        .await
        .unwrap()
}

/// Two retries by filter find the actor of a failed message deleted, and it is created again before either writes. With
/// no row to lock they do not take turns, so neither may send a copy.
#[tokio::test(flavor = "multi_thread")]
async fn retries_that_found_no_actor_send_nothing_when_it_is_created_again_before_they_end() {
    use crate::store::MessageId;

    let db = test_db!("retry");
    let store = db.open().await;
    store.register(crate::tests::conformance::type_def(&type_name(), "test")).await.unwrap();
    let a = addr("pg/a");
    store.create(&a, json!({}), None).await.unwrap();
    let message = OutgoingMessage::new(a.clone(), "T", json!(1));
    let original = message.id.clone();
    assert!(matches!(store.enqueue(message).await.unwrap(), EnqueueResult::Enqueued(_)));
    let node = NodeId::new("n").unwrap();
    let claim = store.claim_due(&types(type_name()), &node, Duration::from_secs(60), 1).await.unwrap().remove(0);
    let failure = CommitRequest::new(a.clone(), claim.epoch, original.clone(), TurnOutcome::Failed("boom".into()));
    assert!(matches!(store.commit(failure).await.unwrap(), CommitResult::Committed { .. }));
    store.delete(&a, &MessageId::random()).await.unwrap();

    // The probe holds the table of outcomes, so both retries wait on it after they looked for the actor.
    let mut probe = db.connect().await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; LOCK TABLE \"{}\".outcomes IN ACCESS EXCLUSIVE MODE",
        db.schema
    )))
    .execute(&mut probe)
    .await
    .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut probe).await.unwrap();
    let retries: Vec<_> = (0..2)
        .map(|_| {
            let (store, original) = (store.clone(), original.clone());
            let copy = OutgoingMessage::new(a.clone(), "T", json!(1));
            tokio::spawn(async move { store.enqueue_retry(&original, copy, RetryUnless::Handled).await.unwrap() })
        })
        .collect();
    timeout(Duration::from_secs(30), async {
        while blocked_by(&mut probe, pid).await.len() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("both retries wait on the probe");
    store.create(&a, json!({}), None).await.unwrap();
    sqlx::raw_sql("COMMIT").execute(&mut probe).await.unwrap();

    for retry in join_all(retries).await {
        assert_eq!(retry.unwrap(), Some(EnqueueResult::NoSuchInstance));
    }
    assert!(store.pending(&a, None, 10).await.unwrap().items.is_empty(), "no copy was sent");
    let open = OutcomesQuery::new().status(OutcomeStatus::Failed).handled(false);
    assert_eq!(store.outcomes(&open).await.unwrap().items.len(), 1, "the next call retries it");
    db.cleanup().await;
}

/// Polls until `pid` blocks one backend, for at most 30 seconds, and returns that backend; fails with the answer of
/// `task` when it ends before it waits.
async fn wait_blocked<T: std::fmt::Debug>(
    probe: &mut sqlx::PgConnection,
    pid: i32,
    task: &mut tokio::task::JoinHandle<T>,
) -> i32 {
    for _ in 0..600 {
        if let [waiting] = blocked_by(probe, pid).await[..] {
            return waiting;
        }
        if task.is_finished() {
            let ended = task.await;
            panic!("it ended before it waited on {pid}: {ended:?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("nothing waited on {pid} within 30 seconds");
}

/// A store with the actors `pg/a` and `pg/b`, the rows of both in version 1 of `pg.list`, and a probe that holds the
/// lock of `pg/b`'s row, so a removal of `pg.list` waits on it holding the name's exclusive lock; and the probe's pid.
async fn removal_waiting_on_a_probe(
    db: &super::common::TestDb,
) -> (std::sync::Arc<PostgresStore>, sqlx::PgConnection, i32, ActorAddress) {
    use crate::store::projection::{ProjectionRow, ReplaceResult};

    let store = db.open().await;
    store.register(crate::tests::conformance::type_def(&type_name(), "test")).await.unwrap();
    let a = addr("pg/a");
    for actor in [&a, &addr("pg/b")] {
        store.create(actor, json!({}), None).await.unwrap();
        let (_, life) = store.projection_source(actor).await.unwrap().expect("created");
        let row = ProjectionRow { key: "k".into(), ord: 1, filters: Default::default(), row: json!({}) };
        let replaced = store.replace_rows("pg.list", 1, actor, life, 0, vec![row]).await.unwrap();
        assert_eq!(replaced, ReplaceResult::Replaced);
    }
    let mut probe = db.connect().await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; SELECT 1 FROM \"{}\".projection_rows WHERE source = 'pg/b' FOR UPDATE",
        db.schema
    )))
    .execute(&mut probe)
    .await
    .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut probe).await.unwrap();
    (store, probe, pid, a)
}

/// Scenario: A write that waited on the removal. The write waits on the name's lock that the removal holds, and runs
/// after it: the version exists again, not complete, with only that actor's rows.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_that_waited_on_a_removal_records_the_version_again_with_its_rows() {
    use crate::store::projection::{ProjectionRow, ProjectionVersion, ReadRows, RemoveResult, ReplaceResult};

    let db = test_db!("remove_write");
    let (store, mut probe, probe_pid, a) = removal_waiting_on_a_probe(&db).await;
    let mut removing = {
        let store = store.clone();
        tokio::spawn(async move { store.remove_projection("pg.list").await })
    };
    let removal = wait_blocked(&mut probe, probe_pid, &mut removing).await;
    let (_, life) = store.projection_source(&a).await.unwrap().expect("created");
    let mut writing = {
        let (store, a) = (store.clone(), a.clone());
        let row = ProjectionRow { key: "new".into(), ord: 1, filters: Default::default(), row: json!({}) };
        tokio::spawn(async move { store.replace_rows("pg.list", 1, &a, life, 0, vec![row]).await })
    };
    wait_blocked(&mut probe, removal, &mut writing).await;
    sqlx::raw_sql("COMMIT").execute(&mut probe).await.unwrap();

    assert_eq!(removing.await.unwrap().unwrap(), RemoveResult::Removed { versions: 1 });
    assert_eq!(writing.await.unwrap().unwrap(), ReplaceResult::Replaced);
    let versions = store.projection_versions("pg.list").await.unwrap();
    assert_eq!(versions, [ProjectionVersion { version: 1, complete: false }]);
    let ReadRows::Rows(page) = store.read_rows("pg.list", 1, &Default::default(), false, None, 10).await.unwrap()
    else {
        panic!("version 1 is recorded");
    };
    let rows: Vec<_> = page.items.iter().map(|r| (r.source.as_str(), r.key.as_str())).collect();
    assert_eq!(rows, [("pg/a", "new")], "only the writer's rows");
    db.cleanup().await;
}

/// Scenario: A removal during a completion. The completion waits on the removal, then completes the version without
/// the rows the removal took.
#[tokio::test(flavor = "multi_thread")]
async fn a_completion_that_waited_on_a_removal_completes_without_the_removed_rows() {
    use crate::store::projection::{CompleteResult, ProjectionVersion, ReadRows, RemoveResult};

    let db = test_db!("remove_complete");
    let (store, mut probe, probe_pid, _) = removal_waiting_on_a_probe(&db).await;
    let mut removing = {
        let store = store.clone();
        tokio::spawn(async move { store.remove_projection("pg.list").await })
    };
    let removal = wait_blocked(&mut probe, probe_pid, &mut removing).await;
    let mut completing = {
        let store = store.clone();
        tokio::spawn(async move { store.complete_projection("pg.list", 1).await })
    };
    wait_blocked(&mut probe, removal, &mut completing).await;
    sqlx::raw_sql("COMMIT").execute(&mut probe).await.unwrap();

    assert_eq!(removing.await.unwrap().unwrap(), RemoveResult::Removed { versions: 1 });
    assert_eq!(completing.await.unwrap().unwrap(), CompleteResult::Completed);
    let versions = store.projection_versions("pg.list").await.unwrap();
    assert_eq!(versions, [ProjectionVersion { version: 1, complete: true }]);
    let read = store.read_rows("pg.list", 1, &Default::default(), false, None, 10).await.unwrap();
    assert!(matches!(&read, ReadRows::Rows(page) if page.items.is_empty()), "{read:?}");
    db.cleanup().await;
}

/// Polls until `pid` blocks `count` backends, for at most 30 seconds, and returns them.
async fn wait_until_blocked(probe: &mut sqlx::PgConnection, pid: i32, count: usize) -> Vec<i32> {
    timeout(Duration::from_secs(30), async {
        loop {
            let waiting = blocked_by(probe, pid).await;
            if waiting.len() >= count {
                return waiting;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{count} backends wait on {pid}"))
}

/// Creates of a type under way, by a call, by a send and by a commit, hold off a registration and a removal of the
/// type, and not its pause (ADR 0140).
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_of_a_type_does_not_wait_for_the_creates_of_its_actors() {
    let db = test_db!("pause_create");
    let (store, operator) = (db.open().await, db.open().await);
    let def = |name: &TypeName, hash: &str| crate::tests::conformance::type_def(name, hash);
    store.register(def(&type_name(), "test")).await.unwrap();
    let mut with_first_state = def(&other(), "test");
    with_first_state.contract["createOnSend"] = json!({});
    store.register(with_first_state).await.unwrap();
    let parent = addr("pg/parent");
    store.create(&parent, json!({}), None).await.unwrap();
    store.enqueue(OutgoingMessage::new(parent.clone(), "T", json!(1))).await.unwrap();
    let node = NodeId::new("n").unwrap();
    let claim = store.claim_due(&types(type_name()), &node, Duration::from_secs(60), 1).await.unwrap().remove(0);

    // The probe is about to create the same actors, so each create waits on it, with its lock on the type.
    let mut probe = db.connect().await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; INSERT INTO \"{}\".actors (address, type, state, created_at) VALUES
             ('pg/called', 'pg', '{{}}', now()), ('pg/committed', 'pg', '{{}}', now()), ('pg-other/sent', 'pg-other', '{{}}', now())",
        db.schema
    )))
    .execute(&mut probe)
    .await
    .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut probe).await.unwrap();
    let called = tokio::spawn({
        let store = store.clone();
        async move { store.create(&addr("pg/called"), json!({}), None).await }
    });
    let sent = tokio::spawn({
        let store = store.clone();
        async move { store.enqueue(OutgoingMessage::new(addr("pg-other/sent"), "T", json!(1))).await }
    });
    let mut commit = CommitRequest::new(parent, claim.epoch, claim.message.id, TurnOutcome::Done);
    commit.creates.push(ActorCreate {
        address: addr("pg/committed"),
        state: json!({}),
        child: false,
        pinned_to: None,
        labels: BTreeMap::new(),
    });
    let committed = tokio::spawn({
        let store = store.clone();
        async move { store.commit(commit).await }
    });
    let creating = wait_until_blocked(&mut probe, pid, 3).await;

    for name in [type_name(), other()] {
        let paused = timeout(Duration::from_secs(5), operator.set_type_paused(&name, true)).await;
        assert!(paused.expect("the pause does not wait").unwrap());
    }
    assert_eq!(operator.paused_types().await.unwrap(), BTreeSet::from([type_name(), other()]));

    let registered = tokio::spawn({
        let (operator, newer) = (operator.clone(), def(&type_name(), "newer"));
        async move { operator.register_over(newer).await }
    });
    let removed = tokio::spawn({
        let operator = operator.clone();
        async move { operator.remove_type(&other()).await }
    });
    timeout(Duration::from_secs(30), async {
        let mut waiting: BTreeSet<i32> = BTreeSet::new();
        while waiting.len() < 2 {
            // One of the two waits behind the other.
            for pid in creating.iter().copied().chain(waiting.clone()) {
                waiting.extend(blocked_by(&mut probe, pid).await);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the registration and the removal wait for the creates");
    assert!(!registered.is_finished() && !removed.is_finished());

    sqlx::raw_sql("ROLLBACK").execute(&mut probe).await.unwrap();
    assert!(matches!(called.await.unwrap(), Ok(CreateResult::Created)));
    assert!(matches!(sent.await.unwrap(), Ok(EnqueueResult::Enqueued(_))));
    assert!(matches!(committed.await.unwrap(), Ok(CommitResult::Committed { .. })));
    assert!(matches!(registered.await.unwrap(), Ok(RegisterResult::Replaced { .. })));
    assert_eq!(removed.await.unwrap().unwrap(), RemoveTypeResult::InUse);
    assert_eq!(operator.paused_types().await.unwrap(), BTreeSet::from([type_name(), other()]), "still paused");
    db.cleanup().await;
}

/// The pause of a type answers after the claims that did not see it: their turns are in the list of running turns by
/// then. A claim that hangs ends the wait with an error, holds the other claims up no longer, and leaves the pause.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_of_a_type_waits_for_a_claim_under_way_and_not_forever() {
    let db = test_db!("pause_claim");
    let (store, operator) = (db.open().await, db.open().await);
    for name in [type_name(), other()] {
        store.register(crate::tests::conformance::type_def(&name, "test")).await.unwrap();
    }
    let node = NodeId::new("n").unwrap();
    let ttl = Duration::from_secs(60);
    for (actor, hangs) in [("pg/a", false), ("pg/b", true)] {
        store.create(&addr(actor), json!({}), None).await.unwrap();
        let message = OutgoingMessage::new(addr(actor), "T", json!(1));
        let id = message.id.clone();
        store.enqueue(message).await.unwrap();
        // The probe holds the row of the message, on which the claim waits after it read which types are paused.
        let mut probe = db.connect().await;
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "BEGIN; SELECT 1 FROM \"{}\".messages WHERE id = '{}' FOR UPDATE",
            db.schema,
            id.as_str()
        )))
        .execute(&mut probe)
        .await
        .unwrap();
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut probe).await.unwrap();
        let claiming = tokio::spawn({
            let (store, node) = (store.clone(), node.clone());
            async move { store.claim_due(&types(type_name()), &node, ttl, 8).await }
        });
        let claim = wait_until_blocked(&mut probe, pid, 1).await[0];
        let mut pausing = tokio::spawn({
            let operator = operator.clone();
            async move { operator.set_type_paused(&type_name(), true).await }
        });
        assert_eq!(wait_until_blocked(&mut probe, claim, 1).await.len(), 1);
        assert_eq!(operator.paused_types().await.unwrap(), BTreeSet::from([type_name()]), "set before the wait");
        assert!(!pausing.is_finished());
        if hangs {
            let error = timeout(Duration::from_secs(20), &mut pausing).await.expect("it gives up").unwrap();
            let error = error.expect_err("a claim is still under way");
            assert!(error.to_string().contains("pg is paused, but a claim"), "{error}");
            let StoreError::Unavailable(cause) = error else { panic!("{error:?}") };
            assert_eq!(cause.downcast_ref(), Some(&ClaimUnderWay { name: type_name() }));
            assert_eq!(operator.paused_types().await.unwrap(), BTreeSet::from([type_name()]), "and stays set");
            let both = crate::tests::hashed([type_name(), other()], "test");
            let others = timeout(Duration::from_secs(5), store.claim_due(&both, &node, ttl, 8)).await;
            assert!(others.expect("claims go on").unwrap().is_empty());
        }
        sqlx::raw_sql("COMMIT").execute(&mut probe).await.unwrap();
        if !hangs {
            assert!(pausing.await.unwrap().unwrap());
            let running = store.running_turns(None, "pg/", None, 10).await.unwrap().items;
            assert_eq!(running.iter().map(|turn| turn.actor.clone()).collect::<Vec<_>>(), [addr(actor)]);
        }
        assert_eq!(claiming.await.unwrap().unwrap().len(), 1, "the claim is not lost");
        assert!(operator.set_type_paused(&type_name(), false).await.unwrap());
    }
    db.cleanup().await;
}

/// Nodes that claim as fast as they can, and a pause in between: no turn starts after the pause answered.
#[tokio::test(flavor = "multi_thread")]
async fn no_turn_of_a_type_starts_after_its_pause_has_answered() {
    let db = test_db!("pause_race");
    let (operator, nodes) = (db.open().await, [db.open().await, db.open().await]);
    for round in 0..20 {
        let name = TypeName::parse(&format!("race{round}")).unwrap();
        operator.register(crate::tests::conformance::type_def(&name, "test")).await.unwrap();
        db.sql(&format!(
            "INSERT INTO \"{0}\".actors (address, type, state, created_at, next_due_at)
                 SELECT '{name}/' || g, '{name}', '{{}}', now(), now() FROM generate_series(1, 200) AS g;
             INSERT INTO \"{0}\".messages (id, actor_address, seq, type, payload, headers, deliver_at)
                 SELECT '{name}-' || g, '{name}/' || g, g, 'T', '1', '{{}}', now() FROM generate_series(1, 200) AS g",
            db.schema
        ))
        .await;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let claimers: Vec<_> = (0..6)
            .map(|n| {
                let (store, name, stop) = (nodes[n % 2].clone(), name.clone(), stop.clone());
                let node = NodeId::new(format!("n{n}")).unwrap();
                tokio::spawn(async move {
                    let mut claimed = 0;
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        let claims = store.claim_due(&types(name.clone()), &node, Duration::from_secs(60), 1).await;
                        claimed += claims.unwrap().len();
                    }
                    claimed
                })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(operator.set_type_paused(&name, true).await.unwrap());
        let prefix = format!("{name}/");
        let at_the_answer = operator.running_turns(None, &prefix, None, 1000).await.unwrap().items.len();
        tokio::time::sleep(Duration::from_millis(30)).await;
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let claimed: usize = join_all(claimers).await.into_iter().map(|claimed| claimed.unwrap()).sum();
        assert_eq!(claimed, at_the_answer, "round {round}: turns that started after the answer");
    }
    db.cleanup().await;
}

/// The contract of `pg` in `version`, whose first state is `{"v": version}`.
fn versioned(version: u32) -> crate::store::TypeDef {
    let mut def = crate::tests::conformance::type_def(&type_name(), &format!("v{version}"));
    def.version = version;
    def.contract["createOnSend"] = json!({ "v": version });
    def
}

/// A connection that is about to create the actor at `address`, so that a create of it waits, with its lock on the
/// type, until this connection rolls back; and its backend.
async fn hold_create(db: &super::common::TestDb, address: &str) -> (sqlx::PgConnection, i32) {
    let mut probe = db.connect().await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; INSERT INTO \"{}\".actors (address, type, state, created_at)
             VALUES ('{address}', split_part('{address}', '/', 1), '{{}}', now())",
        db.schema
    )))
    .execute(&mut probe)
    .await
    .unwrap();
    let pid = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut probe).await.unwrap();
    (probe, pid)
}

/// Sends that create actors of `pg` without a gap: each ends only once the next has its lock on the type, or waits
/// behind a registration.
struct Creates<'a> {
    db: &'a super::common::TestDb,
    store: std::sync::Arc<PostgresStore>,
    count: usize,
    under_way: Option<(sqlx::PgConnection, tokio::task::JoinHandle<Result<EnqueueResult, StoreError>>)>,
}

impl<'a> Creates<'a> {
    async fn start(db: &'a super::common::TestDb) -> Self {
        let mut creates = Self { db, store: db.open().await, count: 0, under_way: None };
        creates.next().await;
        creates
    }

    /// Begins a create, and then ends the one before it.
    async fn next(&mut self) {
        self.count += 1;
        let to = addr(&format!("pg/{}", self.count));
        let (mut probe, pid) = hold_create(self.db, to.as_str()).await;
        let sent = tokio::spawn({
            let store = self.store.clone();
            async move { store.enqueue(OutgoingMessage::new(to, "T", json!(1))).await }
        });
        for _ in 0..10 {
            if !blocked_by(&mut probe, pid).await.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let before = self.under_way.replace((probe, sent));
        Self::end(before).await;
    }

    /// Goes on until `task` has ended, for at most 15 seconds.
    async fn until<T>(&mut self, task: tokio::task::JoinHandle<T>) -> T {
        let started = std::time::Instant::now();
        while !task.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(15), "the creates pass the registration or the removal");
            self.next().await;
        }
        task.await.unwrap()
    }

    async fn end(create: Option<(sqlx::PgConnection, tokio::task::JoinHandle<Result<EnqueueResult, StoreError>>)>) {
        let Some((mut probe, sent)) = create else { return };
        sqlx::raw_sql("ROLLBACK").execute(&mut probe).await.unwrap();
        assert!(matches!(sent.await.unwrap(), Ok(EnqueueResult::Enqueued(_))));
    }
}

/// `store` registers `pg` in `version`, in a task.
fn replace(store: &std::sync::Arc<PostgresStore>, version: u32) -> tokio::task::JoinHandle<RegisterResult> {
    let store = store.clone();
    tokio::spawn(async move { store.register(versioned(version)).await.unwrap() })
}

/// A new contract gets through while creates go on without a gap, and so does the removal of a type.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_contract_and_a_removal_get_through_while_creates_go_on_without_a_gap() {
    let db = test_db!("register_load");
    let operator = db.open().await;
    operator.register(versioned(1)).await.unwrap();
    let mut creates = Creates::start(&db).await;
    let replaced = creates.until(replace(&operator, 2)).await;
    assert!(matches!(replaced, RegisterResult::Replaced { .. }));
    let removing = tokio::spawn({
        let operator = operator.clone();
        async move { operator.remove_type(&type_name()).await.unwrap() }
    });
    assert_eq!(creates.until(removing).await, RemoveTypeResult::InUse);
    Creates::end(creates.under_way.take()).await;
    db.cleanup().await;
}

/// A create that takes several seconds, of the type or of another, holds up a new contract no longer than it lasts,
/// although the other creates go on without a gap.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_contract_gets_through_after_a_slow_create_while_creates_go_on_without_a_gap() {
    let db = test_db!("register_slow");
    let (store, operator) = (db.open().await, db.open().await);
    operator.register(versioned(1)).await.unwrap();
    operator.register(crate::tests::conformance::type_def(&other(), "test")).await.unwrap();
    let mut creates = Creates::start(&db).await;
    for (at, version) in [("pg/slow", 2), ("pg-other/slow", 3)] {
        let (mut probe, pid) = hold_create(&db, at).await;
        let slow = tokio::spawn({
            let store = store.clone();
            async move { store.create(&addr(at), json!({}), None).await }
        });
        wait_until_blocked(&mut probe, pid, 1).await;
        let replaced = replace(&operator, version);
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_millis(2500) {
            creates.next().await;
        }
        assert!(!replaced.is_finished(), "{at} is under way");
        sqlx::raw_sql("ROLLBACK").execute(&mut probe).await.unwrap();
        assert!(matches!(slow.await.unwrap(), Ok(CreateResult::Created)));
        assert!(matches!(creates.until(replaced).await, RegisterResult::Replaced { .. }));
    }
    Creates::end(creates.under_way.take()).await;
    db.cleanup().await;
}

/// A send that creates its actor before a replace takes the first state of the old contract, and one that waited for
/// the replace that of the new one, although it began before it.
#[tokio::test(flavor = "multi_thread")]
async fn an_actor_created_beside_a_replace_has_the_first_state_of_the_contract_that_is_registered() {
    let db = test_db!("register_state");
    let (store, operator) = (db.open().await, db.open().await);
    store.register(versioned(1)).await.unwrap();
    let send = |to: &str| {
        let (store, message) = (store.clone(), OutgoingMessage::new(addr(to), "T", json!(1)));
        tokio::spawn(async move { store.enqueue(message).await })
    };
    let (mut probe, pid) = hold_create(&db, "pg/before").await;
    let before = send("pg/before");
    let creating = wait_until_blocked(&mut probe, pid, 1).await[0];
    let asked = std::time::Instant::now();
    let replaced = replace(&operator, 2);
    let replacing = wait_until_blocked(&mut probe, creating, 1).await[0];
    let behind = send("pg/behind");
    wait_until_blocked(&mut probe, replacing, 1).await;
    let in_time = asked.elapsed() < Duration::from_millis(800); // after a second the replace lets the send pass
    sqlx::raw_sql("ROLLBACK").execute(&mut probe).await.unwrap();
    for sent in [before, behind] {
        assert!(matches!(sent.await.unwrap(), Ok(EnqueueResult::Enqueued(_))));
    }
    assert!(matches!(replaced.await.unwrap(), RegisterResult::Replaced { .. }));
    let state = async |at: &str| store.get(&addr(at)).await.unwrap().unwrap().state;
    assert_eq!(state("pg/before").await, json!({"v": 1}));
    if in_time {
        assert_eq!(state("pg/behind").await, json!({"v": 2}));
    }

    // The same under load: the contract of a new actor is never older than the last one that was registered before its
    // send began, nor newer than the last one whose registration had begun when the send ended.
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    let (begun, done) = (std::sync::Arc::new(AtomicU32::new(2)), std::sync::Arc::new(AtomicU32::new(2)));
    let senders: Vec<_> = (0..4)
        .map(|sender| {
            let (store, begun, done) = (store.clone(), begun.clone(), done.clone());
            tokio::spawn(async move {
                for n in 0.. {
                    let oldest = done.load(SeqCst);
                    if oldest == 30 {
                        break;
                    }
                    let to = addr(&format!("pg/{sender}-{n}"));
                    store.enqueue(OutgoingMessage::new(to.clone(), "T", json!(1))).await.unwrap();
                    let newest = begun.load(SeqCst);
                    let v = store.get(&to).await.unwrap().unwrap().state["v"].as_u64().unwrap() as u32;
                    assert!((oldest..=newest).contains(&v), "{to} has {v}, not within {oldest} to {newest}");
                }
            })
        })
        .collect();
    for version in 3..=30 {
        begun.store(version, SeqCst);
        assert!(matches!(operator.register(versioned(version)).await, Ok(RegisterResult::Replaced { .. })));
        done.store(version, SeqCst);
    }
    for sender in senders {
        sender.await.unwrap();
    }
    db.cleanup().await;
}

/// While a create hangs, of a node that froze in it, nodes that start with new contracts wait, and other creates keep
/// most of the time, however many nodes start.
#[tokio::test(flavor = "multi_thread")]
async fn creates_keep_most_of_the_time_while_new_contracts_wait_for_a_create_that_hangs() {
    let db = test_db!("register_hang");
    let (store, operator) = (db.open().await, db.open().await);
    store.register(versioned(1)).await.unwrap();
    store.register(crate::tests::conformance::type_def(&other(), "test")).await.unwrap();
    let (mut probe, pid) = hold_create(&db, "pg/hangs").await;
    let hanging = tokio::spawn({
        let store = store.clone();
        async move { store.create(&addr("pg/hangs"), json!({}), None).await }
    });
    let creating = wait_until_blocked(&mut probe, pid, 1).await[0];
    let replacing: Vec<_> = (2..=4).map(|version| replace(&operator, version)).collect();
    wait_until_blocked(&mut probe, creating, 1).await;
    let (started, mut held_up) = (std::time::Instant::now(), Duration::ZERO);
    for n in 0.. {
        if started.elapsed() > Duration::from_secs(9) {
            break;
        }
        for name in ["pg", "pg-other"] {
            let asked = std::time::Instant::now();
            let created = store.create(&addr(&format!("{name}/goes-on-{n}")), json!({}), None).await;
            assert!(matches!(created, Ok(CreateResult::Created)));
            if asked.elapsed() > Duration::from_millis(300) {
                held_up += asked.elapsed();
            }
        }
    }
    assert!(held_up < started.elapsed() / 2, "creates waited {held_up:?} of {:?}", started.elapsed());
    assert!(replacing.iter().all(|r| !r.is_finished()), "the hanging create holds the old contract");
    sqlx::raw_sql("ROLLBACK").execute(&mut probe).await.unwrap();
    assert!(matches!(hanging.await.unwrap(), Ok(CreateResult::Created)));
    for replaced in join_all(replacing).await {
        replaced.unwrap(); // or refused, after a higher version
    }
    assert!(operator.list_types().await.unwrap().contains(&versioned(4)));
    db.cleanup().await;
}

/// Of several registrations, also of other types, one at a time holds up the creates: only one waits for a create under
/// way, and the others wait for that one.
#[tokio::test(flavor = "multi_thread")]
async fn one_registration_at_a_time_waits_for_the_creates_under_way() {
    let db = test_db!("register_turns");
    let (store, operator) = (db.open().await, db.open().await);
    store.register(versioned(1)).await.unwrap();
    store.register(crate::tests::conformance::type_def(&other(), "test")).await.unwrap();
    let (mut probe, pid) = hold_create(&db, "pg/hangs").await;
    let hanging = tokio::spawn({
        let store = store.clone();
        async move { store.create(&addr("pg/hangs"), json!({}), None).await }
    });
    let creating = wait_until_blocked(&mut probe, pid, 1).await[0];
    let first = replace(&operator, 2);
    let waiting = wait_until_blocked(&mut probe, creating, 1).await;
    let mut newer = crate::tests::conformance::type_def(&other(), "newer");
    newer.version = 2;
    let second = tokio::spawn({
        let operator = operator.clone();
        async move { operator.register(newer).await.unwrap() }
    });
    wait_until_blocked(&mut probe, waiting[0], 1).await;
    assert_eq!(blocked_by(&mut probe, creating).await, waiting, "the second waits for the first alone");
    sqlx::raw_sql("ROLLBACK").execute(&mut probe).await.unwrap();
    assert!(matches!(hanging.await.unwrap(), Ok(CreateResult::Created)));
    for replaced in [first, second] {
        assert!(matches!(replaced.await.unwrap(), RegisterResult::Replaced { .. }));
    }
    db.cleanup().await;
}

/// A send to an actor that exists, a claim and a commit do not wait for the lock for which a registration queues, and
/// a registration that is refused does not ask for it.
#[tokio::test(flavor = "multi_thread")]
async fn turns_and_refused_contracts_do_not_wait_for_the_lock_of_a_new_contract() {
    let db = test_db!("register_locked");
    let store = db.open().await;
    store.register(versioned(2)).await.unwrap();
    let to = addr("pg/there");
    store.create(&to, json!({}), None).await.unwrap();
    let mut probe = db.connect().await;
    let lock = format!("BEGIN; LOCK TABLE \"{}\".actor_types IN EXCLUSIVE MODE", db.schema);
    sqlx::raw_sql(sqlx::AssertSqlSafe(lock)).execute(&mut probe).await.unwrap();
    timeout(Duration::from_secs(10), async {
        store.enqueue(OutgoingMessage::new(to.clone(), "T", json!(1))).await.unwrap();
        let hosted = crate::tests::hashed([type_name()], "v2");
        let node = NodeId::new("n").unwrap();
        let claim = store.claim_due(&hosted, &node, Duration::from_secs(60), 1).await.unwrap().remove(0);
        let commit = CommitRequest::new(to, claim.epoch, claim.message.id, TurnOutcome::Done);
        assert!(matches!(store.commit(commit).await.unwrap(), CommitResult::Committed { .. }));
        let mut other_contract = versioned(2);
        other_contract.contract_hash = "other".into();
        for refused in [versioned(1), other_contract] {
            assert!(matches!(store.register(refused).await.unwrap(), RegisterResult::Conflict { .. }));
        }
    })
    .await
    .expect("none of these waits for the lock");
    sqlx::raw_sql("ROLLBACK").execute(&mut probe).await.unwrap();
    db.cleanup().await;
}

/// Nodes that start at one moment with different contracts of a type that is new: each gets its answer, and the highest
/// version ends registered. Those that lose the insert wait for each other, which PostgreSQL ends and the store runs
/// again.
#[tokio::test(flavor = "multi_thread")]
async fn first_registrations_of_one_type_at_one_moment_all_get_an_answer() {
    let db = test_db!("register_new");
    let store = db.open().await;
    let (mut probe, pid) = {
        let mut probe = db.connect().await;
        // All four find no registration and then wait for this one, which never comes.
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "BEGIN; INSERT INTO \"{}\".actor_types (name, contract, contract_hash) VALUES ('pg', '{{}}', 'probe')",
            db.schema
        )))
        .execute(&mut probe)
        .await
        .unwrap();
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut probe).await.unwrap();
        (probe, pid)
    };
    let registering: Vec<_> = (1..=4)
        .map(|version| {
            let store = store.clone();
            tokio::spawn(async move { store.register(versioned(version)).await })
        })
        .collect();
    wait_until_blocked(&mut probe, pid, 4).await;
    sqlx::raw_sql("ROLLBACK").execute(&mut probe).await.unwrap();
    for registered in join_all(registering).await {
        registered.unwrap().unwrap();
    }
    assert_eq!(store.list_types().await.unwrap(), [versioned(4)]);
    db.cleanup().await;
}
