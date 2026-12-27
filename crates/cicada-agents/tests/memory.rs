//! Many readers of one transcript (N08). A test binary of its own, with one test that runs, so that its counting
//! allocator sees nothing else, and one measurement to run by hand.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cicada_actors::{FlowMsg, FlowRun, FlowState};
use cicada_agents::{AgentRun, AgentRuns, Author, Catalog, RunRequest, RunSpec, Runs, Transcript};
use cicada_containers::{
    ContainerSettings, ContainerStatus, CopyFile, FakeRuntime, FolderOutputStore, LogCursor, LogLine, LogPage,
    LogStream, OutputStore,
};
use cicada_test::TestActors;
use futures::StreamExt;
use futures::future::join_all;
use peak_alloc::PeakAlloc;
use serde_json::{Value, json};

#[global_allocator]
static ALLOCATOR: PeakAlloc = PeakAlloc;

const MIB: usize = 1024 * 1024;
const READERS: usize = 100;

struct TestRuns;

impl Runs for TestRuns {
    const TYPE: &'static str = "test.agent-run";
    const CONTAINER_TYPE: &'static str = "test.agent-container";
}

fn runs(fake: &FakeRuntime, store: &FolderOutputStore) -> AgentRuns<TestRuns> {
    let config = json!({
        "images": {"node-agent": {"reference": "registry.example.com/agents/node:1", "pull": "never"}},
        "limits": {
            "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4096 * MIB, "outputBytes": 100 * MIB},
            "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8192 * MIB, "outputBytes": 1024 * MIB}
        }
    });
    let catalog = Arc::new(Catalog::new(serde_json::from_value(config).unwrap()).unwrap());
    let settings = ContainerSettings::new("agent-").unwrap();
    AgentRuns::new(catalog, Arc::new(fake.clone()), settings, Arc::new(store.clone()))
}

/// A node with the run `r1`, whose container of the name given works.
async fn start(fake: &FakeRuntime, store: &FolderOutputStore) -> (TestActors, String) {
    let runs = runs(fake, store);
    let (flow, containers) = (runs.flow(), runs.containers());
    let test = TestActors::builder().with(move |node| node.host(flow).host(containers)).build().await.unwrap();
    let run = FlowRun::<AgentRun<TestRuns>>::named("r1");
    let spec: RunSpec = serde_json::from_value(json!({"harness": {"kind": "command", "argv": ["make"]},
        "image": "node-agent", "prompt": "Run the tests"}))
    .unwrap();
    let request = RunRequest::new(spec, Author::new("ann", ["a"]));
    test.create(&run, &FlowRun::<AgentRun<TestRuns>>::initial(request)).await;
    test.send(&run, FlowMsg::Continue).await;
    test.run_until_idle().await;
    let state: FlowState<RunRequest, Value> = test.state(&run).await;
    let setup: Value = state.result("setup").unwrap().unwrap();
    (test, format!("agent-{}", setup["container"].as_str().unwrap()))
}

/// The event `seq`, of some 360 bytes.
fn event(seq: u64) -> String {
    json!({"seq": seq, "time": "2026-12-12T10:00:00.000Z", "kind": "thought", "text": "x".repeat(280)}).to_string()
}

/// Readers that stop reading, as a browser that sleeps, hold a part of the file each and not the file.
#[tokio::test(start_paused = true)]
async fn readers_that_stop_hold_little_of_the_transcript() {
    let root = tempfile::tempdir().unwrap();
    let (fake, store) = (FakeRuntime::new(), FolderOutputStore::new(root.path()));
    let (test, name) = start(&fake, &store).await;
    fake.exit_with(&name, ContainerStatus::Exited { code: 0 });
    test.advance_time_by(Duration::from_secs(30)).await;
    let count = 31 * MIB as u64 / (event(10_000).len() as u64 + 1);
    let file = (1..=count).map(|seq| event(seq) + "\n").collect::<String>();
    assert!(file.len() > 30 * MIB, "{} bytes", file.len());
    store.put_file(&name, &CopyFile::new("/out/transcript.jsonl", file)).await.unwrap();

    let runs = runs(&FakeRuntime::new(), &store);
    ALLOCATOR.reset_peak_usage();
    let before = ALLOCATOR.current_usage();
    let mut readers: Vec<Transcript> = Vec::new();
    for _ in 0..READERS {
        let mut reader = runs.transcript(test.system(), "r1", 1).await.unwrap().unwrap();
        for seq in 1..=1000 {
            assert_eq!(reader.next().await.unwrap().unwrap().seq, seq);
        }
        readers.push(reader);
    }
    let peak = ALLOCATOR.peak_usage() - before;
    println!("{READERS} readers: {} KiB at most", peak / 1024);
    assert!(peak < 100_000_000, "{peak} bytes");

    // One of them reads on to the end.
    let rest: Vec<u64> = readers.pop().unwrap().map(|line| line.unwrap().seq).collect().await;
    assert_eq!(rest, (1001..=count).collect::<Vec<_>>());
}

/// 100 readers of the 90,000 stored events of a run that goes on elsewhere: how long they take to catch up, and how
/// late they are for the events after that. Run it with
/// `cargo test --release -p cicada-agents --test memory -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement on the clock of the machine, for a release build"]
async fn many_readers_of_a_log_catch_up() {
    const EVENTS: u64 = 90_000;
    let root = tempfile::tempdir().unwrap();
    let store = FolderOutputStore::new(root.path());
    let (test, name) = start(&FakeRuntime::new(), &store).await;
    let mut after: Option<LogCursor> = None;
    let mut append = async |seqs: std::ops::RangeInclusive<u64>| {
        let time = cicada::time::from_micros(1_764_000_000_000_000);
        let next = format!("1764000000:{}", seqs.end()).parse().unwrap();
        let lines = seqs.map(|seq| LogLine::new(time, LogStream::Out, event(seq))).collect();
        store.append_logs(&name, after.as_ref(), &LogPage::new(lines, next)).await.unwrap();
        after = Some(next);
    };
    for first in (1..EVENTS).step_by(500) {
        append(first..=first + 499).await;
    }

    let runs = runs(&FakeRuntime::new(), &store);
    // When each of the late events was stored.
    let stored: Arc<Mutex<Vec<Instant>>> = Arc::default();
    let start = Instant::now();
    let mut readers = Vec::new();
    for _ in 0..READERS {
        let stored = Arc::clone(&stored);
        let mut reader = runs.transcript(test.system(), "r1", 1).await.unwrap().unwrap();
        readers.push(tokio::spawn(async move {
            for seq in 1..=EVENTS {
                assert_eq!(reader.next().await.unwrap().unwrap().seq, seq);
            }
            let caught_up = start.elapsed();
            let mut late = Duration::ZERO;
            for at in 0..20 {
                assert_eq!(reader.next().await.unwrap().unwrap().seq, EVENTS + 1 + at);
                late = late.max(stored.lock().unwrap()[at as usize].elapsed());
            }
            (caught_up, late)
        }));
    }
    tokio::time::sleep(Duration::from_secs(5)).await;
    for seq in EVENTS + 1..=EVENTS + 20 {
        stored.lock().unwrap().push(Instant::now());
        append(seq..=seq).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let done: Vec<_> = join_all(readers).await.into_iter().map(Result::unwrap).collect();
    let caught_up = done.iter().map(|(caught_up, _)| *caught_up).max().unwrap();
    let late = done.iter().map(|(_, late)| *late).max().unwrap();
    println!("{READERS} readers: caught up on {EVENTS} events after {caught_up:?}, then at most {late:?} late");
    assert!(caught_up < Duration::from_secs(10), "{caught_up:?}");
    // The archiver takes up to 2 more seconds to store a line.
    assert!(late < Duration::from_secs(3), "{late:?}");
}
