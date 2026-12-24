//! A flow run removes itself after its keep (ADR 0101), on virtual time with `TestActors`: the removal armed in the
//! turn that gives the caller its outcome, or in the turn that ends a run without a caller, for every end; none without
//! a keep, past `MAX_INSTANT` or for a run a flow requested; the children that go with the run; a `Remove` that acts
//! only when it is due; a purged removal; a keep changed later; and the key of a removed run starting a new run. Also
//! the time an ended run records (ADR 0106), set by every end and left by later turns.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::ActorApi;
use cicada::time::{self, Timestamp};
use cicada::{StopCause, Stopped};
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowMsg, FlowOutcome, FlowRun, FlowState, FlowStatus, ReplyRoute, Step, Target, Waited,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};

const DAY: Duration = Duration::from_secs(86_400);

/// What a run of `test.kept` does: starts the child run `child` first when given, which sleeps ten days; sleeps
/// `sleep` seconds when not zero; runs its step `work`; then fails for good when `fail`, or returns 7. Its cleanup's
/// step `undo` fails for good when `undo_fails`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
struct Job {
    child: Option<String>,
    sleep: u64,
    fail: bool,
    undo_fails: bool,
}

fn sleeping(seconds: u64) -> Job {
    Job { sleep: seconds, ..Job::default() }
}

/// How often the steps `work` and `undo` ran.
#[derive(Default)]
struct Counts {
    work: AtomicUsize,
    undo: AtomicUsize,
}

/// `test.kept`: a flow whose keep is the test's setting, which a test may change while runs exist.
struct Kept {
    keep: Arc<Mutex<Option<Duration>>>,
    counts: Arc<Counts>,
}

impl Flow for Kept {
    const TYPE: &'static str = "test.kept";
    type Input = Job;
    type Output = u32;

    fn keep(&self) -> Option<Duration> {
        *self.keep.lock().unwrap()
    }

    async fn run(&self, step: &mut Step, job: Job) -> Result<u32, HandlerError> {
        if let Some(key) = &job.child {
            let initial = FlowRun::<Kept>::initial(sleeping(10 * DAY.as_secs()));
            step.send("child", Target::child(&kept(key), &initial), FlowMsg::Continue).await?;
        }
        if job.sleep > 0 {
            step.sleep("nap", Duration::from_secs(job.sleep)).await?;
        }
        let counts = self.counts.clone();
        step.run("work", |_key| async move {
            counts.work.fetch_add(1, Ordering::SeqCst);
            Ok::<_, HandlerError>(())
        })
        .await?;
        if job.fail {
            return Err(HandlerError::permanent("the job failed"));
        }
        Ok(7)
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, job: Job) -> HandlerResult {
        let counts = self.counts.clone();
        cleanup
            .run("undo", |_key| async move {
                counts.undo.fetch_add(1, Ordering::SeqCst);
                if job.undo_fails {
                    return Err(HandlerError::permanent("the undo failed"));
                }
                Ok(())
            })
            .await
    }
}

fn kept(key: &str) -> FlowRun<Kept> {
    FlowRun::named(key)
}

/// What `test.asker` asks: the run `key` of `test.kept`, doing `job`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Ask {
    key: String,
    job: Job,
}

/// `test.asker`: requests its child run of `test.kept` with `request_flow`, waits 10 seconds for its outcome, then holds
/// for 30 days. Its cleanup cancels the child with `cancel_flow` and saves what that returned as the step `result`.
struct Asker;

impl Flow for Asker {
    const TYPE: &'static str = "test.asker";
    type Input = Ask;
    type Output = ();

    async fn run(&self, step: &mut Step, ask: Ask) -> HandlerResult {
        let initial = FlowRun::<Kept>::initial(ask.job);
        let request = step.request_flow::<Kept>("verify", Target::child(&kept(&ask.key), &initial)).await?;
        let _ = step.wait_timeout("outcome", &request, Duration::from_secs(10)).await?;
        step.sleep("hold", 30 * DAY).await
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, _ask: Ask) -> HandlerResult {
        let result = match cleanup.cancel_flow::<u32>("verify", Duration::from_secs(60)).await? {
            None => "none",
            Some(Waited::TimedOut) => "timedOut",
            Some(Waited::Received(_)) => "received",
        };
        cleanup.run("result", |_key| async move { Ok::<_, HandlerError>(result.to_owned()) }).await.map(|_: String| ())
    }
}

fn asker(key: &str) -> FlowRun<Asker> {
    FlowRun::named(key)
}

/// `callers/<key>`: an actor that starts runs of `test.kept`, watches them, and keeps what it hears.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Caller(String);

impl ActorRef for Caller {
    const TYPE: &'static str = "callers";
    type Message = CallerMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CallerMsg {
    /// Creates the run `key` doing `job`, independent of the caller, starts it with the caller as its route, and
    /// watches it.
    Ask {
        key: String,
        job: Job,
    },
    FlowDone {
        run: ActorAddress,
        output: u32,
    },
    FlowCancelled {
        run: ActorAddress,
    },
    FlowFailed {
        run: ActorAddress,
        reason: String,
    },
    Failed(cicada::Failed),
    Stopped(Stopped),
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct Heard {
    /// The types of the outcomes it got.
    outcomes: Vec<String>,
    stopped: Vec<Stopped>,
}

struct CallerActor;

impl Actor for CallerActor {
    type Ref = Caller;
    type State = Heard;

    async fn handle(&self, turn: &mut Turn<Self>, message: CallerMsg) -> HandlerResult {
        let heard = match message {
            CallerMsg::Ask { key, job } => {
                turn.create(&kept(&key), &FlowRun::<Kept>::initial(job))?;
                let route = ReplyRoute::<FlowOutcome<u32>>::actor(turn.self_address().clone());
                turn.send(&kept(&key), FlowMsg::start(route))?;
                turn.watch(&kept(&key))?;
                return Ok(());
            }
            CallerMsg::FlowDone { .. } => "FlowDone",
            CallerMsg::FlowCancelled { .. } => "FlowCancelled",
            CallerMsg::FlowFailed { .. } => "FlowFailed",
            CallerMsg::Failed(_) => "Failed",
            CallerMsg::Stopped(stopped) => {
                turn.state_mut().stopped.push(stopped);
                return Ok(());
            }
        };
        turn.state_mut().outcomes.push(heard.to_owned());
        Ok(())
    }
}

/// A node hosting the flows and the callers, with the keep of `test.kept` and the step counts.
struct Node {
    test: TestActors,
    keep: Arc<Mutex<Option<Duration>>>,
    counts: Arc<Counts>,
}

impl Node {
    async fn new(keep: Option<Duration>) -> Self {
        let (keep, counts) = (Arc::new(Mutex::new(keep)), Arc::new(Counts::default()));
        let flow = Kept { keep: keep.clone(), counts: counts.clone() };
        let test = TestActors::builder()
            .with(move |node| node.host(FlowActor::new(flow)).host(FlowActor::new(Asker)).host(CallerActor))
            .build()
            .await
            .unwrap();
        Self { test, keep, counts }
    }

    fn set_keep(&self, keep: Option<Duration>) {
        *self.keep.lock().unwrap() = keep;
    }

    async fn state(&self, key: &str) -> FlowState<Job, u32> {
        self.test.state(&kept(key)).await
    }

    async fn heard(&self, caller: &str) -> Heard {
        self.test.state(&Caller(caller.to_owned())).await
    }

    /// The types of the messages pending for the run `key`.
    async fn pending(&self, key: &str) -> Vec<String> {
        self.test.pending(&kept(key)).await.into_iter().map(|m| m.message_type).collect()
    }

    /// Starts the run `key` doing `job` with a host start, without a route, and runs what is due.
    async fn start(&self, key: &str, job: Job) {
        let api: &dyn ActorApi = self.test.system();
        assert!(kept(key).start(api, job).await.unwrap().created(), "created");
        self.test.run_until_idle().await;
    }

    /// Creates the caller `caller`, which asks for the run `key` doing `job`, and runs what is due.
    async fn ask(&self, caller: &str, key: &str, job: Job) {
        self.test.create(&Caller(caller.to_owned()), &Heard::default()).await;
        self.test.send(&Caller(caller.to_owned()), CallerMsg::Ask { key: key.to_owned(), job }).await;
        self.test.run_until_idle().await;
    }

    async fn exists(&self, key: &str) -> bool {
        self.test.exists(&kept(key)).await
    }

    /// Advances the virtual time by `duration` and runs what is due.
    async fn pass(&self, duration: Duration) {
        self.test.advance_time_by(duration).await;
        self.test.run_until_idle().await;
    }
}

fn addr(run: &impl ActorRef) -> ActorAddress {
    run.address().unwrap()
}

/// `now + keep`, as the run saves it.
fn after(now: Timestamp, keep: Duration) -> Option<Timestamp> {
    Some(time::ceil(time::add(now, keep).unwrap()))
}

/// Scenario: A done run is removed after its keep. The turn that ends the run arms the outcome; the turn that sends it
/// to the actor caller arms the removal, 30 days after that turn, and its watcher gets `Stopped` once it is gone.
#[tokio::test(start_paused = true)]
async fn a_done_run_is_removed_after_its_keep_and_its_watchers_get_stopped() {
    let node = Node::new(Some(30 * DAY)).await;
    node.test.create(&Caller("a".into()), &Heard::default()).await;
    node.test.send(&Caller("a".into()), CallerMsg::Ask { key: "k".into(), job: Job::default() }).await;
    while !node.exists("k").await || node.state("k").await.status != FlowStatus::Done {
        node.test.system().run_due_turns(1).await.unwrap();
    }
    let ended = node.state("k").await;
    assert_eq!((ended.replied, ended.removes_at), (false, None), "the end arms the outcome, not the removal");
    assert_eq!(node.pending("k").await, ["Continue"]);

    node.test.run_until_idle().await;
    let replied = node.state("k").await;
    assert_eq!((replied.replied, replied.removes_at), (true, after(node.test.now(), 30 * DAY)));
    assert_eq!(node.pending("k").await, ["Remove"]);
    let written = node.test.state_json(&kept("k")).await.unwrap();
    assert_eq!(written["removesAt"], serde_json::to_value(replied.removes_at).unwrap());
    assert_eq!(node.heard("a").await.outcomes, ["FlowDone"]);

    node.pass(30 * DAY - Duration::from_secs(1)).await;
    assert!(node.exists("k").await, "kept until its time");
    node.pass(Duration::from_secs(1)).await;
    assert!(!node.exists("k").await, "removed");
    assert!(node.test.pending(&kept("k")).await.is_empty());
    let stopped = Stopped { actor: addr(&kept("k")), cause: StopCause::Stopped, by: Some(addr(&kept("k"))) };
    assert_eq!(node.heard("a").await.stopped, [stopped]);
    assert!(node.test.failures().await.is_empty(), "{:?}", node.test.failures().await);
}

/// A run without a caller arms its removal in the turn that ends it, done, failed or cancelled; one with an actor caller
/// that is cancelled arms it when the caller gets its `FlowCancelled`.
#[tokio::test(start_paused = true)]
async fn every_end_arms_the_removal_once_the_caller_has_the_outcome() {
    for (end, status) in
        [("done", FlowStatus::Done), ("failed", FlowStatus::Failed), ("cancelled", FlowStatus::Cancelled)]
    {
        let node = Node::new(Some(DAY)).await;
        match end {
            "done" => node.start("k", Job::default()).await,
            "failed" => node.start("k", Job { fail: true, ..Job::default() }).await,
            _ => {
                node.start("k", sleeping(3600)).await;
                node.test.send(&kept("k"), FlowMsg::Cancel).await;
                node.test.run_until_idle().await;
            }
        }
        let state = node.state("k").await;
        assert_eq!((state.status, state.removes_at), (status, after(node.test.now(), DAY)), "{end}");
        assert_eq!(node.pending("k").await, ["Remove"], "{end}");
        node.pass(DAY).await;
        assert!(!node.exists("k").await, "{end}: removed");
    }

    let node = Node::new(Some(DAY)).await;
    node.ask("a", "k", sleeping(3600)).await;
    node.test.send(&kept("k"), FlowMsg::Cancel).await;
    node.test.run_until_idle().await;
    assert_eq!(node.heard("a").await.outcomes, ["FlowCancelled"]);
    assert_eq!(node.counts.undo.load(Ordering::SeqCst), 1, "its cleanup ran before it ended");
    let state = node.state("k").await;
    assert_eq!((state.status, state.removes_at), (FlowStatus::Cancelled, after(node.test.now(), DAY)));
    node.pass(DAY).await;
    assert!(!node.exists("k").await);
}

/// Scenario: A run that ends (ADR 0106). Done, failed by its main code or by its cleanup, or cancelled, the turn that
/// ends the run saves its time as `endedAt`, once: a later `Continue`, a late `Reply`, a `Remove` before its time, and
/// the later turn that sends the outcome to an actor caller, leave it.
#[tokio::test(start_paused = true)]
async fn every_end_records_its_time_once() {
    for (end, status) in [
        ("done", FlowStatus::Done),
        ("failed", FlowStatus::Failed),
        ("cancelled", FlowStatus::Cancelled),
        ("failed by its cleanup", FlowStatus::Failed),
    ] {
        let node = Node::new(Some(2 * DAY)).await;
        let undo_fails = end == "failed by its cleanup";
        node.start("k", Job { sleep: 3600, fail: end == "failed", undo_fails, ..Job::default() }).await;
        assert_eq!(node.state("k").await.ended_at, None, "{end}: running");
        if end == "cancelled" || undo_fails {
            node.pass(Duration::from_secs(60)).await;
            node.test.send(&kept("k"), FlowMsg::Cancel).await;
            node.test.run_until_idle().await;
        } else {
            node.pass(Duration::from_secs(3600)).await;
        }
        let at = node.test.now();
        let state = node.state("k").await;
        assert_eq!((state.status, state.ended_at), (status, Some(at)), "{end}");
        if undo_fails {
            assert_eq!(state.failure.as_deref(), Some("cleanup: the undo failed"));
        }
        let written = node.test.state_json(&kept("k")).await.unwrap();
        assert_eq!(written["endedAt"], serde_json::to_value(at).unwrap(), "{end}");

        node.pass(DAY).await;
        let reply = FlowMsg::Reply { request: MessageId::new("m1").unwrap(), value: serde_json::json!(1) };
        for message in [FlowMsg::Continue, reply, FlowMsg::Remove] {
            node.test.send(&kept("k"), message.clone()).await;
            node.test.run_until_idle().await;
            let later = node.state("k").await;
            assert_eq!((later.status, later.ended_at), (status, Some(at)), "{end}: {message:?} leaves it");
        }
        node.pass(DAY).await;
        assert!(!node.exists("k").await, "{end}: removed at its time");
    }

    let node = Node::new(None).await;
    node.test.create(&Caller("a".into()), &Heard::default()).await;
    node.test.send(&Caller("a".into()), CallerMsg::Ask { key: "k".into(), job: Job::default() }).await;
    while !node.exists("k").await || node.state("k").await.status != FlowStatus::Done {
        node.test.system().run_due_turns(1).await.unwrap();
    }
    let at = node.test.now();
    let ended = node.state("k").await;
    assert_eq!((ended.replied, ended.ended_at), (false, Some(at)), "the end saves it before the outcome is sent");
    node.pass(Duration::from_secs(60)).await;
    let replied = node.state("k").await;
    assert_eq!((replied.replied, replied.ended_at), (true, Some(at)), "the outcome's turn leaves it");
    assert_eq!(node.heard("a").await.outcomes, ["FlowDone"]);
    assert!(node.test.failures().await.is_empty(), "{:?}", node.test.failures().await);
}

/// Scenario: No keep keeps the run. Neither a flow without a keep nor a keep that would end after `MAX_INSTANT` arms
/// anything.
#[tokio::test(start_paused = true)]
async fn no_keep_or_one_past_the_last_instant_keeps_the_run() {
    for keep in [None, Some(Duration::from_secs(10_000 * 365 * DAY.as_secs()))] {
        let node = Node::new(keep).await;
        node.start("k", Job::default()).await;
        node.ask("a", "r", Job::default()).await;
        for key in ["k", "r"] {
            let state = node.state(key).await;
            assert_eq!((state.status, state.removes_at), (FlowStatus::Done, None), "{keep:?} {key}");
            assert!(node.pending(key).await.is_empty(), "{keep:?} {key}: nothing armed");
        }
        assert!(node.test.state_json(&kept("k")).await.unwrap().get("removesAt").is_none());
        node.pass(400 * DAY).await;
        assert!(node.exists("k").await && node.exists("r").await, "{keep:?}");
    }
}

/// Scenario: A run a flow requested stays. The child of a flow ends after its caller's wait timed out: it arms nothing,
/// outlives its keep, and its caller's cleanup still sends it `Cancel`; it goes with its caller.
#[tokio::test(start_paused = true)]
async fn a_run_a_flow_requested_arms_nothing_and_its_callers_cleanup_can_still_cancel_it() {
    let node = Node::new(Some(DAY)).await;
    node.test.create(&asker("p"), &FlowRun::<Asker>::initial(Ask { key: "c".into(), job: sleeping(20) })).await;
    node.test.send(&asker("p"), FlowMsg::Continue).await;
    node.test.run_until_idle().await;
    node.pass(Duration::from_secs(10)).await;
    node.pass(Duration::from_secs(10)).await;
    let child = node.state("c").await;
    assert_eq!((child.status, child.replied, child.removes_at), (FlowStatus::Done, true, None));
    assert!(node.pending("c").await.is_empty(), "no removal");

    node.pass(2 * DAY).await;
    assert!(node.exists("c").await, "kept past its keep");
    node.test.send(&asker("p"), FlowMsg::Cancel).await;
    node.test.run_until_idle().await;
    let parent: FlowState<Ask, ()> = node.test.state(&asker("p")).await;
    assert_eq!(parent.status, FlowStatus::Cancelled);
    let result = parent.cleanup.iter().find(|e| e.id() == "result").expect("the cleanup's result");
    assert!(matches!(result, cicada_actors::JournalEntry::Step { result, .. } if result == "timedOut"), "{result:?}");
    assert!(node.test.failures().await.is_empty(), "the cancel reached the child: {:?}", node.test.failures().await);

    node.test.system().delete_actor(&addr(&asker("p"))).await.unwrap();
    assert!(!node.exists("c").await, "the child went with its caller");
}

/// Scenario: Children go with the run. A run ends while its child still sleeps; once its keep passed, the child is
/// gone with it, without its cleanup.
#[tokio::test(start_paused = true)]
async fn children_go_with_the_run_without_their_cleanup() {
    let node = Node::new(Some(DAY)).await;
    node.start("k", Job { child: Some("c".into()), ..Job::default() }).await;
    assert_eq!(node.state("k").await.status, FlowStatus::Done);
    assert_eq!(node.state("c").await.status, FlowStatus::Running, "the child sleeps ten days");
    let record = node.test.system().get_actor(&addr(&kept("c"))).await.unwrap().unwrap();
    assert_eq!(record.parent, Some(addr(&kept("k"))));

    node.pass(DAY).await;
    assert!(!node.exists("k").await && !node.exists("c").await, "both are gone");
    assert!(node.test.pending(&kept("c")).await.is_empty(), "its mailbox too");
    assert_eq!(node.counts.undo.load(Ordering::SeqCst), 0, "no cleanup");
    node.pass(10 * DAY).await;
    assert!(node.test.failures().await.is_empty(), "{:?}", node.test.failures().await);
}

/// Scenario: A Remove sent by hand. To a running run, to an ended run without `removes_at` whose outcome is still to be
/// sent, and to an ended run before its time, it changes nothing; the outcome is still sent.
#[tokio::test(start_paused = true)]
async fn a_remove_sent_by_hand_changes_nothing_unless_it_is_due() {
    let node = Node::new(Some(DAY)).await;
    node.start("r", sleeping(3600)).await;
    let before = node.test.state_json(&kept("r")).await;
    node.test.send(&kept("r"), FlowMsg::Remove).await;
    node.test.run_until_idle().await;
    assert_eq!(node.test.state_json(&kept("r")).await, before, "a running run");
    node.pass(Duration::from_secs(3600)).await;
    assert_eq!(node.state("r").await.status, FlowStatus::Done, "it ran on");

    node.test.create(&Caller("a".into()), &Heard::default()).await;
    let mut unsent = FlowRun::<Kept>::initial(Job::default());
    (unsent.status, unsent.output) = (FlowStatus::Done, Some(7));
    unsent.reply = Some(ReplyRoute::actor(addr(&Caller("a".into()))));
    node.test.create(&kept("o"), &unsent).await;
    node.test.send(&kept("o"), FlowMsg::Remove).await;
    node.test.run_until_idle().await;
    assert_eq!(node.state("o").await, unsent, "an ended run without a removal time");
    assert!(node.heard("a").await.outcomes.is_empty());

    node.test.send(&kept("o"), FlowMsg::Continue).await;
    node.test.run_until_idle().await;
    assert_eq!(node.heard("a").await.outcomes, ["FlowDone"], "the outcome is still sent");
    let armed = node.state("o").await;
    assert_eq!(armed.removes_at, after(node.test.now(), DAY));

    node.test.send(&kept("o"), FlowMsg::Remove).await;
    node.test.run_until_idle().await;
    assert_eq!(node.state("o").await, armed, "before its time");
    node.pass(DAY).await;
    assert!(!node.exists("o").await, "the armed one removes it");
    assert!(node.test.failures().await.is_empty(), "{:?}", node.test.failures().await);
}

/// Scenario: A purged removal. The run stays with its `removes_at` until it is deleted, and a `Continue` arms nothing.
#[tokio::test(start_paused = true)]
async fn a_purged_removal_leaves_the_run_until_it_is_deleted() {
    let node = Node::new(Some(DAY)).await;
    node.start("k", Job::default()).await;
    let armed = node.state("k").await;
    assert!(armed.removes_at.is_some());
    node.test.system().purge_mailbox(&addr(&kept("k"))).await.unwrap();
    node.test.send(&kept("k"), FlowMsg::Continue).await;
    node.pass(2 * DAY).await;
    assert_eq!(node.state("k").await, armed, "it stays as it was");
    assert!(node.pending("k").await.is_empty(), "nothing armed again");
}

/// Scenario: The keep changes later. A run armed with 30 days is removed 30 days after its end, also when the keep
/// becomes 7 days; a run that ends after the change gets 7 days.
#[tokio::test(start_paused = true)]
async fn a_later_keep_does_not_move_a_saved_removal() {
    let node = Node::new(Some(30 * DAY)).await;
    node.start("old", Job::default()).await;
    node.set_keep(Some(7 * DAY));
    node.start("new", Job::default()).await;
    assert_eq!(node.state("new").await.removes_at, after(node.test.now(), 7 * DAY));
    node.pass(7 * DAY).await;
    assert!(node.exists("old").await && !node.exists("new").await);
    node.pass(23 * DAY).await;
    assert!(!node.exists("old").await, "30 days after its end");
}

/// Scenario: Started again after the removal. The key starts a new run, which runs from its first step.
#[tokio::test(start_paused = true)]
async fn a_removed_runs_key_starts_a_new_run_from_its_first_step() {
    let node = Node::new(Some(DAY)).await;
    node.start("k", Job::default()).await;
    assert_eq!(node.counts.work.load(Ordering::SeqCst), 1);
    node.pass(DAY).await;
    assert!(!node.exists("k").await);

    node.start("k", Job::default()).await;
    assert_eq!(node.counts.work.load(Ordering::SeqCst), 2, "its first step ran again");
    let again = node.state("k").await;
    assert_eq!((again.status, again.at("work")), (FlowStatus::Done, Some(node.test.now())));
    assert_eq!(again.removes_at, after(node.test.now(), DAY));
}
