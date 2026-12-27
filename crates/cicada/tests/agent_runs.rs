//! An agent run as an app sees it that has no part in the runs (ADR 0148 and 0149): a node hosts none of the types, a
//! runner over HTTP has the containers, and the app has a token for the runs that it calls. In real time, as the two
//! programs talk over a socket.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use cicada::ActorSystem;
use cicada::actors::{TopicActor, flow_routes};
use cicada::agents::{AgentRunRoutes, AgentRuns, Catalog, Runs};
use cicada::app::{App, AppError, Env};
use cicada::containers::{
    ArchiveSettings, ContainerRuntime, ContainerSettings, ContainerStatus, CopyFile, FakeRuntime, FolderOutputStore,
    Label, LogLine, LogStream, PREFIX_LABEL,
};
use futures::StreamExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tower::ServiceExt;

struct FactoryRuns;

impl Runs for FactoryRuns {
    const TYPE: &'static str = "factory.agent-run";
    const CONTAINER_TYPE: &'static str = "factory.agent-container";
}

fn token(name: &str) -> String {
    format!("{name}-0123456789abcdef0123456789abcdef")
}

/// A line of `App::tokens` for a `worker` token with the limit `words`.
fn line(name: &str, words: &str) -> String {
    let digest: String = Sha256::digest(token(name)).iter().map(|b| format!("{b:02x}")).collect();
    format!("worker sha256:{digest} {name} {words}\n")
}

/// The output of a node, which names the address it listens on.
#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// An app that runs until it is stopped.
struct Running {
    stop: oneshot::Sender<()>,
    task: JoinHandle<Result<(), AppError>>,
}

impl Running {
    fn start(app: App, args: &[&str], env: Env, output: Output) -> Self {
        let args = args.iter().map(Into::into).collect();
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(app.run_with(args, env, output, async move {
            let _ = stopped.await;
        }));
        Self { stop, task }
    }

    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

/// The app: the node's routes with its token, for the run `r1`.
struct Shop(Router);

impl Shop {
    async fn ask(&self, method: Method, path: &str, last: Option<u64>, body: Value) -> axum::response::Response {
        let mut request = Request::builder().method(method).uri(path);
        request = request.header("authorization", format!("Bearer {}", token("shop")));
        request = request.header("content-type", "application/json");
        if let Some(last) = last {
            request = request.header("last-event-id", last.to_string());
        }
        let body = if body.is_null() { Body::empty() } else { Body::from(body.to_string()) };
        self.0.clone().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn json(&self, method: Method, path: &str, body: Value) -> Value {
        let answer = self.ask(method, path, None, body).await;
        let status = answer.status();
        let bytes = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        assert!(status.is_success(), "{path}: {status} {}", String::from_utf8_lossy(&bytes));
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    /// Reads the transcript after `seen` until it has the event `until`, or to its end; gives each event with the time
    /// it came at. Then the connection is cut.
    async fn transcript(&self, seen: &mut Vec<(u64, Instant)>, until: Option<u64>) {
        let last = seen.last().map(|(seq, _)| *seq);
        let answer = self.ask(Method::GET, "/agent-runs/factory.agent-run/r1/transcript", last, Value::Null).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let mut frames = answer.into_body().into_data_stream();
        while until.is_none_or(|until| seen.last().is_none_or(|(seq, _)| *seq < until)) {
            let frame = tokio::time::timeout(Duration::from_secs(20), frames.next()).await.expect("an event");
            let frame = String::from_utf8(frame.expect("more").unwrap().to_vec()).unwrap();
            match frame.lines().find_map(|line| line.strip_prefix("id: ")) {
                Some(id) => seen.push((id.parse().unwrap(), Instant::now())),
                None if frame.starts_with(':') => {}
                None => {
                    assert_eq!((frame.as_str(), until), ("event: end\ndata: {}\n\n", None));
                    return;
                }
            }
        }
    }
}

#[tokio::test]
async fn an_app_follows_and_stops_a_run_whose_containers_a_runner_has() {
    let folder = tempfile::tempdir().unwrap();
    let outputs = || Arc::new(FolderOutputStore::new(folder.path().join("outputs")));
    let settings = || ContainerSettings::new("agent-").unwrap();

    let routes = {
        let (store, settings) = (outputs(), settings());
        move |system: ActorSystem| {
            AgentRunRoutes::new().runs_elsewhere::<FactoryRuns>(&settings, Some(store)).build(system)
        }
    };
    let (send, receive) = oneshot::channel();
    let hosts = ["factory.agent-run", "factory.agent-container", "factory.agent-run.door"];
    let node = App::new()
        .host(TopicActor)
        .routes(flow_routes)
        .routes(routes)
        .tokens(
            line("runner", &hosts.map(|name| format!("hosts={name}")).join(" "))
                + &line("shop", "calls=factory.agent-run"),
        )
        .http(move |routes, _| {
            let _ = send.send(routes.clone());
            routes
        });
    let output = Output::default();
    let store = folder.path().join("a.db");
    let args = ["app", "serve", "--listen", "127.0.0.1:0", "--store", store.to_str().unwrap()];
    let node = Running::start(node, &args, Env::new(), output.clone());
    let shop = Shop(receive.await.expect("the node starts"));
    let server = loop {
        let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        if let Some(address) = text.lines().find_map(|line| line.strip_prefix("Listening on ")) {
            break address.to_owned();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };

    let limits = json!({"time": "PT5M", "cpuMillis": 1000, "memoryBytes": 1 << 30, "outputBytes": 1 << 20});
    let catalog = json!({"images": {"scanner": {"reference": "scanner:1", "pull": "never"}},
        "limits": {"default": limits, "max": limits}});
    let catalog = Catalog::new(serde_json::from_value(catalog).unwrap()).unwrap();
    let docker = FakeRuntime::new();
    let mut runs = AgentRuns::<FactoryRuns>::new(Arc::new(catalog), Arc::new(docker.clone()), settings(), outputs());
    let archiver = runs.archiver(ArchiveSettings::new()).unwrap();
    let runner = App::new().host(runs.flow()).host(runs.containers()).host(runs.door()).task(
        "agent-logs",
        move |_, stopping| async move {
            archiver.run(async move { stopping.wait().await }).await;
            Ok(())
        },
    );
    let config = folder.path().join("config.toml").to_str().unwrap().to_owned();
    let env = Env::from([("CICADA_TOKEN".to_owned(), token("runner")), ("CICADA_CONFIG".to_owned(), config)]);
    let runner = Running::start(runner, &["app", "worker", "--server", &server], env, Output::default());

    let run = "/flows/factory.agent-run/r1";
    let spec = json!({"harness": {"kind": "command", "argv": ["scan"]}, "image": "scanner", "prompt": ""});
    let input = json!({"input": {"author": {"id": "app"}, "spec": spec}});
    // The runner registers the type when it starts.
    let started = Instant::now();
    loop {
        let answer = shop.ask(Method::PUT, run, None, input.clone()).await;
        if answer.status().is_success() {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "{answer:?}");
        if runner.task.is_finished() {
            panic!("the runner ended: {:?}", runner.task.await);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let label = Label::new(PREFIX_LABEL, "agent-");
    let name = loop {
        if let Some(found) = docker.list(&label).await.unwrap().pop()
            && found.status == ContainerStatus::Running
        {
            break found.name;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "no container: {:?}", docker.calls());
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    // One event each 300 ms, so that they come at every moment of the two intervals.
    const EVENTS: u64 = 30;
    let agent = tokio::spawn(async move {
        let mut written = Vec::new();
        for seq in 1..=EVENTS {
            let event = json!({"seq": seq, "time": "2026-12-27T10:00:00.000Z", "kind": "thought", "text": "hm"});
            let time = cicada::time::from_micros(1_766_829_600_000_000 + seq as i64 * 300_000);
            docker.push_log(&name, LogLine::new(time, LogStream::Out, event.to_string()));
            written.push(Instant::now());
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        docker.put_file(&name, CopyFile::new("/out/report.json", "{}"));
        written
    });
    let mut seen = Vec::new();
    for until in [4, 11, 17, EVENTS] {
        shop.transcript(&mut seen, Some(until)).await;
    }
    let written = agent.await.unwrap();
    let delays = seen.iter().map(|(seq, at)| at.duration_since(written[*seq as usize - 1]));
    let longest = delays.max().unwrap();
    println!("the longest delay of an event was {longest:?}");
    assert!(longest < Duration::from_secs(5), "{longest:?}");

    let stop = shop.ask(Method::POST, "/agent-runs/factory.agent-run/r1/stop", None, Value::Null).await;
    assert_eq!(stop.status(), StatusCode::NO_CONTENT);
    let end = shop.json(Method::GET, &format!("{run}?wait=30s"), Value::Null).await;
    assert_eq!((&end["status"], &end["output"]["outcome"]), (&json!("done"), &json!("stopped")), "{end}");
    shop.transcript(&mut seen, None).await;
    assert_eq!(seen.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(), (1..=EVENTS).collect::<Vec<_>>());

    let files = shop.json(Method::GET, "/agent-runs/factory.agent-run/r1/files", Value::Null).await;
    assert_eq!(files, json!({"items": [{"path": "report.json", "size": 2}], "complete": true}));
    let report = "/agent-runs/factory.agent-run/r1/files/content?path=report.json";
    assert_eq!(shop.json(Method::GET, report, Value::Null).await, json!({}));
    runner.stop().await;
    node.stop().await;
}
