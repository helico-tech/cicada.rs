//! The log of an agent container over `GET /containers/{type}/{key}/log` (ADR 0138): its store drops the `delta` events
//! while the runtime's cursor counts them, and a position holds in both.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use cicada_actors::{FlowMsg, FlowRun, FlowState};
use cicada_agents::{AgentRun, AgentRuns, Author, Catalog, RunRequest, Runs};
use cicada_containers::{
    ArchiveSettings, ContainerRoutes, ContainerSettings, CopyFile, FakeRuntime, LineRule, LogCursor, LogEnd, LogLine,
    LogPage, LogStream, MemoryOutputStore, OutputError, OutputStore, StoredFile, StoredLine,
};
use cicada_test::TestActors;
use futures::StreamExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct TestRuns;

impl Runs for TestRuns {
    const TYPE: &'static str = "test.agent-run";
    const CONTAINER_TYPE: &'static str = "test.agent-container";
}

/// A host's store that drops lines of its own, those with the numbers in `.1`, and says so.
#[derive(Clone)]
struct Choosy(MemoryOutputStore, &'static [usize]);

#[async_trait]
impl OutputStore for Choosy {
    fn keeps(&self) -> Option<LineRule> {
        let drops = self.1;
        Some(Arc::new(move |line| !drops.contains(&number(&line.text))))
    }

    async fn append_logs(&self, name: &str, after: Option<&LogCursor>, page: &LogPage) -> Result<u64, OutputError> {
        let mut page = page.clone();
        page.lines.retain(|line| !self.1.contains(&number(&line.text)));
        self.0.append_logs(name, after, &page).await
    }

    async fn log_end(&self, name: &str) -> Result<LogEnd, OutputError> {
        self.0.log_end(name).await
    }

    async fn read_logs(&self, name: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.0.read_logs(name, from, limit).await
    }

    async fn put_file(&self, name: &str, file: &CopyFile) -> Result<(), OutputError> {
        self.0.put_file(name, file).await
    }

    async fn files(&self, name: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.0.files(name).await
    }

    async fn read_file(&self, name: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.0.read_file(name, path).await
    }

    async fn remove(&self, name: &str) -> Result<(), OutputError> {
        self.0.remove(name).await
    }
}

fn runs(fake: &FakeRuntime, store: &Choosy) -> AgentRuns<TestRuns> {
    let limits = json!({"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 1 << 30, "outputBytes": 1 << 20});
    let config = json!({
        "images": {"node": {"reference": "agents/node:1", "pull": "never"}},
        "limits": {"default": limits, "max": limits}
    });
    let catalog = Catalog::new(serde_json::from_value(config).unwrap()).unwrap();
    let settings = ContainerSettings::new("agent-").unwrap();
    AgentRuns::new(Arc::new(catalog), Arc::new(fake.clone()), settings, Arc::new(store.clone()))
}

/// Line `n` of the log: every line but the first two and each fifth is a `delta` event.
fn line(n: usize, second: i64) -> LogLine {
    let kind = if n < 2 || n.is_multiple_of(5) { "thought" } else { "delta" };
    let text = json!({"seq": n + 1, "time": "2026-12-12T10:00:00.000Z", "kind": kind, "text": "pi", "of": "message"});
    LogLine::new(cicada::time::from_micros(second * 1_000_000), LogStream::Out, text.to_string())
}

/// The page at `path`.
async fn page(routes: &Router, path: &str) -> Value {
    let response = routes.clone().oneshot(Request::get(path).body(Body::empty()).unwrap()).await.unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

/// The number of the line `text`.
fn number(text: &str) -> usize {
    let event: Value = serde_json::from_str(text).unwrap();
    event["seq"].as_u64().unwrap() as usize - 1
}

/// The number of each line of a page, and the position after it.
fn lines(page: &Value) -> Vec<(usize, String)> {
    let line = |line: &Value| (number(line["text"].as_str().unwrap()), line["position"].as_str().unwrap().to_owned());
    page["items"].as_array().unwrap_or_else(|| panic!("{page}")).iter().map(line).collect()
}

fn numbers(page: &Value) -> Vec<usize> {
    lines(page).into_iter().map(|(n, _)| n).collect()
}

/// Every position of a live read, a live stream and a live tail, in the middle of a second too, goes on in the store
/// with the next stored line; and on the container's node with the next line of all.
#[tokio::test(start_paused = true)]
async fn a_position_read_live_loses_and_repeats_no_stored_line() {
    positions_hold(&[]).await;
}

/// The same for a host whose own store drops lines too: both rules count.
#[tokio::test(start_paused = true)]
async fn a_position_holds_where_the_host_drops_lines_too() {
    positions_hold(&[1, 15]).await;
}

/// Reads a log of 30 lines of which the host's store drops those with the numbers in `drops`.
async fn positions_hold(drops: &'static [usize]) {
    let (fake, store) = (FakeRuntime::new(), Choosy(MemoryOutputStore::new(), drops));
    let mut runs = runs(&fake, &store);
    let away = self::runs(&FakeRuntime::new(), &store).add_containers(ContainerRoutes::new(FakeRuntime::new()));
    let here = runs.add_containers(ContainerRoutes::new(fake.clone()));
    let (flow, containers) = (runs.flow(), runs.containers());
    let test = TestActors::builder().with(move |node| node.host(flow).host(containers)).build().await.unwrap();
    let (here, away): (Router, Router) =
        (here.build(test.system().clone()).into(), away.build(test.system().clone()).into());

    let run = FlowRun::<AgentRun<TestRuns>>::named("r1");
    let spec = json!({"harness": {"kind": "command", "argv": ["make"]}, "image": "node", "prompt": "Run the tests"});
    let request = RunRequest::new(serde_json::from_value(spec).unwrap(), Author::new("ann", ["a"]));
    test.create(&run, &FlowRun::<AgentRun<TestRuns>>::initial(request)).await;
    test.send(&run, FlowMsg::Continue).await;
    test.run_until_idle().await;
    let state: FlowState<RunRequest, Value> = test.state(&run).await;
    let setup: Value = state.result("setup").unwrap().unwrap();
    let key = setup["container"].as_str().unwrap().to_owned();
    let (name, path) = (format!("agent-{key}"), format!("/containers/test.agent-container/{key}/log"));

    // Three lines per second, and one that is stamped a second too early.
    let log: Vec<LogLine> = (0..30).map(|n| line(n, 100 + n as i64 / 3 - i64::from(n == 16))).collect();
    let kept = |n: &usize| (*n < 2 || n.is_multiple_of(5)) && !drops.contains(n);
    let archiver = runs.archiver(ArchiveSettings::new()).unwrap();
    log[..12].iter().for_each(|line| fake.push_log(&name, line.clone()));
    tokio::spawn(archiver.run(std::future::pending()));
    test.advance_time_by(Duration::from_secs(4)).await;
    let stored: Vec<usize> = (0..12).filter(kept).collect();
    assert_eq!(numbers(&page(&away, &path).await), stored);

    let stream = Request::get(format!("{path}/stream")).body(Body::empty()).unwrap();
    let mut stream = here.clone().oneshot(stream).await.unwrap().into_body().into_data_stream();
    log[12..].iter().for_each(|line| fake.push_log(&name, line.clone()));
    // The stored lines first, then every line of the container.
    let whole = page(&here, &path).await;
    let expected: Vec<usize> = stored.into_iter().chain(12..30).collect();
    assert_eq!(numbers(&whole), expected);
    let mut positions = lines(&whole);
    let mut streamed = Vec::new();
    while streamed.len() < expected.len() {
        let frame = String::from_utf8(stream.next().await.unwrap().unwrap().to_vec()).unwrap();
        if frame.contains("event: line\n") {
            let data = frame.lines().find_map(|line| line.strip_prefix("data: ")).unwrap();
            streamed.push(serde_json::from_str::<Value>(data).unwrap());
        }
    }
    let streamed = json!({ "items": streamed });
    assert_eq!(numbers(&streamed), expected);
    positions.extend(lines(&streamed));
    for tail in 1..=30 {
        let read = page(&here, &format!("{path}?tail={tail}")).await;
        assert_eq!(numbers(&read), (30 - tail..30).collect::<Vec<_>>());
        positions.extend(lines(&read));
    }

    // Before the archiver's next round, and after it.
    for stored in [12, 30] {
        for (after, position) in &positions {
            let away = page(&away, &format!("{path}?cursor={position}")).await;
            let expected: Vec<usize> = (after + 1..stored).filter(kept).collect();
            assert_eq!(numbers(&away), expected, "from the store after line {after} at {position}, {stored}");
            let here = numbers(&page(&here, &format!("{path}?cursor={position}")).await);
            assert!(here.is_sorted(), "{here:?}");
            assert!(here.iter().all(|n| n > after), "again after line {after} at {position}, {stored}: {here:?}");
            let missed: Vec<usize> = (after + 1..30).filter(kept).filter(|n| !here.contains(n)).collect();
            assert!(missed.is_empty(), "lost after line {after} at {position}, {stored}: {missed:?}");
        }
        test.advance_time_by(Duration::from_secs(4)).await;
    }
    assert_eq!(store.log_end(&name).await.unwrap().lines, 7 - drops.len() as u64);
}
