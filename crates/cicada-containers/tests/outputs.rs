//! The container actor with an output store (ADR 0066), on virtual time with `TestActors`, the fake runtime and the
//! memory store: at an end the container ran for, the rest of its log and its job's outputs go into the store before
//! the end is recorded and sent with its report. One scenario of the spec per test, and the design's tests.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use cicada::prelude::*;
use cicada::runtime::NodeConfig;
use cicada::time::MAX_INSTANT;
use cicada_axum::{assert_message_sample, assert_state_sample};
use cicada_containers::{
    ArchiveSettings, Call, Container, ContainerActor, ContainerEnded, ContainerError, ContainerJob, ContainerMsg,
    ContainerProgress, ContainerRuntime, ContainerSettings, ContainerSpec, ContainerState, ContainerStatus,
    ContainerSummary, CopyFile, CopyLimits, CopyOut, ErrorKind, FailureKind, FakeRuntime, Goal, Inputs, Label,
    LogArchiver, LogCursor, LogEnd, LogPage, MemoryOutputStore, Method, NetworkRemoval, NetworkSpec, Outcome,
    OutputError, OutputErrorKind, OutputStore, Outputs, OutputsReport, PREFIX_LABEL, Phase, SkippedFile, StoredCopy,
    StoredFile, StoredLine, Swept, VolumeSpec,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Notify;

const SECOND: Duration = Duration::from_secs(1);
/// The container of `j1`.
const NAME: &str = "app-j1";

/// The request of a test container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Run {
    /// The image to run.
    image: String,
}

/// The test job: its outputs folder, or none, and the stored files of its inputs.
struct Job {
    outputs: Option<Outputs>,
    stored: Vec<StoredCopy>,
}

impl Job {
    /// Outputs at `/work/out` with the default limits.
    fn out() -> Self {
        Self { outputs: Some(Outputs::new("/work/out")), stored: Vec::new() }
    }

    /// Outputs at `/work/out` with at most `max_bytes` bytes.
    fn bytes(max_bytes: u64) -> Self {
        let mut outputs = Outputs::new("/work/out");
        outputs.limits = CopyLimits::new(1000, max_bytes);
        Self { outputs: Some(outputs), stored: Vec::new() }
    }

    /// No outputs, and `stored` copied in.
    fn copying(stored: Vec<StoredCopy>) -> Self {
        Self { outputs: None, stored }
    }
}

impl ContainerJob for Job {
    const TYPE: &'static str = "test.collect";
    /// The node's limit, which a test sets.
    const MAX_TURN: Option<Duration> = None;
    type Request = Run;

    fn spec(&self, name: &str, run: &Run) -> Result<ContainerSpec, String> {
        Ok(ContainerSpec::new(name, run.image.clone()))
    }

    fn outputs(&self, _: &Run) -> Option<Outputs> {
        self.outputs.clone()
    }

    fn inputs(&self, _: &str, _: &Run) -> Result<Inputs, String> {
        let mut inputs = Inputs::default();
        inputs.stored.clone_from(&self.stored);
        Ok(inputs)
    }
}

/// The target of the ends.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Watcher;

impl ActorRef for Watcher {
    const TYPE: &'static str = "test.watcher";
    type Message = WatcherMsg;
}

/// The messages of the target.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum WatcherMsg {
    /// A container's end.
    Ended(ContainerEnded),
    /// A container's progress.
    Progress(ContainerProgress),
}

/// What the target got, in order: `progress <seq>` or `end <key>`, and the ends.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct Got {
    /// The ends.
    ends: Vec<ContainerEnded>,
    /// What came, in order.
    order: Vec<String>,
}

struct WatcherActor;

impl Actor for WatcherActor {
    type Ref = Watcher;
    type State = Got;

    async fn handle(&self, turn: &mut Turn<Self>, message: WatcherMsg) -> HandlerResult {
        let state = turn.state_mut();
        match message {
            WatcherMsg::Ended(ended) => {
                state.order.push(format!("end {}", ended.key));
                state.ends.push(ended);
            }
            WatcherMsg::Progress(progress) => state.order.push(format!("progress {}", progress.seq)),
        }
        Ok(())
    }
}

type State = ContainerState<Run>;

/// The settings of most tests: ended containers stay until `Remove`, so a test can look at them.
fn settings() -> ContainerSettings {
    let mut settings = defaults();
    settings.remove_on_end = false;
    settings
}

/// The default settings, which remove a container at its end.
fn defaults() -> ContainerSettings {
    ContainerSettings::new("app-").unwrap()
}

/// A node that hosts `job` on `runtime` with `settings`, with `store` when given, and the target.
async fn harness_on(
    runtime: Arc<dyn ContainerRuntime>,
    store: Option<Arc<dyn OutputStore>>,
    settings: ContainerSettings,
    job: Job,
) -> TestActors {
    let test = TestActors::builder()
        .with(move |node| {
            let actor = ContainerActor::new(job, runtime, settings);
            let actor = match store {
                Some(store) => actor.with_store(store),
                None => actor,
            };
            node.host(actor).host(WatcherActor)
        })
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &Got::default()).await;
    test
}

/// A node with `job` on `fake` and `store`, with [`settings`].
async fn harness(fake: &FakeRuntime, store: &MemoryOutputStore, job: Job) -> TestActors {
    harness_on(Arc::new(fake.clone()), Some(Arc::new(store.clone())), settings(), job).await
}

/// The container keyed `key`, created, started and running.
async fn started(test: &TestActors, key: &str) -> Container<Job> {
    let container = Container::<Job>::named(key);
    test.create(&container, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&container, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;
    container
}

/// Writes `contents` to `path` of `app-j1`.
fn write(fake: &FakeRuntime, path: &str, contents: impl Into<Vec<u8>>) {
    fake.put_file(NAME, CopyFile::new(path, contents));
}

/// Exits `app-j1` with code 0 and runs the poll that sees it, and what follows at once.
async fn exit(test: &TestActors, fake: &FakeRuntime) {
    fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    test.advance_time_by(2 * SECOND).await;
}

async fn ends(test: &TestActors) -> Vec<ContainerEnded> {
    test.state::<_, Got>(&Watcher).await.ends
}

/// The one end the target got, with its report.
async fn the_end(test: &TestActors) -> (ContainerEnded, OutputsReport) {
    let ends = ends(test).await;
    assert_eq!(ends.len(), 1, "{ends:?}");
    let report = ends[0].end.outputs.clone().expect("an end with a report");
    (ends[0].clone(), report)
}

/// The texts of the stored log of `name`.
async fn stored_log(store: &dyn OutputStore, name: &str) -> Vec<String> {
    store.read_logs(name, 0, 100_000).await.unwrap().into_iter().map(|s| s.line.text).collect()
}

/// The paths of the stored files of `name`.
async fn stored_files(store: &dyn OutputStore, name: &str) -> Vec<String> {
    store.files(name).await.unwrap().into_iter().map(|f| f.path).collect()
}

fn count(fake: &FakeRuntime, of: fn(&Call) -> bool) -> usize {
    fake.calls().iter().filter(|call| of(call)).count()
}

fn copy_outs(fake: &FakeRuntime) -> usize {
    count(fake, |call| matches!(call, Call::CopyOut { .. }))
}

fn log_reads(fake: &FakeRuntime) -> usize {
    count(fake, |call| matches!(call, Call::LogsSince { .. }))
}

fn report(stored: u32, bytes: u64, skipped: &[(&str, &str)], error: Option<&str>) -> OutputsReport {
    OutputsReport {
        stored,
        bytes,
        skipped: skipped.len() as u32,
        first_skipped: skipped.iter().map(|(path, reason)| SkippedFile::new(*path, *reason)).collect(),
        error: error.map(str::to_owned),
        log_cut: false,
    }
}

/// Scenario: Outputs at the end.
#[tokio::test(start_paused = true)]
async fn the_rest_of_the_log_and_the_outputs_go_into_the_store_before_the_end() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::bytes(10)).await;
    let job = started(&test, "j1").await;
    fake.set_logs(NAME, "one\ntwo");
    write(&fake, "/work/out/a.txt", "hello");
    write(&fake, "/work/out/big", vec![b'x'; 20]);
    write(&fake, "/work/elsewhere", "not an output");
    exit(&test, &fake).await;

    let (ended, outputs) = the_end(&test).await;
    assert_eq!((ended.key.as_str(), ended.end.outcome, ended.end.code), ("j1", Outcome::Exited, Some(0)));
    assert_eq!(ended.end.logs, "one\ntwo\n", "the tail, as before");
    assert_eq!(outputs, report(1, 5, &[("/work/out/big", "20 bytes, more than the 5 left")], None));
    assert_eq!(stored_files(&store, NAME).await, ["/work/out/a.txt"]);
    assert_eq!(store.read_file(NAME, "/work/out/a.txt").await.unwrap().unwrap().contents, b"hello");
    assert_eq!(stored_log(&store, NAME).await, ["one", "two"]);

    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.pending, state.errors, state.armed), (Phase::Ended, None, 0, None));
    assert_eq!(state.end.as_ref(), Some(&ended.end), "the saved end is the sent one");
    let Some(Call::CopyOut { path, limits, .. }) = fake.calls().into_iter().find(|c| matches!(c, Call::CopyOut { .. }))
    else {
        panic!("no copy: {:?}", fake.calls())
    };
    assert_eq!((path.as_str(), limits), ("/work/out", CopyLimits::new(1000, 10)));
    assert_state_sample::<State>(&test.state_json(&job).await.unwrap());
    let mut sample = serde_json::to_value(&ended).unwrap();
    assert_eq!(
        sample["end"]["outputs"],
        json!({"stored": 1, "bytes": 5, "skipped": 1,
            "firstSkipped": [{"path": "/work/out/big", "reason": "20 bytes, more than the 5 left"}], "error": null, "logCut": false})
    );
    sample.as_object_mut().unwrap().insert("type".into(), json!("Ended"));
    assert_message_sample::<WatcherMsg>(&sample);
    assert!(test.failures().await.is_empty());
}

/// The defaults of an outputs folder.
#[test]
fn an_outputs_folder_has_64_mib_and_1000_files() {
    let outputs = Outputs::new("/work/out");
    assert_eq!((outputs.path.as_str(), outputs.limits), ("/work/out", CopyLimits::new(1000, 64 * 1024 * 1024)));
}

/// Scenario: A file the store refuses.
#[tokio::test(start_paused = true)]
async fn a_file_the_store_refuses_is_skipped_with_its_reason_and_the_others_are_stored() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    started(&test, "j1").await;
    for path in ["/work/out/a", "/work/out/b\u{1}c", "/work/out/d\0e", "/work/out/f"] {
        write(&fake, path, "x");
    }
    exit(&test, &fake).await;

    let (_, outputs) = the_end(&test).await;
    assert_eq!((outputs.stored, outputs.bytes, outputs.skipped, outputs.error), (2, 2, 2, None));
    assert_eq!(stored_files(&store, NAME).await, ["/work/out/a", "/work/out/f"]);
    let skipped: Vec<(&str, &str)> =
        outputs.first_skipped.iter().map(|s| (s.path.as_str(), s.reason.as_str())).collect();
    assert_eq!(
        skipped,
        [
            ("/work/out/b\u{1}c", "invalid: \"/work/out/b\\u{1}c\" has a control character"),
            ("/work/out/d\u{FFFD}e", "invalid: \"/work/out/d\\0e\" has a control character"),
        ],
        "a NUL in a path is stored as U+FFFD"
    );
}

/// More than 10 skipped entries: all are counted, the first 10 listed.
#[tokio::test(start_paused = true)]
async fn more_than_ten_skipped_are_counted_and_ten_are_listed() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let mut outputs = Outputs::new("/work/out");
    outputs.limits = CopyLimits::new(1000, 1).with_max_read(1000); // each skipped file is read too
    let test = harness(&fake, &store, Job { outputs: Some(outputs), stored: Vec::new() }).await;
    started(&test, "j1").await;
    for i in 10..22 {
        write(&fake, &format!("/work/out/f{i}"), "xx");
    }
    exit(&test, &fake).await;

    let (_, outputs) = the_end(&test).await;
    assert_eq!((outputs.stored, outputs.skipped, outputs.first_skipped.len()), (0, 12, 10));
    assert_eq!(outputs.first_skipped[0], SkippedFile::new("/work/out/f10", "2 bytes, more than the 1 left"));
    assert_eq!(outputs.first_skipped[9].path, "/work/out/f19");
}

/// Scenario: No store. And a store without an outputs folder stores the log only, with counts of 0.
#[tokio::test(start_paused = true)]
async fn without_a_store_the_end_has_no_outputs_and_without_a_folder_the_counts_are_zero() {
    let fake = FakeRuntime::new();
    let test = harness_on(Arc::new(fake.clone()), None, settings(), Job::out()).await;
    let job = started(&test, "j1").await;
    fake.set_logs(NAME, "one");
    write(&fake, "/work/out/a", "x");
    fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    assert_eq!(test.advance_time_by(2 * SECOND).await, 2, "the poll that records and sends, and the target's turn");
    let ended = ends(&test).await;
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].end.outputs, None);
    assert!(serde_json::to_value(&ended[0]).unwrap()["end"].get("outputs").is_none(), "absent on the wire");
    assert_eq!((log_reads(&fake), copy_outs(&fake)), (0, 0));
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Ended);

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::copying(Vec::new())).await;
    started(&test, "j1").await;
    fake.set_logs(NAME, "one");
    write(&fake, "/work/out/a", "x");
    exit(&test, &fake).await;
    let (_, outputs) = the_end(&test).await;
    assert_eq!(outputs, OutputsReport::default());
    assert_eq!(stored_log(&store, NAME).await, ["one"]);
    assert!(stored_files(&store, NAME).await.is_empty());
    assert_eq!(copy_outs(&fake), 0);
}

/// Ends the container did not run for never collect: a refused spec, a missing container, too many errors.
#[tokio::test(start_paused = true)]
async fn ends_the_container_did_not_run_for_carry_no_outputs() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    let refused = Container::<Job>::named("a/b");
    test.create(&refused, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&refused, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;
    let missing = started(&test, "j2").await;
    fake.remove("app-j2").await.unwrap();
    test.advance_time_by(2 * SECOND).await;
    let stopped = Container::<Job>::named("j3");
    test.create(&stopped, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&stopped, ContainerMsg::Stop).await;
    test.send(&stopped, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;

    let ends = ends(&test).await;
    assert_eq!(ends.len(), 3, "{ends:?}");
    assert!(ends.iter().all(|ended| ended.end.outputs.is_none()), "{ends:?}");
    assert_eq!((log_reads(&fake), copy_outs(&fake)), (0, 0));
    assert_eq!(test.state::<_, State>(&missing).await.phase, Phase::Ended);
}

/// Scenario: Start during the collection, then a Remove. And a state in `Collecting` passes its sample.
#[tokio::test(start_paused = true)]
async fn a_start_during_the_collection_gets_the_end_once_after_it() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    let job = started(&test, "j1").await;
    write(&fake, "/work/out/a", "x");
    fake.fail_always(Method::CopyOut, ErrorKind::DaemonUnavailable);
    exit(&test, &fake).await;

    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.end.is_none(), state.errors), (Phase::Collecting, true, 1));
    assert_eq!(state.pending.as_ref().map(|end| end.outcome), Some(Outcome::Exited));
    let collecting = test.state_json(&job).await.unwrap();
    assert_eq!(collecting["pending"]["outcome"], "exited");
    assert!(collecting["pending"].get("outputs").is_none());
    assert_state_sample::<State>(&collecting);
    assert!(ends(&test).await.is_empty(), "no end before the collection finished");

    // A second Start names a type the target does not take: the end goes to the first one.
    test.send(&job, ContainerMsg::start(&Watcher, "Elsewhere").unwrap()).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.goal, state.errors), (Phase::Collecting, Some(Goal::Run), 1));
    assert!(ends(&test).await.is_empty());
    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Exited { code: 0 }, "not removed yet");

    fake.clear_failures();
    test.advance_time_by(8 * SECOND).await;

    let (ended, outputs) = the_end(&test).await;
    assert_eq!((ended.end.outcome, outputs.stored, outputs.error), (Outcome::Exited, 1, None));
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(ends(&test).await.len(), 1, "no second end");
    let state: State = test.state(&job).await;
    assert_eq!(
        (state.phase, state.undelivered, state.target.unwrap().message_type),
        (Phase::Removed, None, "Ended".into())
    );
    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing);
    assert_eq!(stored_files(&store, NAME).await, ["/work/out/a"], "the store outlives the container");
}

/// A `Remove` of a running container collects before it removes, and the same `Remove` again changes nothing.
#[tokio::test(start_paused = true)]
async fn a_remove_before_the_end_collects_first() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    let job = started(&test, "j1").await;
    write(&fake, "/work/out/a", "x");
    fake.fail_always(Method::CopyOut, ErrorKind::DaemonUnavailable);
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.goal), (Phase::Collecting, Some(Goal::Remove)));
    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Exited { code: 143 }, "not removed yet");

    fake.clear_failures();
    test.send(&job, ContainerMsg::Remove).await;
    test.advance_time_by(8 * SECOND).await;
    let (ended, outputs) = the_end(&test).await;
    assert_eq!((ended.end.outcome, outputs), (Outcome::Stopped, report(1, 1, &[], None)));
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
    let calls = fake.calls();
    let last_copy = calls.iter().rposition(|c| matches!(c, Call::CopyOut { .. })).unwrap();
    let remove = calls.iter().position(|c| matches!(c, Call::Remove(_))).unwrap();
    assert!(last_copy < remove, "removed after the collection: {calls:?}");
}

/// A container that printed ten times the cap: the end comes after the turns of the cap, not of the log, the store
/// holds the cap, and the end, its outputs whole, says that the log is cut. A log of exactly the cap is not cut.
#[tokio::test(start_paused = true)]
async fn a_log_past_the_cap_is_cut_and_does_not_hold_up_the_end() {
    let mut lines = settings();
    lines.stored_log_lines = 12_000;
    let mut bytes = settings();
    bytes.stored_log_bytes = 12_000 * 6;
    for settings in [lines, bytes] {
        for (printed, cut) in [(120_000, true), (12_000, false)] {
            let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
            let shared: Arc<dyn OutputStore> = Arc::new(store.clone());
            let test = harness_on(Arc::new(fake.clone()), Some(shared), settings.clone(), Job::out()).await;
            let job = started(&test, "j1").await;
            let log: Vec<String> = (0..printed).map(|i| format!("{i:06}")).collect();
            fake.set_logs(NAME, log.join("\n"));
            write(&fake, "/work/out/a", "x");
            fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
            tokio::time::sleep(2 * SECOND).await;
            // The poll that sees the exit, 10,000 lines, then the last 2,000 and the copy.
            for _ in 0..3 {
                assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
            }
            assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Ended, "after 3 turns");
            test.run_until_idle().await;

            let (ended, mut outputs) = the_end(&test).await;
            assert_eq!(ended.end.outcome, Outcome::Exited);
            assert_eq!(outputs.log_cut, cut, "{printed} lines");
            assert!(ended.end.logs.ends_with(&format!("{:06}\n", printed - 1)), "the end's own tail is the last lines");
            outputs.log_cut = false;
            assert_eq!(outputs, report(1, 1, &[], None), "the outputs are collected all the same");
            let end = store.log_end(NAME).await.unwrap();
            assert_eq!((end.lines, end.bytes, end.cut), (12_000, 72_000, cut));
            assert_eq!(stored_log(&store, NAME).await, log[..12_000]);
        }
    }
}

/// A log that the archiver cut while the container ran is reported as cut by every end of the collection, also by one
/// that never got to the log: Docker does not answer any more, or cannot look at the label, another job took the name,
/// or a `Remove` came.
#[tokio::test(start_paused = true)]
async fn a_cut_log_is_reported_as_cut_whatever_ends_the_collection() {
    type Fault = fn(&FakeRuntime);
    let faults: [(&str, Fault); 4] = [
        ("failed 10 times in a row", |fake| fake.fail_always(Method::List, ErrorKind::DaemonUnavailable)),
        ("unsupported", |fake| fake.fail_always(Method::List, ErrorKind::Unsupported)),
        ("is taken", |_| {}),
        ("a Remove ended the collection", |_| {}),
    ];
    for (error, fault) in faults {
        for cut in [true, false] {
            let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
            let test = harness(&fake, &store, Job::out()).await;
            let job = started(&test, "j1").await;
            fake.set_logs(NAME, vec!["x"; 50_000].join("\n"));
            let mut page = fake.logs_since(NAME, None, 500).await.unwrap();
            page.cut = cut;
            store.append_logs(NAME, None, &page).await.unwrap();
            fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
            tokio::time::sleep(2 * SECOND).await;
            assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the poll that sees the exit");
            assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Collecting);
            fault(&fake);
            if error == "is taken" {
                fake.remove(NAME).await.unwrap();
                fake.create(&ContainerSpec::new(NAME, "alpine:3")).await.unwrap();
            }
            if error.contains("Remove") {
                // The poll that waits would read the log first.
                let mut state: State = test.state(&job).await;
                state.pending.as_mut().unwrap().outputs =
                    Some(report(0, 0, &[], Some(&format!("(no outputs: {error})"))));
                (state.armed, state.due) = (None, None);
                let other = harness(&fake, &store, Job::out()).await;
                other.create(&job, &state).await;
                other.send(&job, ContainerMsg::Check).await;
                other.run_until_idle().await;
                let (_, outputs) = the_end(&other).await;
                assert_eq!(outputs.log_cut, cut, "{error}");
                continue;
            }
            test.advance_time_by(3600 * SECOND).await;
            let (ended, outputs) = the_end(&test).await;
            assert_eq!(ended.end.outcome, Outcome::Exited);
            assert!(outputs.error.as_ref().is_some_and(|e| e.contains(error)), "{error}: {outputs:?}");
            assert_eq!(outputs.log_cut, cut, "{error}");
        }
    }
}

/// A cut that the actor saw is in its state, so an end that asks no store says it too: here an actor without a store
/// takes over, or one whose prefix changed.
#[tokio::test(start_paused = true)]
async fn a_cut_the_actor_saw_is_reported_without_the_store() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let mut capped = settings();
    capped.stored_log_lines = 1_000;
    let shared: Arc<dyn OutputStore> = Arc::new(store.clone());
    let test = harness_on(Arc::new(fake.clone()), Some(shared.clone()), capped, Job::out()).await;
    let job = started(&test, "j1").await;
    fake.set_logs(NAME, vec!["x"; 2_000].join("\n"));
    fake.fail_always(Method::CopyOut, ErrorKind::DaemonUnavailable);
    exit(&test, &fake).await;
    let mut state: State = test.state(&job).await;
    assert_eq!((state.phase, state.log_cut), (Phase::Collecting, true), "the copy backs off");
    (state.armed, state.due) = (None, None); // the poll stays behind

    let mut long = settings();
    long.prefix = "x".repeat(300);
    for (store, settings) in [(None, settings()), (Some(shared), long)] {
        let test = harness_on(Arc::new(fake.clone()), store, settings, Job::out()).await;
        test.create(&job, &state).await;
        test.send(&job, ContainerMsg::Check).await;
        test.run_until_idle().await;
        let (_, outputs) = the_end(&test).await;
        assert!(outputs.error.is_some() && outputs.log_cut, "{outputs:?}");
    }
}

/// A store that keeps only the lines that start with `k`, as the one of an agent run drops its `delta` events;
/// each call of its log takes the given time.
struct Dropping(MemoryOutputStore, Duration);

#[async_trait]
impl OutputStore for Dropping {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        tokio::time::sleep(self.1).await;
        self.0.log_end(container).await
    }

    async fn append_logs(&self, name: &str, after: Option<&LogCursor>, page: &LogPage) -> Result<u64, OutputError> {
        tokio::time::sleep(self.1).await;
        let mut kept =
            LogPage::new(page.lines.iter().filter(|l| l.text.starts_with('k')).cloned().collect(), page.next);
        kept.cut = page.cut;
        self.0.append_logs(name, after, &kept).await
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.0.read_logs(container, from, limit).await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        self.0.put_file(container, file).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.0.files(container).await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.0.read_file(container, path).await
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.0.remove(container).await
    }
}

/// Lines the store drops bound the collection too, across its turns: past the cap in lines read or in bytes read, the
/// log is cut and the end goes out. What was read before the end does not count, and a log of exactly the cap is whole.
#[tokio::test(start_paused = true)]
async fn a_store_that_drops_lines_does_not_hold_up_the_end() {
    let mut lines = settings();
    lines.stored_log_lines = 12_000;
    let mut bytes = settings();
    bytes.stored_log_bytes = 12_000 * 6;
    for settings in [lines, bytes] {
        // The lines printed, those of them an archiver read while the container ran, and what the end must say.
        for (printed, before, cut) in [(120_000, 0, true), (12_000, 0, false), (20_000, 8_000, false)] {
            let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
            let dropping = Arc::new(Dropping(store.clone(), Duration::ZERO));
            let runtime = Arc::new(fake.clone());
            let test = harness_on(runtime, Some(dropping.clone()), settings.clone(), Job::out()).await;
            let job = started(&test, "j1").await;
            // Every tenth line is kept.
            let line = |i| if i % 10 == 0 { "keep 1" } else { "drop 1" };
            let log: Vec<_> = (0..printed).map(line).collect();
            fake.set_logs(NAME, log.join("\n"));
            for _ in 0..before / 500 {
                let after = store.log_end(NAME).await.unwrap().cursor;
                let page = fake.logs_since(NAME, after, 500).await.unwrap();
                dropping.append_logs(NAME, after.as_ref(), &page).await.unwrap();
            }
            write(&fake, "/work/out/a", "x");
            fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
            tokio::time::sleep(2 * SECOND).await;
            for _ in 0..3 {
                assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
            }
            assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Ended, "after 3 turns");
            test.run_until_idle().await;

            let (_, mut outputs) = the_end(&test).await;
            assert_eq!(outputs.log_cut, cut, "{printed} lines, {before} read before the end");
            outputs.log_cut = false;
            assert_eq!(outputs, report(1, 1, &[], None));
            let end = store.log_end(NAME).await.unwrap();
            assert_eq!((end.lines, end.cut), ((before + 12_000) / 10, cut));
        }
    }
}

/// An archiver that stores the same log at the same time: a page it was first to store, and a mark it was first to
/// overtake, do not make the actor read on past the cap. The end goes out after the turns of the cap.
#[tokio::test(start_paused = true)]
async fn an_archiver_at_work_on_a_dropped_log_does_not_hold_up_the_end() {
    let ms = Duration::from_millis;
    for (read, call) in [(10, 10), (30, 10), (10, 50), (11, 10), (10, 11), (30, 7)] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let dropping = Arc::new(Dropping(store.clone(), ms(call)));
        let gate = Arc::new(Notify::new());
        let gated = Gated { fake: fake.clone(), slow: "", gate, begun: Arc::default(), log_read: ms(read) };
        let runtime = Arc::new(gated);
        let mut settings = settings();
        settings.stored_log_lines = 12_000;
        let test = harness_on(runtime.clone(), Some(dropping.clone()), settings, Job::out()).await;
        let job = started(&test, "j1").await;
        write(&fake, "/work/out/a", "x");
        fake.set_logs(NAME, vec!["drop"; 200_000].join("\n"));
        fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
        tokio::time::sleep(2 * SECOND).await;
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the poll that sees the exit");
        let archiver = LogArchiver::new(runtime, dropping, "app-", ArchiveSettings::new()).unwrap();
        let archiving = tokio::spawn(archiver.run(std::future::pending::<()>()));
        // 10,000 lines, then the last 2,000, the look for more and the copy.
        for _ in 0..2 {
            assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
        }
        let state: State = test.state(&job).await;
        assert_eq!(state.phase, Phase::Ended, "reads of {read} ms, store calls of {call} ms: {}", state.log_lines_read);
        assert_eq!(state.log_lines_read, 12_500, "one page more than the cap");
        archiving.abort();
        test.run_until_idle().await;
        let (_, mut outputs) = the_end(&test).await;
        assert!(outputs.log_cut, "the actor left lines unread");
        outputs.log_cut = false;
        assert_eq!(outputs, report(1, 1, &[], None), "the outputs are collected all the same");
    }
}

/// Scenario: An end saved by 0.22.
#[tokio::test(start_paused = true)]
async fn an_end_saved_by_022_collects_nothing_and_sends_no_second_end() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    fake.create(&ContainerSpec::new(NAME, "alpine:3")).await.unwrap();
    fake.start(NAME).await.unwrap();
    fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    let job = Container::<Job>::named("j1");
    let saved = json!({"request": {"image": "alpine:3"}, "goal": "run", "phase": "ended",
        "target": {"to": "test.watcher/_", "messageType": "Ended"}, "deadline": null,
        "end": {"outcome": "exited", "code": 0, "kind": null, "reason": "exited with code 0", "logs": ""},
        "undelivered": null, "armed": null, "due": null, "errors": 0, "progressSeq": 0, "progressHash": null});
    test.create(&job, &saved).await;
    test.send(&job, ContainerMsg::Check).await;
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;

    assert!(ends(&test).await.is_empty());
    assert_eq!((log_reads(&fake), copy_outs(&fake)), (0, 0));
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.end.unwrap().outputs), (Phase::Removed, None));
}

/// A long log is stored across turns, at most 20 pages of 500 lines in each.
#[tokio::test(start_paused = true)]
async fn a_long_log_is_drained_across_several_turns() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    let job = started(&test, "j1").await;
    let lines: Vec<String> = (0..25_000).map(|i| format!("l{i}")).collect();
    fake.set_logs(NAME, lines.join("\n"));
    fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    tokio::time::sleep(2 * SECOND).await;

    // The poll that sees the exit, then one turn per 20 pages.
    let mut reads = Vec::new();
    for _ in 0..4 {
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
        reads.push(log_reads(&fake));
    }
    assert_eq!(reads, [0, 20, 40, 51], "10 000, 10 000, then 5 000 lines and a short page");
    let state: State = test.state(&job).await;
    assert_eq!(state.phase, Phase::Ended);
    assert_eq!(stored_log(&store, NAME).await, lines);
    let max = fake.calls().into_iter().filter_map(|c| match c {
        Call::LogsSince { max_lines, .. } => Some(max_lines),
        _ => None,
    });
    assert!(max.into_iter().all(|m| m == 500));
}

/// A node whose `j1` printed 50 000 lines, wrote one output and ended; it is collecting, 10 000 lines in.
async fn collecting() -> (FakeRuntime, MemoryOutputStore, TestActors, Container<Job>) {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    let job = started(&test, "j1").await;
    fake.set_logs(NAME, vec!["x"; 50_000].join("\n"));
    write(&fake, "/work/out/a", "x");
    fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    tokio::time::sleep(2 * SECOND).await;
    // The poll that sees the exit, then one collecting turn of 20 pages.
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Collecting);
    assert_eq!(log_reads(&fake), 20);
    (fake, store, test, job)
}

/// A `Remove` sent while the actor collects ends the collection: the next poll reads no more of the log, makes no copy
/// and sends the end, which says so; then the container is removed.
#[tokio::test(start_paused = true)]
async fn a_remove_during_the_collection_ends_it_at_the_next_poll() {
    let (fake, store, test, job) = collecting().await;
    // The poll in the mailbox before the message collects once more; the one the message arms ends it.
    test.send(&job, ContainerMsg::Remove).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    assert_eq!((log_reads(&fake), ends(&test).await.len()), (40, 0));
    test.run_until_idle().await;

    assert_eq!((log_reads(&fake), copy_outs(&fake)), (40, 0), "nothing more is collected");
    let (ended, outputs) = the_end(&test).await;
    assert_eq!((ended.end.outcome, ended.end.code), (Outcome::Exited, Some(0)), "the outcome stays");
    assert_eq!(outputs, report(0, 0, &[], Some("(no outputs: a Remove ended the collection)")));
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing);
    assert_eq!(stored_log(&store, NAME).await.len(), 20_000, "what was stored stays");
}

/// A `Stop` sent while the actor collects moves the goal and loses nothing: its sender cannot know that the container
/// had just ended by itself.
#[tokio::test(start_paused = true)]
async fn a_stop_during_the_collection_keeps_all_outputs() {
    let (fake, store, test, job) = collecting().await;
    test.send(&job, ContainerMsg::Stop).await;
    test.run_until_idle().await;

    let (ended, outputs) = the_end(&test).await;
    assert_eq!((ended.end.outcome, ended.end.code), (Outcome::Exited, Some(0)), "it ended by itself");
    assert_eq!(outputs, report(1, 1, &[], None));
    assert_eq!(stored_log(&store, NAME).await.len(), 50_000);
    assert_eq!(stored_files(&store, NAME).await, ["/work/out/a"]);
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.goal), (Phase::Ended, Some(Goal::Stop)));
    assert_eq!(count(&fake, |c| matches!(c, Call::Stop { .. })), 0, "there is nothing to stop");
    assert!(test.failures().await.is_empty());
}

/// An output store whose first `append_logs` stores the same page first, as a log archiver running next to the actor
/// would, so the actor's append fails with `Conflict`; whose `put_file` fails with `Unavailable` a number of times; and
/// whose `log_end` and `files` never answer when told so.
#[derive(Default)]
struct Racing {
    store: MemoryOutputStore,
    races: AtomicUsize,
    unavailable: AtomicUsize,
    log_end_hangs: bool,
    files_hangs: bool,
}

#[async_trait]
impl OutputStore for Racing {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        if self.log_end_hangs {
            std::future::pending::<()>().await;
        }
        self.store.log_end(container).await
    }

    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        if self.races.fetch_sub(1, Ordering::SeqCst) > 0 {
            self.store.append_logs(container, after, page).await?;
        }
        self.store.append_logs(container, after, page).await
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.store.read_logs(container, from, limit).await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        if self.unavailable.load(Ordering::SeqCst) > 0 {
            self.unavailable.fetch_sub(1, Ordering::SeqCst);
            return Err(OutputError::new(OutputErrorKind::Unavailable, "the store is down"));
        }
        self.store.put_file(container, file).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        if self.files_hangs {
            std::future::pending::<()>().await;
        }
        self.store.files(container).await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.store.read_file(container, path).await
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.store.remove(container).await
    }
}

/// A log archiver next to the actor: what it stored is not stored again, also when it races the end's append.
#[tokio::test(start_paused = true)]
async fn a_running_archiver_and_the_end_store_each_line_once() {
    let fake = FakeRuntime::new();
    let racing = Arc::new(Racing { races: AtomicUsize::new(1), ..Racing::default() });
    let store = racing.store.clone();
    let test = harness_on(Arc::new(fake.clone()), Some(racing.clone()), settings(), Job::out()).await;
    started(&test, "j1").await;
    fake.set_logs(NAME, "a\nb");
    let archiver =
        LogArchiver::new(Arc::new(fake.clone()), Arc::new(store.clone()), "app-", ArchiveSettings::new()).unwrap();
    archiver.run(tokio::time::sleep(SECOND)).await;
    assert_eq!(stored_log(&store, NAME).await, ["a", "b"], "the archiver followed the running container");
    assert!(fake.list(&Label::new(PREFIX_LABEL, "app-")).await.unwrap().iter().any(|c| c.name == NAME));

    fake.set_logs(NAME, "a\nb\nc\nd");
    exit(&test, &fake).await;
    assert_eq!(stored_log(&store, NAME).await, ["a", "b", "c", "d"], "each line once");
    let (_, outputs) = the_end(&test).await;
    assert_eq!(outputs.error, None);
}

/// A copy that fails with `DaemonUnavailable` counts, backs off and succeeds on the next poll.
#[tokio::test(start_paused = true)]
async fn a_daemon_error_of_the_copy_retries_and_then_succeeds() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    let job = started(&test, "j1").await;
    write(&fake, "/work/out/a", "abc");
    fake.fail_next(Method::CopyOut, ErrorKind::DaemonUnavailable);
    exit(&test, &fake).await;
    assert_eq!(test.state::<_, State>(&job).await.errors, 1);
    test.advance_time_by(3 * SECOND).await;
    assert!(ends(&test).await.is_empty(), "the backoff after one error is 4 s");
    test.advance_time_by(SECOND).await;
    let (_, outputs) = the_end(&test).await;
    assert_eq!(outputs, report(1, 3, &[], None));
    assert_eq!(test.state::<_, State>(&job).await.errors, 0);
}

/// Scenario: A store that comes back.
#[tokio::test(start_paused = true)]
async fn a_store_that_comes_back_gets_the_files_and_the_end_has_no_error() {
    let fake = FakeRuntime::new();
    let racing = Arc::new(Racing { unavailable: AtomicUsize::new(2), ..Racing::default() });
    let store = racing.store.clone();
    let test = harness_on(Arc::new(fake.clone()), Some(racing), settings(), Job::out()).await;
    started(&test, "j1").await;
    write(&fake, "/work/out/a", "abc");
    exit(&test, &fake).await;
    test.advance_time_by(4 * SECOND).await;
    assert!(ends(&test).await.is_empty(), "two polls failed");
    test.advance_time_by(8 * SECOND).await;
    let (_, outputs) = the_end(&test).await;
    assert_eq!(outputs, report(1, 3, &[], None));
    assert_eq!(stored_files(&store, NAME).await, ["/work/out/a"]);
    assert_eq!(copy_outs(&fake), 3);
}

/// Scenario: Errors while outputs are collected.
#[tokio::test(start_paused = true)]
async fn too_many_errors_while_collecting_deliver_the_end_with_its_outcome_and_the_error() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let mut settings = settings();
    settings.max_errors = 3;
    let test = harness_on(Arc::new(fake.clone()), Some(Arc::new(store.clone())), settings, Job::out()).await;
    started(&test, "j1").await;
    fake.set_logs(NAME, "kept");
    fake.fail_always(Method::CopyOut, ErrorKind::DaemonUnavailable);
    exit(&test, &fake).await;
    test.advance_time_by(4 * SECOND + 8 * SECOND).await;

    let (ended, outputs) = the_end(&test).await;
    assert_eq!((ended.end.outcome, ended.end.code, ended.end.kind), (Outcome::Exited, Some(0), None));
    let error = outputs.error.clone().unwrap();
    assert!(error.starts_with("(no outputs: failed 3 times in a row: daemon unavailable: "), "{error}");
    assert_eq!((outputs.stored, outputs.skipped), (0, 0));
    assert_eq!(copy_outs(&fake), 3);
    assert_eq!(stored_log(&store, NAME).await, ["kept"], "the log stored before the errors stays");
}

/// Scenario: The container is removed at its end once its log and outputs are in the store, and a retention counts from
/// there.
#[tokio::test(start_paused = true)]
async fn a_container_is_removed_at_its_end_after_its_log_and_outputs_are_stored() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let mut settings = defaults();
    settings.output_retention = Some(DAY);
    let test = harness_on(Arc::new(fake.clone()), Some(Arc::new(store.clone())), settings, Job::out()).await;
    let job = started(&test, "j1").await;
    fake.set_logs(NAME, "one\ntwo");
    write(&fake, "/work/out/a", "abc");
    exit(&test, &fake).await;

    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing);
    assert_eq!(the_end(&test).await.1, report(1, 3, &[], None));
    assert_eq!(stored_files(&store, NAME).await, ["/work/out/a"]);
    assert_eq!(stored_log(&store, NAME).await, ["one", "two"]);
    let until = cicada::time::add(test.now(), DAY).unwrap();
    assert_eq!(test.state::<_, State>(&job).await.outputs_until, Some(until));

    test.send(&job, ContainerMsg::Remove).await;
    test.advance_time_by(DAY - SECOND).await;
    assert!(kept(&store).await, "a later `Remove` does not move it");
    test.advance_time_by(SECOND).await;
    assert!(!kept(&store).await);
    assert_eq!(ends(&test).await.len(), 1);
    assert!(test.failures().await.is_empty());
}

/// Scenario: The outputs could not be collected: the container, which holds the only copy, stays until `Remove`.
#[tokio::test(start_paused = true)]
async fn a_container_whose_outputs_were_not_collected_stays_until_remove() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let mut settings = defaults();
    settings.max_errors = 2;
    let test = harness_on(Arc::new(fake.clone()), Some(Arc::new(store.clone())), settings, Job::out()).await;
    let job = started(&test, "j1").await;
    fake.fail_always(Method::CopyOut, ErrorKind::DaemonUnavailable);
    exit(&test, &fake).await;
    test.advance_time_by(3600 * SECOND).await;
    assert!(the_end(&test).await.1.error.is_some());
    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Exited { code: 0 });

    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing);
}

/// Scenario: The tail could not be read and the runtime has no `logs_since`: nobody has the log, so the container stays
/// until `Remove`, also when the end keeps no log at all.
#[tokio::test(start_paused = true)]
async fn a_container_whose_log_was_neither_read_nor_stored_stays_until_remove() {
    for log_bytes in [defaults().log_bytes, 0] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let mut settings = defaults();
        (settings.max_errors, settings.log_bytes) = (2, log_bytes);
        let test = harness_on(Arc::new(fake.clone()), Some(Arc::new(store.clone())), settings, Job::out()).await;
        let job = started(&test, "j1").await;
        fake.set_logs(NAME, "the only copy");
        fake.fail_always(Method::Logs, ErrorKind::Other);
        fake.fail_always(Method::LogsSince, ErrorKind::Unsupported);
        exit(&test, &fake).await;
        test.advance_time_by(3600 * SECOND).await;
        let (ended, outputs) = the_end(&test).await;
        assert_eq!(ended.end.logs.starts_with("(no logs: error"), log_bytes > 0, "{}", ended.end.logs);
        assert_eq!(outputs, report(0, 0, &[], None), "the outputs themselves were collected");
        assert!(stored_log(&store, NAME).await.is_empty());
        assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Exited { code: 0 }, "log_bytes {log_bytes}");

        test.send(&job, ContainerMsg::Remove).await;
        test.run_until_idle().await;
        assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing);
    }
}

/// The tail could not be read and the stored log was cut: nobody else has the end of the log, so the container stays.
#[tokio::test(start_paused = true)]
async fn a_container_whose_log_was_cut_and_not_read_stays_until_remove() {
    for unread in [true, false] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let mut settings = defaults();
        (settings.max_errors, settings.stored_log_lines) = (2, 1);
        let test = harness_on(Arc::new(fake.clone()), Some(Arc::new(store.clone())), settings, Job::out()).await;
        started(&test, "j1").await;
        fake.set_logs(NAME, "one\ntwo");
        if unread {
            fake.fail_always(Method::Logs, ErrorKind::Other);
        }
        exit(&test, &fake).await;
        test.advance_time_by(3600 * SECOND).await;
        let (_, outputs) = the_end(&test).await;
        assert_eq!((outputs.error.clone(), outputs.log_cut), (None, true), "{outputs:?}");
        assert_eq!(fake.inspect(NAME).await.unwrap() != ContainerStatus::Missing, unread);
    }
}

/// Scenario: An unread tail is no loss when the whole log is in the store, nor is a log the runtime can never read:
/// the container goes at its end.
#[tokio::test(start_paused = true)]
async fn a_container_whose_log_is_stored_or_can_never_be_read_is_removed_at_its_end() {
    for (logs, logs_since, stored) in [
        (Some(ErrorKind::Other), None, vec!["a line"]),
        (Some(ErrorKind::Unsupported), Some(ErrorKind::Unsupported), Vec::new()),
        (None, Some(ErrorKind::Unsupported), Vec::new()),
    ] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let mut settings = defaults();
        settings.max_errors = 2;
        let test = harness_on(Arc::new(fake.clone()), Some(Arc::new(store.clone())), settings, Job::out()).await;
        started(&test, "j1").await;
        fake.set_logs(NAME, "a line");
        logs.into_iter().for_each(|kind| fake.fail_always(Method::Logs, kind));
        logs_since.into_iter().for_each(|kind| fake.fail_always(Method::LogsSince, kind));
        exit(&test, &fake).await;
        test.advance_time_by(3600 * SECOND).await;
        assert_eq!(the_end(&test).await.1, report(0, 0, &[], None));
        assert_eq!(stored_log(&store, NAME).await, stored);
        assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing, "{logs:?}, {logs_since:?}");
    }
}

/// Scenario: A bad outputs path. And a runtime without `copy_out` ends the collection at once; one without
/// `logs_since` skips the log.
#[tokio::test(start_paused = true)]
async fn a_bad_path_and_a_missing_copy_end_the_collection_at_once_and_a_missing_log_is_skipped() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job { outputs: Some(Outputs::new("work/out")), stored: Vec::new() }).await;
    let job = started(&test, "j1").await;
    exit(&test, &fake).await;
    let (_, outputs) = the_end(&test).await;
    let expected = "(no outputs: invalid spec: copy out of app-j1: relative path work/out)";
    assert_eq!(outputs, report(0, 0, &[], Some(expected)));
    assert_eq!((copy_outs(&fake), test.state::<_, State>(&job).await.errors), (1, 0));

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    started(&test, "j1").await;
    fake.fail_always(Method::CopyOut, ErrorKind::Unsupported);
    exit(&test, &fake).await;
    let (_, outputs) = the_end(&test).await;
    assert!(outputs.error.unwrap().starts_with("(no outputs: unsupported: "));
    assert_eq!(copy_outs(&fake), 1);

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    started(&test, "j1").await;
    fake.set_logs(NAME, "never stored");
    write(&fake, "/work/out/a", "x");
    fake.fail_always(Method::LogsSince, ErrorKind::Unsupported);
    exit(&test, &fake).await;
    let (_, outputs) = the_end(&test).await;
    assert_eq!(outputs, report(1, 1, &[], None));
    assert!(stored_log(&store, NAME).await.is_empty());
}

/// Scenario: A container removed during the collection.
#[tokio::test(start_paused = true)]
async fn a_container_removed_during_the_collection_delivers_what_is_stored() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    started(&test, "j1").await;
    fake.set_logs(NAME, "kept");
    write(&fake, "/work/out/a", "x");
    fake.fail_next(Method::CopyOut, ErrorKind::DaemonUnavailable);
    exit(&test, &fake).await;
    fake.remove(NAME).await.unwrap();
    test.advance_time_by(4 * SECOND).await;

    let (ended, outputs) = the_end(&test).await;
    assert_eq!(ended.end.outcome, Outcome::Exited);
    assert_eq!(outputs, report(0, 0, &[], Some("(no outputs: conflict: no container app-j1)")));
    assert_eq!(stored_log(&store, NAME).await, ["kept"]);
}

/// The name changes hands while a collection backs off: the end keeps its outcome and its own log's tail, its report
/// names the taken name, nothing of the other job's container is read or stored, and the retention leaves the name.
#[tokio::test(start_paused = true)]
async fn a_name_taken_during_the_collection_stores_nothing_of_the_other_job() {
    let fake = FakeRuntime::new();
    let racing = Arc::new(Racing { unavailable: AtomicUsize::new(1), ..Racing::default() });
    let store = racing.store.clone();
    let test = harness_on(Arc::new(fake.clone()), Some(racing), retained(DAY), Job::out()).await;
    let job = started(&test, "j1").await;
    fake.set_logs(NAME, "ours");
    write(&fake, "/work/out/a", "ours");
    exit(&test, &fake).await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Collecting, "the store failed once");
    let (reads, copies) = (log_reads(&fake), copy_outs(&fake));

    fake.remove(NAME).await.unwrap();
    fake.create(&ContainerSpec::new(NAME, "alpine:3")).await.unwrap();
    fake.start(NAME).await.unwrap();
    fake.set_logs(NAME, "ours\ntheirs\n");
    write(&fake, "/work/out/b", "theirs");
    test.advance_time_by(4 * SECOND).await;

    let (ended, outputs) = the_end(&test).await;
    assert_eq!((ended.end.outcome, ended.end.code, ended.end.logs.as_str()), (Outcome::Exited, Some(0), "ours\n"));
    let error = "(no outputs: the container name app-j1 is taken: the container that has it does not carry the label \
                 cicada.container.prefix=app-)";
    assert_eq!(outputs, report(0, 0, &[], Some(error)));
    assert_eq!((log_reads(&fake), copy_outs(&fake)), (reads, copies), "nothing of the other's is read");
    assert_eq!(stored_log(&store, NAME).await, ["ours"], "what was stored before stays");
    assert!(stored_files(&store, NAME).await.is_empty());

    store.put_file(NAME, &CopyFile::new("/work/out/b", "theirs")).await.unwrap();
    test.send(&job, ContainerMsg::Remove).await;
    test.advance_time_by(30 * DAY).await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Running, "not removed here");
    assert_eq!(stored_files(&store, NAME).await, ["/work/out/b"]);
}

/// The same with a `Remove` during the collection: the end names the taken name, not the `Remove`, so the retention
/// leaves what the other job stored.
#[tokio::test(start_paused = true)]
async fn a_remove_after_the_name_was_taken_leaves_the_other_jobs_outputs() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let shared: Arc<dyn OutputStore> = Arc::new(store.clone());
    let test = harness_on(Arc::new(fake.clone()), Some(shared), retained(DAY), Job::out()).await;
    let job = started(&test, "j1").await;
    fake.set_logs(NAME, vec!["x"; 50_000].join("\n"));
    fake.exit_with(NAME, ContainerStatus::Exited { code: 0 });
    tokio::time::sleep(2 * SECOND).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the poll that sees the exit");
    fake.remove(NAME).await.unwrap();
    fake.create(&ContainerSpec::new(NAME, "alpine:3")).await.unwrap();
    store.put_file(NAME, &CopyFile::new("/work/out/b", "theirs")).await.unwrap();
    test.send(&job, ContainerMsg::Remove).await;
    test.advance_time_by(30 * DAY).await;

    let (_, outputs) = the_end(&test).await;
    assert!(outputs.error.as_ref().is_some_and(|error| error.contains("app-j1 is taken")), "{outputs:?}");
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Created, "not removed here");
    assert_eq!(stored_files(&store, NAME).await, ["/work/out/b"]);
}

/// A collection goes on at an actor without a store after the name changed hands: the end goes out, and the other
/// job's progress is not read.
#[tokio::test(start_paused = true)]
async fn a_collection_without_a_store_reads_no_progress_of_another_job() {
    let fake = FakeRuntime::new();
    let racing = Arc::new(Racing { unavailable: AtomicUsize::new(1), ..Racing::default() });
    let test = harness_on(Arc::new(fake.clone()), Some(racing), settings(), Job::out()).await;
    let job = Container::<Job>::named("j1");
    test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&job, ContainerMsg::start_with_progress(&Watcher, "Ended", "Progress").unwrap()).await;
    test.run_until_idle().await;
    write(&fake, "/work/out/a", "ours");
    exit(&test, &fake).await;
    let mut state: State = test.state(&job).await;
    assert_eq!(state.phase, Phase::Collecting);
    (state.armed, state.due) = (None, None); // the poll stays behind

    let fake = FakeRuntime::new();
    fake.create(&ContainerSpec::new(NAME, "alpine:3")).await.unwrap();
    fake.start(NAME).await.unwrap();
    write(&fake, "/tmp/cicada-progress", "theirs 50%");
    let test = harness_on(Arc::new(fake.clone()), None, settings(), Job::out()).await;
    test.create(&job, &state).await;
    test.send(&job, ContainerMsg::Check).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, Got>(&Watcher).await.order, ["end j1"]);
    let (_, outputs) = the_end(&test).await;
    assert_eq!(outputs, report(0, 0, &[], Some("(no outputs: the actor has no output store)")));
    assert_eq!(copy_outs(&fake), 0);
}

/// The last progress goes in the turn that finishes the collection, before the end.
#[tokio::test(start_paused = true)]
async fn with_a_store_the_last_progress_is_read_when_the_collection_finishes() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    let job = Container::<Job>::named("j1");
    test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&job, ContainerMsg::start_with_progress(&Watcher, "Ended", "Progress").unwrap()).await;
    test.run_until_idle().await;
    write(&fake, "/tmp/cicada-progress", "done");
    write(&fake, "/work/out/a", "x");
    exit(&test, &fake).await;

    assert_eq!(test.state::<_, Got>(&Watcher).await.order, ["progress 1", "end j1"]);
    let paths: Vec<String> = fake
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::CopyOut { path, .. } => Some(path),
            _ => None,
        })
        .collect();
    assert_eq!(paths, ["/work/out", "/tmp/cicada-progress"], "the outputs, then the progress, once");
}

/// The fake, whose `copy_out` of one container waits for a gate, and whose reads of a log page take a time; counts the
/// copies of that container begun.
struct Gated {
    fake: FakeRuntime,
    slow: &'static str,
    gate: Arc<Notify>,
    begun: Arc<AtomicUsize>,
    log_read: Duration,
}

#[async_trait]
impl ContainerRuntime for Gated {
    async fn create(&self, spec: &ContainerSpec) -> Result<(), ContainerError> {
        self.fake.create(spec).await
    }
    async fn copy_in(&self, name: &str, files: &[CopyFile]) -> Result<(), ContainerError> {
        self.fake.copy_in(name, files).await
    }
    async fn start(&self, name: &str) -> Result<(), ContainerError> {
        self.fake.start(name).await
    }
    async fn inspect(&self, name: &str) -> Result<ContainerStatus, ContainerError> {
        self.fake.inspect(name).await
    }
    async fn logs(&self, name: &str, tail_lines: u32) -> Result<String, ContainerError> {
        self.fake.logs(name, tail_lines).await
    }
    async fn logs_since(
        &self,
        name: &str,
        cursor: Option<LogCursor>,
        max_lines: u32,
    ) -> Result<LogPage, ContainerError> {
        tokio::time::sleep(self.log_read).await;
        self.fake.logs_since(name, cursor, max_lines).await
    }
    async fn copy_out(&self, name: &str, path: &str, limits: CopyLimits) -> Result<CopyOut, ContainerError> {
        if name == self.slow {
            self.begun.fetch_add(1, Ordering::SeqCst);
            self.gate.notified().await;
        }
        self.fake.copy_out(name, path, limits).await
    }
    async fn stop(&self, name: &str, grace: Duration) -> Result<(), ContainerError> {
        self.fake.stop(name, grace).await
    }
    async fn remove(&self, name: &str) -> Result<(), ContainerError> {
        self.fake.remove(name).await
    }
    async fn list(&self, label: &Label) -> Result<Vec<ContainerSummary>, ContainerError> {
        self.fake.list(label).await
    }
    async fn ensure_network(&self, spec: &NetworkSpec) -> Result<(), ContainerError> {
        self.fake.ensure_network(spec).await
    }
    async fn remove_network(&self, name: &str) -> Result<NetworkRemoval, ContainerError> {
        self.fake.remove_network(name).await
    }
    async fn ensure_volume(&self, spec: &VolumeSpec) -> Result<(), ContainerError> {
        self.fake.ensure_volume(spec).await
    }
    async fn sweep(&self, label: &Label) -> Result<Swept, ContainerError> {
        self.fake.sweep(label).await
    }
}

/// Scenario: A slow copy.
#[tokio::test(start_paused = true)]
async fn a_slow_copy_holds_up_only_its_own_container() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let gate = Arc::new(Notify::new());
    let runtime = Gated {
        fake: fake.clone(),
        slow: "app-slow",
        gate: gate.clone(),
        begun: Arc::default(),
        log_read: Duration::ZERO,
    };
    let test = harness_on(Arc::new(runtime), Some(Arc::new(store.clone())), settings(), Job::out()).await;
    let slow = started(&test, "slow").await;
    let fast = started(&test, "fast").await;
    for name in ["app-slow", "app-fast"] {
        fake.put_file(name, CopyFile::new("/work/out/a", name));
        fake.exit_with(name, ContainerStatus::Exited { code: 0 });
    }
    tokio::time::sleep(2 * SECOND).await;
    assert_eq!(test.system().run_due_turns(10).await.unwrap(), 2, "both see their exits");

    // Both collect at once, as a node runs the turns of different actors in parallel.
    let system = test.system().clone();
    let collecting = tokio::spawn(async move { system.run_due_turns(10).await.unwrap() });
    let mut fast_state: State = test.state(&fast).await;
    for _ in 0..100 {
        if fast_state.phase == Phase::Ended {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        fast_state = test.state(&fast).await;
    }
    assert_eq!(fast_state.phase, Phase::Ended, "the fast end is recorded and sent while the slow copy waits");
    assert_eq!(test.state::<_, State>(&slow).await.phase, Phase::Collecting);
    gate.notify_one();
    assert_eq!(collecting.await.unwrap(), 2);
    test.run_until_idle().await;
    assert_eq!(test.state::<_, Got>(&Watcher).await.order, ["end fast", "end slow"]);
    assert_eq!(stored_files(&store, "app-slow").await, ["/work/out/a"]);
}

/// The test job with a `MAX_TURN` of 60 s and outputs at `/work/out`.
struct Limited;

impl ContainerJob for Limited {
    const TYPE: &'static str = "test.limited";
    const MAX_TURN: Option<Duration> = Some(Duration::from_secs(60));
    type Request = Run;

    fn spec(&self, name: &str, run: &Run) -> Result<ContainerSpec, String> {
        Ok(ContainerSpec::new(name, run.image.clone()))
    }

    fn outputs(&self, _: &Run) -> Option<Outputs> {
        Some(Outputs::new("/work/out"))
    }
}

/// Scenario: A copy longer than the turn limit. Each collecting try times out in the copy; after three, the next
/// sends the end with the error and what the store holds, and makes no fourth copy.
#[tokio::test(start_paused = true)]
async fn a_copy_that_always_times_out_ends_after_three_tries() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    // A gate never opened: every copy of `app-j1` waits past the turn limit.
    let begun = Arc::new(AtomicUsize::new(0));
    let runtime = Arc::new(Gated {
        fake: fake.clone(),
        slow: NAME,
        gate: Arc::new(Notify::new()),
        begun: begun.clone(),
        log_read: Duration::ZERO,
    });
    let output_store: Arc<dyn OutputStore> = Arc::new(store.clone());
    let test = TestActors::builder()
        .with(move |node| {
            node.host(ContainerActor::new(Limited, runtime, settings()).with_store(output_store)).host(WatcherActor)
        })
        .build()
        .await
        .unwrap();
    test.create(&Watcher, &Got::default()).await;
    let job = Container::<Limited>::named("j1");
    test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;
    // A file an earlier try stored before its turn was cut off.
    store.put_file(NAME, &CopyFile::new("/work/out/a", "abc")).await.unwrap();
    exit(&test, &fake).await;
    test.advance_time_by(10 * 60 * SECOND).await;

    let (ended, outputs) = the_end(&test).await;
    assert_eq!(ended.end.outcome, Outcome::Exited, "the end keeps its outcome");
    let error = outputs.error.clone().unwrap();
    assert!(error.starts_with("(no outputs: the collection failed 3 times; last: "), "{error}");
    assert!(error.contains("timeout"), "{error}");
    assert_eq!((outputs.stored, outputs.bytes, outputs.skipped), (1, 3, 0), "what the store holds");
    assert_eq!(begun.load(Ordering::SeqCst), 3, "no fourth copy");
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.pending, state.errors), (Phase::Ended, None, 0));
}

/// A store that never answers `log_end`, nor `files`, does not hold up the end: after three timeouts the next try
/// waits for neither.
#[tokio::test(start_paused = true)]
async fn a_store_that_hangs_ends_after_three_tries() {
    for (files_hangs, counted) in [(false, (1, 3)), (true, (0, 0))] {
        let fake = FakeRuntime::new();
        let store = Arc::new(Racing { log_end_hangs: true, files_hangs, ..Racing::default() });
        let (runtime, output_store) = (Arc::new(fake.clone()), store.clone());
        let test = TestActors::builder()
            .with(move |node| {
                node.host(ContainerActor::new(Limited, runtime, settings()).with_store(output_store)).host(WatcherActor)
            })
            .build()
            .await
            .unwrap();
        test.create(&Watcher, &Got::default()).await;
        let job = Container::<Limited>::named("j1");
        test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
        test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
        test.run_until_idle().await;
        store.store.put_file(NAME, &CopyFile::new("/work/out/a", "abc")).await.unwrap();
        exit(&test, &fake).await;
        test.advance_time_by(10 * 60 * SECOND).await;

        let (ended, outputs) = the_end(&test).await;
        assert_eq!(ended.end.outcome, Outcome::Exited);
        let error = outputs.error.clone().unwrap();
        assert!(error.starts_with("(no outputs: the collection failed 3 times; last: "), "{error}");
        assert_eq!(((outputs.stored, outputs.bytes), outputs.log_cut), (counted, false));
        assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Ended);
    }
}

/// The same with the limit of the node, which the actor cannot see, also when it is shorter than one wait for the
/// store.
#[tokio::test(start_paused = true)]
async fn a_store_that_hangs_ends_within_the_nodes_turn_limit() {
    for limit in [4 * SECOND, SECOND] {
        let fake = FakeRuntime::new();
        let store = Arc::new(Racing { log_end_hangs: true, files_hangs: true, ..Racing::default() });
        let (runtime, output_store) = (Arc::new(fake.clone()), store.clone());
        let config = NodeConfig { default_max_turn: limit, ..NodeConfig::default() };
        let test = TestActors::builder()
            .with(move |node| {
                let actor = ContainerActor::new(Job::out(), runtime, settings()).with_store(output_store);
                node.config(config).host(actor).host(WatcherActor)
            })
            .build()
            .await
            .unwrap();
        test.create(&Watcher, &Got::default()).await;
        for (key, remove) in [("j1", false), ("j2", true)] {
            let job = started(&test, key).await;
            fake.exit_with(&format!("app-{key}"), ContainerStatus::Exited { code: 0 });
            tokio::time::sleep(2 * SECOND).await;
            assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the poll that sees the exit");
            if remove {
                test.send(&job, ContainerMsg::Remove).await;
            }
            test.advance_time_by(10 * 60 * SECOND).await;
            let phase = if remove { Phase::Removed } else { Phase::Ended };
            assert_eq!(test.state::<_, State>(&job).await.phase, phase, "{key}, a limit of {limit:?}");
        }
        assert_eq!(ends(&test).await.len(), 2);
    }
}

/// An output store whose `remove` fails with the given kinds first, in order, and counts its calls; and whose
/// `read_file` fails with `read_errors` first.
#[derive(Default)]
struct Flaky {
    store: MemoryOutputStore,
    remove_errors: Mutex<VecDeque<OutputErrorKind>>,
    removes: AtomicUsize,
    read_errors: Mutex<VecDeque<OutputErrorKind>>,
}

impl Flaky {
    fn failing(kinds: &[OutputErrorKind]) -> Arc<Self> {
        Arc::new(Self { remove_errors: Mutex::new(kinds.iter().copied().collect()), ..Self::default() })
    }

    /// Fails the next removes with `kinds` and counts anew, so without the remove before the create.
    fn fail_removes(&self, kinds: &[OutputErrorKind]) {
        self.remove_errors.lock().unwrap().extend(kinds);
        self.removes.store(0, Ordering::SeqCst);
    }
}

#[async_trait]
impl OutputStore for Flaky {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        self.store.log_end(container).await
    }

    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        self.store.append_logs(container, after, page).await
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.store.read_logs(container, from, limit).await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        self.store.put_file(container, file).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.store.files(container).await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        if let Some(kind) = self.read_errors.lock().unwrap().pop_front() {
            return Err(OutputError::new(kind, "the store is down"));
        }
        self.store.read_file(container, path).await
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.removes.fetch_add(1, Ordering::SeqCst);
        if let Some(kind) = self.remove_errors.lock().unwrap().pop_front() {
            return Err(OutputError::new(kind, "the store said no"));
        }
        self.store.remove(container).await
    }
}

const DAY: Duration = Duration::from_secs(24 * 3600);

/// The settings with an output retention of `retention`.
fn retained(retention: Duration) -> ContainerSettings {
    let mut settings = settings();
    settings.output_retention = Some(retention);
    settings
}

/// A node with `store` and `settings`, and the container `j1` with stored outputs, removed.
async fn removed(
    fake: &FakeRuntime,
    store: Arc<dyn OutputStore>,
    settings: ContainerSettings,
) -> (TestActors, Container<Job>) {
    let test = harness_on(Arc::new(fake.clone()), Some(store), settings, Job::out()).await;
    let job = started(&test, "j1").await;
    fake.set_logs(NAME, "one");
    write(fake, "/work/out/a", "abc");
    exit(&test, fake).await;
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
    (test, job)
}

/// True while `store` still holds the stored outputs of `app-j1`.
async fn kept(store: &dyn OutputStore) -> bool {
    let (files, log) = (stored_files(store, NAME).await, stored_log(store, NAME).await);
    assert_eq!(files.is_empty(), log.is_empty(), "the files and the log go together: {files:?} {log:?}");
    !files.is_empty()
}

/// Scenario: A week after removal. The actor's own record stays.
#[tokio::test(start_paused = true)]
async fn stored_outputs_are_deleted_a_retention_after_the_removal_and_not_before() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let (test, job) = removed(&fake, Arc::new(store.clone()), retained(7 * DAY)).await;
    let state: State = test.state(&job).await;
    let until = cicada::time::add(test.now(), 7 * DAY).unwrap();
    assert_eq!((state.outputs_until, state.due), (Some(until), Some(until)));
    assert_state_sample::<State>(&test.state_json(&job).await.unwrap());
    let calls = fake.calls();
    assert!(calls.iter().any(|c| matches!(c, Call::Remove(_))), "the container is removed first: {calls:?}");

    test.advance_time_by(6 * DAY).await;
    assert!(kept(&store).await, "still there after 6 days");
    test.advance_time_by(DAY).await;
    assert!(!kept(&store).await, "gone after 7");
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.outputs_until, state.armed, state.errors), (Phase::Removed, None, None, 0));
    assert_eq!(state.end.unwrap().outcome, Outcome::Exited, "the actor's record stays");
    assert_eq!(ends(&test).await.len(), 1);
    assert!(test.failures().await.is_empty());
}

/// Scenario: No retention. And with a retention but no store, nothing waits.
#[tokio::test(start_paused = true)]
async fn without_a_retention_or_a_store_nothing_is_deleted() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let (test, job) = removed(&fake, Arc::new(store.clone()), settings()).await;
    test.advance_time_by(365 * DAY).await;
    assert!(kept(&store).await);
    let state: State = test.state(&job).await;
    assert_eq!((state.outputs_until, state.armed), (None, None));

    let fake = FakeRuntime::new();
    let test = harness_on(Arc::new(fake.clone()), None, retained(DAY), Job::out()).await;
    let job = started(&test, "j1").await;
    exit(&test, &fake).await;
    test.send(&job, ContainerMsg::Remove).await;
    test.run_until_idle().await;
    let state: State = test.state(&job).await;
    assert_eq!((state.phase, state.outputs_until, state.armed), (Phase::Removed, None, None));
}

/// A container of that name is another job's: the start or the first `Remove` ends `notStarted`, and what that job
/// stored under the name outlives the retention, also when its container is gone before this one's removal.
#[tokio::test(start_paused = true)]
async fn a_taken_name_leaves_the_other_jobs_outputs_in_the_store() {
    for (start_first, other_goes) in [(true, false), (true, true), (false, false)] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        fake.create(&ContainerSpec::new(NAME, "alpine:3")).await.unwrap();
        store.put_file(NAME, &CopyFile::new("/work/out/a", "theirs")).await.unwrap();
        let test = harness_on(Arc::new(fake.clone()), Some(Arc::new(store.clone())), retained(DAY), Job::out()).await;
        let job = if start_first {
            started(&test, "j1").await
        } else {
            let job = Container::<Job>::named("j1");
            test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
            job
        };
        if other_goes {
            fake.remove(NAME).await.unwrap();
        }
        test.send(&job, ContainerMsg::Remove).await;
        test.advance_time_by(30 * DAY).await;
        let state: State = test.state(&job).await;
        assert_eq!((state.phase, state.outputs_until), (Phase::Removed, None));
        assert_eq!(state.end.unwrap().kind, Some(FailureKind::NotStarted));
        assert_eq!(stored_files(&store, NAME).await, ["/work/out/a"]);
        assert_eq!(fake.inspect(NAME).await.unwrap() == ContainerStatus::Missing, other_goes, "not removed here");
    }
}

/// A started container is removed from outside and another job takes its name between two polls: it ends `missing`,
/// the other's container is not started, read or removed, and what is stored under the name stays.
#[tokio::test(start_paused = true)]
async fn a_name_taken_while_it_ran_ends_missing_and_leaves_the_other_job_alone() {
    let exited = ContainerStatus::Exited { code: 0 };
    for status in [ContainerStatus::Created, ContainerStatus::Running, exited.clone()] {
        for goal in [None, Some(ContainerMsg::Stop)] {
            let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
            let store_of_job: Arc<dyn OutputStore> = Arc::new(store.clone());
            let test = harness_on(Arc::new(fake.clone()), Some(store_of_job), retained(DAY), Job::out()).await;
            let job = started(&test, "j1").await;
            fake.remove(NAME).await.unwrap();
            fake.create(&ContainerSpec::new(NAME, "alpine:3")).await.unwrap();
            if status != ContainerStatus::Created {
                fake.start(NAME).await.unwrap();
            }
            if status == exited {
                fake.exit_with(NAME, exited.clone());
            }
            store.put_file(NAME, &CopyFile::new("/work/out/a", "theirs")).await.unwrap();
            let stopped = goal.is_some();
            if let Some(goal) = goal {
                test.send(&job, goal).await;
            }
            test.advance_time_by(2 * SECOND).await;
            assert_eq!(fake.inspect(NAME).await.unwrap(), status, "left as it is");
            if status == ContainerStatus::Running && !stopped {
                // A running one is watched, and found out at its end.
                assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
                fake.exit_with(NAME, exited.clone());
                test.advance_time_by(2 * SECOND).await;
            }
            let end = test.state::<_, State>(&job).await.end.unwrap();
            assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::Missing)), "{status:?}");
            let reason = "the container went missing: the container name app-j1 is taken: the container that has it does \
                          not carry the label cicada.container.prefix=app-";
            assert_eq!((end.reason.as_str(), end.logs.as_str()), (reason, ""));
            assert_eq!((log_reads(&fake), copy_outs(&fake)), (0, 0));

            test.send(&job, ContainerMsg::Remove).await;
            test.advance_time_by(30 * DAY).await;
            assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Removed);
            assert_ne!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Missing, "still there");
            assert_eq!(stored_files(&store, NAME).await, ["/work/out/a"]);
        }
    }
}

/// A retention of zero deletes in the poll right after the removal; one past the largest instant is capped there.
#[tokio::test(start_paused = true)]
async fn a_zero_retention_deletes_at_once_and_a_huge_one_is_capped() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let (test, job) = removed(&fake, Arc::new(store.clone()), retained(Duration::ZERO)).await;
    assert!(!kept(&store).await);
    assert_eq!(test.state::<_, State>(&job).await.outputs_until, None);

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let (test, job) = removed(&fake, Arc::new(store.clone()), retained(Duration::MAX)).await;
    assert_eq!(test.state::<_, State>(&job).await.outputs_until, Some(MAX_INSTANT));
    assert!(kept(&store).await);
}

/// Scenario: A store that is down at the due time. `Other` keeps trying too, with the backoff and without limit.
#[tokio::test(start_paused = true)]
async fn a_store_down_at_the_due_time_is_tried_again_with_the_backoff_and_then_deletes() {
    let fake = FakeRuntime::new();
    let flaky = Flaky::failing(&[]);
    let mut settings = retained(DAY);
    settings.max_errors = 2;
    let (test, job) = removed(&fake, flaky.clone(), settings).await;
    flaky.fail_removes(&[OutputErrorKind::Unavailable, OutputErrorKind::Other, OutputErrorKind::Unavailable]);
    test.advance_time_by(DAY).await;
    assert_eq!(flaky.removes.load(Ordering::SeqCst), 1);
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, state.outputs_until.is_some()), (1, true));
    // The backoff: 4, 8 and 16 s; past `max_errors` it keeps trying.
    test.advance_time_by(4 * SECOND + 8 * SECOND + 15 * SECOND).await;
    assert_eq!(flaky.removes.load(Ordering::SeqCst), 3);
    assert!(kept(&flaky.store).await);
    test.advance_time_by(SECOND).await;
    assert_eq!(flaky.removes.load(Ordering::SeqCst), 4, "deleted at the fourth try");
    assert!(!kept(&flaky.store).await);
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, state.outputs_until, state.armed), (0, None, None));
    assert!(test.failures().await.is_empty());
}

/// Scenario: A store that refuses the name.
#[tokio::test(start_paused = true)]
async fn a_store_that_refuses_the_name_clears_the_due_time_without_retrying() {
    let fake = FakeRuntime::new();
    let flaky = Flaky::failing(&[]);
    let (test, job) = removed(&fake, flaky.clone(), retained(DAY)).await;
    flaky.fail_removes(&[OutputErrorKind::Invalid]);
    test.advance_time_by(30 * DAY).await;
    assert_eq!(flaky.removes.load(Ordering::SeqCst), 1, "not retried");
    let state: State = test.state(&job).await;
    assert_eq!((state.outputs_until, state.armed, state.errors), (None, None, 0));
}

/// Scenario: A lost retention poll. `Check` before the due time arms a fresh poll due then, not sooner; after it, at
/// once.
#[tokio::test(start_paused = true)]
async fn a_lost_retention_poll_comes_back_on_check_and_deletes_at_the_saved_time() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let (test, job) = removed(&fake, Arc::new(store.clone()), retained(7 * DAY)).await;
    let until = test.state::<_, State>(&job).await.outputs_until;
    let address = job.address().unwrap();
    assert_eq!(test.system().purge_mailbox(&address).await.unwrap(), Some(1));
    test.send(&job, ContainerMsg::Check).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.due, until, "due at the saved time");
    test.advance_time_by(7 * DAY - SECOND).await;
    assert!(kept(&store).await);
    test.advance_time_by(SECOND).await;
    assert!(!kept(&store).await);

    // Lost again and found only after the due time: the Check deletes at once.
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let (test, job) = removed(&fake, Arc::new(store.clone()), retained(DAY)).await;
    test.system().purge_mailbox(&job.address().unwrap()).await.unwrap();
    test.advance_time_by(2 * DAY).await;
    assert!(kept(&store).await, "the poll is lost");
    test.send(&job, ContainerMsg::Check).await;
    test.run_until_idle().await;
    assert!(!kept(&store).await);
    assert_eq!(test.state::<_, State>(&job).await.outputs_until, None);
    test.send(&job, ContainerMsg::Check).await;
    assert_eq!(test.run_until_idle().await, 1, "no work left: the Check arms nothing");
}

/// A restart between the removal and the due time: a new node with the state as saved, whose retention is unset by
/// now, still deletes at the saved time. And a node without a store at the due time clears it.
#[tokio::test(start_paused = true)]
async fn a_restart_with_the_retention_unset_still_deletes_at_the_saved_time() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let (test, job) = removed(&fake, Arc::new(store.clone()), retained(7 * DAY)).await;
    let mut saved = test.state_json(&job).await.unwrap();
    let until = test.state::<_, State>(&job).await.outputs_until;
    // The poll is not carried over to the new node.
    saved["armed"] = json!(null);
    saved["due"] = json!(null);

    let at = test.now();
    // Without a store first: the outputs stay for the node with one.
    for with_store in [false, true] {
        let restart = |store: Option<Arc<dyn OutputStore>>| {
            let fake = fake.clone();
            TestActors::builder().start_at(at).with(move |node| {
                let actor = ContainerActor::new(Job::out(), Arc::new(fake), settings());
                let actor = match store {
                    Some(store) => actor.with_store(store),
                    None => actor,
                };
                node.host(actor).host(WatcherActor)
            })
        };
        let node = restart(with_store.then(|| Arc::new(store.clone()) as Arc<dyn OutputStore>)).build().await.unwrap();
        node.create(&job, &saved).await;
        node.send(&job, ContainerMsg::Check).await;
        node.run_until_idle().await;
        assert_eq!(node.state::<_, State>(&job).await.due, until);
        node.advance_time_by(7 * DAY).await;
        assert_eq!(node.state::<_, State>(&job).await.outputs_until, None);
        assert_eq!(kept(&store).await, !with_store, "with a store: deleted; without: kept and cleared");
    }
}

/// The stored file `/out/result.json` of `app-src`, copied to `/in/prev.json`, of `bytes` bytes.
fn prev(bytes: u64) -> StoredCopy {
    StoredCopy::new("app-src", "/out/result.json", "/in/prev.json", bytes)
}

/// Puts `/out/result.json` of `app-src` into `store`, with mode 0o700.
async fn produce(store: &dyn OutputStore) {
    let mut file = CopyFile::new("/out/result.json", "{\"ok\":1}");
    file.mode = 0o700;
    store.put_file("app-src", &file).await.unwrap();
}

/// The one end of the container `j1`, which never ran: `failed` as `notStarted`, nothing made.
async fn not_started(test: &TestActors, fake: &FakeRuntime) -> String {
    let ends = ends(test).await;
    assert_eq!(ends.len(), 1, "{ends:?}");
    let end = &ends[0].end;
    assert_eq!((end.outcome, end.kind), (Outcome::Failed, Some(FailureKind::NotStarted)));
    let made = count(fake, |call| {
        matches!(call, Call::Create(_) | Call::CopyIn { .. } | Call::EnsureNetwork(_) | Call::Start(_))
    });
    assert_eq!(made, 0, "nothing made: {:?}", fake.calls());
    end.reason.clone()
}

/// A stored file goes in with the other files, mode 0o644 whatever its stored mode, read before the create.
#[tokio::test(start_paused = true)]
async fn a_stored_file_is_copied_in_before_the_start() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    produce(&store).await;
    let test = harness(&fake, &store, Job::copying(vec![prev(8)])).await;
    started(&test, "j1").await;
    let calls = fake.calls();
    let copied = calls.iter().find_map(|call| match call {
        Call::CopyIn { name, files } if name == NAME => Some(files.clone()),
        _ => None,
    });
    let files = copied.expect("a copy_in");
    assert_eq!(files.len(), 1);
    assert_eq!((files[0].path.as_str(), files[0].contents.as_slice()), ("/in/prev.json", &b"{\"ok\":1}"[..]));
    assert_eq!(files[0].mode, 0o644);
    assert_eq!(test.state::<_, State>(&Container::<Job>::named("j1")).await.phase, Phase::Started);
}

/// Scenario: A stored file is gone.
#[tokio::test(start_paused = true)]
async fn a_stored_file_that_is_gone_ends_not_started() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::copying(vec![prev(8)])).await;
    started(&test, "j1").await;
    let reason = not_started(&test, &fake).await;
    assert_eq!(reason, "the stored file /out/result.json of app-src is gone");
}

/// Scenario: A stored file of another size.
#[tokio::test(start_paused = true)]
async fn a_stored_file_of_another_size_ends_not_started() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    produce(&store).await;
    let test = harness(&fake, &store, Job::copying(vec![prev(9)])).await;
    started(&test, "j1").await;
    let reason = not_started(&test, &fake).await;
    assert_eq!(reason, "the stored file /out/result.json of app-src is 8 bytes, not the 9 the job names");
}

/// Scenario: No store.
#[tokio::test(start_paused = true)]
async fn a_stored_file_without_a_store_ends_not_started() {
    let fake = FakeRuntime::new();
    let test = harness_on(Arc::new(fake.clone()), None, settings(), Job::copying(vec![prev(8)])).await;
    started(&test, "j1").await;
    let reason = not_started(&test, &fake).await;
    assert_eq!(reason, "the job names stored files, and the actor has no output store");
}

/// A store error a retry can cure counts and backs off as a runtime error does, and creates nothing until the read
/// goes through; one that cannot (`Invalid`) ends it `notStarted`.
#[tokio::test(start_paused = true)]
async fn a_store_error_in_the_read_of_a_stored_file_backs_off() {
    let fake = FakeRuntime::new();
    let flaky = Flaky::failing(&[]);
    produce(&flaky.store).await;
    flaky.read_errors.lock().unwrap().extend([OutputErrorKind::Unavailable, OutputErrorKind::Other]);
    let test = harness_on(Arc::new(fake.clone()), Some(flaky), settings(), Job::copying(vec![prev(8)])).await;
    let job = started(&test, "j1").await;
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, state.phase), (1, Phase::New));
    assert_eq!(count(&fake, |call| matches!(call, Call::Create(_))), 0, "nothing made yet");
    test.advance_time_by(4 * SECOND).await;
    assert_eq!(test.state::<_, State>(&job).await.errors, 2, "the second, after the backoff");
    test.advance_time_by(8 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, state.phase), (0, Phase::Started));

    let fake = FakeRuntime::new();
    let flaky = Flaky::failing(&[]);
    flaky.read_errors.lock().unwrap().push_back(OutputErrorKind::Invalid);
    let test = harness_on(Arc::new(fake.clone()), Some(flaky), settings(), Job::copying(vec![prev(8)])).await;
    started(&test, "j1").await;
    let reason = not_started(&test, &fake).await;
    assert!(reason.starts_with("the stored file /out/result.json of app-src cannot be read: invalid"), "{reason}");
}

/// The test job of a host that writes under a container's name before its start.
struct Before;

impl ContainerJob for Before {
    const TYPE: &'static str = "test.before";
    const CLEAR_STORE: bool = false;
    type Request = Run;

    fn spec(&self, name: &str, run: &Run) -> Result<ContainerSpec, String> {
        Ok(ContainerSpec::new(name, run.image.clone()))
    }
}

/// Deletes the actor of `j1` and makes it again under its key, started and running.
async fn made_again(test: &TestActors, job: &Container<Job>) -> Container<Job> {
    test.system().delete_actor(&job.address().unwrap()).await.unwrap();
    started(test, "j1").await
}

/// A job that ended, was deleted and is made again under its key: the store holds the log and the files of the new
/// container only, also after a log that was cut, which nothing could be added to.
#[tokio::test(start_paused = true)]
async fn a_container_made_again_under_its_key_starts_with_an_empty_store() {
    for (old, cut) in [("old 1\nold 2", false), ("old 1\nold 2\nold 3\nold 4", true)] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let mut settings = defaults();
        settings.stored_log_lines = 3;
        let shared: Arc<dyn OutputStore> = Arc::new(store.clone());
        let test = harness_on(Arc::new(fake.clone()), Some(shared), settings, Job::out()).await;
        let job = started(&test, "j1").await;
        fake.set_logs(NAME, old);
        write(&fake, "/work/out/old", "old");
        exit(&test, &fake).await;
        assert_eq!(store.log_end(NAME).await.unwrap().cut, cut);
        assert_eq!(stored_files(&store, NAME).await, ["/work/out/old"]);

        made_again(&test, &job).await;
        assert!(!kept(&store).await, "empty while the new container runs");
        fake.set_logs(NAME, "new 1\nnew 2");
        write(&fake, "/work/out/new", "new");
        exit(&test, &fake).await;
        assert_eq!(stored_log(&store, NAME).await, ["new 1", "new 2"]);
        assert_eq!(stored_files(&store, NAME).await, ["/work/out/new"]);
        let ends = ends(&test).await;
        assert_eq!(ends.len(), 2);
        assert_eq!(ends[1].end.outputs, Some(report(1, 3, &[], None)), "not cut");
    }
}

/// The log and a file of an old job under the name of `j1`.
async fn old_outputs(store: &MemoryOutputStore) {
    let old = FakeRuntime::new();
    old.create(&ContainerSpec::new(NAME, "alpine:3")).await.unwrap();
    old.set_logs(NAME, "old 1");
    store.append_logs(NAME, None, &old.logs_since(NAME, None, 1).await.unwrap()).await.unwrap();
    store.put_file(NAME, &CopyFile::new("/work/out/old", "old")).await.unwrap();
}

/// A job made again under its key that ends before it has a container does not show the old log and files either: it
/// was stopped or removed first, also with a `Start` before that in the same moment, or its inputs were refused.
#[tokio::test(start_paused = true)]
async fn a_job_made_again_that_never_gets_a_container_has_an_empty_store_too() {
    for (last, outcome) in [(ContainerMsg::Stop, Phase::Ended), (ContainerMsg::Remove, Phase::Removed)] {
        for start in [false, true] {
            let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
            let shared: Arc<dyn OutputStore> = Arc::new(store.clone());
            let test = harness_on(Arc::new(fake.clone()), Some(shared), settings(), Job::out()).await;
            let job = started(&test, "j1").await;
            fake.set_logs(NAME, "old 1");
            write(&fake, "/work/out/old", "old");
            exit(&test, &fake).await;
            test.send(&job, ContainerMsg::Remove).await;
            test.run_until_idle().await;
            assert!(kept(&store).await);
            test.system().delete_actor(&job.address().unwrap()).await.unwrap();

            let creates = count(&fake, |call| matches!(call, Call::Create(_)));
            test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
            if start {
                test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
            }
            test.send(&job, last.clone()).await;
            test.run_until_idle().await;
            let state: State = test.state(&job).await;
            assert_eq!((state.phase, state.end.unwrap().outcome), (outcome, Outcome::Stopped));
            assert_eq!(count(&fake, |call| matches!(call, Call::Create(_))), creates, "no new container");
            assert!(!kept(&store).await, "{last:?}, start: {start}");
        }
    }

    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    old_outputs(&store).await;
    let test = harness(&fake, &store, Job::copying(vec![prev(8)])).await;
    started(&test, "j1").await;
    not_started(&test, &fake).await;
    assert!(!kept(&store).await, "refused");
}

/// A `Stop` that finds the container of a lost commit keeps its stored log and collects the rest.
#[tokio::test(start_paused = true)]
async fn a_stop_that_finds_the_jobs_container_keeps_its_stored_log() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let mut spec = ContainerSpec::new(NAME, "alpine:3");
    spec.labels.insert(PREFIX_LABEL.to_owned(), "app-".to_owned());
    fake.create(&spec).await.unwrap();
    fake.start(NAME).await.unwrap();
    fake.set_logs(NAME, "one\ntwo");
    let page = fake.logs_since(NAME, None, 1).await.unwrap();
    store.append_logs(NAME, None, &page).await.unwrap();

    let test = harness(&fake, &store, Job::out()).await;
    let job = Container::<Job>::named("j1");
    test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&job, ContainerMsg::Stop).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.end.unwrap().outcome, Outcome::Stopped);
    assert_eq!(stored_log(&store, NAME).await, ["one", "two"]);
}

/// A `Stop` of a started container that went missing keeps its stored log: it is this job's own, not an old one's.
#[tokio::test(start_paused = true)]
async fn a_stop_of_a_started_container_that_went_missing_keeps_its_stored_log() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    let test = harness(&fake, &store, Job::out()).await;
    let job = started(&test, "j1").await;
    fake.set_logs(NAME, "one");
    let page = fake.logs_since(NAME, None, 1).await.unwrap();
    store.append_logs(NAME, None, &page).await.unwrap();
    fake.remove(NAME).await.unwrap();

    test.send(&job, ContainerMsg::Stop).await;
    test.run_until_idle().await;
    let end = test.state::<_, State>(&job).await.end.unwrap();
    assert_eq!((end.outcome, end.reason.as_str()), (Outcome::Stopped, "stopped; no container was found"));
    assert_eq!(stored_log(&store, NAME).await, ["one"]);
}

/// A container that is adopted keeps its stored log: that of a lost commit, still running, and one that was created
/// and not started yet.
#[tokio::test(start_paused = true)]
async fn an_adopted_container_keeps_its_stored_log() {
    for running in [true, false] {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let mut spec = ContainerSpec::new(NAME, "alpine:3");
        spec.labels.insert(PREFIX_LABEL.to_owned(), "app-".to_owned());
        fake.create(&spec).await.unwrap();
        if running {
            fake.start(NAME).await.unwrap();
        }
        fake.set_logs(NAME, "one\ntwo");
        let page = fake.logs_since(NAME, None, 1).await.unwrap();
        store.append_logs(NAME, None, &page).await.unwrap();

        let test = harness(&fake, &store, Job::out()).await;
        started(&test, "j1").await;
        assert_eq!(stored_log(&store, NAME).await, ["one"], "running: {running}");
        exit(&test, &fake).await;
        assert_eq!(stored_log(&store, NAME).await, ["one", "two"], "running: {running}");
    }
}

/// A job with `CLEAR_STORE` off keeps what its host stored under the name before the start.
#[tokio::test(start_paused = true)]
async fn a_job_that_turns_the_clearing_off_keeps_what_was_stored_before_its_start() {
    let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
    store.put_file(NAME, &CopyFile::new("/host/note", "x")).await.unwrap();
    let actor = ContainerActor::new(Before, Arc::new(fake.clone()), settings()).with_store(Arc::new(store.clone()));
    let test = TestActors::builder().with(|node| node.host(actor).host(WatcherActor)).build().await.unwrap();
    test.create(&Watcher, &Got::default()).await;
    let job = Container::<Before>::named("j1");
    test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&job, ContainerMsg::start(&Watcher, "Ended").unwrap()).await;
    test.run_until_idle().await;
    assert_eq!(fake.inspect(NAME).await.unwrap(), ContainerStatus::Running);
    assert_eq!(stored_files(&store, NAME).await, ["/host/note"]);

    store.put_file("app-j2", &CopyFile::new("/host/note", "x")).await.unwrap();
    let job = Container::<Before>::named("j2");
    test.create(&job, &ContainerState::new(Run { image: "alpine:3".into() })).await;
    test.send(&job, ContainerMsg::Stop).await;
    test.run_until_idle().await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Ended);
    assert_eq!(stored_files(&store, "app-j2").await, ["/host/note"], "stopped before its start");
}

/// A store that cannot remove holds up the create as a runtime error does, so a new container never runs on the old
/// log; a name the store refuses has nothing stored, and does not.
#[tokio::test(start_paused = true)]
async fn a_store_error_before_the_create_backs_off_and_a_refused_name_does_not() {
    let fake = FakeRuntime::new();
    let flaky = Flaky::failing(&[OutputErrorKind::Unavailable]);
    let test = harness_on(Arc::new(fake.clone()), Some(flaky), settings(), Job::out()).await;
    let job = started(&test, "j1").await;
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, state.phase), (1, Phase::New));
    assert_eq!(count(&fake, |call| matches!(call, Call::Create(_))), 0, "nothing made yet");
    test.advance_time_by(4 * SECOND).await;
    let state: State = test.state(&job).await;
    assert_eq!((state.errors, state.phase), (0, Phase::Started));

    let fake = FakeRuntime::new();
    let flaky = Flaky::failing(&[OutputErrorKind::Invalid]);
    let test = harness_on(Arc::new(fake.clone()), Some(flaky), settings(), Job::out()).await;
    let job = started(&test, "j1").await;
    assert_eq!(test.state::<_, State>(&job).await.phase, Phase::Started);
}
