//! The list of container jobs and one job over HTTP (ADR 0132), on virtual time with `TestActors`: `GET /containers`
//! with each filter, its order and its pages, over jobs of two types that the node runs and one that it knows only by
//! its contract, as a worker over HTTP registers it; `GET /containers/{type}/{key}` with where the log is; and the
//! projection behind the list.
#![cfg(feature = "http")]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use cicada::actor::contract_of;
use cicada::api::containers::ContainerSummaryView;
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::projection::{Projection, ProjectionChange};
use cicada::runtime::{CreateActorResult, RegisterContractResult};
use cicada::store::NodeId;
use cicada::time::{Timestamp, format_instant};
use cicada::{CreateOptions, TypeName};
use cicada_containers::{
    CONTAINER_VERSION, Container, ContainerActor, ContainerJob, ContainerJobs, ContainerMsg, ContainerRoutes,
    ContainerRuntime, ContainerSettings, ContainerSpec, ContainerState, ContainerStatus, CopyFile, ErrorKind,
    FakeRuntime, GenericJob, LogCursor, LogEnd, LogPage, MemoryOutputStore, Method, OutputError, OutputStore,
    PREFIX_LABEL, Run, StoredFile, StoredLine,
};
use cicada_test::{TestActors, UPDATE_CONTRACTS_ENV};
use futures::{FutureExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;

const SECOND: Duration = Duration::from_secs(1);
/// What every text of the request of a generic job holds; no answer of the routes may, but the reason of an end.
const SECRET: &str = "s3cret-token";
/// Its memory limit.
const MEMORY: u64 = 98_765_432_101;

/// A second job type: it runs the image it is given.
struct Build;

impl ContainerJob for Build {
    const TYPE: &'static str = "ci.build";
    type Request = Value;

    fn spec(&self, name: &str, request: &Value) -> Result<ContainerSpec, String> {
        Ok(ContainerSpec::new(name, request["image"].as_str().unwrap_or("alpine:3")))
    }
}

/// Where the ends go; no actor hosts it, so an end is `undelivered`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Nobody;

impl ActorRef for Nobody {
    const TYPE: &'static str = "test.nobody";
    type Message = Value;
}

fn settings(prefix: &str) -> ContainerSettings {
    ContainerSettings::new(prefix).unwrap()
}

/// A node with the list, the generic job (`job-`, with a store) and `ci.build` (`build-`, without), and its routes.
struct Node {
    test: TestActors,
    routes: Router,
    fake: FakeRuntime,
    store: MemoryOutputStore,
}

async fn node() -> Node {
    let mut generic = settings("job-");
    generic.remove_on_end = false;
    node_with(generic).await
}

async fn node_with(generic: ContainerSettings) -> Node {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let jobs = ContainerActor::generic(fake.clone(), generic).with_store(Arc::new(store.clone()));
    let builds = ContainerActor::new(Build, Arc::new(fake.clone()), settings("build-"));
    let routes = ContainerRoutes::new(fake.clone()).actor(&jobs).job::<Build>(&settings("build-"));
    let test =
        TestActors::builder().with(|node| node.host(jobs).host(builds).project(ContainerJobs)).build().await.unwrap();
    let routes = routes.build(test.system().clone()).into();
    Node { test, routes, fake, store }
}

/// A request with the secret in each of its fields.
fn secret_run() -> Run {
    let mut run = Run::image(format!("{SECRET}/image:1"));
    run = run.entrypoint([format!("/{SECRET}")]).cmd(["--token", SECRET]).env(SECRET.to_uppercase(), SECRET);
    (run.workdir, run.user) = (Some(format!("/work/{SECRET}")), Some(SECRET.to_owned()));
    (run.cpu_millis, run.memory_bytes) = (Some(43_211), Some(MEMORY));
    run.timeout = Some(7 * 3600 * SECOND);
    run
}

/// `cicada.container/<key>` with the request of [`secret_run`], created with `options`.
async fn generic(test: &TestActors, key: &str, options: CreateOptions) -> Container<GenericJob> {
    let job = Container::<GenericJob>::named(key);
    let state = serde_json::to_value(ContainerState::new(secret_run())).unwrap();
    create(test, &job.address().unwrap(), state, options).await;
    job
}

async fn create(test: &TestActors, job: &ActorAddress, state: Value, options: CreateOptions) {
    let created = test.system().create_actor_with(job, state, options).await;
    assert!(matches!(created, Ok(CreateActorResult::Created)), "{created:?}");
    test.run_until_idle().await;
}

async fn start<J: ContainerJob>(test: &TestActors, job: &Container<J>) {
    test.send(job, ContainerMsg::start(&Nobody, "Ended").unwrap()).await;
    test.run_until_idle().await;
}

/// The contract of a container job under another name, as a worker over HTTP registers it.
async fn register(test: &TestActors, name: &str) {
    register_with(test, name, contract_of::<ContainerActor<Build>>().unwrap().to_json()).await;
}

async fn register_with(test: &TestActors, name: &str, mut json: Value) {
    json["type"] = json!(name);
    let contract = Contract::from_json(&json).unwrap();
    let registered = test.system().register_contract(&contract).await.unwrap();
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
}

fn of(name: &str, key: &str) -> ActorAddress {
    ActorAddress::of(&TypeName::parse(name).unwrap(), key).unwrap()
}

/// Five jobs, one second apart, then a poll: `cicada.container/a`, which exits with 0; `cicada.container/b`, with 3;
/// `ci.build/c`, which runs on; `ci.build/d`, not started; `mac.build/e`, which a worker of a Mac runs.
/// Gives the creation of the first.
async fn jobs(node: &Node) -> Timestamp {
    let Node { test, fake, .. } = node;
    let created = test.now();
    for (key, team) in [("a", "core"), ("b", "web")] {
        let job = generic(test, key, CreateOptions::new().label("team", team)).await;
        start(test, &job).await;
        test.advance_time_by(SECOND).await;
    }
    let c = Container::<Build>::named("c");
    let build = || serde_json::to_value(ContainerState::new(json!({"image": "rust:1"}))).unwrap();
    create(test, &c.address().unwrap(), build(), CreateOptions::new().label("team", "web")).await;
    start(test, &c).await;
    test.advance_time_by(SECOND).await;
    create(test, &of("ci.build", "d"), build(), CreateOptions::new()).await;
    test.advance_time_by(SECOND).await;
    register(test, "mac.build").await;
    let mut state = build();
    (state["goal"], state["phase"], state["name"]) = (json!("run"), json!("started"), json!("mac-e"));
    state["startedAt"] = json!(format_instant(test.now()));
    create(test, &of("mac.build", "e"), state, CreateOptions::new().pinned_to(NodeId::new("mac-1").unwrap())).await;
    fake.set_logs("job-a", "hello\n");
    fake.exit_with("job-a", ContainerStatus::Exited { code: 0 });
    fake.exit_with("job-b", ContainerStatus::Exited { code: 3 });
    test.advance_time_by(2 * SECOND).await;
    created
}

/// The answer to `path`, which never has a part of the request of a job.
async fn get(routes: &Router, path: &str) -> (StatusCode, Value) {
    let (status, text) = text(routes, path).await;
    for part in [SECRET, &SECRET.to_uppercase(), "43211", &MEMORY.to_string(), "PT7H", "alpine:3"] {
        assert!(!text.contains(part), "{path}: {text}");
    }
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn text(routes: &Router, path: &str) -> (StatusCode, String) {
    let request = Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = routes.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// The answer to `path`, which is a page of the complete list.
async fn page(routes: &Router, path: &str) -> Value {
    let (status, body) = get(routes, path).await;
    assert_eq!((status, &body["complete"]), (StatusCode::OK, &json!(true)), "{path}: {body}");
    body
}

async fn job(routes: &Router, address: &str) -> Value {
    let (status, body) = get(routes, &format!("/containers/{address}")).await;
    assert_eq!(status, StatusCode::OK, "{address}: {body}");
    body
}

/// The jobs of a page.
fn found(page: &Value) -> Vec<&str> {
    page["items"].as_array().unwrap().iter().map(|job| job["address"].as_str().unwrap()).collect()
}

/// The query parameter that reads on after `cursor`, which is JSON as text.
fn after(cursor: &str) -> String {
    let encoded: String = cursor.bytes().map(|b| format!("%{b:02X}")).collect();
    format!("cursor={encoded}")
}

#[tokio::test(start_paused = true)]
async fn the_jobs_of_every_type_come_newest_first_without_their_request() {
    let node = node().await;
    let created = jobs(&node).await;
    let all = page(&node.routes, "/containers").await;
    assert_eq!(
        found(&all),
        ["mac.build/e", "ci.build/d", "ci.build/c", "cicada.container/b", "cicada.container/a"],
        "also of a type that only a worker hosts"
    );
    assert_eq!(all["next"], Value::Null);
    let at = |seconds: u64| json!(format_instant(created + Duration::from_secs(seconds)));
    let failed = &all["items"][3];
    assert_eq!(
        failed,
        &json!({
            "address": "cicada.container/b", "type": "cicada.container", "key": "b", "status": "failed",
            "name": "job-b", "code": 3, "createdAt": at(1), "startedAt": at(1), "endedAt": failed["endedAt"],
            "removed": false, "parent": null, "labels": {"team": "web"},
        })
    );
    assert!(failed["endedAt"].as_str() > failed["startedAt"].as_str(), "{failed}");
    let statuses: Vec<_> = all["items"].as_array().unwrap().iter().map(|job| job["status"].clone()).collect();
    assert_eq!(json!(statuses), json!(["running", "new", "running", "failed", "succeeded"]));
    let new = &all["items"][1];
    assert_eq!((&new["name"], &new["startedAt"]), (&json!("build-d"), &Value::Null), "the name it will have");

    // One job has the same fields, and more.
    for item in all["items"].as_array().unwrap() {
        let alone = job(&node.routes, item["address"].as_str().unwrap()).await;
        for (field, value) in item.as_object().unwrap() {
            assert_eq!(&alone[field], value, "{field} of {alone}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn each_filter_narrows_the_list() {
    let node = node().await;
    let created = jobs(&node).await;
    let at = |seconds: u64| format_instant(created + Duration::from_secs(seconds));
    let (a, b, c, d, e) = ("cicada.container/a", "cicada.container/b", "ci.build/c", "ci.build/d", "mac.build/e");
    let cases: [(String, &[&str]); 14] = [
        ("type=ci.build".into(), &[d, c]),
        ("type=ci.build&type=mac.build".into(), &[e, d, c]),
        ("type=mac.build".into(), &[e]),
        ("prefix=cicada.container/".into(), &[b, a]),
        ("prefix=cicada.container/b".into(), &[b]),
        ("prefix=ci.build/&type=mac.build".into(), &[]),
        ("label=team=web".into(), &[c, b]),
        ("label=team=web&type=ci.build".into(), &[c]),
        ("status=failed".into(), &[b]),
        ("status=succeeded&status=failed&order=asc".into(), &[a, b]),
        ("status=running".into(), &[e, c]),
        (format!("createdSince={}", at(3)), &[e, d]),
        (format!("createdUntil={}&order=asc", at(2)), &[a, b]),
        (format!("createdSince={}&createdUntil={}", at(1), at(2)), &[b]),
    ];
    for (query, jobs) in cases {
        assert_eq!(found(&page(&node.routes, &format!("/containers?{query}")).await), jobs, "{query}");
    }
    let names = "status must be one of new, starting, running, collecting, succeeded, failed, timedOut, stopped";
    for (query, detail) in [
        ("type=Build", "type:"),
        ("status=exited", names),
        ("label=team", "A label is name=value"),
        ("createdSince=today", "createdSince must be an ISO-8601 instant"),
        ("order=up", "order must be asc or desc"),
        ("limit=0", "limit must be a number in 1..1000"),
        ("cursor=nope", "Invalid cursor"),
    ] {
        let (status, body) = get(&node.routes, &format!("/containers?{query}")).await;
        assert_eq!((status, &body["type"]), (StatusCode::BAD_REQUEST, &json!("urn:cicada:problem:bad-request")));
        assert!(body["detail"].as_str().unwrap().contains(detail), "{query}: {body}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_pages_of_the_list_hold_each_job_once() {
    let node = node().await;
    jobs(&node).await;
    for query in ["", "order=asc&"] {
        let all = page(&node.routes, &format!("/containers?{query}")).await;
        let (mut path, mut read, mut sizes) = (format!("/containers?{query}limit=2"), Vec::new(), Vec::new());
        loop {
            let next = page(&node.routes, &path).await;
            sizes.push(next["items"].as_array().unwrap().len());
            read.extend(next["items"].as_array().unwrap().clone());
            let Some(cursor) = next["next"].as_str() else { break };
            path = format!("/containers?{query}limit=2&{}", after(cursor));
        }
        assert_eq!((json!(read), sizes), (all["items"].clone(), vec![2, 2, 1]), "{query}");
    }
}

#[tokio::test(start_paused = true)]
async fn one_job_has_its_end_and_what_is_wanted_of_it() {
    let node = node().await;
    jobs(&node).await;
    let ended = job(&node.routes, "cicada.container/b").await;
    assert_eq!(ended["goal"], "run");
    let end = &ended["end"];
    assert_eq!((&end["outcome"], &end["code"], &end["kind"]), (&json!("exited"), &json!(3), &Value::Null));
    assert_eq!(end["outputs"]["logCut"], json!(false), "{end}");
    assert!(ended["undelivered"].as_str().unwrap().contains("test.nobody"), "{ended}");
    let remote = job(&node.routes, "mac.build/e").await;
    assert_eq!((&remote["name"], &remote["pinnedTo"]), (&json!("mac-e"), &json!("mac-1")));
    assert_eq!(remote["log"], json!({"source": "none", "lines": 0, "bytes": 0, "cut": false}));

    for (path, problem, detail) in [
        ("cicada.container/x", "no-such-instance", "cicada.container/x"),
        ("ci.other/x", "no-such-type", "No registered type ci.other"),
    ] {
        let (status, body) = get(&node.routes, &format!("/containers/{path}")).await;
        assert_eq!((status, &body["type"]), (StatusCode::NOT_FOUND, &json!(format!("urn:cicada:problem:{problem}"))));
        assert!(body["detail"].as_str().unwrap().contains(detail), "{body}");
    }
    let test = TestActors::builder().register::<PlainActor>().build().await.unwrap();
    let routes: Router = ContainerRoutes::new(FakeRuntime::new()).build(test.system().clone()).into();
    let (status, body) = get(&routes, "/containers/test.plain/x").await;
    assert_eq!((status, &body["detail"]), (StatusCode::NOT_FOUND, &json!("The type test.plain is no container job")));
    let (status, body) = get(&routes, "/containers").await;
    assert_eq!((status, &body["type"]), (StatusCode::NOT_FOUND, &json!("urn:cicada:problem:no-such-projection")));
    assert!(body["detail"].as_str().unwrap().contains(".project(cicada_containers::ContainerJobs)"), "{body}");
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Plain(String);

impl ActorRef for Plain {
    const TYPE: &'static str = "test.plain";
    type Message = PlainMsg;
}

/// It takes a `Start`, and is no container job.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum PlainMsg {
    Start,
}

#[derive(Default)]
struct PlainActor;

impl Actor for PlainActor {
    type Ref = Plain;
    type State = NoState;

    async fn handle(&self, _: &mut Turn<Self>, _: PlainMsg) -> HandlerResult {
        Ok(())
    }
}

/// Live while the container is there, then from the store, and without one the tail of the end.
#[tokio::test(start_paused = true)]
async fn the_view_says_where_this_node_reads_the_log() {
    let node = node_with(settings("job-")).await;
    let Node { test, routes, fake, .. } = &node;
    let log = async |address: &str| job(routes, address).await["log"].clone();
    let stored = generic(test, "a", CreateOptions::new()).await;
    assert_eq!(log("cicada.container/a").await["source"], "none", "nothing was made");
    start(test, &stored).await;
    let tail = Container::<Build>::named("a");
    create(test, &tail.address().unwrap(), json!({"request": {"image": "rust:1"}}), CreateOptions::new()).await;
    start(test, &tail).await;
    for name in ["job-a", "build-a"] {
        fake.set_logs(name, "hello\nthere\n");
    }
    assert_eq!(log("cicada.container/a").await, json!({"source": "container", "lines": 0, "bytes": 0, "cut": false}));
    fake.exit_with("job-a", ContainerStatus::Exited { code: 0 });
    fake.exit_with("build-a", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(log("cicada.container/a").await, json!({"source": "store", "lines": 2, "bytes": 10, "cut": false}));
    assert_eq!(log("ci.build/a").await, json!({"source": "tail", "lines": 0, "bytes": 0, "cut": false}));
    assert_eq!(job(routes, "ci.build/a").await["removed"], true);

    // The same key again: what the store has is of the job before.
    test.system().delete_actor(&stored.address().unwrap()).await.unwrap();
    generic(test, "a", CreateOptions::new()).await;
    assert_eq!(log("cicada.container/a").await, json!({"source": "none", "lines": 0, "bytes": 0, "cut": false}));
}

/// Another job's container and stored log have the name: they are not shown as this job's.
#[tokio::test(start_paused = true)]
async fn the_log_of_another_job_under_the_same_name_is_not_this_jobs() {
    let node = node().await;
    let Node { test, routes, fake, store } = &node;
    let mut stranger = ContainerSpec::new("job-a", "alpine:3");
    stranger.labels.insert(PREFIX_LABEL.into(), "other-".into());
    fake.create(&stranger).await.unwrap();
    fake.start("job-a").await.unwrap();
    fake.set_logs("job-a", "theirs\n");
    store.append_logs("job-a", None, &fake.logs_since("job-a", None, 10).await.unwrap()).await.unwrap();
    let a = generic(test, "a", CreateOptions::new()).await;
    start(test, &a).await;
    let view = job(routes, "cicada.container/a").await;
    assert_eq!((&view["status"], &view["end"]["kind"]), (&json!("failed"), &json!("notStarted")));
    assert_eq!(view["log"], json!({"source": "none", "lines": 0, "bytes": 0, "cut": false}));
}

/// A new, a running and an ended job with the secret in every field of the request: [`get`] finds it in no answer of
/// the list, the view and the rows of the projection.
#[tokio::test(start_paused = true)]
async fn no_answer_has_a_part_of_the_request() {
    let node = node().await;
    let Node { test, routes, fake, .. } = &node;
    generic(test, "new", CreateOptions::new()).await;
    for key in ["running", "ended"] {
        start(test, &generic(test, key, CreateOptions::new()).await).await;
    }
    fake.exit_with("job-ended", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(4 * SECOND).await;
    let state = test.state_json(&Container::<GenericJob>::named("ended")).await.unwrap().to_string();
    assert!(state.contains(SECRET) && state.contains(&MEMORY.to_string()), "it is in the state: {state}");
    let listed = page(routes, "/containers").await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 3);
    for (key, status) in [("new", "new"), ("running", "running"), ("ended", "succeeded")] {
        assert_eq!(job(routes, &format!("cicada.container/{key}")).await["status"], status);
    }
    let api = cicada_axum::actor_api(test.system().clone());
    let (status, rows) = get(&api, "/projections/cicada.container-jobs").await;
    assert_eq!((status, rows["items"].as_array().map(Vec::len)), (StatusCode::OK, Some(3)), "{rows}");
}

/// The reason of an end is the text of the job's `spec` or of the runtime, which can quote the request: here the image
/// that the node does not run. The list has no reason.
#[tokio::test(start_paused = true)]
async fn the_reason_of_a_refused_job_can_quote_its_request() {
    let fake = FakeRuntime::new();
    let jobs = ContainerActor::generic(fake.clone(), settings("job-")).images(["alpine:3"]).unwrap();
    let routes = ContainerRoutes::new(fake).actor(&jobs);
    let test = TestActors::builder().with(|node| node.host(jobs).project(ContainerJobs)).build().await.unwrap();
    let routes: Router = routes.build(test.system().clone()).into();
    start(&test, &generic(&test, "a", CreateOptions::new()).await).await;
    assert_eq!(page(&routes, "/containers").await["items"][0]["status"], "failed");
    let (_, view) = text(&routes, "/containers/cicada.container/a").await;
    let view: Value = serde_json::from_str(&view).unwrap();
    let image = format!("{SECRET}/image:1");
    assert!(view["end"]["reason"].as_str().unwrap().contains(&image), "{view}");
    let mut rest = view;
    rest["end"]["reason"] = Value::Null;
    assert!(!rest.to_string().contains(SECRET), "only the reason: {rest}");
}

/// The container `name`, as the actor of `job-` makes it, running and with a log of two lines.
async fn made(fake: &FakeRuntime, name: &str) {
    let mut spec = ContainerSpec::new(name, "alpine:3");
    spec.labels.insert(PREFIX_LABEL.into(), "job-".into());
    fake.create(&spec).await.unwrap();
    fake.start(name).await.unwrap();
    fake.set_logs(name, "hello\nthere\n");
}

/// The container was started and the commit of that step was lost, so the actor does not know: it is new until the
/// `Stop` finds the container, and has no `startedAt`. Its log is shown all the same.
#[tokio::test(start_paused = true)]
async fn the_log_of_a_container_whose_start_was_not_saved_is_shown() {
    for (remove, source) in [(false, "container"), (true, "store")] {
        let mut settings = settings("job-");
        settings.remove_on_end = remove;
        let node = node_with(settings).await;
        let Node { test, routes, fake, .. } = &node;
        made(fake, "job-a").await;
        let a = generic(test, "a", CreateOptions::new()).await;
        assert_eq!(job(routes, "cicada.container/a").await["log"]["source"], "none", "nothing was asked of it");
        test.send(&a, ContainerMsg::Stop).await;
        test.advance_time_by(4 * SECOND).await;
        let view = job(routes, "cicada.container/a").await;
        assert_eq!(
            (&view["status"], &view["code"], &view["removed"]),
            (&json!("stopped"), &json!(143), &json!(remove))
        );
        assert_eq!((&view["name"], &view["startedAt"]), (&json!("job-a"), &Value::Null));
        assert_eq!(view["log"], json!({"source": source, "lines": 2, "bytes": 10, "cut": false}));
    }
}

/// The runtime failed until the actor gave up, before it knew of the start: the container that runs on is shown, and
/// what the store has under the name is not, as an older job of the same key can have left it.
#[tokio::test(start_paused = true)]
async fn a_job_that_was_given_up_before_its_start_shows_only_its_container() {
    let node = node().await;
    let Node { test, routes, fake, store } = &node;
    made(fake, "job-a").await;
    store.append_logs("job-a", None, &fake.logs_since("job-a", None, 10).await.unwrap()).await.unwrap();
    fake.fail_always(Method::Inspect, ErrorKind::Other);
    start(test, &generic(test, "a", CreateOptions::new()).await).await;
    test.advance_time_by(600 * SECOND).await;
    fake.clear_failures();
    let view = job(routes, "cicada.container/a").await;
    assert_eq!((&view["end"]["kind"], &view["startedAt"]), (&json!("runtimeErrors"), &Value::Null), "{view}");
    assert_eq!(view["log"], json!({"source": "container", "lines": 0, "bytes": 0, "cut": false}));
    fake.remove("job-a").await.unwrap();
    assert_eq!(job(routes, "cicada.container/a").await["log"]["source"], "none");
}

/// Jobs that never ran, as versions before 0.42.0 saved them, without a name, and those before 0.21.0 without a kind,
/// and as this version does, on a key that an older job used: neither the runtime nor the store is asked, and nothing of the older job is shown.
#[tokio::test(start_paused = true)]
async fn a_job_that_never_ran_shows_nothing_of_an_older_job_of_its_key() {
    let node = node().await;
    let Node { test, routes, fake, store } = &node;
    let ends = [
        ("a", json!({"outcome": "failed", "kind": "notStarted", "code": null, "reason": "no such image", "logs": ""})),
        ("b", json!({"outcome": "stopped", "code": null, "reason": "stopped; no container was found", "logs": ""})),
        ("c", json!({"outcome": "failed", "code": null, "reason": "no such image", "logs": ""})),
    ];
    for (key, end) in ends {
        let name = format!("job-{key}");
        made(fake, &name).await;
        store.append_logs(&name, None, &fake.logs_since(&name, None, 10).await.unwrap()).await.unwrap();
        for saved_name in [None, Some(&name)] {
            let state = json!({"request": {"image": "alpine:3"}, "goal": "stop", "phase": "ended", "end": end,
                "name": saved_name});
            let address = of("cicada.container", key);
            create(test, &address, state, CreateOptions::new()).await;
            let asked = fake.calls().len();
            let view = job(routes, address.as_str()).await;
            assert_eq!(view["name"], json!(name));
            assert_eq!(view["log"], json!({"source": "none", "lines": 0, "bytes": 0, "cut": false}), "{view}");
            assert_eq!(fake.calls().len(), asked, "the runtime was not asked");
            test.system().delete_actor(&address).await.unwrap();
        }
    }
}

/// A job that 0.41.0 started has no `startedAt`, and its deadline says that it ran: what is stored is its own log.
#[tokio::test(start_paused = true)]
async fn the_deadline_of_a_job_of_the_version_before_says_that_it_ran() {
    let node = node().await;
    let Node { test, routes, fake, store } = &node;
    made(fake, "job-a").await;
    store.append_logs("job-a", None, &fake.logs_since("job-a", None, 10).await.unwrap()).await.unwrap();
    fake.remove("job-a").await.unwrap();
    let address = of("cicada.container", "a");
    for end in [
        json!({"outcome": "failed", "kind": "runtimeErrors", "code": null, "reason": "the runtime failed", "logs": ""}),
        json!({"outcome": "stopped", "code": null, "reason": "stopped; no container was found", "logs": ""}),
        json!({"outcome": "failed", "code": null, "reason": "the container went missing", "logs": ""}),
    ] {
        for (deadline, source) in [(json!("2026-01-01T02:00:00Z"), "store"), (Value::Null, "none")] {
            let state = json!({"request": {"image": "alpine:3"}, "goal": "stop", "phase": "ended", "end": end,
                "deadline": deadline});
            create(test, &address, state, CreateOptions::new()).await;
            let view = job(routes, "cicada.container/a").await;
            assert_eq!((&view["startedAt"], &view["log"]["source"]), (&Value::Null, &json!(source)), "{view}");
            test.system().delete_actor(&address).await.unwrap();
        }
    }
}

/// A job that ran, whose container was gone when it was stopped, ends like one that never ran. Its start is saved, so
/// the log that an archiver stored is shown.
#[tokio::test(start_paused = true)]
async fn a_job_that_ran_and_lost_its_container_before_the_stop_shows_its_stored_log() {
    let node = node().await;
    let Node { test, routes, fake, store } = &node;
    let a = generic(test, "a", CreateOptions::new()).await;
    start(test, &a).await;
    fake.set_logs("job-a", "hello\n");
    store.append_logs("job-a", None, &fake.logs_since("job-a", None, 10).await.unwrap()).await.unwrap();
    fake.remove("job-a").await.unwrap();
    test.send(&a, ContainerMsg::Stop).await;
    test.run_until_idle().await;
    let view = job(routes, "cicada.container/a").await;
    assert_eq!((&view["status"], &view["code"]), (&json!("stopped"), &Value::Null));
    assert_eq!(view["log"], json!({"source": "store", "lines": 1, "bytes": 5, "cut": false}));
}

/// A store whose `log_end` never answers.
struct Hanging;

#[async_trait]
impl OutputStore for Hanging {
    async fn log_end(&self, _: &str) -> Result<LogEnd, OutputError> {
        std::future::pending().await
    }

    async fn append_logs(&self, _: &str, _: Option<&LogCursor>, _: &LogPage) -> Result<u64, OutputError> {
        unreachable!()
    }

    async fn read_logs(&self, _: &str, _: u64, _: u32) -> Result<Vec<StoredLine>, OutputError> {
        unreachable!()
    }

    async fn put_file(&self, _: &str, _: &CopyFile) -> Result<(), OutputError> {
        unreachable!()
    }

    async fn files(&self, _: &str) -> Result<Vec<StoredFile>, OutputError> {
        unreachable!()
    }

    async fn read_file(&self, _: &str, _: &str) -> Result<Option<CopyFile>, OutputError> {
        unreachable!()
    }

    async fn remove(&self, _: &str) -> Result<(), OutputError> {
        unreachable!()
    }
}

#[tokio::test(start_paused = true)]
async fn a_runtime_that_fails_and_a_store_that_hangs_do_not_hold_up_the_answer() {
    let node = node().await;
    jobs(&node).await;
    let broken = FakeRuntime::new();
    broken.fail_always(Method::Inspect, ErrorKind::Other);
    broken.fail_always(Method::List, ErrorKind::Other);
    let routes = ContainerRoutes::new(broken).outputs(Arc::new(Hanging)).job::<GenericJob>(&settings("job-"));
    let routes: Router = routes.build(node.test.system().clone()).into();
    let asked = tokio::time::Instant::now();
    let view = job(&routes, "cicada.container/a").await;
    assert_eq!(asked.elapsed(), 2 * SECOND);
    assert_eq!((&view["status"], &view["log"]["source"]), (&json!("succeeded"), &json!("tail")));
}

/// A job that 0.41 saved: no name and no times. The name is that of its type's settings, when the host named the type.
#[tokio::test(start_paused = true)]
async fn a_job_saved_by_the_version_before_has_no_times_and_is_listed() {
    let node = node().await;
    let Node { test, routes, .. } = &node;
    register(test, "mac.build").await;
    let end = json!({"outcome": "exited", "code": 0, "reason": "exited with code 0", "logs": "done\n"});
    let saved = json!({"request": {"image": "alpine:3"}, "goal": "run", "phase": "removed", "end": end});
    for (name, expected) in [("cicada.container", json!("job-old")), ("mac.build", Value::Null)] {
        create(test, &of(name, "old"), saved.clone(), CreateOptions::new()).await;
        let listed = page(routes, &format!("/containers?type={name}")).await["items"][0].clone();
        let alone = job(routes, &format!("{name}/old")).await;
        for view in [&listed, &alone] {
            assert_eq!((&view["status"], &view["removed"]), (&json!("succeeded"), &json!(true)));
            assert_eq!((&view["startedAt"], &view["endedAt"]), (&Value::Null, &Value::Null));
            assert_eq!(view["name"], expected);
        }
        assert_eq!(alone["log"]["source"], "tail");
    }
}

/// The name is saved at the first step, so it stays when the host changes the prefix of the type.
#[tokio::test(start_paused = true)]
async fn the_name_of_a_job_stays_when_the_prefix_changes() {
    let node = node().await;
    jobs(&node).await;
    let changed = ContainerRoutes::new(node.fake.clone()).job::<GenericJob>(&settings("task-"));
    let routes: Router = changed.build(node.test.system().clone()).into();
    let view = job(&routes, "cicada.container/a").await;
    assert_eq!((&view["name"], &view["log"]["source"]), (&json!("job-a"), &json!("container")));
}

/// Each poll of a running container is a turn that saves the next poll, and none of that is in the row.
#[tokio::test(start_paused = true)]
async fn the_polls_of_a_running_container_write_no_row_and_send_no_hint() {
    let node = node().await;
    let Node { test, fake, .. } = &node;
    let a = generic(test, "a", CreateOptions::new()).await;
    start(test, &a).await;
    let mut changes = test.system().projection(ContainerJobs::NAME).unwrap().changes();
    assert_eq!(changes.next().await, Some(ProjectionChange::Resync));
    let address = a.address().unwrap();
    let version = async || test.system().get_actor(&address).await.unwrap().unwrap().version;
    let before = version().await;
    test.advance_time_by(20 * SECOND).await;
    assert!(version().await >= before + 9, "it was polled");
    assert_eq!(changes.next().now_or_never(), None, "no hint, and so no row: the runner sends one for each write");

    fake.exit_with("job-a", ContainerStatus::Exited { code: 0 });
    test.advance_time_by(4 * SECOND).await;
    let hint = changes.next().now_or_never().flatten();
    assert!(matches!(&hint, Some(ProjectionChange::Changed { source, .. }) if *source == address), "{hint:?}");
}

/// An actor whose type only looks like a container job's has no row, and does not hold up the list.
#[tokio::test(start_paused = true)]
async fn a_state_that_is_no_jobs_has_no_row() {
    let node = node().await;
    let Node { test, routes, .. } = &node;
    let mut contract = contract_of::<ContainerActor<Build>>().unwrap().to_json();
    contract["state"] = json!({"type": "object", "properties": {"request": {}, "phase": {}}});
    register_with(test, "looks-like-one", contract).await;
    create(test, &of("looks-like-one", "x"), json!({"request": 1, "phase": "full"}), CreateOptions::new()).await;
    generic(test, "a", CreateOptions::new()).await;
    assert_eq!(found(&page(routes, "/containers").await), ["cicada.container/a"]);
}

/// Nodes of two releases with one `VERSION` write over each other's rows, and the older one gives a job that it cannot
/// decode no row: so a new version of the actor's contract needs a new version of the list.
#[test]
fn the_version_of_the_list_rises_with_the_version_of_the_container_actor() {
    assert_eq!(
        (CONTAINER_VERSION, ContainerJobs::VERSION),
        (2, 1),
        "CONTAINER_VERSION changed: raise ContainerJobs::VERSION too, then write both numbers here. \
         ContainerJobs::VERSION alone may rise, for a change of the row"
    );
    assert!(ContainerJobs.sources().is_empty());
}

/// `value` without its descriptions, the doc comments of a schema.
fn without_descriptions(value: &Value) -> Value {
    match value {
        Value::Object(o) => {
            let kept = o.iter().filter(|(k, v)| k.as_str() != "description" || !v.is_string());
            Value::Object(kept.map(|(k, v)| (k.clone(), without_descriptions(v))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(without_descriptions).collect()),
        other => other.clone(),
    }
}

/// The row is pinned with its version, so that a change of it, which is also one of the API's view, without a raise of
/// `VERSION` fails: also with the update variable, which leaves the file as it was.
#[test]
fn the_row_of_the_list_matches_its_snapshot_at_its_version() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contracts/cicada.container-jobs.json");
    let row = without_descriptions(&cicada::schema::root_schema::<ContainerSummaryView>());
    let current = json!({"name": ContainerJobs::NAME, "version": ContainerJobs::VERSION, "row": row});
    let recorded: Option<Value> = std::fs::read_to_string(&file).ok().map(|text| serde_json::from_str(&text).unwrap());
    if recorded.as_ref() == Some(&current) {
        return;
    }
    let same_version = recorded.is_some_and(|old| old["version"] == current["version"]);
    assert!(!same_version, "The row of {} changed: raise ContainerJobs::VERSION", ContainerJobs::NAME);
    let update = std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|v| v == "true");
    assert!(update, "The row differs from {}: rewrite it with {UPDATE_CONTRACTS_ENV}=true", file.display());
    std::fs::write(&file, serde_json::to_string_pretty(&current).unwrap() + "\n").unwrap();
}
