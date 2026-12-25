//! Data errors, fault injection inside a commit (S2), privileges, broken connections.

use super::common::{RoundTrips, eventually, open_store, test_db, url_as};
use super::connect::connect;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::str::FromStr;
use std::time::{Duration, Instant};

use crate::address::{ActorAddress, TypeName};
use crate::retry::{Backoff, RetryPolicy};
use crate::store::postgres::PostgresStore;
use crate::store::{
    ActorCreate, Backend, CommitRequest, CommitResult, EnqueueResult, MessageId, MessageStatus, NodeId, OutcomeStatus,
    OutgoingMessage, StateChange, StoreError, TurnOutcome,
};
use crate::tests::conformance::outcome_record;
use futures::FutureExt;
use serde_json::json;
use sqlx::pool::PoolConnection;
use sqlx::postgres::PgConnectOptions;
use sqlx::{AssertSqlSafe, Postgres};

fn type_name() -> TypeName {
    TypeName::parse("pgr").unwrap()
}

fn types() -> BTreeMap<TypeName, String> {
    crate::tests::hashed([type_name()], "test")
}

fn a() -> ActorAddress {
    ActorAddress::parse("pgr/a").unwrap()
}

fn node() -> NodeId {
    NodeId::new("n").unwrap()
}

const TTL: Duration = Duration::from_secs(30);

fn is_invalid<T: std::fmt::Debug>(result: Result<T, StoreError>) -> bool {
    matches!(result, Err(StoreError::Invalid(_)))
}

#[tokio::test(flavor = "multi_thread")]
async fn values_postgres_refuses_are_invalid_not_an_unavailable_store() {
    let db = test_db!("r");
    let store = db.open().await;
    store.register(crate::tests::conformance::type_def(a().type_name(), "test")).await.unwrap();
    store.create(&a(), serde_json::json!({}), None).await.unwrap();
    let nul = "a\u{0}b";
    assert!(is_invalid(store.enqueue(OutgoingMessage::new(a(), "T", json!(nul))).await), "NUL in a JSON string");
    let mut m = OutgoingMessage::new(a(), "T", json!(1));
    m.correlation_id = Some(nul.into());
    assert!(is_invalid(store.enqueue(m).await), "NUL in a text column");
    let mut m = OutgoingMessage::new(a(), "T", json!(1));
    m.id = MessageId::new(nul).unwrap();
    assert!(is_invalid(store.enqueue(m).await), "NUL in a key");
    let mut m = OutgoingMessage::new(a(), "T", json!(1));
    m.id = MessageId::new((0..600).map(|_| MessageId::random().to_string()).collect::<String>()).unwrap();
    assert!(is_invalid(store.enqueue(m).await), "an id too large for its index");
    assert!(store.pending(&a(), None, 100).await.unwrap().items.is_empty());

    // A commit with refused state applies nothing and keeps the lease, so it can be committed as failed.
    store.enqueue(OutgoingMessage::new(a(), "T", json!(1))).await.unwrap();
    let claim = store.claim_due(&types(), &node(), TTL, 1).await.unwrap().remove(0);
    let mut commit = CommitRequest::new(a(), claim.epoch, claim.message.id.clone(), TurnOutcome::Done);
    commit.state = StateChange::NewState(json!({"s": nul}));
    assert!(is_invalid(store.commit(commit).await));
    assert!(matches!(store.status(&claim.message.id).await.unwrap(), Some(MessageStatus::Running { .. })));
    let failed = CommitRequest::new(a(), claim.epoch, claim.message.id, TurnOutcome::Failed("state refused".into()));
    assert!(matches!(store.commit(failed).await.unwrap(), CommitResult::Committed { .. }));
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s2_a_commit_failing_half_way_applies_nothing() {
    let db = test_db!("r");
    let store = db.open().await;
    store.register(crate::tests::conformance::type_def(a().type_name(), "test")).await.unwrap();
    store.create(&a(), serde_json::json!({}), None).await.unwrap();
    let target = ActorAddress::parse("pgr/target").unwrap();
    store.register(crate::tests::conformance::type_def(target.type_name(), "test")).await.unwrap();
    store.create(&target, json!({}), None).await.unwrap();
    let EnqueueResult::Enqueued(m) = store.enqueue(OutgoingMessage::new(a(), "T", json!(0))).await.unwrap() else {
        panic!("enqueued")
    };
    let s = &db.schema;
    db.sql(&format!(
        "CREATE FUNCTION \"{s}\".poison() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected fault'; END $$"
    ))
    .await;
    db.sql(&format!(
        "CREATE TRIGGER poison BEFORE INSERT ON \"{s}\".messages FOR EACH ROW WHEN (NEW.type = 'Poison') \
         EXECUTE FUNCTION \"{s}\".poison()"
    ))
    .await;
    let claim = store.claim_due(&types(), &node(), TTL, 1).await.unwrap().remove(0);
    let child = ActorAddress::parse("pgr/child").unwrap();
    let mut commit = CommitRequest::new(a(), claim.epoch, claim.message.id, TurnOutcome::Done);
    commit.state = StateChange::NewState(json!(1));
    commit.creates = vec![ActorCreate {
        address: child.clone(),
        state: json!({}),
        child: false,
        pinned_to: None,
        labels: Default::default(),
    }];
    commit.sends = vec![
        OutgoingMessage::new(target.clone(), "Good", json!(1)),
        OutgoingMessage::new(target.clone(), "Poison", json!(2)),
    ];
    match store.commit(commit).await {
        Err(e @ StoreError::Unavailable(_)) => assert!(format!("{e:?}").contains("injected fault"), "{e:?}"),
        other => panic!("expected the injected fault, got {other:?}"),
    }
    assert!(outcome_record(&*store, &m.id).await.is_none(), "no outcome");
    assert!(
        matches!(store.status(&m.id).await.unwrap(), Some(MessageStatus::Running { .. })),
        "the lease is still held"
    );
    assert!(store.pending(&target, None, 100).await.unwrap().items.is_empty(), "no send");
    assert!(store.get(&child).await.unwrap().is_none(), "no create");
    assert_eq!(store.get(&a()).await.unwrap().unwrap().version, 0, "state untouched");
    db.cleanup().await;
}

/// Runs `block` with the URL of a user with rights on the rows and sequences the schema has now, and no others. Its
/// password is `dml`. The user is dropped again also when `block` panics: a role belongs to the whole server, not to
/// the schema of the test.
async fn as_dml_role<T>(db: &super::common::TestDb, block: impl AsyncFnOnce(String) -> T) -> T {
    let s = &db.schema;
    let role = format!("dml_{s}");
    db.sql(&format!("CREATE ROLE \"{role}\" LOGIN PASSWORD 'dml'")).await;
    let result = AssertUnwindSafe(async {
        db.sql(&format!("GRANT USAGE ON SCHEMA \"{s}\" TO \"{role}\"")).await;
        db.sql(&format!("GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA \"{s}\" TO \"{role}\"")).await;
        db.sql(&format!("GRANT USAGE, SELECT, UPDATE ON ALL SEQUENCES IN SCHEMA \"{s}\" TO \"{role}\"")).await;
        block(url_as(&db.url, &role, "dml")).await
    })
    .catch_unwind()
    .await;
    db.sql(&format!("DROP OWNED BY \"{role}\"")).await;
    db.sql(&format!("DROP ROLE \"{role}\"")).await;
    result.unwrap_or_else(|panic| resume_unwind(panic))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_can_start_as_a_user_without_create_privileges_once_the_schema_is_current() {
    let db = test_db!("r");
    db.open().await;
    db.close_stores().await;
    let result = as_dml_role(&db, async |url| {
        let store = open_store(&url, db.config()).await?;
        store.register(crate::tests::conformance::type_def(a().type_name(), "test")).await.unwrap();
        store.create(&a(), serde_json::json!({}), None).await?;
        let enqueued = store.enqueue(OutgoingMessage::new(a(), "T", json!(1))).await?;
        let claim = store.claim_due(&types(), &node(), TTL, 1).await?.remove(0);
        let committed = store.commit(CommitRequest::new(a(), claim.epoch, claim.message.id, TurnOutcome::Done)).await?;
        store.close().await;
        Ok::<_, StoreError>((enqueued, committed))
    })
    .await;
    let (enqueued, committed) = result.expect("a DML-only user can run the store");
    assert!(matches!(enqueued, EnqueueResult::Enqueued(_)));
    assert!(matches!(committed, CommitResult::Committed { .. }));
    db.cleanup().await;
}

/// Migration 18 needs no new grant: it adds columns and no table or sequence, so a user whose rights were given at schema
/// version 17 goes on, on a node of that version that still runs and on a new one.
#[tokio::test(flavor = "multi_thread")]
async fn a_user_granted_at_schema_version_17_creates_restarts_and_projects_at_18() {
    use crate::store::projection::{ProjectionRow, ReplaceResult};
    use crate::store::{Control, ControlEffect, CreateResult, postgres::schema};

    let db = test_db!("r");
    let s = &db.schema;
    schema::migrate_to(&mut db.connect().await, s, 17).await.unwrap();
    let old = ActorAddress::parse("pgr/old").unwrap();
    let result = as_dml_role(&db, async |url| {
        schema::migrate(&mut db.connect().await, s).await.unwrap();
        let store = open_store(&url, db.config()).await?;
        store.register(crate::tests::conformance::type_def(a().type_name(), "test")).await?;
        // The statement of a node of version 17, which does not name the new column.
        let insert = format!(
            "INSERT INTO \"{s}\".actors (address, type, state, created_at)
             VALUES ('{old}', 'pgr', '{{}}', clock_timestamp())"
        );
        let mut c = connect(&url).await.expect("the user can connect");
        sqlx::raw_sql(AssertSqlSafe(insert))
            .execute(&mut c)
            .await
            .map_err(|e| StoreError::unavailable(e.to_string()))?;
        let created = store.create(&a(), json!({}), None).await?;

        store.enqueue(OutgoingMessage::new(a(), "T", json!(1))).await?;
        let claim = store.claim_due(&types(), &node(), TTL, 1).await?.remove(0);
        let before = store.projection_source(&old).await?.expect("inserted").1;
        let mut restart = CommitRequest::new(a(), claim.epoch, claim.message.id, TurnOutcome::Done);
        restart.controls = vec![Control { effect: ControlEffect::Delete, actor: old.clone() }];
        restart.creates = vec![ActorCreate {
            address: old.clone(),
            state: json!({}),
            child: false,
            pinned_to: None,
            labels: Default::default(),
        }];
        let committed = store.commit(restart).await?;
        let after = store.projection_source(&old).await?.expect("restarted").1;
        let row = || vec![ProjectionRow { key: "k".into(), ord: 1, filters: Default::default(), row: json!({}) }];
        let late = store.replace_rows("pg.list", 1, &old, before, 0, row()).await?;
        let current = store.replace_rows("pg.list", 1, &old, after, 0, row()).await?;
        store.close().await;
        Ok::<_, StoreError>((created, before.id, after.id, committed, late, current))
    })
    .await;
    let (created, before, after, committed, late, current) = result.expect("the old grants are enough");
    assert_eq!(created, CreateResult::Created);
    assert!(0 < before && before < after, "{before}, {after}");
    assert!(matches!(committed, CommitResult::Committed { .. }));
    assert_eq!((late, current), (ReplaceResult::Stale, ReplaceResult::Replaced));
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_retry_policy_this_version_cannot_decode_reads_as_no_policy_and_does_not_break_claims() {
    let db = test_db!("r");
    let store = db.open().await;
    store.register(crate::tests::conformance::type_def(a().type_name(), "test")).await.unwrap();
    store.create(&a(), serde_json::json!({}), None).await.unwrap();
    let mut m = OutgoingMessage::new(a(), "T", json!(1));
    m.retry = Some(RetryPolicy::new(3, Backoff::fixed(Duration::from_secs(1)).unwrap()).unwrap());
    let EnqueueResult::Enqueued(bad) = store.enqueue(m).await.unwrap() else { panic!("enqueued") };
    db.sql(&format!(
        r#"UPDATE "{}".messages SET retry_policy = '{{"maxAttempts":3,"backoff":{{"kind":"jittered","delay":"PT1S"}}}}' WHERE id = '{}'"#,
        db.schema, bad.id
    ))
    .await;
    assert!(store.pending(&a(), None, 100).await.unwrap().items[0].retry.is_none());
    match store.status(&bad.id).await.unwrap() {
        Some(MessageStatus::Pending(message)) => assert!(message.retry.is_none()),
        other => panic!("expected pending, got {other:?}"),
    }
    let claim = store.claim_due(&types(), &node(), TTL, 1).await.unwrap().remove(0);
    assert_eq!(claim.message.id, bad.id);
    assert!(claim.message.retry.is_none());
    let committed =
        store.commit(CommitRequest::new(a(), claim.epoch, bad.id.clone(), TurnOutcome::Done)).await.unwrap();
    assert!(matches!(committed, CommitResult::Committed { .. }));
    let outcome = outcome_record(&*store, &bad.id).await.unwrap();
    assert_eq!(outcome.status, OutcomeStatus::Done);
    assert!(outcome.envelope.retry.is_none());
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transaction_past_the_socket_timeout_fails_as_unavailable_and_the_store_recovers() {
    let db = test_db!("r");
    let config = crate::store::postgres::PostgresOptions { socket_timeout: Duration::from_millis(500), ..db.config() };
    let store = db.open_with(config).await;
    store.register(crate::tests::conformance::type_def(a().type_name(), "test")).await.unwrap();
    store.create(&a(), serde_json::json!({}), None).await.unwrap();
    // Hold the instance's row lock from another connection: the enqueue waits for it beyond the timeout.
    let mut blocker = db.connect().await;
    sqlx::raw_sql(AssertSqlSafe(format!(
        "BEGIN; SELECT 1 FROM \"{}\".actors WHERE address = '{}' FOR UPDATE",
        db.schema,
        a()
    )))
    .execute(&mut blocker)
    .await
    .unwrap();
    match store.enqueue(OutgoingMessage::new(a(), "T", json!(1))).await {
        Err(e @ StoreError::Unavailable(_)) => assert!(e.to_string().contains("socket timeout"), "{e}"),
        other => panic!("expected a timeout, got {other:?}"),
    }
    sqlx::raw_sql("ROLLBACK").execute(&mut blocker).await.unwrap();
    assert!(matches!(store.enqueue(OutgoingMessage::new(a(), "T", json!(2))).await, Ok(EnqueueResult::Enqueued(_))));
    assert_eq!(store.pending(&a(), None, 100).await.unwrap().items.len(), 1, "the timed-out enqueue applied nothing");
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_test_connects_again_after_a_broken_answer_and_not_after_a_wrong_password() {
    let db = test_db!("r");
    let trips = RoundTrips::to(&db.url).await;

    trips.break_next(1);
    let mut c = connect(&trips.url).await.expect("the second try connects");
    let one: i32 = sqlx::query_scalar("SELECT 1").fetch_one(&mut c).await.unwrap();
    assert_eq!(one, 1);

    let before = trips.connections();
    let error = connect(&url_as(&trips.url, "cicada", "wrong")).await.expect_err("the password is wrong");
    assert_eq!(error.as_database_error().and_then(|e| e.code()).as_deref(), Some("28P01"), "{error}");
    assert_eq!(trips.connections() - before, 1, "one try");
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_test_opens_its_store_after_a_broken_answer() {
    let mut db = test_db!("r");
    let trips = RoundTrips::to(&db.url).await;
    db.url = trips.url.clone();
    // Two, because the pool fills itself next to the store's first connection: one of them could take a single one.
    trips.break_next(2);
    let store = db.open().await;
    assert!(store.get(&a()).await.expect("the store answers").is_none());
    db.cleanup().await;
}

/// A broken answer to a new connection is an unavailable store, which a host at its start, a node and a client try again:
/// both while the store opens and when its pool needs another connection later.
#[tokio::test(flavor = "multi_thread")]
async fn a_broken_answer_to_a_connection_is_an_unavailable_store_that_works_when_tried_again() {
    let broken = |e: &StoreError| match e {
        StoreError::Unavailable(source) => {
            matches!(source.downcast_ref::<sqlx::Error>(), Some(sqlx::Error::Protocol(_)))
        }
        _ => false,
    };
    let db = test_db!("r");
    let trips = RoundTrips::to(&db.url).await;

    trips.break_next(usize::MAX);
    let error = PostgresStore::connect(&trips.url, db.config()).await.expect_err("no connection works");
    assert!(broken(&error), "{error:?}");
    trips.break_next(0);
    let store = PostgresStore::connect(&trips.url, db.config()).await.expect("the store opens");

    let held = hold_connections(&store).await;
    trips.break_next(usize::MAX);
    let error = store.get(&a()).await.expect_err("no connection works");
    assert!(broken(&error), "{error:?}");
    trips.break_next(0);
    assert!(store.get(&a()).await.expect("the store answers again").is_none());

    drop(held);
    store.close().await;
    db.cleanup().await;
}

/// Takes every connection that the pool of `store` has, so that the next call opens a new one. Waits first for one that
/// the pool still opens by itself, which could else take the place of the call's.
async fn hold_connections(store: &PostgresStore) -> Vec<PoolConnection<Postgres>> {
    let pool = store.pool();
    eventually(Duration::from_secs(10), "an idle pool", || async { pool.num_idle() == pool.size() as usize }).await;
    let held: Vec<_> = std::iter::from_fn(|| pool.try_acquire()).collect();
    assert!((1..pool.options().get_max_connections() as usize).contains(&held.len()), "room for a new connection");
    held
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_connects_again_after_a_broken_answer_to_a_later_connection() {
    let db = test_db!("r");
    let trips = RoundTrips::to(&db.url).await;
    let store = open_store(&trips.url, db.config()).await.expect("the store opens");
    let held = hold_connections(&store).await;

    let before = trips.connections();
    trips.break_next(1);
    assert!(store.get(&a()).await.expect("the second connection answers").is_none());
    assert_eq!(trips.connections() - before, 2, "the broken connection and the good one");

    drop(held);
    store.close().await;
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_whose_every_connection_is_broken_ends_as_unavailable_in_bounded_time() {
    let db = test_db!("r");
    let trips = RoundTrips::to(&db.url).await;
    let store = open_store(&trips.url, db.config()).await.expect("the store opens");
    let held = hold_connections(&store).await;

    let before = trips.connections();
    trips.break_next(usize::MAX);
    let started = Instant::now();
    let error = store.get(&a()).await.expect_err("no connection works");
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert!(matches!(error, StoreError::Unavailable(_)), "{error:?}");
    assert!((2..=10).contains(&(trips.connections() - before)), "a few tries: {}", trips.connections() - before);

    drop(held);
    store.close().await;
    db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_does_not_connect_again_after_a_wrong_password_or_a_missing_database() {
    let db = test_db!("r");
    let trips = RoundTrips::to(&db.url).await;
    let store = open_store(&trips.url, db.config()).await.expect("the store opens");
    let held = hold_connections(&store).await;

    let options = PgConnectOptions::from_str(&trips.url).expect("a PostgreSQL URL");
    for (options, state) in
        [(options.clone().password("wrong"), "28P01"), (options.database("cicada_no_such_database"), "3D000")]
    {
        store.pool().set_connect_options(options);
        let before = trips.connections();
        let error = match store.get(&a()).await {
            Err(StoreError::Unavailable(source)) => source.downcast::<sqlx::Error>().expect("an error of sqlx"),
            other => panic!("expected an unavailable store, got {other:?}"),
        };
        assert_eq!(error.as_database_error().and_then(|e| e.code()).as_deref(), Some(state), "{error}");
        assert_eq!(trips.connections() - before, 1, "one try");
    }

    drop(held);
    store.close().await;
    db.cleanup().await;
}
