//! The log of a container job over HTTP (ADR 0138), on virtual time with `TestActors` and `FakeRuntime`: one page at a
//! time and as Server-Sent Events, from the container, from the store, and across a change from one to the other.
#![cfg(feature = "http")]

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use cicada::CreateOptions;
use cicada::prelude::*;
use cicada::runtime::CreateActorResult;
use cicada::store::NodeId;
use cicada_containers::{
    Container, ContainerActor, ContainerJobs, ContainerMsg, ContainerRoutes, ContainerRuntime, ContainerSettings,
    ContainerState, ContainerStatus, ErrorKind, FakeRuntime, GenericJob, LogLine, LogPage, LogStream,
    MemoryOutputStore, Method, OutputStore, Run,
};
use cicada_test::TestActors;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tower::ServiceExt;

const SECOND: Duration = Duration::from_secs(1);
/// The log of the job `a`.
const LOG: &str = "/containers/cicada.container/a/log";

/// Where the ends go; no actor hosts it, so an end is `undelivered`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Nobody;

impl ActorRef for Nobody {
    const TYPE: &'static str = "test.nobody";
    type Message = Value;
}

/// A node that runs the generic job (`job-`), with its routes, and the routes of a node on another host, which shares
/// the store but has no container.
struct Node {
    test: TestActors,
    here: Router,
    elsewhere: Router,
    fake: FakeRuntime,
    store: MemoryOutputStore,
}

async fn node() -> Node {
    let settings = ContainerSettings::new("job-").unwrap();
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let jobs = ContainerActor::generic(fake.clone(), settings.clone()).with_store(Arc::new(store.clone()));
    let here = ContainerRoutes::new(fake.clone()).actor(&jobs);
    let elsewhere =
        ContainerRoutes::new(FakeRuntime::new()).outputs(Arc::new(store.clone())).job::<GenericJob>(&settings);
    let test = TestActors::builder().with(|node| node.host(jobs).project(ContainerJobs)).build().await.unwrap();
    let here = here.build(test.system().clone()).into();
    let elsewhere = elsewhere.build(test.system().clone()).into();
    Node { test, here, elsewhere, fake, store }
}

impl Node {
    /// A node whose job `a` runs in the container `job-a`.
    async fn running() -> Node {
        let node = node().await;
        node.create("a", CreateOptions::new()).await;
        node.send("a", ContainerMsg::start(&Nobody, "Ended").unwrap()).await;
        assert_eq!(node.fake.inspect("job-a").await.unwrap(), ContainerStatus::Running);
        node
    }

    async fn create(&self, key: &str, options: CreateOptions) {
        let job = Container::<GenericJob>::named(key).address().unwrap();
        let state = serde_json::to_value(ContainerState::new(Run::image("alpine:3"))).unwrap();
        let created = self.test.system().create_actor_with(&job, state, options).await.unwrap();
        assert_eq!(created, CreateActorResult::Created);
        self.test.run_until_idle().await;
    }

    async fn send(&self, key: &str, message: ContainerMsg) {
        self.test.send(&Container::<GenericJob>::named(key), message).await;
        self.test.run_until_idle().await;
    }

    /// The container writes `text` in `second`.
    fn write(&self, second: i64, text: &str) {
        let time = cicada::time::from_micros(second * 1_000_000);
        self.fake.push_log("job-a", LogLine::new(time, LogStream::Out, text));
    }

    /// Stores up to `lines` further lines of the container, as an archiver does; the log is then cut when `cut`.
    async fn archive(&self, lines: u32, cut: bool) {
        let end = self.store.log_end("job-a").await.unwrap();
        let mut page = self.fake.logs_since("job-a", end.read_from(), lines).await.unwrap();
        page.cut = cut;
        self.store.append_logs("job-a", end.cursor.as_ref(), &page).await.unwrap();
    }

    /// Ends the container with `code`, and gives the actor the time to see it, keep its log and remove it.
    async fn exit(&self, code: i64) {
        self.fake.exit_with("job-a", ContainerStatus::Exited { code });
        self.test.advance_time_by(5 * SECOND).await;
        assert_eq!(self.fake.inspect("job-a").await.unwrap(), ContainerStatus::Missing);
    }
}

async fn get(routes: &Router, path: &str) -> (StatusCode, Value) {
    let response = routes.clone().oneshot(Request::builder().uri(path).body(Body::empty()).unwrap()).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/// The answer to `path`, which is a page of a log.
async fn page(routes: &Router, path: &str) -> Value {
    let (status, body) = get(routes, path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body
}

fn texts(page: &Value) -> Vec<&str> {
    page["items"].as_array().unwrap().iter().map(|line| line["text"].as_str().unwrap()).collect()
}

/// Everything of a page but its lines.
fn rest(mut page: Value) -> Value {
    page.as_object_mut().unwrap().remove("items");
    page
}

/// A reader of the stream of a log, in a task of its own.
struct Viewer {
    events: mpsc::UnboundedReceiver<(String, Option<String>, Value)>,
    /// The texts of the lines so far.
    lines: Vec<String>,
    /// The last `id`.
    last: Option<String>,
    /// The other events.
    others: Vec<(String, Value)>,
    /// Whether the body ended.
    closed: bool,
}

impl Viewer {
    async fn open(routes: &Router, path: &str) -> Viewer {
        Viewer::request(routes, Request::builder().uri(path).body(Body::empty()).unwrap()).await
    }

    /// One that connects again after the last line of `last`.
    async fn after(routes: &Router, path: &str, last: &str) -> Viewer {
        let request = Request::builder().uri(path).header("Last-Event-ID", last);
        Viewer::request(routes, request.body(Body::empty()).unwrap()).await
    }

    async fn request(routes: &Router, request: Request<Body>) -> Viewer {
        let response = routes.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        let mut body = response.into_body().into_data_stream();
        let (sender, events) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(frame) = body.next().await {
                let frame = String::from_utf8(frame.unwrap().to_vec()).unwrap();
                let field = |name: &str| {
                    let mut fields = frame.lines().filter_map(|line| line.split_once(": "));
                    fields.find(|(field, _)| *field == name).map(|(_, value)| value.to_owned())
                };
                let Some(kind) = field("event") else { continue }; // a keep-alive
                let data = serde_json::from_str(&field("data").unwrap()).unwrap();
                if sender.send((kind, field("id"), data)).is_err() {
                    return;
                }
            }
        });
        Viewer { events, lines: Vec::new(), last: None, others: Vec::new(), closed: false }
    }

    /// Reads what came so far, after letting the other tasks run without moving time, and gives every line.
    async fn seen(&mut self) -> &[String] {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        loop {
            match self.events.try_recv() {
                Ok((kind, id, data)) => {
                    assert_eq!(id.as_deref(), data["position"].as_str(), "the id is the position");
                    self.last = id.or(self.last.take());
                    if kind == "line" {
                        self.lines.push(data["text"].as_str().unwrap().to_owned());
                    } else {
                        self.others.push((kind, data));
                    }
                }
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    self.closed = true;
                    break;
                }
            }
        }
        &self.lines
    }

    /// The sources so far, and the data of the `end` or `failed`.
    fn sources(&self) -> Vec<&str> {
        let sources = self.others.iter().filter(|(kind, _)| kind == "source");
        sources.map(|(_, data)| data["source"].as_str().unwrap()).collect()
    }

    fn end(&self) -> Option<(&str, &Value)> {
        self.others.last().filter(|(kind, _)| kind != "source").map(|(kind, data)| (kind.as_str(), data))
    }
}

/// Five lines stored with the cursor `100:2`, two more only in the container: one second from before the change, and
/// one after it. Every position that either node gives leads on every node to the next line and no other.
#[tokio::test(start_paused = true)]
async fn every_position_goes_on_with_the_next_line_on_every_node() {
    let node = Node::running().await;
    let log = [(98, "one"), (99, "two"), (99, "three"), (100, "four"), (100, "five"), (100, "six"), (101, "seven")];
    for (second, text) in log {
        node.write(second, text);
    }
    node.archive(5, false).await;
    assert_eq!(node.store.log_end("job-a").await.unwrap().cursor.unwrap().to_string(), "100:2");

    let whole = page(&node.here, LOG).await;
    assert_eq!(texts(&whole), log.map(|(_, text)| text));
    assert_eq!(
        whole["items"][4],
        json!({"text": "five", "stream": "out", "time": "1970-01-01T00:01:40Z", "position": "5.100:2"})
    );
    assert_eq!(
        rest(whole.clone()),
        json!({"next": null, "position": "7.100:4", "source": "container", "cut": false, "ended": false})
    );
    let stored = page(&node.elsewhere, LOG).await;
    assert_eq!(texts(&stored), log[..5].iter().map(|(_, text)| *text).collect::<Vec<_>>());
    assert_eq!(
        rest(stored.clone()),
        json!({"next": null, "position": "5.100:2", "source": "store", "cut": false, "ended": false})
    );
    let mut live = Viewer::open(&node.here, &format!("{LOG}/stream?tail=6")).await;
    assert_eq!(live.seen().await, &log[1..].iter().map(|(_, text)| *text).collect::<Vec<_>>()[..]);
    positions_hold(&log, 5).await;
}

/// Docker keeps stdout and stderr apart, so a line can come after one of a later second. The same holds for such logs:
/// the one of the review, others of all shapes, and more lines in a second than a page reads again.
#[tokio::test(start_paused = true)]
async fn every_position_holds_when_times_go_back() {
    let review = [(100, "a"), (101, "b"), (100, "late"), (101, "c"), (101, "d")];
    for stored in [0, 1, 3, 4] {
        positions_hold(&review, stored).await;
    }
    let names: Vec<String> = (0..12).map(|n| n.to_string()).collect();
    let mut random = 7u64;
    for _ in 0..10 {
        let mut next = |below: u64| {
            random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (random >> 33) % below
        };
        let (mut before, mut second) = (100, 100);
        let mut log = Vec::new();
        for name in &names {
            match next(4) {
                0 if !log.is_empty() => (before, second) = (second, second + 1 + next(3) as i64),
                1 if !log.is_empty() => {
                    log.push((before, name.as_str()));
                    continue;
                }
                _ => {}
            }
            log.push((second, name.as_str()));
        }
        // An archiver goes on from the second of its last line: the store loses a line that is stamped before it.
        let whole = |stored: &usize| log[*stored..].iter().all(|line| *stored == 0 || line.0 >= log[*stored - 1].0);
        let stored: Vec<usize> = (0..log.len()).filter(whole).collect();
        positions_hold(&log, stored[next(stored.len() as u64) as usize]).await;
    }
}

/// More lines in a second than a page reads again, with a late one among them.
#[tokio::test(start_paused = true)]
async fn a_busy_second_is_read_page_by_page() {
    let node = Node::running().await;
    for n in 0..2500 {
        node.write(if n < 10 || n == 1200 { 99 } else { 100 + n / 2400 }, &n.to_string());
    }
    let mut cursor = String::from("0.");
    let mut read = 0;
    loop {
        let page = page(&node.here, &format!("{LOG}?cursor={cursor}&limit=700")).await;
        for (line, n) in page["items"].as_array().unwrap().iter().zip(read..) {
            assert_eq!(line["text"], n.to_string());
            if n % 97 == 0 || n % 700 > 697 {
                let after = line["position"].as_str().unwrap();
                let next = self::page(&node.here, &format!("{LOG}?cursor={after}&limit=2")).await;
                assert_eq!(texts(&next), [(n + 1).to_string(), (n + 2).to_string()], "after {n} at {after}");
            }
        }
        read += texts(&page).len();
        let Some(next) = page["next"].as_str() else { break };
        cursor = next.to_owned();
    }
    assert_eq!(read, 2500);
}

/// Every position that either node gives for `log`, in a whole read, in pages, in a tail and in a stream, leads on
/// every node to the next line and no other: while the store has the first `stored` lines, and once it has them all.
async fn positions_hold(log: &[(i64, &str)], stored: usize) {
    let node = Node::running().await;
    log.iter().for_each(|(second, text)| node.write(*second, text));
    if stored > 0 {
        node.archive(stored as u32, false).await;
    }
    let all: Vec<&str> = log.iter().map(|(_, text)| *text).collect();
    // The number of lines up to each position, and the position.
    let mut positions: Vec<(usize, String)> = Vec::new();
    let mut take = |read: &Value, from: usize, lines: usize| {
        assert_eq!(texts(read), all[from..lines.max(from)], "{log:?}");
        let items = read["items"].as_array().unwrap();
        positions.extend(items.iter().zip(from + 1..).map(|(line, n)| (n, line["position"].as_str().unwrap().into())));
    };
    take(&page(&node.here, LOG).await, 0, log.len());
    take(&page(&node.elsewhere, LOG).await, 0, stored);
    for lines in 1..=log.len() {
        take(&page(&node.here, &format!("{LOG}?tail={lines}")).await, log.len() - lines, log.len());
    }
    for limit in 1..=3 {
        let (mut cursor, mut from) = (String::from("0."), 0);
        while from < log.len() {
            let read = page(&node.here, &format!("{LOG}?cursor={cursor}&limit={limit}")).await;
            let lines = texts(&read).len();
            take(&read, from, from + lines);
            from += lines;
            cursor = read["position"].as_str().unwrap().to_owned();
        }
    }
    for from in [0, log.len() / 2] {
        let mut stream = Viewer::open(&node.here, &format!("{LOG}/stream?tail={}", log.len() - from)).await;
        assert_eq!(stream.seen().await, &all[from..], "{log:?}");
        positions.push((log.len(), stream.last.unwrap()));
    }

    for stored in [stored, log.len()] {
        for (after, position) in &positions {
            for (routes, lines) in [(&node.here, log.len()), (&node.elsewhere, stored)] {
                let expected = &all[*after.min(&lines)..lines];
                let read = page(routes, &format!("{LOG}?cursor={position}")).await;
                assert_eq!(texts(&read), expected, "{log:?} after line {after} at {position}, {stored} stored");
                assert_eq!(read["cut"], false, "{position}: {read}");
                // The same two lines at a time.
                let mut cursor = position.clone();
                let mut paged = Vec::new();
                loop {
                    let read = page(routes, &format!("{LOG}?cursor={cursor}&limit=2")).await;
                    paged.extend(texts(&read).into_iter().map(str::to_owned));
                    let Some(next) = read["next"].as_str() else { break };
                    cursor = next.to_owned();
                }
                assert_eq!(paged, expected, "{log:?} in pages after line {after} at {position}, {stored} stored");
            }
        }
        if stored < log.len() {
            node.archive(1000, false).await;
        }
    }
}

/// Two stdout lines and one of stderr that is stamped in an earlier second: Docker keeps the two streams apart, so
/// times go back, and only the count of the cursor tells the lines apart.
#[tokio::test(start_paused = true)]
async fn a_line_stamped_earlier_than_the_one_before_it_is_not_lost() {
    let node = Node::running().await;
    for (second, text) in [(100, "a"), (101, "b"), (100, "late"), (101, "c")] {
        node.write(second, text);
    }
    node.archive(1, false).await;
    assert_eq!(texts(&page(&node.here, LOG).await), ["a", "b", "late", "c"]);
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream")).await;
    assert_eq!(viewer.seen().await, ["a", "b", "late", "c"]);
    node.archive(10, false).await;
    assert_eq!(texts(&page(&node.elsewhere, &format!("{LOG}?cursor=2.")).await), ["late", "c"]);
}

/// A stream over the whole life of a job: before its start, live from its container, and to its end from the store,
/// which has it once the container is removed.
#[tokio::test(start_paused = true)]
async fn a_stream_follows_a_job_from_before_its_start_to_its_end() {
    let node = node().await;
    node.create("a", CreateOptions::new()).await;
    let (stream, elsewhere) = (format!("{LOG}/stream"), node.elsewhere.clone());
    let mut live = Viewer::open(&node.here, &stream).await;
    let mut behind = Viewer::open(&elsewhere, &stream).await;
    assert!(live.seen().await.is_empty() && behind.seen().await.is_empty());
    assert_eq!((live.sources(), behind.sources()), (vec!["none"], vec!["none"]));

    node.send("a", ContainerMsg::start(&Nobody, "Ended").unwrap()).await;
    node.write(100, "one");
    node.test.advance_time_by(2 * SECOND).await;
    assert_eq!(live.seen().await, ["one"]);
    node.write(100, "two");
    assert_eq!(live.seen().await, ["one", "two"], "without moving time");
    assert!(behind.seen().await.is_empty(), "nothing is stored");

    node.archive(1, false).await;
    node.test.advance_time_by(2 * SECOND).await;
    assert_eq!(behind.seen().await, ["one"]);
    node.write(101, "three");
    node.exit(0).await;
    node.test.advance_time_by(2 * SECOND).await;
    for (viewer, sources) in [(&mut live, ["none", "container", "store"].as_slice()), (&mut behind, &["none", "store"])]
    {
        assert_eq!(viewer.seen().await, ["one", "two", "three"]);
        assert_eq!(viewer.sources(), sources);
        assert_eq!(viewer.end(), Some(("end", &json!({"status": "succeeded", "cut": false}))));
        assert!(viewer.closed);
    }
    let read = page(&node.here, LOG).await;
    assert_eq!(texts(&read), ["one", "two", "three"]);
    assert_eq!(
        rest(read),
        json!({"next": null, "position": "3.101:1", "source": "store", "cut": false, "ended": true})
    );
}

#[tokio::test(start_paused = true)]
async fn a_stream_goes_on_after_the_last_event_id_on_another_node() {
    let node = Node::running().await;
    let stream = format!("{LOG}/stream");
    node.write(100, "one");
    let mut live = Viewer::open(&node.here, &stream).await;
    node.write(100, "two");
    assert_eq!(live.seen().await, ["one", "two"]);
    let last = live.last.take().unwrap();
    assert_eq!(last, "2.0:2");
    drop(live);

    // The store does not have those lines yet; the header wins over the query.
    node.archive(1, false).await;
    let mut other = Viewer::after(&node.elsewhere, &format!("{stream}?tail=1"), &last).await;
    node.write(100, "three");
    node.archive(1, false).await;
    node.test.advance_time_by(2 * SECOND).await;
    assert!(other.seen().await.is_empty());
    node.archive(1, false).await;
    node.test.advance_time_by(2 * SECOND).await;
    assert_eq!(other.seen().await, ["three"]);
    // And back, live.
    let mut back = Viewer::after(&node.here, &stream, &other.last.take().unwrap()).await;
    assert!(back.seen().await.is_empty());
    node.write(100, "four");
    assert_eq!(back.seen().await, ["four"]);
}

/// The store keeps the first lines up to its cap, so only the container has the last ones, and then the job's end.
#[tokio::test(start_paused = true)]
async fn the_tail_of_a_log_that_reached_its_cap_has_the_last_lines() {
    let node = Node::running().await;
    for (n, text) in ["one", "two", "three", "four", "five"].into_iter().enumerate() {
        node.write(100 + n as i64, text);
    }
    node.archive(2, true).await;
    let tail = page(&node.here, &format!("{LOG}?tail=2")).await;
    assert_eq!((texts(&tail), &tail["source"]), (vec!["four", "five"], &json!("container")));
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream?tail=2")).await;
    assert_eq!(viewer.seen().await, ["four", "five"]);
    node.write(105, "six");
    assert_eq!(viewer.seen().await, ["four", "five", "six"]);
    // The whole log goes past the cap too, while the container is here.
    assert_eq!(texts(&page(&node.here, LOG).await).len(), 6);
    let stored = page(&node.elsewhere, LOG).await;
    assert_eq!((texts(&stored), &stored["cut"]), (vec!["one", "two"], &json!(true)));

    node.exit(3).await;
    for routes in [&node.here, &node.elsewhere] {
        let tail = page(routes, &format!("{LOG}?tail=2")).await;
        assert_eq!(texts(&tail), ["five", "six"], "of the tail in its end");
        assert_eq!(tail["items"][0], json!({"text": "five", "stream": null, "time": null, "position": null}));
        assert_eq!(rest(tail), json!({"next": null, "position": null, "source": "tail", "cut": false, "ended": true}));
        let stored = page(routes, LOG).await;
        assert_eq!(
            (texts(&stored), &stored["cut"], &stored["ended"]),
            (vec!["one", "two"], &json!(true), &json!(true))
        );
        // A reader from before the end, whose lines the store does not have.
        let read = page(routes, &format!("{LOG}?cursor=4.103:1")).await;
        assert_eq!((texts(&read).len(), &read["cut"], &read["next"]), (0, &json!(true), &Value::Null));
    }
}

/// A job without a store: its container, and then the tail in its end.
#[tokio::test(start_paused = true)]
async fn a_job_without_a_store_has_the_tail_of_its_end() {
    let settings = ContainerSettings::new("job-").unwrap();
    let fake = FakeRuntime::new();
    let jobs = ContainerActor::generic(fake.clone(), settings);
    let routes = ContainerRoutes::new(fake.clone()).actor(&jobs);
    let test = TestActors::builder().with(|node| node.host(jobs).project(ContainerJobs)).build().await.unwrap();
    let here: Router = routes.build(test.system().clone()).into();
    let store = MemoryOutputStore::new();
    let node = Node { elsewhere: here.clone(), here, test, fake, store };
    node.create("a", CreateOptions::new()).await;
    node.send("a", ContainerMsg::start(&Nobody, "Ended").unwrap()).await;
    node.write(100, "one");
    node.write(100, "two");
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream")).await;
    assert_eq!(viewer.seen().await, ["one", "two"]);
    node.exit(0).await;
    node.test.advance_time_by(2 * SECOND).await;
    assert_eq!(viewer.seen().await, ["one", "two"], "not again from the tail");
    assert_eq!(viewer.end(), Some(("end", &json!({"status": "succeeded", "cut": false}))), "it saw the whole log");
    let read = page(&node.here, LOG).await;
    assert_eq!((texts(&read), &read["source"], &read["position"]), (vec!["one", "two"], &json!("tail"), &Value::Null));
    let mut late = Viewer::open(&node.here, &format!("{LOG}/stream?tail=1")).await;
    assert_eq!(late.seen().await, ["two"]);
    assert_eq!(late.sources(), ["tail"]);
    assert!(late.last.is_none() && late.closed);
}

/// Docker is not there on most nodes: the read goes to the store and does not fail.
#[tokio::test(start_paused = true)]
async fn a_node_without_a_runtime_reads_the_store() {
    let node = Node::running().await;
    node.write(100, "one");
    node.archive(1, false).await;
    node.fake.fail_always(Method::Inspect, ErrorKind::DaemonUnavailable);
    node.fake.fail_always(Method::List, ErrorKind::DaemonUnavailable);
    let read = page(&node.here, LOG).await;
    assert_eq!((texts(&read), &read["source"], &read["ended"]), (vec!["one"], &json!("store"), &json!(false)));
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream")).await;
    assert_eq!(viewer.seen().await, ["one"]);
    assert_eq!(viewer.sources(), ["store"]);
}

#[tokio::test(start_paused = true)]
async fn a_job_whose_actor_is_gone_still_has_its_stored_log() {
    let node = Node::running().await;
    node.write(100, "one");
    let mut viewer = Viewer::open(&node.elsewhere, &format!("{LOG}/stream")).await;
    node.exit(0).await;
    node.test.advance_time_by(2 * SECOND).await;
    let a = Container::<GenericJob>::named("a").address().unwrap();
    node.test.system().delete_actor(&a).await.unwrap();
    for routes in [&node.here, &node.elsewhere] {
        let read = page(routes, LOG).await;
        assert_eq!((texts(&read), &read["source"], &read["ended"]), (vec!["one"], &json!("store"), &json!(true)));
        let mut late = Viewer::open(routes, &format!("{LOG}/stream")).await;
        assert_eq!(late.seen().await, ["one"]);
        assert_eq!(late.end(), Some(("end", &json!({"status": null, "cut": true}))), "nothing says how far it is");
        for path in [LOG.to_owned(), format!("{LOG}/stream")] {
            let (status, problem) = get(routes, &path.replace("/a/", "/never/")).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{problem}");
            assert_eq!(problem["type"], "urn:cicada:problem:no-such-instance");
        }
    }
    assert_eq!(viewer.seen().await, ["one"]);
}

/// 32 streams follow the container; the ones after them ask it for its new lines.
#[tokio::test(start_paused = true)]
async fn the_33rd_reader_sees_new_lines_and_a_reader_that_leaves_gives_its_place() {
    let node = Node::running().await;
    node.write(100, "one");
    let stream = format!("{LOG}/stream");
    let mut followers = Vec::new();
    for _ in 0..32 {
        let mut viewer = Viewer::open(&node.here, &stream).await;
        assert_eq!(viewer.seen().await, ["one"]);
        followers.push(viewer);
    }
    let mut last = Viewer::open(&node.here, &stream).await;
    assert_eq!(last.seen().await, ["one"]);
    assert_eq!(last.sources(), ["container"]);
    node.write(100, "two");
    assert_eq!(followers[31].seen().await, ["one", "two"], "it follows");
    assert_eq!(last.seen().await, ["one"], "it does not");
    node.test.advance_time_by(2 * SECOND).await;
    assert_eq!(last.seen().await, ["one", "two"]);
    assert_eq!(last.sources(), ["container"]);

    node.exit(0).await;
    node.test.advance_time_by(2 * SECOND).await;
    for viewer in followers.iter_mut().chain([&mut last]) {
        assert_eq!(viewer.seen().await, ["one", "two"]);
        assert_eq!(viewer.end(), Some(("end", &json!({"status": "succeeded", "cut": false}))));
    }
}

#[tokio::test(start_paused = true)]
async fn an_open_stream_ends_when_its_node_has_stopped_and_says_no_end() {
    let node = Node::running().await;
    node.write(100, "one");
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream")).await;
    assert_eq!(viewer.seen().await, ["one"]);
    node.test.system().stop().await;
    tokio::time::sleep(SECOND).await;
    viewer.seen().await;
    assert!(viewer.closed);
    assert_eq!(viewer.end(), None);
}

/// Runtimes that cannot follow a log, or not even page it: the stream asks for new lines, or reads the store.
#[tokio::test(start_paused = true)]
async fn a_stream_does_with_what_the_runtime_can() {
    let node = Node::running().await;
    node.write(100, "one");
    node.fake.fail_always(Method::FollowLogs, ErrorKind::Unsupported);
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream")).await;
    assert_eq!(viewer.seen().await, ["one"]);
    assert_eq!(viewer.sources(), ["container"]);
    node.write(100, "two");
    node.test.advance_time_by(2 * SECOND).await;
    assert_eq!(viewer.seen().await, ["one", "two"]);

    node.archive(1, false).await;
    node.fake.fail_always(Method::LogsSince, ErrorKind::Unsupported);
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream")).await;
    assert_eq!(viewer.seen().await, ["one"]);
    assert_eq!(viewer.sources(), ["container", "store"], "it found out");
}

#[tokio::test(start_paused = true)]
async fn a_failure_is_a_503_of_a_page_and_the_last_event_of_a_stream() {
    let node = Node::running().await;
    node.write(100, "one");
    for method in [Method::LogsSince, Method::LogsTail] {
        node.fake.fail_always(method, ErrorKind::DaemonUnavailable);
    }
    for path in [LOG.to_owned(), format!("{LOG}?tail=1")] {
        let (status, problem) = get(&node.here, &path).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{problem}");
        assert_eq!(problem["type"], "urn:cicada:problem:container-runtime-unavailable");
    }
    // What is stored comes first, and the next page tells the failure.
    node.fake.clear_failures();
    node.archive(1, false).await;
    node.fake.fail_always(Method::LogsSince, ErrorKind::DaemonUnavailable);
    let read = page(&node.here, LOG).await;
    assert_eq!((texts(&read), &read["next"]), (vec!["one"], &json!("1.100:1")));

    node.fake.fail_always(Method::FollowLogs, ErrorKind::DaemonUnavailable);
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream")).await;
    node.test.advance_time_by(20 * SECOND).await;
    assert_eq!(viewer.seen().await, ["one"]);
    assert_eq!(viewer.end(), None, "it tries again");
    node.test.advance_time_by(20 * SECOND).await;
    viewer.seen().await;
    let message = "the container runtime failed; see the node's log";
    assert_eq!(viewer.end(), Some(("failed", &json!({"message": message}))));
    assert!(viewer.closed);
}

/// The source says which node or worker has the container.
#[tokio::test(start_paused = true)]
async fn the_source_of_a_stream_has_the_pin_of_the_job() {
    let node = node().await;
    node.create("a", CreateOptions::new().pinned_to(NodeId::new("mac-1").unwrap())).await;
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream")).await;
    assert!(viewer.seen().await.is_empty());
    assert_eq!(
        viewer.others,
        [("source".to_owned(), json!({"source": "none", "pinnedTo": "mac-1", "position": "0."}))]
    );
    let read = page(&node.here, LOG).await;
    assert_eq!(
        read,
        json!({"items": [], "next": null, "position": "0.", "source": "none", "cut": false, "ended": false})
    );
}

#[tokio::test(start_paused = true)]
async fn a_bad_request_is_a_400() {
    let node = Node::running().await;
    let bad = [
        "?cursor=x",
        "?cursor=",
        "?cursor=5",
        "?cursor=05.100:2",
        "?cursor=+5.100:2",
        "?cursor=5.-3:0",
        "?cursor=.",
        "?cursor=~.100:2",
        "?cursor=5-.100:2",
        "?cursor=5-0.100:2",
        "?cursor=5-7.",
        "?cursor=-7.100:2",
        "?cursor=~100:1-7.100:2",
        // A second past 32 bits, which Docker does not take, and numbers whose sum is past 64 bits.
        "?cursor=5.2147483648:0",
        "?cursor=~2147483648:0.100:2",
        "?cursor=5.100:18446744073709551615",
        "?cursor=18446744073709551615.",
        "?cursor=18446744073709551615.100:2",
        "?cursor=5-18446744073709551615.100:2",
        "?tail=0",
        "?tail=1001",
        "?tail=x",
        "?cursor=5.100:2&tail=1",
    ];
    for path in [LOG.to_owned(), format!("{LOG}/stream")] {
        for query in bad {
            let (status, problem) = get(&node.here, &format!("{path}{query}")).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}{query}: {problem}");
            assert_eq!(problem["type"], "urn:cicada:problem:bad-request");
        }
        let (status, problem) = get(&node.here, &path.replace("cicada.container", "test.nobody")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{problem}");
        assert_eq!(problem["type"], "urn:cicada:problem:no-such-type");
    }
    for query in ["?limit=0", "?limit=1001", "?tail=1&limit=1"] {
        assert_eq!(get(&node.here, &format!("{LOG}{query}")).await.0, StatusCode::BAD_REQUEST, "{query}");
    }
    let last = Request::builder().uri(format!("{LOG}/stream")).header("Last-Event-ID", "7");
    let response = node.here.clone().oneshot(last.body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

/// A page of an empty log, with the cursor of [`LogPage`] alone, moves nothing.
#[tokio::test(start_paused = true)]
async fn a_log_that_was_started_and_has_no_line_is_empty() {
    let node = Node::running().await;
    let started = LogPage::new(Vec::new(), "-7:0".parse().unwrap());
    node.store.append_logs("job-a", None, &started).await.unwrap();
    for (routes, source) in [(&node.here, "container"), (&node.elsewhere, "none")] {
        let read = page(routes, LOG).await;
        assert_eq!((texts(&read).len(), &read["source"], &read["position"]), (0, &json!(source), &json!("0.")));
        assert_eq!(texts(&page(routes, &format!("{LOG}?tail=5")).await).len(), 0);
    }
    node.write(100, "one");
    assert_eq!(texts(&page(&node.here, LOG).await), ["one"]);
}

/// A viewer that asks for the last line before there is any gets each line from the first one on, also when it is cut
/// off before that and connects again with the last `id`.
#[tokio::test(start_paused = true)]
async fn a_tail_from_before_the_container_loses_no_line() {
    let node = node().await;
    node.create("a", CreateOptions::new()).await;
    let stream = format!("{LOG}/stream");
    let mut viewers = Vec::new();
    for routes in [&node.here, &node.elsewhere] {
        let mut viewer = Viewer::open(routes, &format!("{stream}?tail=1")).await;
        assert!(viewer.seen().await.is_empty());
        assert_eq!(viewer.last.as_deref(), Some("0."));
        viewers.push(viewer);
    }
    node.send("a", ContainerMsg::start(&Nobody, "Ended").unwrap()).await;
    for text in ["one", "two", "three"] {
        node.write(100, text);
    }
    // This one was cut off, and an `EventSource` sends its query again too.
    viewers.push(Viewer::after(&node.here, &format!("{stream}?tail=1"), "0.").await);
    // And one that reads a running container without a line yet, as its log is not stored.
    let mut behind = Viewer::open(&node.elsewhere, &format!("{stream}?tail=1")).await;
    assert!(behind.seen().await.is_empty());
    viewers.push(behind);
    node.archive(10, false).await;
    node.test.advance_time_by(2 * SECOND).await;
    for viewer in &mut viewers {
        assert_eq!(viewer.seen().await, ["one", "two", "three"]);
    }
    // From here on there is a log, whose last line it is.
    assert_eq!(Viewer::open(&node.here, &format!("{stream}?tail=1")).await.seen().await, ["three"]);
}

/// Nobody but this node's runtime has the log, and it does not answer: the last lines stay the last ones.
#[tokio::test(start_paused = true)]
async fn a_tail_waits_for_a_runtime_that_does_not_answer() {
    let node = Node::running().await;
    ["one", "two", "three"].iter().for_each(|text| node.write(100, text));
    node.fake.fail_next(Method::List, ErrorKind::DaemonUnavailable);
    let mut viewer = Viewer::open(&node.here, &format!("{LOG}/stream?tail=1")).await;
    assert!(viewer.seen().await.is_empty());
    assert_eq!((viewer.last.as_ref(), viewer.sources()), (None, vec!["none"]));
    node.test.advance_time_by(2 * SECOND).await;
    assert_eq!(viewer.seen().await, ["three"]);
}

/// What is stored is not the whole log, and the end of the job says so: the answer does too, and the last lines come
/// from the end.
#[tokio::test(start_paused = true)]
async fn a_log_that_was_not_stored_whole_is_cut() {
    async fn cut(node: &Node, tail: Option<&[&str]>) {
        for routes in [&node.here, &node.elsewhere] {
            let read = page(routes, LOG).await;
            assert_eq!(
                (texts(&read), &read["cut"], &read["ended"]),
                (vec!["one"], &json!(true), &json!(true)),
                "{read}"
            );
            let mut viewer = Viewer::open(routes, &format!("{LOG}/stream")).await;
            assert_eq!(viewer.seen().await, ["one"]);
            assert_eq!(viewer.end().unwrap().1["cut"], true);
            if let Some(tail) = tail {
                let read = page(routes, &format!("{LOG}?tail=2")).await;
                assert_eq!((texts(&read), &read["source"]), (tail.to_vec(), &json!("tail")));
            }
        }
    }
    let lines = ["one", "two", "three"];

    // The actor has no store, and an archiver beside it came as far as the first line.
    let settings = ContainerSettings::new("job-").unwrap();
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let jobs = ContainerActor::generic(fake.clone(), settings.clone());
    let routes = |fake: &FakeRuntime| {
        ContainerRoutes::new(fake.clone()).outputs(Arc::new(store.clone())).job::<GenericJob>(&settings)
    };
    let (here, elsewhere) = (routes(&fake), routes(&FakeRuntime::new()));
    let test = TestActors::builder().with(|node| node.host(jobs)).build().await.unwrap();
    let here = here.build(test.system().clone()).into();
    let elsewhere = elsewhere.build(test.system().clone()).into();
    let node = Node { test, here, elsewhere, fake, store };
    node.create("a", CreateOptions::new()).await;
    node.send("a", ContainerMsg::start(&Nobody, "Ended").unwrap()).await;
    lines.iter().for_each(|text| node.write(100, text));
    node.archive(1, false).await;
    node.exit(0).await;
    cut(&node, Some(&lines[1..])).await;

    // The collection of the log was ended.
    let node = Node::running().await;
    lines.iter().for_each(|text| node.write(100, text));
    node.archive(1, false).await;
    node.fake.fail_always(Method::LogsSince, ErrorKind::DaemonUnavailable);
    node.fake.exit_with("job-a", ContainerStatus::Exited { code: 0 });
    node.test.advance_time_by(5 * SECOND).await;
    node.send("a", ContainerMsg::Remove {}).await;
    node.fake.clear_failures();
    for _ in 0..60 {
        node.test.advance_time_by(10 * SECOND).await;
    }
    assert_eq!(node.fake.inspect("job-a").await.unwrap(), ContainerStatus::Missing);
    cut(&node, Some(&lines[1..])).await;

    // The container went missing.
    let node = Node::running().await;
    lines.iter().for_each(|text| node.write(100, text));
    node.archive(1, false).await;
    node.fake.remove("job-a").await.unwrap();
    node.test.advance_time_by(5 * SECOND).await;
    cut(&node, None).await;
}

/// A position far past what this node has: each request reads a part of the log and says where to go on.
#[tokio::test(start_paused = true)]
async fn one_request_reads_a_part_of_the_log() {
    let node = Node::running().await;
    for n in 0..12_000 {
        node.write(100 + n / 300, "line");
    }
    let mut cursor = String::from("11990.");
    let mut requests = 0;
    loop {
        let before = node.fake.calls().len();
        let read = page(&node.here, &format!("{LOG}?cursor={cursor}&limit=1")).await;
        requests += 1;
        let calls = node.fake.calls().len() - before;
        assert!(calls <= 25, "{calls} calls for {cursor}");
        cursor = read["next"].as_str().unwrap_or_else(|| panic!("{read}")).to_owned();
        if !texts(&read).is_empty() {
            break;
        }
        assert!(cursor.contains('-'), "it is on the way: {cursor}");
        assert!(requests < 10, "{cursor}");
    }
    assert!(cursor.starts_with("11991."), "{cursor}");
    let read = page(&node.here, &format!("{LOG}?cursor={cursor}")).await;
    assert_eq!((texts(&read).len(), &read["next"]), (9, &Value::Null));
    // A node that has them stored goes on at the same place.
    let mut half = page(&node.here, &format!("{LOG}?cursor=11990.&limit=1")).await["next"].clone();
    for _ in 0..12 {
        node.archive(1000, false).await;
    }
    let read = page(&node.elsewhere, &format!("{LOG}?cursor={}", half.take().as_str().unwrap())).await;
    assert_eq!(texts(&read).len(), 10);
}

/// Lines that are stamped one second back, after more lines in a second than a page reads again: each page, and a
/// stream that pages, goes on without a loss. So does a log whose second line is the late one.
#[tokio::test(start_paused = true)]
async fn a_late_line_after_a_busy_second_is_not_lost() {
    let logs: [&[(usize, i64)]; 4] = [
        &[(1000, 100), (999, 102), (1, 103), (1, 102), (1, 103)],
        &[(600, 100), (400, 101), (599, 102), (1599, 103), (1, 102), (1, 103)],
        // The lines that a page skips are partly of the second that it goes on from.
        &[(600, 100), (900, 105), (500, 106), (1, 105), (700, 107), (1, 106), (1, 107)],
        &[(1, 100), (1, 99), (1, 100)],
    ];
    for log in logs {
        let node = Node::running().await;
        let mut all = Vec::new();
        for (lines, second) in log {
            for _ in 0..*lines {
                node.write(*second, &all.len().to_string());
                all.push(all.len().to_string());
            }
        }
        for limit in [1000, 999, 700, 501, if all.len() < 10 { 1 } else { 37 }] {
            let (mut cursor, mut read) = (String::from("0."), Vec::new());
            loop {
                let page = page(&node.here, &format!("{LOG}?cursor={cursor}&limit={limit}")).await;
                read.extend(texts(&page).into_iter().map(str::to_owned));
                let Some(next) = page["next"].as_str() else { break };
                cursor = next.to_owned();
            }
            assert!(read == all, "{log:?} in pages of {limit}: {} of {} lines", read.len(), all.len());
        }
        node.fake.fail_always(Method::FollowLogs, ErrorKind::Unsupported);
        let mut stream = Viewer::open(&node.here, &format!("{LOG}/stream")).await;
        assert!(stream.seen().await == all, "{log:?} in a stream: {} of {} lines", stream.lines.len(), all.len());
    }
}
