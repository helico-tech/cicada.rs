//! The list of flow runs over HTTP (ADR 0128), on virtual time with `TestActors`: `GET /flows` with each filter, its
//! order and its pages, `GET /flows/stats` and `GET /flows/types`, over runs of three flows, one of which the node knows only
//! by its contract, as a worker in TypeScript registers it. The projection behind it is tested in `flow_runs.rs`.
#![cfg(feature = "http")]

use std::collections::BTreeMap;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::projection::{Projection, ProjectionState, Rows, SourceActor};
use cicada::runtime::{ActorApi, CreateActorResult, RegisterContractResult};
use cicada::time::{Timestamp, format_instant};
use cicada::{CreateOptions, TypeName};
use cicada_actors::{Flow, FlowActor, FlowOutcome, FlowRun, FlowRuns, Step, Target, flow_routes};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;

const SECOND: Duration = Duration::from_secs(1);

/// What a run of `flows.import` does: starts the child `mail` with the label `team=core` and waits for it, when given;
/// sleeps `sleep` seconds; then fails for good when `fail`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
struct Job {
    mail: Option<String>,
    sleep: u64,
    fail: bool,
}

struct Import;

impl Flow for Import {
    const TYPE: &'static str = "flows.import";
    type Input = Job;
    type Output = String;

    async fn run(&self, step: &mut Step, job: Job) -> Result<String, HandlerError> {
        if let Some(key) = &job.mail {
            let initial = FlowRun::<Mail>::initial(1_000);
            let run = FlowRun::<Mail>::named(key);
            let request = step.request_flow::<Mail>("ask", Target::child(&run, &initial).label("team", "core")).await?;
            let _: FlowOutcome<()> = step.wait("mail", &request).await?;
        }
        if job.sleep > 0 {
            step.sleep("nap", Duration::from_secs(job.sleep)).await?;
        }
        if job.fail { Err(HandlerError::permanent("no such file")) } else { Ok("imported".into()) }
    }
}

/// Sleeps the seconds it is given.
struct Mail;

impl Flow for Mail {
    const TYPE: &'static str = "flows.mail";
    type Input = u64;
    type Output = ();

    async fn run(&self, step: &mut Step, seconds: u64) -> HandlerResult {
        step.sleep("rest", Duration::from_secs(seconds)).await
    }
}

/// The contract of a flow of another language: only what makes it one, with an input that refers to a definition.
fn contract(name: &str) -> Contract {
    let messages = BTreeMap::from([("Continue".to_owned(), json!({"type": "object"}))]);
    let state = json!({
        "type": "object",
        "properties": {
            "input": {"type": "object", "properties": {"user": {"$ref": "#/$defs/User"}}, "required": ["user"]},
            "journal": {"type": "array", "items": {"$ref": "#/$defs/JournalEntry"}},
        },
        "required": ["input"],
        "$defs": {"User": {"type": "string", "minLength": 1}, "JournalEntry": {"type": "object"}},
    });
    Contract::new(TypeName::parse(name).unwrap(), state, messages)
}

async fn register(test: &TestActors, contract: Contract) {
    let registered = test.system().register_contract(&contract).await.unwrap();
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
}

/// Creates an actor of the registered type `name` with `state` and the label `team=web`.
async fn create(test: &TestActors, name: &str, key: &str, state: Value) {
    let run = ActorAddress::of(&TypeName::parse(name).unwrap(), key).unwrap();
    let options = CreateOptions::new().label("team", "web");
    let created = test.system().create_actor_with(&run, state, options).await;
    assert!(matches!(created, Ok(CreateActorResult::Created)), "{created:?}");
}

async fn import(test: &TestActors, key: &str, job: Job) {
    let api: &dyn ActorApi = test.system();
    assert!(FlowRun::<Import>::named(key).start(api, job).await.unwrap().created());
    test.run_until_idle().await;
}

/// A node with the list and the first two flows, and its flow routes.
async fn node() -> (TestActors, Router) {
    let test = TestActors::builder()
        .with(|node| node.host(FlowActor::new(Import)).host(FlowActor::new(Mail)).project(FlowRuns))
        .build()
        .await
        .unwrap();
    let routes = flow_routes(test.system().clone()).into();
    (test, routes)
}

/// The runs, one second apart: `flows.import/a` with its child `flows.mail/m`, both running; `flows.import/b`, failed;
/// `flows.import/c`, which ended a minute after its start; `flows.onboarding/u`, whose flow is only registered. Gives
/// the start of the first.
async fn runs(test: &TestActors) -> Timestamp {
    let started = test.now();
    import(test, "a", Job { mail: Some("m".into()), ..Job::default() }).await;
    test.advance_time_by(SECOND).await;
    import(test, "b", Job { fail: true, ..Job::default() }).await;
    test.advance_time_by(SECOND).await;
    import(test, "c", Job { sleep: 60, ..Job::default() }).await;
    test.advance_time_by(SECOND).await;
    register(test, contract("flows.onboarding")).await;
    create(test, "flows.onboarding", "u", json!({"input": {"user": "ada"}})).await;
    test.advance_time_by(Duration::from_secs(60)).await;
    started
}

async fn get(routes: &Router, path: &str) -> (StatusCode, Value) {
    let request = Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = routes.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// The answer to `path`, which is a page of the complete list.
async fn page(routes: &Router, path: &str) -> Value {
    let (status, body) = get(routes, path).await;
    assert_eq!((status, &body["complete"]), (StatusCode::OK, &json!(true)), "{path}: {body}");
    body
}

/// The runs of a page.
fn found(page: &Value) -> Vec<&str> {
    page["items"].as_array().unwrap().iter().map(|run| run["run"].as_str().unwrap()).collect()
}

/// The query parameter that reads on after `cursor`, which is JSON as text.
fn after(cursor: &str) -> String {
    let encoded: String = cursor.bytes().map(|b| format!("%{b:02X}")).collect();
    format!("cursor={encoded}")
}

async fn refused(routes: &Router, path: &str, detail: &str) {
    let (status, body) = get(routes, path).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {body}");
    assert_eq!(body["type"], "urn:cicada:problem:bad-request");
    assert!(body["detail"].as_str().unwrap().contains(detail), "{path}: {body}");
}

#[tokio::test(start_paused = true)]
async fn the_runs_of_every_flow_come_newest_first_without_their_output() {
    let (test, routes) = node().await;
    let started = runs(&test).await;
    let all = page(&routes, "/flows").await;
    assert_eq!(
        found(&all),
        ["flows.onboarding/u", "flows.import/c", "flows.import/b", "flows.mail/m", "flows.import/a"]
    );
    assert_eq!(all["next"], Value::Null);
    let at = |seconds: u64| json!(format_instant(started + Duration::from_secs(seconds)));
    assert_eq!(
        all["items"][3],
        json!({
            "run": "flows.mail/m", "type": "flows.mail", "key": "m", "status": "running", "failure": null,
            "waiting": null, "startedAt": at(0), "endedAt": null, "retries": 0, "labels": {"team": "core"},
            "parent": "flows.import/a", "paused": false, "nextTurnAt": at(1_000), "turnRunning": false, "failures": 0,
            "lastError": null, "stuck": null,
        })
    );
    let failed = &all["items"][2];
    assert_eq!((&failed["status"], &failed["endedAt"]), (&json!("failed"), &at(1)));
    assert!(failed["failure"].as_str().unwrap().contains("no such file"), "{failed}");
    assert_eq!((&all["items"][4]["waiting"], &all["items"][4]["stuck"]), (&json!("mail"), &Value::Null));
    assert_eq!(all["items"][0]["stuck"]["reason"], "notStarted", "it was only created");
    let done = &all["items"][1];
    assert_eq!((&done["status"], &done["endedAt"], done.get("output")), (&json!("done"), &at(62), None));

    // The run alone is the same view, with its output.
    let (_, mut alone) = get(&routes, "/flows/flows.import/c").await;
    assert_eq!(alone.as_object_mut().unwrap().remove("output"), Some(json!("imported")));
    assert_eq!(&alone, done);
}

#[tokio::test(start_paused = true)]
async fn each_filter_narrows_the_list() {
    let (test, routes) = node().await;
    let started = runs(&test).await;
    let at = |seconds: u64| format_instant(started + Duration::from_secs(seconds));
    let cases: [(String, &[&str]); 19] = [
        ("type=flows.mail".into(), &["flows.mail/m"]),
        ("type=flows.mail&type=flows.onboarding".into(), &["flows.onboarding/u", "flows.mail/m"]),
        ("prefix=flows.import/".into(), &["flows.import/c", "flows.import/b", "flows.import/a"]),
        ("prefix=flows.import/b".into(), &["flows.import/b"]),
        ("prefix=flows.m".into(), &["flows.mail/m"]),
        ("prefix=flows.mail/&type=flows.import".into(), &[]),
        ("label=team=core".into(), &["flows.mail/m"]),
        ("label=team=web".into(), &["flows.onboarding/u"]),
        ("parent=flows.import/a".into(), &["flows.mail/m"]),
        ("status=failed".into(), &["flows.import/b"]),
        ("status=failed&status=done&order=asc".into(), &["flows.import/b", "flows.import/c"]),
        (format!("startedSince={}", at(2)), &["flows.onboarding/u", "flows.import/c"]),
        (format!("startedUntil={}&order=asc", at(1)), &["flows.import/a", "flows.mail/m"]),
        (format!("startedSince={}&startedUntil={}", at(1), at(2)), &["flows.import/b"]),
        (format!("endedSince={}", at(2)), &["flows.import/c"]),
        (format!("endedSince={}&status=failed", at(1)), &["flows.import/b"]),
        (format!("endedUntil={}", at(3600)), &["flows.import/c", "flows.import/b"]),
        (format!("endedUntil={}", at(62)), &["flows.import/b"]),
        (format!("endedSince={}&endedUntil={}", at(62), at(62)), &[]),
    ];
    for (query, runs) in cases {
        assert_eq!(found(&page(&routes, &format!("/flows?{query}")).await), runs, "{query}");
    }
    refused(&routes, "/flows?type=Import", "type:").await;
    refused(&routes, "/flows?status=paused", "status must be one of running, cancelling, done, cancelled, failed")
        .await;
    refused(&routes, "/flows?parent=a", "parent:").await;
    refused(&routes, "/flows?label=team", "A label is name=value").await;
    refused(&routes, "/flows?startedSince=today", "startedSince must be an ISO-8601 instant").await;
    refused(&routes, "/flows?endedSince=today", "endedSince must be an ISO-8601 instant").await;
    refused(&routes, "/flows?endedUntil=today", "endedUntil must be an ISO-8601 instant").await;
    refused(&routes, "/flows?order=up", "order must be asc or desc").await;
    refused(&routes, "/flows?limit=0", "limit must be a number in 1..1000").await;
    refused(&routes, "/flows?cursor=nope", "Invalid cursor").await;
    refused(&routes, "/flows/stats?type=Import", "type:").await;
}

/// Also with `endedSince`, which stops inside a page of rows: `flows.import/c` and `b` have ended.
#[tokio::test(start_paused = true)]
async fn the_pages_of_the_list_hold_each_run_once() {
    let (test, routes) = node().await;
    let started = runs(&test).await;
    let since = format!("endedSince={}&", format_instant(started));
    for (query, sizes) in [("", &[2, 2, 1][..]), ("order=asc&", &[2, 2, 1]), (&since, &[2])] {
        let all = page(&routes, &format!("/flows?{query}")).await;
        let (mut path, mut read, mut lengths) = (format!("/flows?{query}limit=2"), Vec::new(), Vec::new());
        loop {
            let next = page(&routes, &path).await;
            read.extend(next["items"].as_array().unwrap().clone());
            lengths.push(next["items"].as_array().unwrap().len());
            let Some(cursor) = next["next"].as_str() else { break };
            path = format!("/flows?{query}limit=2&{}", after(cursor));
        }
        assert_eq!((json!(read), &lengths[..]), (all["items"].clone(), sizes), "{query}");
    }
    let first = page(&routes, &format!("/flows?{since}limit=1")).await;
    let second = page(&routes, &format!("/flows?{since}limit=1&{}", after(first["next"].as_str().unwrap()))).await;
    assert_eq!((found(&first), found(&second)), (vec!["flows.import/c"], vec!["flows.import/b"]));
}

#[tokio::test(start_paused = true)]
async fn the_counts_are_per_flow_and_status() {
    let (test, routes) = node().await;
    let started = runs(&test).await;
    let counts = |running: u64, done: u64, failed: u64| json!({"running": running, "cancelling": 0, "done": done, "cancelled": 0, "failed": failed});
    let stats = page(&routes, "/flows/stats").await;
    let types = json!([
        {"type": "flows.import", "counts": counts(1, 1, 1)},
        {"type": "flows.mail", "counts": counts(1, 0, 0)},
        {"type": "flows.onboarding", "counts": counts(1, 0, 0)},
    ]);
    assert_eq!(stats, json!({"total": counts(3, 1, 1), "types": types, "complete": true}));
    let since = format_instant(started + SECOND);
    for (query, total) in [
        ("type=flows.import".to_owned(), counts(1, 1, 1)),
        ("prefix=flows.import/a".to_owned(), counts(1, 0, 0)),
        ("label=team=core".to_owned(), counts(1, 0, 0)),
        (format!("startedSince={since}"), counts(1, 1, 1)),
        (format!("startedUntil={since}"), counts(2, 0, 0)),
        ("type=flows.other".to_owned(), counts(0, 0, 0)),
    ] {
        assert_eq!(page(&routes, &format!("/flows/stats?{query}")).await["total"], total, "{query}");
    }
}

/// A form to start a run needs the input alone, as a document of its own: the definitions it does not use are left out.
#[tokio::test(start_paused = true)]
async fn the_types_are_the_registered_flows_with_the_schema_of_their_input() {
    let (test, routes) = node().await;
    register(&test, contract("flows.onboarding")).await;
    let plain = Contract::new(
        TypeName::parse("plain").unwrap(),
        json!({"type": "object", "properties": {"input": {}}}),
        BTreeMap::from([("Continue".to_owned(), json!({"type": "object"}))]),
    );
    register(&test, plain).await;
    let (status, body) = get(&routes, "/flows/types").await;
    assert_eq!(status, StatusCode::OK);
    let names: Vec<&str> = body["items"].as_array().unwrap().iter().map(|t| t["type"].as_str().unwrap()).collect();
    assert_eq!(names, ["flows.import", "flows.mail", "flows.onboarding"]);
    assert_eq!(
        body["items"][2]["input"],
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": {"user": {"$ref": "#/$defs/User"}},
            "required": ["user"],
            "$defs": {"User": {"type": "string", "minLength": 1}},
        })
    );
}

/// An upgrade of a store that has a run with an entry of a later engine and an actor that only looks like a flow: they
/// have no row, and the new version completes with the runs of the others.
#[tokio::test(start_paused = true)]
async fn a_state_that_is_no_flow_runs_does_not_hold_up_the_list() {
    let old = release::<1>().await;
    register(&old, contract("flows.onboarding")).await;
    let journal = json!([{"kind": "later"}]);
    create(&old, "flows.onboarding", "odd", json!({"input": {"user": "bo"}, "journal": journal})).await;
    register(&old, contract("looks-like-one")).await;
    create(&old, "looks-like-one", "x", json!({"input": {"user": "cy"}, "status": "polling"})).await;

    let new = ActorSystem::builder(old.store().clone()).project(FlowRuns).build();
    let routes: Router = flow_routes(new.clone()).into();
    new.start().await.unwrap();
    // A failing actor keeps a version from completing however long it takes, so the wait has an end.
    tokio::time::sleep(60 * SECOND).await;
    let list = new.projection(FlowRuns::NAME).unwrap().status().await.unwrap();
    assert_eq!(
        (list.failing, list.served_version, list.state),
        (0, Some(FlowRuns::VERSION), ProjectionState::Complete)
    );
    let all = page(&routes, "/flows?order=asc").await;
    assert_eq!(all["complete"], true);
    assert_eq!(found(&all), ["flows.import/a", "flows.import/b", "flows.mail/m"]);
    let stats = page(&routes, "/flows/stats").await;
    assert_eq!((&stats["complete"], stats["types"].as_array().unwrap().len()), (&json!(true), 2), "{stats}");
    new.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_node_without_the_list_says_which_line_adds_it() {
    let test = TestActors::builder().register::<CounterActor>().build().await.unwrap();
    let routes: Router = flow_routes(test.system().clone()).into();
    for path in ["/flows", "/flows/stats"] {
        let (status, body) = get(&routes, path).await;
        assert_eq!((status, &body["type"]), (StatusCode::NOT_FOUND, &json!("urn:cicada:problem:no-such-projection")));
        assert!(body["detail"].as_str().unwrap().contains(".project(cicada_actors::FlowRuns)"), "{body}");
    }
    assert_eq!(get(&routes, "/flows/types").await, (StatusCode::OK, json!({"items": []})));
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Counter(String);

impl ActorRef for Counter {
    const TYPE: &'static str = "counter";
    type Message = CounterMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CounterMsg {
    Add,
}

#[derive(Default)]
struct CounterActor;

impl Actor for CounterActor {
    type Ref = Counter;
    type State = NoState;

    async fn handle(&self, _: &mut Turn<Self>, _: CounterMsg) -> HandlerResult {
        Ok(())
    }
}

/// The list as another release of the crate kept it, at `VERSION`.
struct Release<const VERSION: u32>;

impl<const V: u32> Projection for Release<V> {
    const NAME: &'static str = FlowRuns::NAME;
    const VERSION: u32 = V;
    const FILTERS: &'static [&'static str] = &["type"];
    type Row = Value;

    fn sources(&self) -> &[&str] {
        &["flows.import", "flows.mail"]
    }

    async fn rows(&self, run: &SourceActor) -> Result<Rows<Value>, HandlerError> {
        Ok(Rows::new().row("run", run.created_at.timestamp_millis(), json!({"type": run.address.type_name()})))
    }
}

/// A node of another release, whose list of three runs is complete at `V`.
async fn release<const V: u32>() -> TestActors {
    let test = TestActors::builder()
        .with(|node| node.host(FlowActor::new(Import)).host(FlowActor::new(Mail)).project(Release::<V>))
        .build()
        .await
        .unwrap();
    import(&test, "a", Job { mail: Some("m".into()), ..Job::default() }).await;
    import(&test, "b", Job::default()).await;
    test
}

/// After an upgrade: the rows of version 1 are not read, and the list says that runs are missing until version 2 is
/// built.
#[tokio::test(start_paused = true)]
async fn while_the_new_version_is_built_the_list_says_it_is_not_complete() {
    let old = release::<1>().await;
    let rows = old.system().rows::<Release<1>>().limit(1).page().await.unwrap();
    assert!(rows.complete && rows.next.is_some());

    let new = ActorSystem::builder(old.store().clone()).project(FlowRuns).build();
    let routes: Router = flow_routes(new.clone()).into();
    assert_eq!(get(&routes, "/flows").await, (StatusCode::OK, json!({"items": [], "next": null, "complete": false})));
    let none = json!({"running": 0, "cancelling": 0, "done": 0, "cancelled": 0, "failed": 0});
    let empty = json!({"total": none, "types": [], "complete": false});
    assert_eq!(get(&routes, "/flows/stats").await, (StatusCode::OK, empty));
    let (status, body) = get(&routes, &format!("/flows?{}", after(&rows.next.unwrap().0))).await;
    assert_eq!(
        (status, &body["type"]),
        (StatusCode::CONFLICT, &json!("urn:cicada:problem:projection-version-changed"))
    );

    new.start().await.unwrap();
    while get(&routes, "/flows").await.1["complete"] != json!(true) {
        tokio::time::sleep(SECOND).await;
    }
    assert_eq!(found(&page(&routes, "/flows?order=asc").await), ["flows.import/a", "flows.import/b", "flows.mail/m"]);
    new.stop().await;
}

/// A node that is left behind by an upgrade cannot read the list of the newer ones, and says so.
#[tokio::test(start_paused = true)]
async fn a_node_whose_version_of_the_list_is_replaced_says_so() {
    let newer = release::<3>().await;
    let left = ActorSystem::builder(newer.store().clone()).project(FlowRuns).build();
    let routes: Router = flow_routes(left).into();
    for path in ["/flows", "/flows/stats"] {
        let (status, body) = get(&routes, path).await;
        assert_eq!(
            (status, &body["type"]),
            (StatusCode::CONFLICT, &json!("urn:cicada:problem:projection-version-removed"))
        );
        assert!(body["detail"].as_str().unwrap().contains("upgrade this node"), "{body}");
    }
}
