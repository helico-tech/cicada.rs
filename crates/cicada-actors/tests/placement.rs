//! The placement pool, on virtual time with `TestActors`: offers that renew and replace, labels sorted and each once,
//! silence with one notice and the return with `back`, the check armed at the earliest end of a silence, a lost check
//! and `Rearm`, a `Check` or `Alert` from another sender, a failing alert target, a pool without a target, and the
//! bounds of an offer and of the pool. And asks (ADR 0068): placement by needs and free places, refusals, the line that
//! skips asks it cannot place, the holder limit, releases and cancels, repeated asks, grants from the line and the
//! grant nobody received. And holders that go away: the pool watches each target with `watch_existing` while it
//! holds or waits, and a deleted target frees its places and leaves the line. And an operator's drain, undrain and gone:
//! a draining node gets no new places and keeps its holders, and a silent node declared gone tells each holder once.
//! And a second machine under one node id (ADR 0069): its offers are ignored, the node is marked in conflict with one
//! alert, and the mark ends when the node goes silent or the other machine stops. And a member's `Duplicate` report
//! (ADR 0071): the mark with the other host, one alert, no new places while marked, and the end one silence time after
//! the last report; a report of a silent node changes nothing and one of an unknown node is refused.
//! And resource keys (ADR 0072): one live node holds a key, an offer of a held key changes nothing for its node and is
//! listed in `contested` with one alert, the contest ends one silence time after its last offer, the next node takes
//! the key once the holder is silent, offers without a key are not checked, and the list's limit.
//! And a full pool (ADR 0075): a new node's offer is ignored with one `full` alert per full period, the mark moves with
//! later ignored offers, ends one silence time after the last one or when an offer adds a node, a held key is still a
//! contest, and an ignored offer arms the check.
//! And the operator's `cicada send` recipes for `Drain`, `Undrain`, `Gone` and `Release`, over the HTTP send route.
//! And `Configure`: each setting alone or together, refusals that change nothing, lower limits that keep what the pool
//! has and serve only under them, a higher holder limit that grants at once, a new silence that re-arms the check, and
//! its `cicada send` recipe.
//! And answers sent in later turns carry the headers and correlation id of the ask they answer, with `CopyHeaders`.
//! And a flow run as the caller (ADR 0091): one answer per route, no `queued`, `cancelled` in the commit of a `Cancel`,
//! a grant that crossed the cancel, and `gone` only to a run not yet told of its grant. And the pool steps of a flow:
//! `Step::take_place`, `Step::release` and `Cleanup::give_back`. And `Placement::ensure`: a create, new settings that
//! keep the nodes and the alert target, and a lost check armed again.

mod common;

use std::time::Duration;

use cicada::observer::CopyHeaders;
use cicada::prelude::*;
use cicada::runtime::{ActorApi, RetryResult};
use cicada::store::{Message, OutcomeStatus};
use cicada::time::{self, Timestamp};
use cicada::{Failed, FailureCause, OutcomesQuery, StopCause, Stopped};
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowMsg, FlowRun, FlowState, FlowStatus, JournalEntry, MainReply, Placement,
    PlacementActor, PlacementAlerts, PlacementAnswer, PlacementAnswerKind, PlacementConflict, PlacementMsg,
    PlacementNodeStatus, PlacementNotice, PlacementNoticeKind, PlacementRefusal, PlacementState, Step,
};
use cicada_test::TestActors;
use common::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn pool() -> Placement {
    Placement::named("runners")
}

/// `ops/{id}`: keeps the notices of the pool.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ops {
    id: String,
}

impl ActorRef for Ops {
    const TYPE: &'static str = "ops";
    type Message = OpsMsg;
}

fn ops() -> Ops {
    Ops { id: "pager".into() }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum OpsMsg {
    /// A notice of a placement pool.
    Placement(PlacementNotice),
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct Notices {
    notices: Vec<PlacementNotice>,
}

struct OpsActor;

impl Actor for OpsActor {
    type Ref = Ops;
    type State = Notices;

    async fn handle(&self, turn: &mut Turn<Self>, message: OpsMsg) -> HandlerResult {
        let OpsMsg::Placement(notice) = message;
        turn.state_mut().notices.push(notice);
        Ok(())
    }
}

/// `forger/_`: sends the pool what it is given, as another actor.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Forger;

impl ActorRef for Forger {
    const TYPE: &'static str = "forger";
    type Message = ForgerMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum ForgerMsg {
    Forward { message: PlacementMsg },
}

struct ForgerActor;

impl Actor for ForgerActor {
    type Ref = Forger;
    type State = NoState;

    async fn handle(&self, turn: &mut Turn<Self>, message: ForgerMsg) -> HandlerResult {
        let ForgerMsg::Forward { message } = message;
        turn.send(&pool(), message)?;
        Ok(())
    }
}

/// `run/{id}`: keeps the answers of the pool to its asks.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Run {
    id: String,
}

impl ActorRef for Run {
    const TYPE: &'static str = "run";
    type Message = RunMsg;
}

fn run(id: &str) -> Run {
    Run { id: id.into() }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum RunMsg {
    /// An answer of a placement pool.
    Placed(PlacementAnswer),
    /// Fails for good.
    Fail,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct Answers {
    answers: Vec<PlacementAnswer>,
}

struct RunActor;

impl Actor for RunActor {
    type Ref = Run;
    type State = Answers;

    async fn handle(&self, turn: &mut Turn<Self>, message: RunMsg) -> HandlerResult {
        match message {
            RunMsg::Placed(answer) => turn.state_mut().answers.push(answer),
            RunMsg::Fail => return Err(HandlerError::permanent("asked to fail")),
        }
        Ok(())
    }
}

/// A node with the pool type, `ops/pager`, the run type, the forger and the witness, which watches the pools, and the
/// pool `runners` created with a silence of `silence` seconds, at most `max_nodes` nodes, at most `max_waiting` waiting
/// asks and `max_holders` holders, and its notices going to `ops/pager`.
async fn node_limits(silence: u64, max_nodes: u32, max_waiting: u32, max_holders: u32) -> TestActors {
    let test = hosts().await;
    let state = PlacementState::new(secs(silence), max_nodes, max_waiting, max_holders).unwrap();
    test.create(&pool(), &state).await;
    send(&test, PlacementMsg::alerts(&ops(), "Placement").unwrap()).await;
    test
}

/// A node with the pool type, `ops/pager`, the run type, the forger and the witness, and no pool yet.
async fn hosts() -> TestActors {
    let test = TestActors::builder()
        .start_at("2026-01-01T00:00:00Z".parse().unwrap())
        .with(|node| {
            node.host(PlacementActor)
                .host(OpsActor)
                .host(ForgerActor)
                .host(WitnessActor)
                .host(RunActor)
                .host(FlowActor::new(Seeker))
                .host(FlowActor::new(Placer))
        })
        .build()
        .await
        .unwrap();
    test.create(&ops(), &Notices::default()).await;
    test.create(&Forger, &NoState {}).await;
    witness(&test, "cicada.placement").await;
    test
}

async fn node_with(silence: u64, max_nodes: u32) -> TestActors {
    node_limits(silence, max_nodes, 10, 10).await
}

async fn node() -> TestActors {
    node_with(60, 10).await
}

/// Sends the pool `message` from a client and runs what is due.
async fn send(test: &TestActors, message: PlacementMsg) -> Message {
    let m = test.send(&pool(), message).await;
    test.run_until_idle().await;
    m
}

async fn offer(test: &TestActors, node: &str, labels: &[&str], places: u32) -> Message {
    send(test, PlacementMsg::offer(node, "i1", labels.iter().copied(), places).unwrap()).await
}

async fn held(test: &TestActors) -> PlacementState {
    test.state(&pool()).await
}

/// The notices `ops/pager` got, as node and kind.
async fn notices(test: &TestActors) -> Vec<(String, PlacementNoticeKind)> {
    let notices = test.state::<_, Notices>(&ops()).await.notices;
    assert!(notices.iter().all(|n| n.pool == "runners"), "{notices:?}");
    notices.into_iter().map(|n| (n.node, n.kind)).collect()
}

/// The checks waiting in the mailbox of the pool, as offsets of their due times from `start`.
async fn checks(test: &TestActors, start: Timestamp) -> Vec<Duration> {
    let pending = test.pending(&pool()).await;
    pending.iter().filter(|m| m.message_type == "Check").map(|m| time::between(start, m.deliver_at)).collect()
}

/// The `Failed` the witness was told of the pool, as message type and cause.
async fn failed(test: &TestActors) -> Vec<(String, FailureCause)> {
    let told: Vec<Failed> = told(test).await.into_iter().filter(|f| f.actor == addr(&pool())).collect();
    told.into_iter().map(|f| (f.message_type, f.cause)).collect()
}

fn status_of(state: &PlacementState, node: &str) -> PlacementNodeStatus {
    state.nodes[node].status
}

/// Scenario: A renewed offer.
#[tokio::test(start_paused = true)]
async fn an_offer_replaces_the_last_one_and_records_when_the_node_was_heard() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 4).await;
    test.advance_time_by(secs(15)).await;
    let renewal = PlacementMsg::Offer {
        node: "mac-1".into(),
        instance: "i1".into(),
        labels: vec!["docker".into(), "arm64".into(), "docker".into()],
        places: 2,
        resource: None,
    };
    send(&test, renewal).await;
    let state = held(&test).await;
    let entry = &state.nodes["mac-1"];
    assert_eq!(
        (entry.instance.as_str(), entry.labels.clone(), entry.places),
        ("i1", vec!["arm64".into(), "docker".into()], 2)
    );
    assert_eq!((entry.heard_at, entry.status), (time::add(start, secs(15)).unwrap(), PlacementNodeStatus::Live));
    assert_eq!(state.armed, time::add(start, secs(60)).ok(), "armed at the first offer, not moved by the renewal");
    assert_eq!(checks(&test, start).await, [secs(60)], "one check");
    test.advance_time_by(secs(45)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Live, "heard 45 s before the check");
    assert_eq!(checks(&test, start).await, [secs(75)], "the early check armed the next at the end of the silence");
    offer(&test, "mac-2", &[], 0).await;
    assert_eq!(status_of(&held(&test).await, "mac-2"), PlacementNodeStatus::Live, "no places: known but full");
    assert!(notices(&test).await.is_empty() && failed(&test).await.is_empty());
}

/// Scenario: Silence and return. A node quiet over three checks gets one `silent` notice, its next offer one `back`.
#[tokio::test(start_paused = true)]
async fn a_quiet_node_is_silent_once_and_an_offer_brings_it_back() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 4).await;
    offer(&test, "mac-2", &["x86_64"], 4).await;
    let mut seen: Vec<Message> = Vec::new();
    for _ in 0..12 {
        seen.extend(test.pending(&pool()).await.into_iter().filter(|m| m.message_type == "Check"));
        test.advance_time_by(secs(15)).await;
        offer(&test, "mac-2", &["x86_64"], 4).await;
    }
    let state = held(&test).await;
    assert_eq!(status_of(&state, "mac-1"), PlacementNodeStatus::Silent);
    assert_eq!(status_of(&state, "mac-2"), PlacementNodeStatus::Live);
    assert_eq!(state.nodes["mac-1"].heard_at, start, "a silent node keeps its last offer");
    assert_eq!(notices(&test).await, [("mac-1".to_owned(), PlacementNoticeKind::Silent)], "one notice over the checks");
    seen.dedup_by(|a, b| a.id == b.id);
    let mut ran = 0;
    for check in &seen {
        ran += usize::from(hidden(&test, check).await);
    }
    assert!(ran >= 3, "at least three checks ran and ended done, not listed: {ran}");

    offer(&test, "mac-1", &["arm64"], 4).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Live);
    assert_eq!(
        notices(&test).await,
        [("mac-1".to_owned(), PlacementNoticeKind::Silent), ("mac-1".to_owned(), PlacementNoticeKind::Back)]
    );
    test.advance_time_by(secs(60)).await;
    let told = notices(&test).await;
    assert!(told[2..].contains(&("mac-1".to_owned(), PlacementNoticeKind::Silent)), "the next silence is told again");
    assert!(failed(&test).await.is_empty());
}

/// Once no node is live the pool arms nothing; the next offer arms a check at the end of its silence.
#[tokio::test(start_paused = true)]
async fn a_pool_without_live_nodes_arms_no_check_until_an_offer() {
    let test = node().await;
    let start = test.now();
    assert!(checks(&test, start).await.is_empty(), "a new pool arms nothing");
    offer(&test, "mac-1", &[], 1).await;
    test.advance_time_by(secs(60)).await;
    let state = held(&test).await;
    assert_eq!((status_of(&state, "mac-1"), state.armed), (PlacementNodeStatus::Silent, None));
    assert!(checks(&test, start).await.is_empty());
    test.advance_time_by(secs(40)).await;
    offer(&test, "mac-1", &[], 1).await;
    assert_eq!(checks(&test, start).await, [secs(160)]);
    assert_eq!(held(&test).await.armed, time::add(start, secs(160)).ok());
}

/// Scenario: A lost check. A purged check leaves the pool without a timer; `Rearm` arms it at the old time, at once
/// when that passed, and the silent node is found.
#[tokio::test(start_paused = true)]
async fn a_rearm_brings_back_a_purged_check() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 4).await;
    test.system().purge_mailbox(&addr(&pool())).await.unwrap();
    test.advance_time_by(secs(100)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Live, "nobody checked");
    assert_eq!(held(&test).await.armed, time::add(start, secs(60)).ok(), "the old time is kept");
    send(&test, PlacementMsg::Rearm).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    assert_eq!(notices(&test).await, [("mac-1".to_owned(), PlacementNoticeKind::Silent)]);
    assert_eq!(held(&test).await.armed, None);
    let m = send(&test, PlacementMsg::Rearm).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert!(checks(&test, start).await.is_empty(), "nothing to arm without a live node");
}

/// The one pending check, which is the armed one.
async fn armed_check(test: &TestActors) -> Message {
    let pending: Vec<Message> = test.pending(&pool()).await.into_iter().filter(|m| m.message_type == "Check").collect();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(held(test).await.armed_id.as_ref(), Some(&pending[0].id), "the pending check is the armed one");
    pending.into_iter().next().unwrap()
}

/// Repeated `Rearm`s while the check is still there each replace it, at the same time: one chain stays.
#[tokio::test(start_paused = true)]
async fn a_rearm_beside_a_live_check_replaces_it() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &[], 1).await;
    let first = armed_check(&test).await;
    test.advance_time_by(secs(30)).await;
    offer(&test, "mac-2", &[], 1).await;
    for _ in 0..3 {
        send(&test, PlacementMsg::Rearm).await;
    }
    assert_eq!(status(&test, &first).await, Some(OutcomeStatus::Cancelled), "the check before it");
    assert_eq!(checks(&test, start).await, [secs(60)]);
    armed_check(&test).await;
    test.advance_time_by(secs(30)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    assert_eq!(checks(&test, start).await, [secs(90)], "one check armed for mac-2");
    test.advance_time_by(secs(30)).await;
    assert!(checks(&test, start).await.is_empty());
    let silent = |n: &str| (n.to_owned(), PlacementNoticeKind::Silent);
    assert_eq!(notices(&test).await, [silent("mac-1"), silent("mac-2")]);
}

/// The armed check made due early by an operator marks nothing and arms itself again at the unchanged time, so a quiet
/// node is still found.
#[tokio::test(start_paused = true)]
async fn a_check_made_due_early_arms_itself_again_at_the_same_time() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &[], 1).await;
    let early = armed_check(&test).await;
    test.advance_time_by(secs(10)).await;
    test.system().deliver_now(&early.id).await.unwrap();
    test.run_until_idle().await;
    assert!(hidden(&test, &early).await, "it ended done and is not listed");
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Live, "nothing is due yet");
    let again = armed_check(&test).await;
    assert_ne!(again.id, early.id);
    assert_eq!(checks(&test, start).await, [secs(60)], "the same time");
    test.advance_time_by(secs(600)).await;
    let state = held(&test).await;
    assert_eq!((status_of(&state, "mac-1"), state.armed, state.armed_id), (PlacementNodeStatus::Silent, None, None));
    assert_eq!(notices(&test).await, [("mac-1".to_owned(), PlacementNoticeKind::Silent)]);
}

/// An operator's retry of a cancelled check comes from the pool under a new id, which is not the armed one: it changes
/// nothing.
#[tokio::test(start_paused = true)]
async fn a_retried_check_changes_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &[], 1).await;
    let cancelled = armed_check(&test).await;
    send(&test, PlacementMsg::Rearm).await;
    assert_eq!(status(&test, &cancelled).await, Some(OutcomeStatus::Cancelled));
    test.advance_time_by(secs(70)).await;
    offer(&test, "mac-1", &[], 1).await;
    let (before, version, pending) = (held(&test).await, test.version(&pool()).await, test.pending(&pool()).await);
    let RetryResult::Accepted(copy) = test.system().retry_message(&cancelled.id).await.unwrap() else {
        panic!("not retried")
    };
    test.run_until_idle().await;
    assert_eq!(copy.from, Some(addr(&pool())));
    assert_eq!(status(&test, &copy).await, None, "done, which a check leaves no outcome of");
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version));
    assert_eq!(test.pending(&pool()).await, pending, "no check armed or cancelled");
    assert_eq!(failed(&test).await, []);
}

/// A `Check` or an `Alert` from a client or another actor is refused for good and changes nothing.
#[tokio::test(start_paused = true)]
async fn a_check_or_alert_from_another_sender_is_refused() {
    let test = node().await;
    offer(&test, "mac-1", &[], 1).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let alert = PlacementMsg::Alert { node: "mac-1".into(), kind: PlacementNoticeKind::Silent };
    for message in [PlacementMsg::Check, alert] {
        let m = send(&test, message.clone()).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed), "{message:?} from a client");
        test.send(&Forger, ForgerMsg::Forward { message }).await;
        test.run_until_idle().await;
    }
    let refused = |t: &str| (t.to_owned(), FailureCause::Refused);
    assert_eq!(failed(&test).await, [refused("Check"), refused("Check"), refused("Alert"), refused("Alert")]);
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version));
    assert!(notices(&test).await.is_empty());
}

/// Scenario: A failing alert target. A target that does not take the notice fails only the `Alert`; the node is
/// silent all the same, and a later target gets the next notice.
#[tokio::test(start_paused = true)]
async fn a_failing_alert_target_fails_only_its_alert() {
    let test = node().await;
    send(&test, PlacementMsg::alerts(&ops(), "Unknown").unwrap()).await;
    offer(&test, "mac-1", &[], 1).await;
    test.advance_time_by(secs(60)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    assert_eq!(failed(&test).await, [("Alert".to_owned(), FailureCause::Refused)]);
    assert!(notices(&test).await.is_empty());
    send(&test, PlacementMsg::alerts(&ops(), "Placement").unwrap()).await;
    offer(&test, "mac-1", &[], 1).await;
    assert_eq!(notices(&test).await, [("mac-1".to_owned(), PlacementNoticeKind::Back)], "the last Alerts stands");
}

/// A pool without an alert target sends no notices; its alert ends done.
#[tokio::test(start_paused = true)]
async fn a_pool_without_a_target_marks_silence_and_tells_nobody() {
    let test = node().await;
    let quiet = Placement::named("quiet");
    test.create(&quiet, &PlacementState::new(secs(10), 1, 0, 1).unwrap()).await;
    test.send(&quiet, PlacementMsg::offer("mac-1", "i1", ["arm64"], 1).unwrap()).await;
    test.run_until_idle().await;
    test.advance_time_by(secs(10)).await;
    let state: PlacementState = test.state(&quiet).await;
    assert_eq!((status_of(&state, "mac-1"), state.alerts), (PlacementNodeStatus::Silent, None));
    assert!(test.failures().await.is_empty(), "the alert ended done");
    assert!(test.pending(&quiet).await.is_empty() && notices(&test).await.is_empty());
}

/// Out-of-bounds offers are refused for good with the state unchanged; a known node may still renew in a full pool.
#[tokio::test(start_paused = true)]
async fn offers_out_of_bounds_are_refused() {
    let test = node_with(60, 2).await;
    offer(&test, "mac-1", &[], 1).await;
    offer(&test, "mac-2", &[], 1).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let raw = |node: &str, instance: &str, labels: Vec<String>, places: u32| PlacementMsg::Offer {
        node: node.into(),
        instance: instance.into(),
        labels,
        places,
        resource: None,
    };
    let keyed = |resource: String| PlacementMsg::Offer {
        node: "mac-1".into(),
        instance: "i1".into(),
        labels: vec![],
        places: 1,
        resource: Some(resource),
    };
    let invalid = [
        keyed(String::new()),
        keyed("k".repeat(201)),
        raw("", "i1", vec![], 1),
        raw(" ", "i1", vec![], 1),
        raw(&"n".repeat(201), "i1", vec![], 1),
        raw("mac-1", "", vec![], 1),
        raw("mac-1", &"i".repeat(201), vec![], 1),
        raw("mac-1", "i1", (0..33).map(|n| format!("l{n}")).collect(), 1),
        raw("mac-1", "i1", vec!["".into()], 1),
        raw("mac-1", "i1", vec!["l".repeat(101)], 1),
        raw("mac-1", "i1", vec![], 1001),
    ];
    let count = invalid.len();
    for message in invalid {
        let m = send(&test, message.clone()).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed), "{message:?}");
    }
    assert_eq!(failed(&test).await, vec![("Offer".to_owned(), FailureCause::Refused); count]);
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version), "nothing recorded");
    let m = offer(&test, "mac-1", &["arm64"], 3).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "a known node renews in a full pool");
    for (message, why) in [
        (PlacementMsg::Alerts { to: addr(&ops()), message_type: String::new() }, "an empty message type"),
        (PlacementMsg::Alert { node: String::new(), kind: PlacementNoticeKind::Back }, "an empty node"),
    ] {
        let m = send(&test, message).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed), "{why}");
    }
}

/// Creates `run/{holder}` when it does not exist and asks the pool a place for `holder` with `needs`, its answers going
/// to `run/{holder}`.
async fn ask(test: &TestActors, holder: &str, needs: &[&str]) -> Message {
    if test.state_json(&run(holder)).await.is_none() {
        test.create(&run(holder), &Answers::default()).await;
    }
    send(test, PlacementMsg::ask(holder, needs.iter().copied(), &run(holder), "Placed").unwrap()).await
}

async fn release(test: &TestActors, holder: &str, grant: u64) -> Message {
    send(test, PlacementMsg::release(holder, grant).unwrap()).await
}

/// What `run/{holder}` was told: kind, grant, node and reason.
async fn answers(test: &TestActors, holder: &str) -> Vec<(PlacementAnswerKind, Option<u64>, Option<String>)> {
    let answers = test.state::<_, Answers>(&run(holder)).await.answers;
    assert!(answers.iter().all(|a| a.pool == "runners" && a.holder == holder), "{answers:?}");
    answers
        .into_iter()
        .map(|a| {
            assert_eq!(a.reason.is_some(), a.kind == PlacementAnswerKind::Refused, "{a:?}");
            (a.kind, a.grant, a.node)
        })
        .collect()
}

/// The reasons of the refusals `run/{holder}` was told.
async fn reasons(test: &TestActors, holder: &str) -> Vec<PlacementRefusal> {
    test.state::<_, Answers>(&run(holder)).await.answers.into_iter().filter_map(|a| a.reason).collect()
}

fn granted(grant: u64, node: &str) -> (PlacementAnswerKind, Option<u64>, Option<String>) {
    (PlacementAnswerKind::Granted, Some(grant), Some(node.to_owned()))
}

const QUEUED: (PlacementAnswerKind, Option<u64>, Option<String>) = (PlacementAnswerKind::Queued, None, None);
const REFUSED: (PlacementAnswerKind, Option<u64>, Option<String>) = (PlacementAnswerKind::Refused, None, None);

/// The holders of the pool as holder, grant and node.
async fn holders(test: &TestActors) -> Vec<(String, u64, String)> {
    held(test).await.holders.into_iter().map(|h| (h.holder, h.grant, h.node)).collect()
}

/// The holder ids waiting in the line, in order.
async fn line(test: &TestActors) -> Vec<String> {
    held(test).await.waiting.into_iter().map(|w| w.holder).collect()
}

fn holder(holder: &str, grant: u64, node: &str) -> (String, u64, String) {
    (holder.to_owned(), grant, node.to_owned())
}

/// Scenario: Most free places first. Ties go to the smaller node id; grant numbers go up.
#[tokio::test(start_paused = true)]
async fn a_grant_goes_to_the_node_with_the_most_free_places_then_the_smaller_id() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    offer(&test, "mac-3", &["arm64", "docker"], 3).await;
    offer(&test, "mac-2", &["arm64"], 3).await;
    offer(&test, "x86-1", &["x86_64"], 9).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    ask(&test, "r3", &["docker", "arm64", "docker"]).await;
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-2")], "3 free on mac-2 and mac-3: the smaller id");
    assert_eq!(answers(&test, "r2").await, [granted(2, "mac-3")], "mac-2 has 2 free now");
    assert_eq!(answers(&test, "r3").await, [granted(3, "mac-3")], "only mac-3 has docker");
    assert_eq!(holders(&test).await, [holder("r1", 1, "mac-2"), holder("r2", 2, "mac-3"), holder("r3", 3, "mac-3")]);
    let state = held(&test).await;
    assert_eq!(state.next_grant, 4);
    assert_eq!(state.holders[2].needs, ["arm64", "docker"], "needs sorted, each once");
    assert!(state.holders.iter().all(|h| h.notified), "told in the ask's commit");
    assert!(failed(&test).await.is_empty());
}

/// Scenario: No node has the needs. Nothing is recorded, also when no node is known at all.
#[tokio::test(start_paused = true)]
async fn an_ask_no_node_could_meet_is_refused_with_no_node() {
    let test = node().await;
    ask(&test, "r0", &["arm64"]).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let m = ask(&test, "r1", &["arm64", "gpu"]).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(
        (answers(&test, "r0").await, reasons(&test, "r0").await),
        (vec![REFUSED], vec![PlacementRefusal::NoNode])
    );
    assert_eq!(
        (answers(&test, "r1").await, reasons(&test, "r1").await),
        (vec![REFUSED], vec![PlacementRefusal::NoNode])
    );
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version), "nothing recorded");
}

/// Scenario: A full line. A place frees and the next in line is granted, told in a turn of its own.
#[tokio::test(start_paused = true)]
async fn a_full_line_refuses_and_a_release_grants_the_next() {
    let test = node_limits(60, 10, 1, 10).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    ask(&test, "r3", &["arm64"]).await;
    assert_eq!(
        (answers(&test, "r3").await, reasons(&test, "r3").await),
        (vec![REFUSED], vec![PlacementRefusal::LineFull])
    );
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version), "nothing recorded");
    assert_eq!(answers(&test, "r2").await, [QUEUED]);
    test.send(&pool(), PlacementMsg::release("r1", 1).unwrap()).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    let state = held(&test).await;
    assert_eq!(holders(&test).await, [holder("r2", 2, "mac-1")], "granted in the release's commit");
    assert!(!state.holders[0].notified && state.waiting.is_empty());
    test.run_until_idle().await;
    assert_eq!(answers(&test, "r2").await, [QUEUED, granted(2, "mac-1")]);
    assert!(held(&test).await.holders[0].notified);
}

/// `since` of an entry is the store time of the turn that granted or queued it: a holder that waited first has the time
/// of its grant, also after it was told of it, and a repeated ask changes neither.
#[tokio::test(start_paused = true)]
async fn since_is_the_time_of_the_grant_for_a_holder_and_of_the_queueing_for_a_waiting_ask() {
    let test = node_limits(3600, 10, 10, 10).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    let first = test.now();
    ask(&test, "r1", &["arm64"]).await;
    test.advance_time_by(secs(5)).await;
    let queued = test.now();
    ask(&test, "r2", &["arm64"]).await;
    test.advance_time_by(secs(5)).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    let state = held(&test).await;
    assert_eq!((state.holders[0].since, state.waiting[0].since), (Some(first), Some(queued)));

    let freed = test.now();
    test.send(&pool(), PlacementMsg::release("r1", 1).unwrap()).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    test.advance_time_by(secs(5)).await;
    let holder = held(&test).await.holders.remove(0);
    assert_eq!((holder.holder.as_str(), holder.notified, holder.since), ("r2", true, Some(freed)));
}

/// A pool that holds `maxHolders` queues an ask that fits, and refuses it with `poolFull` when the line is full.
#[tokio::test(start_paused = true)]
async fn a_pool_at_its_holder_limit_queues_and_then_refuses_with_pool_full() {
    let test = node_limits(60, 10, 1, 1).await;
    offer(&test, "mac-1", &["arm64"], 3).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    ask(&test, "r3", &["arm64"]).await;
    assert_eq!(answers(&test, "r2").await, [QUEUED], "a place fits but the pool holds maxHolders");
    assert_eq!(
        (answers(&test, "r3").await, reasons(&test, "r3").await),
        (vec![REFUSED], vec![PlacementRefusal::PoolFull])
    );
    assert_eq!((holders(&test).await, line(&test).await), (vec![holder("r1", 1, "mac-1")], vec!["r2".to_owned()]));
    release(&test, "r1", 1).await;
    assert_eq!(answers(&test, "r2").await, [QUEUED, granted(2, "mac-1")]);
}

/// Scenario: An ask to a gone target. With a self-watch in place, its `Failed` changes nothing either.
#[tokio::test(start_paused = true)]
async fn an_ask_to_a_gone_target_fails_and_records_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    release(&test, "r1", 1).await;
    let watches = test.system().watches(Some(&addr(&pool())), None, None, 10).await.unwrap().items;
    let targets: Vec<String> = watches.iter().map(|w| w.target.to_string()).collect();
    assert_eq!(targets, ["cicada.placement/runners", "run/r2"], "itself once it sent a Notify, and its holder");
    for (ghost, needs) in [("ghost-1", vec!["arm64"]), ("ghost-2", vec!["arm64"]), ("ghost-3", vec!["gpu"])] {
        let (before, version) = (held(&test).await, test.version(&pool()).await);
        let m = send(&test, PlacementMsg::ask(ghost, needs, &run(ghost), "Placed").unwrap()).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed), "{ghost}");
        assert_eq!(failed(&test).await.last(), Some(&("Ask".to_owned(), FailureCause::Commit)));
        assert_eq!(held(&test).await, before, "{ghost}: nothing recorded");
        assert_eq!(test.version(&pool()).await, version, "{ghost}");
    }
    assert_eq!(holders(&test).await, [holder("r2", 2, "mac-1")]);
    assert!(line(&test).await.is_empty());
}

/// Out-of-bounds asks, releases and cancels, and a `Notify` from a client or another actor, are refused for good with
/// the state unchanged.
#[tokio::test(start_paused = true)]
async fn asks_releases_and_cancels_out_of_bounds_and_a_foreign_notify_are_refused() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let raw = |holder: &str, needs: Vec<String>, message_type: &str| PlacementMsg::Ask {
        holder: holder.into(),
        needs,
        to: addr(&run("r1")),
        message_type: message_type.into(),
    };
    let invalid = [
        raw("", vec![], "Placed"),
        raw(&"h".repeat(201), vec![], "Placed"),
        raw("r9", (0..33).map(|n| format!("l{n}")).collect(), "Placed"),
        raw("r9", vec!["".into()], "Placed"),
        raw("r9", vec!["l".repeat(101)], "Placed"),
        raw("r9", vec![], ""),
        raw("r9", vec!["arm64".into()], "Unknown"),
        PlacementMsg::Release { holder: String::new(), grant: 1 },
        PlacementMsg::Cancel { holder: "h".repeat(201) },
        PlacementMsg::Notify { holder: String::new() },
        PlacementMsg::Notify { holder: "r2".into() },
        PlacementMsg::Notify { holder: "r1".into() },
    ];
    let count = invalid.len();
    for message in invalid {
        let m = send(&test, message.clone()).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed), "{message:?}");
    }
    test.send(&Forger, ForgerMsg::Forward { message: PlacementMsg::Notify { holder: "r2".into() } }).await;
    test.run_until_idle().await;
    let told = failed(&test).await;
    assert_eq!(told.len(), count + 1, "{told:?}");
    assert!(told.iter().all(|(_, cause)| *cause == FailureCause::Refused), "{told:?}");
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version), "nothing recorded");
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1")]);
    assert_eq!(answers(&test, "r2").await, [QUEUED]);
}

/// A new node, or an offer with a new label, grants a waiting ask that a full node could meet.
#[tokio::test(start_paused = true)]
async fn a_new_node_or_a_new_label_grants_a_waiting_ask() {
    let test = node().await;
    offer(&test, "gpu-1", &["gpu"], 0).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["gpu"]).await;
    ask(&test, "r2", &["gpu"]).await;
    assert_eq!((answers(&test, "r1").await, line(&test).await), (vec![QUEUED], vec!["r1".to_owned(), "r2".to_owned()]));
    offer(&test, "gpu-2", &["gpu"], 1).await;
    assert_eq!(answers(&test, "r1").await, [QUEUED, granted(1, "gpu-2")], "a new node");
    offer(&test, "mac-1", &["arm64", "gpu"], 1).await;
    assert_eq!(answers(&test, "r2").await, [QUEUED, granted(2, "mac-1")], "a new label");
    assert!(line(&test).await.is_empty());
}

/// Scenario: Waiting for a node to come back.
#[tokio::test(start_paused = true)]
async fn an_ask_only_a_silent_node_could_meet_waits_until_it_offers_again() {
    let test = node().await;
    offer(&test, "gpu-1", &["gpu"], 1).await;
    test.advance_time_by(secs(60)).await;
    assert_eq!(status_of(&held(&test).await, "gpu-1"), PlacementNodeStatus::Silent);
    ask(&test, "r1", &["gpu"]).await;
    assert_eq!((answers(&test, "r1").await, line(&test).await), (vec![QUEUED], vec!["r1".to_owned()]));
    offer(&test, "gpu-1", &["gpu"], 1).await;
    assert_eq!(answers(&test, "r1").await, [QUEUED, granted(1, "gpu-1")]);
    test.advance_time_by(secs(60)).await;
    assert_eq!(holders(&test).await, [holder("r1", 1, "gpu-1")], "a silent node keeps its holders");
}

/// Scenario: A rare label does not block. Neither at the ask nor when a place frees.
#[tokio::test(start_paused = true)]
async fn an_ask_for_a_rare_label_does_not_hold_up_the_asks_behind_it() {
    let test = node().await;
    offer(&test, "gpu-1", &["gpu"], 0).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "g1", &["gpu"]).await;
    ask(&test, "r1", &["arm64"]).await;
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1")], "granted at once past the waiting gpu ask");
    ask(&test, "r2", &["arm64"]).await;
    assert_eq!(line(&test).await, ["g1", "r2"]);
    release(&test, "r1", 1).await;
    assert_eq!(answers(&test, "r2").await, [QUEUED, granted(2, "mac-1")]);
    assert_eq!(line(&test).await, ["g1"], "the gpu ask keeps its place");
    offer(&test, "gpu-1", &[], 1).await;
    assert_eq!(line(&test).await, ["g1"], "a waiting ask whose needs no node has stays");
    let m = send(&test, PlacementMsg::cancel("g1").unwrap()).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert!(line(&test).await.is_empty());
    assert_eq!(answers(&test, "g1").await, [QUEUED]);
}

/// Scenario: A late release. A release with another grant, or of a holder id not in the books, frees nothing.
#[tokio::test(start_paused = true)]
async fn a_release_with_an_older_grant_frees_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    ask(&test, "r1", &["arm64"]).await;
    release(&test, "r1", 1).await;
    ask(&test, "r1", &["arm64"]).await;
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1"), granted(2, "mac-1")]);
    for (holder, grant) in [("r1", 1), ("r1", 3), ("r1", 0), ("r9", 2)] {
        let m = release(&test, holder, grant).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    }
    assert_eq!(holders(&test).await, [holder("r1", 2, "mac-1")]);
}

/// A repeated ask of a holder answers the same grant and node; of a waiting ask, `queued` with its place kept. Both keep
/// the first ask's needs and target.
#[tokio::test(start_paused = true)]
async fn a_repeated_ask_is_answered_again_with_the_first_needs_and_target() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    offer(&test, "gpu-1", &["gpu"], 0).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    test.create(&run("other"), &Answers::default()).await;
    for holder in ["r1", "r2"] {
        send(&test, PlacementMsg::ask(holder, ["gpu"], &run("other"), "Placed").unwrap()).await;
    }
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1"), granted(1, "mac-1")]);
    assert_eq!(answers(&test, "r2").await, [QUEUED, QUEUED]);
    assert!(test.state::<_, Answers>(&run("other")).await.answers.is_empty(), "the first target is kept");
    let state = held(&test).await;
    assert_eq!((state.holders.len(), state.waiting.len(), state.next_grant), (1, 1, 2));
    assert_eq!(
        (state.holders[0].needs.clone(), state.waiting[0].needs.clone()),
        (vec!["arm64".into()], vec!["arm64".into()])
    );
}

/// The `Notify` failures the witness was told of the pool.
async fn failed_notifies(test: &TestActors) -> Vec<Failed> {
    told(test).await.into_iter().filter(|f| f.actor == addr(&pool()) && f.message_type == "Notify").collect()
}

/// Scenario: A grant nobody received. Its target is deleted after the grant's commit and before its `Notify`: the
/// place is freed once, by the `Stopped` or the failed `Notify`, and goes to the next ask that fits.
#[tokio::test(start_paused = true)]
async fn a_grant_from_the_line_to_a_gone_target_is_freed() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    for id in ["r1", "r2", "r3"] {
        ask(&test, id, &["arm64"]).await;
    }
    let m = test.send(&pool(), PlacementMsg::release("r1", 1).unwrap()).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "the release commits");
    assert_eq!(holders(&test).await, [holder("r2", 2, "mac-1")], "granted, not yet told");
    test.system().delete_actor(&addr(&run("r2"))).await.unwrap();
    test.run_until_idle().await;
    let failed = failed_notifies(&test).await;
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!((failed[0].cause, &failed[0].payload["holder"]), (FailureCause::Commit, &serde_json::json!("r2")));
    assert_eq!(holders(&test).await, [holder("r3", 3, "mac-1")]);
    assert!(line(&test).await.is_empty());
    assert_eq!(answers(&test, "r3").await, [QUEUED, granted(3, "mac-1")]);
}

/// An offer with fewer places than holders keeps every holder; new grants wait until fewer hold than the places.
#[tokio::test(start_paused = true)]
async fn fewer_offered_places_keep_the_holders() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r3", &["arm64"]).await;
    assert_eq!(holders(&test).await, [holder("r1", 1, "mac-1"), holder("r2", 2, "mac-1")]);
    assert_eq!(answers(&test, "r3").await, [QUEUED]);
    release(&test, "r1", 1).await;
    assert_eq!(line(&test).await, ["r3"], "one holder on one place");
    release(&test, "r2", 2).await;
    assert_eq!(answers(&test, "r3").await, [QUEUED, granted(3, "mac-1")]);
}

/// `Cancel` takes a waiting ask out of the line, which is never granted; for a holder it does nothing.
#[tokio::test(start_paused = true)]
async fn a_cancel_withdraws_a_waiting_ask_and_keeps_a_holder() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    for holder in ["r1", "r2", "r9"] {
        let m = send(&test, PlacementMsg::cancel(holder).unwrap()).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    }
    assert_eq!((holders(&test).await, line(&test).await), (vec![holder("r1", 1, "mac-1")], vec![]));
    release(&test, "r1", 1).await;
    assert!(holders(&test).await.is_empty());
    assert_eq!(answers(&test, "r2").await, [QUEUED]);
}

/// Asks the pool a place for `holder` with `needs`, its answers going to `run/{target}`, created when it does not exist.
async fn ask_for(test: &TestActors, holder: &str, needs: &[&str], target: &str) -> Message {
    if test.state_json(&run(target)).await.is_none() {
        test.create(&run(target), &Answers::default()).await;
    }
    send(test, PlacementMsg::ask(holder, needs.iter().copied(), &run(target), "Placed").unwrap()).await
}

/// The targets the pool watches, itself included.
async fn watched(test: &TestActors) -> Vec<String> {
    let watches = test.system().watches(Some(&addr(&pool())), None, None, 100).await.unwrap().items;
    let mut targets: Vec<String> = watches.iter().map(|w| w.target.to_string()).collect();
    targets.sort();
    targets
}

async fn delete(test: &TestActors, target: &str) {
    test.system().delete_actor(&addr(&run(target))).await.unwrap();
    test.run_until_idle().await;
}

/// The messages of `message_type` that the pool finished `done`.
async fn done(test: &TestActors, message_type: &str) -> usize {
    let page = test
        .system()
        .outcomes(&OutcomesQuery::new().prefix("cicada.placement/").status(OutcomeStatus::Done).limit(500))
        .await
        .unwrap();
    page.items.iter().filter(|o| o.envelope.message_type == message_type).count()
}

/// The pool watches a target from the commit that records its ask, granted or queued, and unwatches it after the last
/// release; a waiting ask turned holder keeps the watch.
#[tokio::test(start_paused = true)]
async fn the_pool_watches_the_targets_that_hold_or_wait_and_unwatches_after_the_last_release() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    assert_eq!(watched(&test).await, ["run/r1"], "granted at once");
    ask(&test, "r2", &["arm64"]).await;
    assert_eq!(watched(&test).await, ["run/r1", "run/r2"], "queued");
    release(&test, "r1", 1).await;
    assert_eq!(watched(&test).await, ["cicada.placement/runners", "run/r2"], "a waiting ask granted from the line");
    release(&test, "r2", 2).await;
    assert_eq!(watched(&test).await, ["cicada.placement/runners"], "the last release unwatches");
    let m = send(&test, PlacementMsg::cancel("r9").unwrap()).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    ask(&test, "r3", &["gpu"]).await;
    assert_eq!(watched(&test).await, ["cicada.placement/runners"], "a refused ask records no watch");
}

/// A release and a grant from the line to one target in one turn leave it watched; a cancel of its waiting ask, while
/// it still holds, too.
#[tokio::test(start_paused = true)]
async fn a_release_and_a_line_grant_to_one_target_leave_it_watched() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask_for(&test, "a1", &["arm64"], "a").await;
    ask_for(&test, "a2", &["arm64"], "a").await;
    ask_for(&test, "a3", &["arm64"], "a").await;
    assert_eq!(
        (holders(&test).await, line(&test).await),
        (vec![holder("a1", 1, "mac-1")], vec!["a2".into(), "a3".into()])
    );
    release(&test, "a1", 1).await;
    assert_eq!(holders(&test).await, [holder("a2", 2, "mac-1")]);
    assert_eq!(watched(&test).await, ["cicada.placement/runners", "run/a"]);
    send(&test, PlacementMsg::cancel("a3").unwrap()).await;
    assert_eq!(watched(&test).await, ["cicada.placement/runners", "run/a"], "it still holds");
    release(&test, "a2", 2).await;
    assert_eq!(watched(&test).await, ["cicada.placement/runners"]);
}

/// Scenario: A run deleted after its grant. The place goes to the waiting ask.
#[tokio::test(start_paused = true)]
async fn a_holder_deleted_after_its_grant_frees_the_place_for_the_line() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    delete(&test, "r1").await;
    assert_eq!(holders(&test).await, [holder("r2", 2, "mac-1")]);
    assert!(line(&test).await.is_empty());
    assert_eq!(answers(&test, "r2").await, [QUEUED, granted(2, "mac-1")]);
    assert_eq!(watched(&test).await, ["cicada.placement/runners", "run/r2"], "the gone target is unwatched");
    assert_eq!(done(&test, "Stopped").await, 1);
}

/// Scenario: A run deleted before its grant. Deleted while it waits, or after the release that would grant it and
/// before that turn: it gets no place, and the place stays free.
#[tokio::test(start_paused = true)]
async fn a_target_deleted_before_its_grant_gets_no_place() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    ask(&test, "r3", &["arm64"]).await;
    delete(&test, "r2").await;
    assert_eq!((holders(&test).await, line(&test).await), (vec![holder("r1", 1, "mac-1")], vec!["r3".into()]));
    test.send(&pool(), PlacementMsg::release("r1", 1).unwrap()).await;
    test.system().delete_actor(&addr(&run("r3"))).await.unwrap();
    test.run_until_idle().await;
    let state = held(&test).await;
    assert!(state.holders.is_empty() && state.waiting.is_empty(), "{state:?}");
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1")]);
    assert_eq!(watched(&test).await, ["cicada.placement/runners"]);
    ask(&test, "r4", &["arm64"]).await;
    assert_eq!(answers(&test, "r4").await, [granted(3, "mac-1")], "the place stayed free");
}

/// Scenario: Two holders of one target. Both places are freed, once each, and go to the line.
#[tokio::test(start_paused = true)]
async fn a_deleted_target_with_two_holders_frees_both_places() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    ask_for(&test, "a1", &["arm64"], "a").await;
    ask_for(&test, "a2", &["arm64"], "a").await;
    ask_for(&test, "a3", &["arm64"], "a").await;
    for id in ["b1", "b2", "b3"] {
        ask(&test, id, &["arm64"]).await;
    }
    delete(&test, "a").await;
    assert_eq!(holders(&test).await, [holder("b1", 3, "mac-1"), holder("b2", 4, "mac-1")]);
    assert_eq!(line(&test).await, ["b3"], "two places freed, not more");
    assert_eq!(watched(&test).await, ["cicada.placement/runners", "run/b1", "run/b2", "run/b3"]);
}

/// Scenario: A failed message of a holder. The pool is told of it and nothing changes.
#[tokio::test(start_paused = true)]
async fn a_failed_message_of_a_holder_changes_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    let before = held(&test).await;
    let m = test.send(&run("r1"), RunMsg::Fail).await;
    test.run_until_idle().await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed));
    assert_eq!(done(&test, "Failed").await, 1, "the pool was told");
    assert_eq!(held(&test).await, before);
    assert_eq!(watched(&test).await, ["run/r1", "run/r2"]);
}

/// A `Stopped` from a client, about a holder or the pool itself, and a real one for a target that holds nothing any
/// more change nothing.
#[tokio::test(start_paused = true)]
async fn a_stopped_for_the_pool_a_client_or_a_target_that_holds_nothing_changes_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    let before = held(&test).await;
    for actor in [addr(&run("r1")), addr(&pool())] {
        let stopped = Stopped { actor, cause: StopCause::Deleted, by: None };
        let m = send(&test, PlacementMsg::Stopped(stopped)).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    }
    assert_eq!(held(&test).await, before, "only a notification counts");
    test.send(&pool(), PlacementMsg::release("r1", 1).unwrap()).await;
    test.system().delete_actor(&addr(&run("r1"))).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(holders(&test).await, [holder("r2", 2, "mac-1")]);
    assert_eq!(watched(&test).await, ["run/r2"]);
}

/// An ask whose target is the pool itself is refused for good and records nothing.
#[tokio::test(start_paused = true)]
async fn an_ask_to_the_pool_itself_is_refused() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let m = send(&test, PlacementMsg::ask("p1", ["arm64"], &pool(), "Placed").unwrap()).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed));
    assert_eq!(failed(&test).await.last(), Some(&("Ask".to_owned(), FailureCause::Refused)));
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version));
    assert!(watched(&test).await.is_empty());
}

fn gone(grant: u64, node: &str) -> (PlacementAnswerKind, Option<u64>, Option<String>) {
    (PlacementAnswerKind::Gone, Some(grant), Some(node.to_owned()))
}

/// Scenario: Draining a node with work. The ask only it could take waits, its holders keep their places, and after
/// `Undrain` the ask is granted.
#[tokio::test(start_paused = true)]
async fn a_draining_node_gets_no_new_places_and_keeps_its_holders_until_undrain() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 3).await;
    offer(&test, "x86-1", &["x86_64"], 3).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    send(&test, PlacementMsg::drain("mac-1").unwrap()).await;
    assert!(held(&test).await.nodes["mac-1"].draining);
    ask(&test, "r3", &["arm64"]).await;
    assert_eq!(answers(&test, "r3").await, [QUEUED], "queued, not refused: the never-meet check counts it");
    ask(&test, "x1", &["x86_64"]).await;
    assert_eq!(answers(&test, "x1").await, [granted(3, "x86-1")], "another node still grants");
    assert_eq!(holders(&test).await, [holder("r1", 1, "mac-1"), holder("r2", 2, "mac-1"), holder("x1", 3, "x86-1")]);
    release(&test, "r1", 1).await;
    assert_eq!(line(&test).await, ["r3"], "a freed place on a draining node grants nothing");
    send(&test, PlacementMsg::undrain("mac-1").unwrap()).await;
    assert!(!held(&test).await.nodes["mac-1"].draining);
    assert_eq!(answers(&test, "r3").await, [QUEUED, granted(4, "mac-1")], "undrain scans the line");
    assert!(failed(&test).await.is_empty());
}

/// An offer keeps the drain, also after the node went silent and came back; repeated drains and undrains change
/// nothing.
#[tokio::test(start_paused = true)]
async fn an_offer_keeps_the_drain_and_repeats_change_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    send(&test, PlacementMsg::drain("mac-1").unwrap()).await;
    let before = held(&test).await;
    let m = send(&test, PlacementMsg::drain("mac-1").unwrap()).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(held(&test).await, before, "draining a draining node");
    offer(&test, "mac-1", &["arm64", "docker"], 4).await;
    assert!(held(&test).await.nodes["mac-1"].draining, "an offer keeps the drain");
    test.advance_time_by(secs(60)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    offer(&test, "mac-1", &["arm64"], 4).await;
    let state = held(&test).await;
    assert_eq!(status_of(&state, "mac-1"), PlacementNodeStatus::Live);
    assert!(state.nodes["mac-1"].draining, "back from silence, still draining");
    ask(&test, "r1", &["arm64"]).await;
    assert_eq!(answers(&test, "r1").await, [QUEUED]);
    send(&test, PlacementMsg::undrain("mac-1").unwrap()).await;
    let before = held(&test).await;
    let m = send(&test, PlacementMsg::undrain("mac-1").unwrap()).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(held(&test).await, before, "undraining a node that is not draining");
    assert_eq!(answers(&test, "r1").await, [QUEUED, granted(1, "mac-1")]);
}

/// Scenario: An unknown node. `Drain`, `Undrain` and `Gone` of a node the pool does not know, or with a node id out of
/// bounds, are refused for good and change nothing.
#[tokio::test(start_paused = true)]
async fn drain_undrain_and_gone_of_an_unknown_node_are_refused() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let messages = [
        PlacementMsg::drain("mac-9").unwrap(),
        PlacementMsg::undrain("mac-9").unwrap(),
        PlacementMsg::gone("mac-9").unwrap(),
        PlacementMsg::Drain { node: " ".into() },
        PlacementMsg::Undrain { node: "n".repeat(201) },
        PlacementMsg::Gone { node: String::new() },
    ];
    let count = messages.len();
    for message in messages {
        let m = send(&test, message.clone()).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed), "{message:?}");
    }
    let told = failed(&test).await;
    assert_eq!(told.len(), count, "{told:?}");
    assert!(told.iter().all(|(_, cause)| *cause == FailureCause::Refused), "{told:?}");
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version));
    assert!(PlacementMsg::drain("").is_err() && PlacementMsg::undrain("a\0").is_err());
    assert!(PlacementMsg::gone("n".repeat(201)).is_err());
}

/// Scenario: Gone for a live node. Also one whose silence ended but whose check has not run yet.
#[tokio::test(start_paused = true)]
async fn gone_of_a_live_node_is_refused_and_changes_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let m = send(&test, PlacementMsg::gone("mac-1").unwrap()).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed));
    assert_eq!(failed(&test).await, [("Gone".to_owned(), FailureCause::Refused)]);
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version));
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1")]);
}

/// Scenario: A machine that will not come back. Both holders get one `gone` answer, the node is removed, a later release
/// of those grants frees nothing, waiting asks stay, and the node offering again is a new node.
#[tokio::test(start_paused = true)]
async fn gone_of_a_silent_node_frees_its_places_and_tells_each_holder_once() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64", "gpu"], 2).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    ask(&test, "r3", &["arm64"]).await;
    ask(&test, "g1", &["gpu"]).await;
    assert_eq!(holders(&test).await, [holder("r1", 1, "mac-1"), holder("r2", 2, "mac-1"), holder("r3", 3, "mac-2")]);
    send(&test, PlacementMsg::drain("mac-1").unwrap()).await;
    test.advance_time_by(secs(30)).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    test.advance_time_by(secs(30)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    ask(&test, "r4", &["arm64"]).await;
    let m = send(&test, PlacementMsg::gone("mac-1").unwrap()).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1"), gone(1, "mac-1")]);
    assert_eq!(answers(&test, "r2").await, [granted(2, "mac-1"), gone(2, "mac-1")]);
    assert_eq!(answers(&test, "r3").await, [granted(3, "mac-2")], "a holder of another node hears nothing");
    let state = held(&test).await;
    assert!(!state.nodes.contains_key("mac-1"));
    assert_eq!(holders(&test).await, [holder("r3", 3, "mac-2")]);
    assert_eq!(line(&test).await, ["g1", "r4"], "waiting asks stay");
    assert_eq!(done(&test, "TellGone").await, 2);
    for grant in [1, 2] {
        let m = release(&test, &format!("r{grant}"), grant).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    }
    assert_eq!(holders(&test).await, [holder("r3", 3, "mac-2")], "a late release frees nothing");
    assert_eq!(watched(&test).await, ["run/g1", "run/r3", "run/r4"], "the told holders are unwatched");
    offer(&test, "mac-1", &["arm64"], 2).await;
    let entry = &held(&test).await.nodes["mac-1"];
    assert!(!entry.draining && entry.status == PlacementNodeStatus::Live, "a new node: {entry:?}");
    assert_eq!(answers(&test, "r4").await, [QUEUED, granted(4, "mac-1")], "the line is served by the new node");
    assert_eq!(line(&test).await, ["g1"], "no node has gpu now: it still waits");
    assert!(failed(&test).await.is_empty());
}

/// Scenario: One holder's target is gone. It is deleted after the `Gone` commits and before its `TellGone`: only its own
/// answer fails, and the other two holders are told.
#[tokio::test(start_paused = true)]
async fn a_gone_target_does_not_stop_the_other_holders_answers() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 3).await;
    for id in ["r1", "r2", "r3"] {
        ask(&test, id, &["arm64"]).await;
    }
    test.advance_time_by(secs(60)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    let m = test.send(&pool(), PlacementMsg::gone("mac-1").unwrap()).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    test.system().delete_actor(&addr(&run("r2"))).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1"), gone(1, "mac-1")]);
    assert_eq!(answers(&test, "r3").await, [granted(3, "mac-1"), gone(3, "mac-1")]);
    assert_eq!(failed(&test).await, [("TellGone".to_owned(), FailureCause::Commit)]);
    let state = held(&test).await;
    assert!(state.nodes.is_empty() && state.holders.is_empty(), "{state:?}");
}

/// Scenario: A TellGone from someone else. From a client or another actor it is refused for good and changes nothing.
#[tokio::test(start_paused = true)]
async fn a_tell_gone_from_another_sender_is_refused() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let tell = PlacementMsg::TellGone {
        holder: "r1".into(),
        grant: 1,
        node: "mac-1".into(),
        to: addr(&run("r1")),
        message_type: Some("Placed".into()),
        reply_request: None,
    };
    let m = send(&test, tell.clone()).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed));
    test.send(&Forger, ForgerMsg::Forward { message: tell }).await;
    test.run_until_idle().await;
    let refused = ("TellGone".to_owned(), FailureCause::Refused);
    assert_eq!(failed(&test).await, [refused.clone(), refused]);
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version));
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1")]);
}

async fn offer_from(test: &TestActors, node: &str, instance: &str, labels: &[&str], places: u32) -> Message {
    send(test, PlacementMsg::offer(node, instance, labels.iter().copied(), places).unwrap()).await
}

fn conflict(instance: &str, start: Timestamp, after: u64) -> Option<PlacementConflict> {
    Some(PlacementConflict { instance: instance.into(), at: time::add(start, secs(after)).unwrap(), host: None })
}

fn told_conflict(node: &str) -> (String, PlacementNoticeKind) {
    (node.to_owned(), PlacementNoticeKind::Conflict)
}

/// Scenario: Two machines under one id. Three offers of a second instance change no entry field, the turns succeed,
/// and one `conflict` alert goes out; the first machine keeps renewing and its places are granted.
#[tokio::test(start_paused = true)]
async fn a_second_instance_under_a_live_node_changes_nothing_and_alerts_once() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 2).await;
    let first = held(&test).await.nodes["mac-1"].clone();
    for after in [10, 20, 30] {
        test.advance_time_by(secs(10)).await;
        let m = offer_from(&test, "mac-1", "i2", &["x86_64"], 7).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "an accepted turn");
        let entry = held(&test).await.nodes["mac-1"].clone();
        assert_eq!(entry.conflict, conflict("i2", start, after), "the mark follows the last conflicting offer");
        let mut unchanged = entry.clone();
        unchanged.conflict = None;
        assert_eq!(unchanged, first, "no entry field changes");
    }
    assert_eq!(notices(&test).await, [told_conflict("mac-1")], "one alert while the mark lasts");
    test.advance_time_by(secs(5)).await;
    offer(&test, "mac-1", &["arm64"], 3).await;
    let entry = held(&test).await.nodes["mac-1"].clone();
    assert_eq!((entry.places, entry.heard_at), (3, time::add(start, secs(35)).unwrap()), "the first machine renews");
    assert_eq!(entry.conflict, conflict("i2", start, 30), "the mark stays within one silence time");
    ask(&test, "r1", &["arm64"]).await;
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1")]);
    assert_eq!(done(&test, "Alert").await, 1);
    assert!(failed(&test).await.is_empty());
}

/// Scenario: A third instance. It updates the mark, and no new alert goes out.
#[tokio::test(start_paused = true)]
async fn a_third_instance_updates_the_mark_without_an_alert() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 2).await;
    test.advance_time_by(secs(5)).await;
    offer_from(&test, "mac-1", "i2", &["arm64"], 2).await;
    test.advance_time_by(secs(5)).await;
    offer_from(&test, "mac-1", "i3", &["arm64"], 2).await;
    let entry = held(&test).await.nodes["mac-1"].clone();
    assert_eq!((entry.instance.as_str(), entry.conflict), ("i1", conflict("i3", start, 10)));
    assert_eq!(notices(&test).await, [told_conflict("mac-1")]);
}

/// Scenario: A replaced machine. The first machine stops: the node goes silent, which clears the mark, and the second
/// machine's next offer takes over the entry and is told `back`.
#[tokio::test(start_paused = true)]
async fn after_the_first_machine_goes_silent_the_second_takes_over_and_the_mark_clears() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 2).await;
    for _ in 0..3 {
        test.advance_time_by(secs(15)).await;
        offer_from(&test, "mac-1", "i2", &["x86_64"], 1).await;
    }
    test.advance_time_by(secs(15)).await;
    let state = held(&test).await;
    assert_eq!(status_of(&state, "mac-1"), PlacementNodeStatus::Silent, "silent from the first machine's last offer");
    assert_eq!(state.nodes["mac-1"].conflict, None, "going silent clears the mark");
    offer_from(&test, "mac-1", "i2", &["x86_64"], 1).await;
    let entry = held(&test).await.nodes["mac-1"].clone();
    assert_eq!((entry.instance.as_str(), entry.labels.clone(), entry.places), ("i2", vec!["x86_64".into()], 1));
    assert_eq!((entry.status, entry.heard_at), (PlacementNodeStatus::Live, time::add(start, secs(60)).unwrap()));
    assert_eq!(entry.conflict, None);
    let kinds = [PlacementNoticeKind::Conflict, PlacementNoticeKind::Silent, PlacementNoticeKind::Back];
    assert_eq!(notices(&test).await, kinds.map(|kind| ("mac-1".to_owned(), kind)));
    assert!(failed(&test).await.is_empty());
}

/// Scenario: The second machine stops. The first keeps offering; its first offer one silence time after the last
/// conflicting offer clears the mark, and a later offer of the second machine marks the node again with a new alert.
#[tokio::test(start_paused = true)]
async fn after_the_second_machine_stops_for_one_silence_time_the_mark_clears_and_a_later_conflict_alerts_again() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 2).await;
    test.advance_time_by(secs(10)).await;
    offer_from(&test, "mac-1", "i2", &["arm64"], 2).await;
    test.advance_time_by(secs(5)).await;
    for _ in 0..3 {
        offer(&test, "mac-1", &["arm64"], 2).await;
        test.advance_time_by(secs(15)).await;
    }
    offer(&test, "mac-1", &["arm64"], 2).await;
    assert_eq!(held(&test).await.nodes["mac-1"].conflict, conflict("i2", start, 10), "50 s after the conflict: kept");
    test.advance_time_by(secs(10)).await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    let entry = held(&test).await.nodes["mac-1"].clone();
    assert_eq!((entry.status, entry.conflict), (PlacementNodeStatus::Live, None), "60 s after the conflict: cleared");
    test.advance_time_by(secs(5)).await;
    offer_from(&test, "mac-1", "i2", &["arm64"], 2).await;
    assert_eq!(held(&test).await.nodes["mac-1"].conflict, conflict("i2", start, 75));
    assert_eq!(notices(&test).await, [told_conflict("mac-1"), told_conflict("mac-1")], "a new mark, a new alert");
    assert!(failed(&test).await.is_empty());
}

async fn report(test: &TestActors, node: &str, host: &str) -> Message {
    send(test, PlacementMsg::Duplicate { node: node.into(), host: host.into() }).await
}

fn reported(instance: &str, start: Timestamp, after: u64, host: &str) -> Option<PlacementConflict> {
    let at = time::add(start, secs(after)).unwrap();
    Some(PlacementConflict { instance: instance.into(), at, host: Some(host.into()) })
}

/// Scenario: A copied identity folder. Reports mark the node with the other host and its own instance, with one alert;
/// the node keeps its holder and offers but gets no new places, and one silence time after the last report the next
/// turn ends the mark and grants the waiting ask.
#[tokio::test(start_paused = true)]
async fn a_reported_duplicate_alerts_once_gives_no_new_places_and_ends_one_silence_time_after_the_last_report() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 2).await;
    ask(&test, "r1", &["arm64"]).await;
    let m = report(&test, "mac-1", "mac-b").await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(held(&test).await.nodes["mac-1"].conflict, reported("i1", start, 0, "mac-b"));
    ask(&test, "r2", &["arm64"]).await;
    assert_eq!(answers(&test, "r2").await, [QUEUED], "no new places while marked");
    for after in [15, 30] {
        test.advance_time_by(secs(15)).await;
        offer(&test, "mac-1", &["arm64"], 2).await;
        report(&test, "mac-1", "mac-c").await;
        assert_eq!(held(&test).await.nodes["mac-1"].conflict, reported("i1", start, after, "mac-c"), "the last report");
    }
    assert_eq!(notices(&test).await, [told_conflict("mac-1")], "one alert per mark");
    assert_eq!(holders(&test).await, [holder("r1", 1, "mac-1")], "the holder stays");
    for _ in 0..3 {
        test.advance_time_by(secs(15)).await;
        offer(&test, "mac-1", &["arm64"], 2).await;
    }
    assert_eq!(held(&test).await.nodes["mac-1"].conflict, reported("i1", start, 30, "mac-c"), "45 s after: kept");
    assert_eq!(answers(&test, "r2").await, [QUEUED]);
    test.advance_time_by(secs(15)).await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    let entry = held(&test).await.nodes["mac-1"].clone();
    assert_eq!((entry.status, entry.conflict), (PlacementNodeStatus::Live, None), "60 s after the last report");
    assert_eq!(answers(&test, "r2").await, [QUEUED, granted(2, "mac-1")], "places again");
    report(&test, "mac-1", "mac-b").await;
    assert_eq!(notices(&test).await, [told_conflict("mac-1"), told_conflict("mac-1")], "a new mark, a new alert");
    assert!(failed(&test).await.is_empty());
}

/// A report on a node marked by another instance's offer keeps that instance and adds the host without a new alert;
/// such a mark ends as an offer's mark does, from the later of the two. An offer of another instance on a reported node
/// keeps the host.
#[tokio::test(start_paused = true)]
async fn a_report_and_a_conflicting_offer_share_one_mark() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 2).await;
    offer_from(&test, "mac-1", "i2", &["arm64"], 2).await;
    test.advance_time_by(secs(10)).await;
    report(&test, "mac-1", "mac-b").await;
    assert_eq!(held(&test).await.nodes["mac-1"].conflict, reported("i2", start, 10, "mac-b"));
    test.advance_time_by(secs(10)).await;
    offer_from(&test, "mac-1", "i3", &["arm64"], 2).await;
    assert_eq!(held(&test).await.nodes["mac-1"].conflict, reported("i3", start, 20, "mac-b"), "the host is kept");
    assert_eq!(notices(&test).await, [told_conflict("mac-1")]);
    test.advance_time_by(secs(50)).await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    assert_eq!(held(&test).await.nodes["mac-1"].conflict, None, "60 s after the last conflict, at an offer");

    // A mark set only by reports on another node.
    offer(&test, "mac-2", &["arm64"], 1).await;
    report(&test, "mac-2", "mac-x").await;
    test.advance_time_by(secs(5)).await;
    offer_from(&test, "mac-2", "i2", &["arm64"], 1).await;
    let at = test.now();
    let conflict = held(&test).await.nodes["mac-2"].conflict.clone();
    assert_eq!(conflict, Some(PlacementConflict { instance: "i2".into(), at, host: Some("mac-x".into()) }));
    assert!(failed(&test).await.is_empty());
}

/// A report of a silent node changes nothing; one of an unknown node, or out of bounds, is refused for good.
#[tokio::test(start_paused = true)]
async fn a_report_of_a_silent_node_changes_nothing_and_of_an_unknown_node_is_refused() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    test.advance_time_by(secs(60)).await;
    let before = held(&test).await;
    assert_eq!(status_of(&before, "mac-1"), PlacementNodeStatus::Silent);
    let m = report(&test, "mac-1", "mac-b").await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(held(&test).await, before);
    for (node, host) in [("mac-9", "mac-b"), ("mac-1", " "), (" ", "mac-b")] {
        let m = report(&test, node, host).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed), "{node:?} {host:?}");
    }
    assert_eq!(held(&test).await, before);
    assert_eq!(notices(&test).await, [("mac-1".to_owned(), PlacementNoticeKind::Silent)]);
}

/// `POST /actors/cicada.placement/runners/messages` on `api` with the type and payload that
/// `cicada send cicada.placement/runners --type {message_type} --payload '{payload}'` sends, then runs what is due: the
/// status of the answer.
async fn send_over_http(test: &TestActors, api: &axum::Router, message_type: &str, payload: Value) -> u16 {
    use tower::ServiceExt;
    let request = axum::http::Request::post("/actors/cicada.placement/runners/messages")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(json!({ "type": message_type, "payload": payload }).to_string()))
        .unwrap();
    let status = api.clone().oneshot(request).await.unwrap().status().as_u16();
    test.run_until_idle().await;
    status
}

/// `GET /actors/cicada.placement/runners` on `api`, which `cicada describe actor cicada.placement/runners -o json`
/// prints: the pool's state.
async fn state_over_http(api: &axum::Router) -> Value {
    use tower::ServiceExt;
    let request = axum::http::Request::get("/actors/cicada.placement/runners").body(axum::body::Body::empty()).unwrap();
    let response = api.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice::<Value>(&body).unwrap()["state"].clone()
}

/// The holders in a state read over HTTP, as holder, grant and node.
fn holders_in(state: &Value) -> Vec<(String, u64, String)> {
    let holders = state["holders"].as_array().unwrap();
    holders
        .iter()
        .map(|h| holder(h["holder"].as_str().unwrap(), h["grant"].as_u64().unwrap(), h["node"].as_str().unwrap()))
        .collect()
}

/// The operator's recipes: the documented `cicada send` payloads of `Drain`, `Undrain`, `Gone` and `Release`, posted to
/// the send route the command uses, act on the pool, and its state read over HTTP shows the nodes, holders and line.
#[tokio::test(start_paused = true)]
async fn the_documented_cicada_send_payloads_drain_undrain_release_and_declare_gone() {
    let test = node().await;
    let api = cicada_axum::actor_api(test.system().clone());
    offer(&test, "mac-1", &["arm64"], 2).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;

    assert_eq!(send_over_http(&test, &api, "Drain", json!({"node": "mac-1"})).await, 202);
    let state = state_over_http(&api).await;
    assert_eq!(state["nodes"]["mac-1"]["draining"], json!(true));
    ask(&test, "r3", &["arm64"]).await;
    ask(&test, "r4", &["arm64"]).await;
    assert_eq!(answers(&test, "r4").await, [QUEUED], "mac-2 is full and mac-1 drains");

    assert_eq!(send_over_http(&test, &api, "Release", json!({"holder": "r1", "grant": 1})).await, 202);
    let state = state_over_http(&api).await;
    assert_eq!(holders_in(&state), [holder("r2", 2, "mac-1"), holder("r3", 3, "mac-2")]);
    assert_eq!(state["waiting"][0]["holder"], json!("r4"), "a freed place on a draining node grants nothing");

    assert_eq!(send_over_http(&test, &api, "Undrain", json!({"node": "mac-1"})).await, 202);
    let state = state_over_http(&api).await;
    assert_eq!(state["nodes"]["mac-1"]["draining"], json!(false));
    assert_eq!(state["waiting"], json!([]));
    assert_eq!(answers(&test, "r4").await, [QUEUED, granted(4, "mac-1")]);

    test.advance_time_by(secs(30)).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    test.advance_time_by(secs(30)).await;
    assert_eq!(state_over_http(&api).await["nodes"]["mac-1"]["status"], json!("silent"));
    assert_eq!(send_over_http(&test, &api, "Gone", json!({"node": "mac-1"})).await, 202);
    let state = state_over_http(&api).await;
    assert!(state["nodes"].get("mac-1").is_none(), "{state}");
    assert_eq!(holders_in(&state), [holder("r3", 3, "mac-2")]);
    assert_eq!(answers(&test, "r2").await, [granted(2, "mac-1"), gone(2, "mac-1")]);
    assert_eq!(answers(&test, "r4").await, [QUEUED, granted(4, "mac-1"), gone(4, "mac-1")]);
    assert!(failed(&test).await.is_empty());
}

/// Sends an offer of `places` places with `arm64` from instance `i1` of `node`, with the resource key `key`.
async fn keyed(test: &TestActors, node: &str, key: &str, places: u32) -> Message {
    let offer = PlacementMsg::Offer {
        node: node.into(),
        instance: "i1".into(),
        labels: vec!["arm64".into()],
        places,
        resource: Some(key.into()),
    };
    send(test, offer).await
}

/// The pool's contests, as key, node and seconds after `start`.
async fn contests(test: &TestActors, start: Timestamp) -> Vec<(String, String, u64)> {
    let contested = held(test).await.contested;
    contested.into_iter().map(|c| (c.resource, c.node, time::between(start, c.at).as_secs())).collect()
}

/// Scenario: A new node offering a held daemon. Three offers change nothing for it, one `conflict` alert goes out, and
/// the contest follows its last offer.
#[tokio::test(start_paused = true)]
async fn a_new_node_offering_a_held_key_is_not_added_and_alerted_once() {
    let test = node().await;
    let start = test.now();
    keyed(&test, "mac-1", "daemon-1", 2).await;
    for after in [10, 20, 30] {
        test.advance_time_by(secs(10)).await;
        let m = keyed(&test, "mac-2", "daemon-1", 4).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "an accepted turn");
        assert_eq!(contests(&test, start).await, [("daemon-1".into(), "mac-2".into(), after)]);
    }
    let state = held(&test).await;
    assert_eq!(state.nodes.keys().collect::<Vec<_>>(), ["mac-1"], "not added");
    assert_eq!(state.nodes["mac-1"].resource.as_deref(), Some("daemon-1"));
    assert_eq!(notices(&test).await, [told_conflict("mac-2")], "one alert, about the offering node");
    for holder in ["r1", "r2", "r3"] {
        ask(&test, holder, &["arm64"]).await;
    }
    assert_eq!(holders(&test).await, [holder("r1", 1, "mac-1"), holder("r2", 2, "mac-1")], "the daemon counts once");
    assert!(failed(&test).await.is_empty());
}

/// Scenario: A known node offering a held daemon. Its offers change nothing, it goes silent, its offer within one
/// silence time of the last one changes nothing again, and only one `conflict` alert goes out.
#[tokio::test(start_paused = true)]
async fn a_known_node_offering_a_held_key_is_ignored_and_alerted_once_even_after_it_goes_silent() {
    let test = node().await;
    let start = test.now();
    keyed(&test, "mac-1", "daemon-1", 2).await;
    offer(&test, "mac-2", &["arm64"], 3).await;
    let entry = held(&test).await.nodes["mac-2"].clone();
    for _ in 0..3 {
        test.advance_time_by(secs(15)).await;
        keyed(&test, "mac-1", "daemon-1", 2).await;
        keyed(&test, "mac-2", "daemon-1", 4).await;
        assert_eq!(held(&test).await.nodes["mac-2"], entry, "it keeps its last entry");
    }
    test.advance_time_by(secs(15)).await;
    keyed(&test, "mac-1", "daemon-1", 2).await;
    assert_eq!(status_of(&held(&test).await, "mac-2"), PlacementNodeStatus::Silent, "silent from its last own offer");
    test.advance_time_by(secs(10)).await;
    keyed(&test, "mac-2", "daemon-1", 4).await;
    let state = held(&test).await;
    assert_eq!(status_of(&state, "mac-2"), PlacementNodeStatus::Silent, "a held key does not bring it back");
    assert_eq!(contests(&test, start).await, [("daemon-1".into(), "mac-2".into(), 70)]);
    let kinds = [PlacementNoticeKind::Conflict, PlacementNoticeKind::Silent];
    assert_eq!(notices(&test).await, kinds.map(|kind| ("mac-2".to_owned(), kind)), "one conflict alert, no back");
    assert!(failed(&test).await.is_empty());
}

/// The contest ends one silence time after the last conflicting offer, at the check, also when no node is live by then;
/// a later conflicting offer is recorded and alerted again.
#[tokio::test(start_paused = true)]
async fn a_contest_ends_one_silence_time_after_its_last_offer_and_a_later_one_alerts_again() {
    let test = node().await;
    let start = test.now();
    keyed(&test, "mac-1", "daemon-1", 2).await;
    test.advance_time_by(secs(30)).await;
    keyed(&test, "mac-2", "daemon-1", 4).await;
    assert_eq!(checks(&test, start).await, [secs(60)], "the holder's silence comes first");
    test.advance_time_by(secs(30)).await;
    let state = held(&test).await;
    assert_eq!(status_of(&state, "mac-1"), PlacementNodeStatus::Silent);
    assert_eq!(contests(&test, start).await, [("daemon-1".into(), "mac-2".into(), 30)], "kept: no node is live");
    assert_eq!((state.armed, checks(&test, start).await), (time::add(start, secs(90)).ok(), vec![secs(90)]));
    test.advance_time_by(secs(30)).await;
    let state = held(&test).await;
    assert!(state.contested.is_empty(), "removed one silence time after its last offer");
    assert_eq!((state.armed, state.armed_id), (None, None), "nothing left to check");

    keyed(&test, "mac-1", "daemon-1", 2).await;
    keyed(&test, "mac-2", "daemon-1", 4).await;
    assert_eq!(contests(&test, start).await, [("daemon-1".into(), "mac-2".into(), 90)]);
    let told = [told_conflict("mac-2"), ("mac-1".into(), PlacementNoticeKind::Silent)];
    let back = [("mac-1".into(), PlacementNoticeKind::Back), told_conflict("mac-2")];
    assert_eq!(notices(&test).await, [&told[..], &back[..]].concat(), "the later contest is told again");
    assert!(failed(&test).await.is_empty());
}

/// Scenario: The holder stops. The first node goes silent and the second keeps offering the key: its next offer takes
/// the key, and its places count.
#[tokio::test(start_paused = true)]
async fn the_second_node_takes_the_key_after_the_holder_goes_silent() {
    let test = node().await;
    keyed(&test, "mac-1", "daemon-1", 2).await;
    for _ in 0..4 {
        test.advance_time_by(secs(15)).await;
        keyed(&test, "mac-2", "daemon-1", 4).await;
    }
    let state = held(&test).await;
    assert_eq!(status_of(&state, "mac-1"), PlacementNodeStatus::Silent);
    let entry = &state.nodes["mac-2"];
    assert_eq!(
        (entry.status, entry.places, entry.resource.as_deref()),
        (PlacementNodeStatus::Live, 4, Some("daemon-1"))
    );
    ask(&test, "r1", &["arm64"]).await;
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-2")]);
    test.advance_time_by(secs(15)).await;
    keyed(&test, "mac-1", "daemon-1", 2).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent, "now the first is contested");
    assert!(failed(&test).await.is_empty());
}

/// Offers without a key, and a key on one node only, are not checked: every node counts.
#[tokio::test(start_paused = true)]
async fn offers_without_a_key_are_unaffected() {
    let test = node().await;
    keyed(&test, "mac-1", "daemon-1", 1).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    offer(&test, "mac-3", &["arm64"], 1).await;
    keyed(&test, "mac-4", "daemon-2", 1).await;
    keyed(&test, "mac-1", "daemon-1", 1).await;
    let state = held(&test).await;
    assert!(state.contested.is_empty());
    assert!(state.nodes.values().all(|n| n.status == PlacementNodeStatus::Live) && state.nodes.len() == 4);
    for holder in ["r1", "r2", "r3", "r4"] {
        ask(&test, holder, &["arm64"]).await;
    }
    assert_eq!(holders(&test).await.len(), 4);
    assert!(notices(&test).await.is_empty());
}

/// A new contest in a pool that lists `maxNodes` contests is refused for good, and a known one still renews.
#[tokio::test(start_paused = true)]
async fn a_contest_past_max_nodes_is_refused() {
    let test = node_with(60, 2).await;
    let start = test.now();
    keyed(&test, "mac-1", "daemon-1", 1).await;
    keyed(&test, "mac-2", "daemon-1", 1).await;
    keyed(&test, "mac-3", "daemon-1", 1).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let m = keyed(&test, "mac-4", "daemon-1", 1).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed));
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version), "nothing recorded");
    test.advance_time_by(secs(5)).await;
    keyed(&test, "mac-3", "daemon-1", 1).await;
    let renewed = [("daemon-1".into(), "mac-2".into(), 0), ("daemon-1".into(), "mac-3".into(), 5)];
    assert_eq!(contests(&test, start).await, renewed);
    assert_eq!(failed(&test).await, [("Offer".to_owned(), FailureCause::Refused)]);
}

/// The pool's `full` mark, as node and seconds after `start`.
async fn full_mark(test: &TestActors, start: Timestamp) -> Option<(String, u64)> {
    held(test).await.full.map(|f| (f.node, time::between(start, f.at).as_secs()))
}

fn told_full(node: &str) -> (String, PlacementNoticeKind) {
    (node.to_owned(), PlacementNoticeKind::Full)
}

/// Scenario: A new node offers to a full pool. Three offers of a second node commit, add nothing and send one `full`
/// alert; a third node within the silence time moves the mark and sends nothing.
#[tokio::test(start_paused = true)]
async fn a_new_node_offering_to_a_full_pool_is_ignored_and_alerted_once() {
    let test = node_with(60, 1).await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 1).await;
    let entry = held(&test).await.nodes["mac-1"].clone();
    for after in [10, 20, 30] {
        test.advance_time_by(secs(10)).await;
        let m = offer(&test, "mac-2", &["arm64"], 4).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "an accepted turn");
        assert_eq!(full_mark(&test, start).await, Some(("mac-2".into(), after)));
    }
    test.advance_time_by(secs(5)).await;
    offer(&test, "mac-3", &["arm64"], 4).await;
    assert_eq!(full_mark(&test, start).await, Some(("mac-3".into(), 35)), "moved to the last ignored node");
    let state = held(&test).await;
    assert_eq!(state.nodes.keys().collect::<Vec<_>>(), ["mac-1"], "not added");
    assert_eq!(state.nodes["mac-1"], entry, "no entry changes");
    assert_eq!(notices(&test).await, [told_full("mac-2")], "one alert, about the first ignored node");
    assert!(failed(&test).await.is_empty());
}

/// Scenario: A known node in a full pool. Its offer renews its entry as before, also while the pool is marked full.
#[tokio::test(start_paused = true)]
async fn a_known_node_in_a_full_pool_offers_as_before() {
    let test = node_with(60, 1).await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 1).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    test.advance_time_by(secs(10)).await;
    let m = offer(&test, "mac-1", &["arm64", "docker"], 3).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    let entry = &held(&test).await.nodes["mac-1"];
    assert_eq!((entry.places, entry.heard_at, entry.labels.len()), (3, time::add(start, secs(10)).unwrap(), 2));
    assert_eq!(full_mark(&test, start).await, Some(("mac-2".into(), 0)), "a known node leaves the mark");
    assert_eq!(notices(&test).await, [told_full("mac-2")]);
}

/// Scenario: The full period ends. The mark ends one silence time after the last ignored offer, at the check, and the
/// next ignored offer is told again.
#[tokio::test(start_paused = true)]
async fn the_full_mark_ends_one_silence_time_after_the_last_ignored_offer_and_a_later_one_alerts_again() {
    let test = node_with(60, 1).await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 1).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    test.advance_time_by(secs(30)).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    test.advance_time_by(secs(30)).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    assert_eq!(full_mark(&test, start).await, Some(("mac-2".into(), 30)), "kept until its end");
    assert_eq!(checks(&test, start).await, [secs(90)], "the mark's end and mac-1's");
    test.advance_time_by(secs(30)).await;
    assert_eq!(full_mark(&test, start).await, None, "removed one silence time after the last ignored offer");
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Live);
    offer(&test, "mac-2", &["arm64"], 1).await;
    assert_eq!(full_mark(&test, start).await, Some(("mac-2".into(), 90)));
    assert_eq!(notices(&test).await, [told_full("mac-2"), told_full("mac-2")], "the next full period is told again");
    assert!(failed(&test).await.is_empty());
}

/// Scenario: The pool fills again. A larger `maxNodes` admits the ignored node at its next offer, which ends the mark;
/// the pool full again within the silence time is told again.
#[tokio::test(start_paused = true)]
async fn a_larger_node_limit_admits_the_next_new_node_ends_the_mark_and_a_pool_full_again_alerts_again() {
    let test = node_with(60, 1).await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 1).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    send(&test, configure(None, Some(2), None, None)).await;
    assert_eq!(full_mark(&test, start).await, Some(("mac-2".into(), 0)), "a Configure keeps the mark");
    test.advance_time_by(secs(10)).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    let state = held(&test).await;
    assert_eq!((state.nodes.len(), state.full), (2, None), "added, and the mark ends");
    test.advance_time_by(secs(10)).await;
    offer(&test, "mac-3", &["arm64"], 1).await;
    assert_eq!(full_mark(&test, start).await, Some(("mac-3".into(), 20)));
    assert_eq!(notices(&test).await, [told_full("mac-2"), told_full("mac-3")]);
    assert!(failed(&test).await.is_empty());
}

/// Scenario: A held key in a full pool. A new node offering a key another live node holds is a contest with its
/// `conflict` alert, not a `full` one; its offer without the key meets the full check.
#[tokio::test(start_paused = true)]
async fn a_new_node_offering_a_held_key_to_a_full_pool_is_a_contest() {
    let test = node_with(60, 1).await;
    let start = test.now();
    keyed(&test, "mac-1", "daemon-1", 1).await;
    let m = keyed(&test, "mac-2", "daemon-1", 1).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done));
    assert_eq!(contests(&test, start).await, [("daemon-1".into(), "mac-2".into(), 0)]);
    assert_eq!(full_mark(&test, start).await, None);
    assert_eq!(notices(&test).await, [told_conflict("mac-2")]);
    offer(&test, "mac-2", &["arm64"], 1).await;
    assert_eq!(full_mark(&test, start).await, Some(("mac-2".into(), 0)));
    assert_eq!(notices(&test).await, [told_conflict("mac-2"), told_full("mac-2")]);
}

/// A full pool whose nodes are all silent has no check armed: an ignored offer arms one at the mark's end, and that
/// check ends the mark and clears `armed`. A `Gone` frees a slot, and the next offer adds the node and ends the mark.
#[tokio::test(start_paused = true)]
async fn a_full_pool_whose_nodes_are_silent_arms_the_check_on_an_ignored_offer_and_the_check_ends_the_mark() {
    let test = node_with(60, 1).await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 1).await;
    test.advance_time_by(secs(60)).await;
    let state = held(&test).await;
    assert_eq!((status_of(&state, "mac-1"), state.armed), (PlacementNodeStatus::Silent, None));
    test.advance_time_by(secs(10)).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    assert_eq!(held(&test).await.armed, time::add(start, secs(130)).ok(), "armed at the mark's end");
    assert_eq!(checks(&test, start).await, [secs(130)]);
    test.advance_time_by(secs(60)).await;
    let state = held(&test).await;
    assert_eq!((state.full, state.armed, state.armed_id), (None, None, None), "nothing left to check");
    assert!(checks(&test, start).await.is_empty());

    offer(&test, "mac-2", &["arm64"], 1).await;
    send(&test, PlacementMsg::gone("mac-1").unwrap()).await;
    assert_eq!(full_mark(&test, start).await, Some(("mac-2".into(), 130)), "a Gone keeps the mark");
    offer(&test, "mac-2", &["arm64"], 1).await;
    let state = held(&test).await;
    assert_eq!(state.nodes.keys().collect::<Vec<_>>(), ["mac-2"]);
    assert_eq!(state.full, None, "the offer that adds the node ends the mark");
    let silent = ("mac-1".to_owned(), PlacementNoticeKind::Silent);
    assert_eq!(notices(&test).await, [silent, told_full("mac-2"), told_full("mac-2")]);
    assert!(failed(&test).await.is_empty());
}

/// A `Configure` that sets the given fields.
fn configure(
    silence: Option<u64>,
    max_nodes: Option<u32>,
    max_waiting: Option<u32>,
    max_holders: Option<u32>,
) -> PlacementMsg {
    PlacementMsg::Configure { silence: silence.map(secs), max_nodes, max_waiting, max_holders }
}

/// The settings of the pool: silence, node limit, line limit and holder limit.
async fn settings(test: &TestActors) -> (Duration, u32, u32, u32) {
    let state = held(test).await;
    (state.silence, state.max_nodes, state.max_waiting, state.max_holders)
}

/// Each field alone replaces its value and keeps the others; together they replace all four.
#[tokio::test(start_paused = true)]
async fn a_configure_replaces_the_settings_it_names_and_keeps_the_others() {
    let test = node_limits(60, 10, 10, 10).await;
    for (message, after) in [
        (configure(Some(120), None, None, None), (secs(120), 10, 10, 10)),
        (configure(None, Some(5), None, None), (secs(120), 5, 10, 10)),
        (configure(None, None, Some(0), None), (secs(120), 5, 0, 10)),
        (configure(None, None, None, Some(1000)), (secs(120), 5, 0, 1000)),
        (configure(Some(1), Some(1000), Some(1000), Some(1)), (secs(1), 1000, 1000, 1)),
    ] {
        let m = send(&test, message.clone()).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "{message:?}");
        assert_eq!(settings(&test).await, after, "{message:?}");
    }
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    send(&test, configure(Some(1), None, None, Some(1))).await;
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version), "equal values write nothing");
    assert!(failed(&test).await.is_empty());
}

/// Scenario: A message without a setting. An empty `Configure` and each value out of bounds are refused for good and
/// change nothing.
#[tokio::test(start_paused = true)]
async fn a_configure_without_a_setting_or_out_of_bounds_is_refused_and_changes_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    let (before, version, pending) = (held(&test).await, test.version(&pool()).await, test.pending(&pool()).await);
    let invalid = [
        configure(None, None, None, None),
        configure(Some(0), None, None, None),
        PlacementMsg::Configure {
            silence: Some(Duration::from_millis(999)),
            max_nodes: None,
            max_waiting: None,
            max_holders: None,
        },
        configure(Some(24 * 3600 + 1), None, None, None),
        configure(None, Some(0), None, None),
        configure(None, Some(1001), None, None),
        configure(None, None, Some(1001), None),
        configure(None, None, None, Some(0)),
        configure(None, None, None, Some(1001)),
        configure(Some(30), None, None, Some(0)),
    ];
    let count = invalid.len();
    for message in invalid {
        let m = send(&test, message.clone()).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed), "{message:?}");
    }
    assert_eq!(failed(&test).await, vec![("Configure".to_owned(), FailureCause::Refused); count]);
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version), "nothing recorded");
    assert_eq!(test.pending(&pool()).await, pending, "no check armed or cancelled");
}

/// Scenario: A lower holder limit. Three holders stay under a limit of 2; an ask a node has room for is queued and
/// granted only once two holders released.
#[tokio::test(start_paused = true)]
async fn a_lower_holder_limit_keeps_the_holders_and_queues_new_asks_until_under_it() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 10).await;
    for holder in ["r1", "r2", "r3"] {
        ask(&test, holder, &["arm64"]).await;
    }
    send(&test, configure(None, None, None, Some(2))).await;
    assert_eq!(holders(&test).await, [holder("r1", 1, "mac-1"), holder("r2", 2, "mac-1"), holder("r3", 3, "mac-1")]);
    ask(&test, "r4", &["arm64"]).await;
    assert_eq!((answers(&test, "r4").await, line(&test).await), (vec![QUEUED], vec!["r4".to_owned()]));
    release(&test, "r1", 1).await;
    assert_eq!(line(&test).await, ["r4"], "two hold, the limit is 2");
    release(&test, "r2", 2).await;
    assert_eq!(answers(&test, "r4").await, [QUEUED, granted(4, "mac-1")], "one holds: room under the limit");
    assert_eq!(holders(&test).await, [holder("r3", 3, "mac-1"), holder("r4", 4, "mac-1")]);
    assert!(failed(&test).await.is_empty());
}

/// Scenario: A higher holder limit. The waiting ask is granted in the turn of the `Configure`.
#[tokio::test(start_paused = true)]
async fn a_higher_holder_limit_grants_the_waiting_asks_in_the_same_turn() {
    let test = node_limits(60, 10, 10, 1).await;
    offer(&test, "mac-1", &["arm64"], 3).await;
    ask(&test, "r1", &["arm64"]).await;
    ask(&test, "r2", &["arm64"]).await;
    assert_eq!(line(&test).await, ["r2"]);
    test.send(&pool(), configure(None, None, None, Some(2))).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    assert_eq!(holders(&test).await, [holder("r1", 1, "mac-1"), holder("r2", 2, "mac-1")], "in the Configure's commit");
    assert!(line(&test).await.is_empty());
    test.run_until_idle().await;
    assert_eq!(answers(&test, "r2").await, [QUEUED, granted(2, "mac-1")]);
}

/// A lower node limit keeps the known nodes, which renew, and refuses a new one until a higher limit admits it at its
/// next offer; a lower line limit keeps the waiting asks and refuses new ones that must wait.
#[tokio::test(start_paused = true)]
async fn a_lower_node_or_line_limit_keeps_what_is_there_and_refuses_new_ones() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    for holder in ["r1", "r2", "r3", "r4"] {
        ask(&test, holder, &["arm64"]).await;
    }
    send(&test, configure(None, Some(1), Some(1), None)).await;
    let state = held(&test).await;
    assert_eq!(state.nodes.keys().collect::<Vec<_>>(), ["mac-1", "mac-2"]);
    assert_eq!(line(&test).await, ["r3", "r4"]);
    let m = offer(&test, "mac-2", &["arm64"], 1).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "a known node renews");
    let m = offer(&test, "mac-3", &["arm64"], 1).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "ignored, not refused");
    assert!(!held(&test).await.nodes.contains_key("mac-3"), "two known, the limit is 1");
    assert_eq!(notices(&test).await, [told_full("mac-3")]);
    ask(&test, "r5", &["arm64"]).await;
    assert_eq!(reasons(&test, "r5").await, [PlacementRefusal::LineFull], "two wait, the limit is 1");
    send(&test, configure(None, Some(3), None, None)).await;
    let m = offer(&test, "mac-3", &["arm64"], 1).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Done), "admitted at its next offer");
    assert_eq!(held(&test).await.full, None, "the offer that adds a node ends the mark");
    assert_eq!(answers(&test, "r3").await, [QUEUED, granted(3, "mac-3")]);
    assert!(failed(&test).await.is_empty());
}

/// Scenario: A shorter silence. A node last heard 50 seconds ago under a silence of 60 is marked silent in the turn
/// after a silence of 30, with a `silent` alert; a node heard 10 seconds ago gets a check at its new end.
#[tokio::test(start_paused = true)]
async fn a_shorter_silence_marks_a_quiet_node_silent_in_the_next_turn() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 1).await;
    test.advance_time_by(secs(40)).await;
    offer(&test, "mac-2", &["arm64"], 1).await;
    test.advance_time_by(secs(10)).await;
    let before = armed_check(&test).await;
    test.send(&pool(), configure(Some(30), None, None, None)).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    let state = held(&test).await;
    assert_eq!(status_of(&state, "mac-1"), PlacementNodeStatus::Live, "marked in the next turn, not in this one");
    assert_eq!(state.armed, time::add(start, secs(30)).ok(), "the new earliest end, passed");
    assert_eq!(status(&test, &before).await, Some(OutcomeStatus::Cancelled));
    test.run_until_idle().await;
    let state = held(&test).await;
    assert_eq!(
        (status_of(&state, "mac-1"), status_of(&state, "mac-2")),
        (PlacementNodeStatus::Silent, PlacementNodeStatus::Live)
    );
    assert_eq!(notices(&test).await, [("mac-1".to_owned(), PlacementNoticeKind::Silent)]);
    assert_eq!(checks(&test, start).await, [secs(70)], "mac-2's end under the new silence");
    test.advance_time_by(secs(20)).await;
    assert_eq!(status_of(&held(&test).await, "mac-2"), PlacementNodeStatus::Silent);
}

/// A longer silence moves the armed check later; an equal one, or one without a check armed, arms nothing.
#[tokio::test(start_paused = true)]
async fn a_longer_silence_moves_the_armed_check_later_and_an_equal_one_arms_nothing() {
    let test = node().await;
    let start = test.now();
    send(&test, configure(Some(30), None, None, None)).await;
    assert!(checks(&test, start).await.is_empty() && held(&test).await.armed.is_none(), "no node: nothing armed");
    send(&test, configure(Some(60), None, None, None)).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    test.advance_time_by(secs(10)).await;
    let first = armed_check(&test).await;
    send(&test, configure(Some(60), None, None, Some(5))).await;
    assert_eq!(armed_check(&test).await.id, first.id, "an equal silence re-arms nothing");
    send(&test, configure(Some(120), None, None, None)).await;
    assert_eq!(status(&test, &first).await, Some(OutcomeStatus::Cancelled));
    assert_eq!(checks(&test, start).await, [secs(120)]);
    assert_eq!(held(&test).await.armed, time::add(start, secs(120)).ok());
    test.advance_time_by(secs(100)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Live, "heard 110 s ago");
    test.advance_time_by(secs(10)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    assert_eq!(notices(&test).await, [("mac-1".to_owned(), PlacementNoticeKind::Silent)]);
}

/// The documented `cicada send` recipe of `Configure`, posted to the send route the command uses; a misspelled field
/// next to a valid one is ignored, and one alone is refused.
#[tokio::test(start_paused = true)]
async fn the_documented_cicada_send_payload_configures_the_pool() {
    let test = node().await;
    let api = cicada_axum::actor_api(test.system().clone());
    assert_eq!(send_over_http(&test, &api, "Configure", json!({"maxHolders": 8, "silence": "PT2M"})).await, 202);
    let state = state_over_http(&api).await;
    assert_eq!((state["maxHolders"].clone(), state["silence"].clone()), (json!(8), json!("PT2M")));
    assert_eq!((state["maxNodes"].clone(), state["maxWaiting"].clone()), (json!(10), json!(10)));
    assert_eq!(send_over_http(&test, &api, "Configure", json!({"maxHolders": 4, "maxWaitng": 0})).await, 202);
    let state = state_over_http(&api).await;
    assert_eq!(
        (state["maxHolders"].clone(), state["maxWaiting"].clone()),
        (json!(4), json!(10)),
        "the typo is ignored"
    );
    assert!(failed(&test).await.is_empty());
    send_over_http(&test, &api, "Configure", json!({"maxWaitng": 0})).await;
    assert_eq!(failed(&test).await, [("Configure".to_owned(), FailureCause::Refused)]);
    assert_eq!(state_over_http(&api).await, state);
}

// A placement answer carries the headers of its ask.

/// A node like [`node`] that copies `work-id`, with `mac-1` offering `places` places.
async fn copying_node(places: u32) -> TestActors {
    let test = TestActors::builder()
        .start_at("2026-01-01T00:00:00Z".parse().unwrap())
        .with(|node| {
            node.host(PlacementActor)
                .host(OpsActor)
                .host(ForgerActor)
                .host(WitnessActor)
                .host(RunActor)
                .host(FlowActor::new(Seeker))
                .observe(CopyHeaders::new(["work-id"]).unwrap())
        })
        .build()
        .await
        .unwrap();
    test.create(&ops(), &Notices::default()).await;
    test.create(&Forger, &NoState {}).await;
    witness(&test, "cicada.placement").await;
    test.create(&pool(), &PlacementState::new(secs(60), 10, 10, 10).unwrap()).await;
    offer(&test, "mac-1", &["arm64"], places).await;
    test
}

/// `holder` asks for `arm64` with the correlation id `{work}-ask` and `work-id={work}`.
async fn ask_as(test: &TestActors, holder: &str, work: &str) {
    test.create(&run(holder), &Answers::default()).await;
    let ask = PlacementMsg::ask(holder, ["arm64"], &run(holder), "Placed").unwrap();
    test.send_with(&pool(), ask, SendOptions::new().correlation_id(format!("{work}-ask")).header("work-id", work))
        .await;
    test.run_until_idle().await;
}

/// The message type, correlation id and `work-id` of each answer pending for `run/{holder}`.
async fn pending_answers(test: &TestActors, holder: &str) -> Vec<(String, Option<String>, Option<String>)> {
    let pending = test.pending(&run(holder)).await;
    pending.into_iter().map(|m| (m.message_type, m.correlation_id, m.headers.get("work-id").cloned())).collect()
}

fn tagged(work: &str) -> (String, Option<String>, Option<String>) {
    ("Placed".to_owned(), Some(format!("{work}-ask")), Some(work.to_owned()))
}

/// Scenario: A grant sent after another holder's release.
#[tokio::test(start_paused = true)]
async fn a_grant_sent_after_another_holders_release_carries_the_headers_of_its_ask() {
    let test = copying_node(1).await;
    ask_as(&test, "r1", "a").await;
    ask_as(&test, "r2", "b").await;
    assert_eq!(line(&test).await, ["r2"]);
    test.system().pause_mailbox(&addr(&run("r2"))).await.unwrap();
    let release = PlacementMsg::release("r1", 1).unwrap();
    test.send_with(&pool(), release, SendOptions::new().correlation_id("a-release").header("work-id", "a")).await;
    test.run_until_idle().await;
    assert_eq!(pending_answers(&test, "r2").await, [tagged("b")]);
    let held = held(&test).await;
    let r2 = &held.holders[0];
    assert_eq!(
        (r2.headers.get("work-id").map(String::as_str), r2.correlation_id.as_deref()),
        (Some("b"), Some("b-ask"))
    );
}

/// Scenario: Gone from an operator. The holders are removed in the `Gone` commit, before their `TellGone` runs, and
/// each still hears with its own headers.
#[tokio::test(start_paused = true)]
async fn gone_from_an_operator_reaches_each_holder_with_its_own_headers() {
    let test = copying_node(2).await;
    ask_as(&test, "x", "x").await;
    ask_as(&test, "y", "y").await;
    test.advance_time_by(secs(60)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    for holder in ["x", "y"] {
        test.system().pause_mailbox(&addr(&run(holder))).await.unwrap();
    }
    let gone = PlacementMsg::gone("mac-1").unwrap();
    test.send_with(&pool(), gone, SendOptions::new().correlation_id("op").header("work-id", "operator")).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    assert!(held(&test).await.holders.is_empty(), "removed before the TellGone runs");
    let tell_gone = test.pending(&pool()).await;
    let tell_gone: Vec<_> = tell_gone.iter().filter(|m| m.message_type == "TellGone").collect();
    let work: Vec<_> = tell_gone.iter().map(|m| m.headers.get("work-id").cloned()).collect();
    assert_eq!(work, [Some("x".to_owned()), Some("y".to_owned())], "on the pool's own step messages");
    test.run_until_idle().await;
    for holder in ["x", "y"] {
        assert_eq!(pending_answers(&test, holder).await, [tagged(holder)], "{holder}");
    }
}

/// An ask stored without headers, from before the change: its grant carries the headers of the turn that sends it.
#[tokio::test(start_paused = true)]
async fn an_ask_stored_without_headers_gets_the_headers_of_the_turn_that_grants_it() {
    let test = copying_node(1).await;
    ask_as(&test, "r1", "a").await;
    test.create(&run("r2"), &Answers::default()).await;
    let mut old = test.state_json(&pool()).await.unwrap();
    old["waiting"] = json!([{"holder": "r2", "needs": ["arm64"], "to": "run/r2", "messageType": "Placed"}]);
    test.system().delete_actor(&addr(&pool())).await.unwrap();
    test.create(&pool(), &old).await;
    assert!(held(&test).await.waiting[0].headers.is_empty());
    test.system().pause_mailbox(&addr(&run("r2"))).await.unwrap();
    let release = PlacementMsg::release("r1", 1).unwrap();
    test.send_with(&pool(), release, SendOptions::new().correlation_id("a-release").header("work-id", "a")).await;
    test.run_until_idle().await;
    assert_eq!(pending_answers(&test, "r2").await, [("Placed".to_owned(), None, Some("a".to_owned()))]);
}

/// A state with a stored header out of bounds is refused.
#[test]
fn a_state_with_a_stored_header_past_the_bound_is_refused() {
    let mut json = serde_json::to_value(PlacementState::new(secs(60), 10, 10, 10).unwrap()).unwrap();
    let big = "v".repeat(1_024);
    json["waiting"] =
        json!([{"holder": "r2", "needs": [], "to": "run/r2", "messageType": "Placed", "headers": {"work-id": big}}]);
    let decoded = serde_json::from_value::<PlacementState>(json);
    assert!(decoded.is_err_and(|e| e.to_string().contains("1024 bytes")));
}

// A flow run as the caller (ADR 0091).

/// What the test flow asks: its holder id and needs, and whether it keeps its place after the answer, sleeping a day.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct Want {
    holder: String,
    needs: Vec<String>,
    #[serde(default)]
    hold: bool,
}

/// `seeker/{run}`: a flow that asks the pool for a place with a reply route and returns the answer. Its cleanup
/// withdraws an open ask with `Withdraw` and waits on it, and releases a grant.
struct Seeker;

impl Flow for Seeker {
    const TYPE: &'static str = "seeker";
    type Input = Want;
    type Output = PlacementAnswer;

    async fn run(&self, step: &mut Step, want: Want) -> Result<PlacementAnswer, HandlerError> {
        let ask = PlacementMsg::ask_with(&want.holder, want.needs).map_err(HandlerError::permanent)?;
        let place = step.request("place", &pool(), ask).await?;
        let answer: PlacementAnswer = step.wait("placed", &place).await?;
        if want.hold {
            step.sleep("hold", Duration::from_secs(86_400)).await?;
        }
        Ok(answer)
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, want: Want) -> HandlerResult {
        let Some(place) = cleanup.main_request::<PlacementAnswer>("place")? else { return Ok(()) };
        let answer = match cleanup.main_reply(&place)? {
            MainReply::Open => {
                let reply = cleanup.reply_to(&place);
                let withdraw = PlacementMsg::Withdraw { holder: want.holder.clone(), reply };
                cleanup.send("withdraw", &pool(), withdraw).await?;
                cleanup.wait("withdrawn", &place).await?
            }
            MainReply::Replied(answer) => answer,
            MainReply::Closed => return Ok(()),
        };
        if let (PlacementAnswerKind::Granted, Some(grant)) = (answer.kind, answer.grant) {
            cleanup.send("release", &pool(), PlacementMsg::release(&want.holder, grant)?).await?;
        }
        Ok(())
    }
}

fn seeker(run: &str) -> FlowRun<Seeker> {
    FlowRun::named(run)
}

fn want(run: &str, needs: &[&str], hold: bool) -> Want {
    Want { holder: run.into(), needs: needs.iter().map(|n| (*n).to_owned()).collect(), hold }
}

/// Starts the run `seeker/{run}` asking for `needs` as the holder `run`, holding its place when `hold`, and runs what
/// is due.
async fn seek(test: &TestActors, run: &str, needs: &[&str], hold: bool) {
    test.create(&seeker(run), &FlowRun::<Seeker>::initial(want(run, needs, hold))).await;
    test.send(&seeker(run), FlowMsg::Continue).await;
    test.run_until_idle().await;
}

async fn seeker_state(test: &TestActors, run: &str) -> FlowState<Want, PlacementAnswer> {
    test.state(&seeker(run)).await
}

/// The answers sent to `seeker/{run}` as a `Reply`, handled or pending: kind, grant and node.
async fn route_answers(test: &TestActors, run: &str) -> Vec<(PlacementAnswerKind, Option<u64>, Option<String>)> {
    let handled =
        test.system().outcomes(&OutcomesQuery::new().prefix(format!("seeker/{run}")).limit(500)).await.unwrap().items;
    let mut messages: Vec<Message> = handled.into_iter().map(|o| o.envelope).collect();
    messages.extend(test.pending(&seeker(run)).await);
    let replies = messages.into_iter().filter(|m| m.message_type == "Reply");
    let answers = replies.map(|m| serde_json::from_value::<PlacementAnswer>(m.payload["value"].clone()).unwrap());
    answers.map(|a| (a.kind, a.grant, a.node)).collect()
}

/// A run of the test flow that never runs: created, its mailbox paused, so every reply it is sent stays pending.
async fn parked_seeker(test: &TestActors, run: &str) {
    test.create(&seeker(run), &FlowRun::<Seeker>::initial(want(run, &[], false))).await;
    test.system().pause_mailbox(&addr(&seeker(run))).await.unwrap();
}

/// The route of request `request` of the run `seeker/{run}`.
fn seeker_route(run: &str, request: &str) -> cicada_actors::ReplyTo<PlacementAnswer> {
    serde_json::from_value(json!({"run": format!("seeker/{run}"), "request": request})).unwrap()
}

const CANCELLED: (PlacementAnswerKind, Option<u64>, Option<String>) = (PlacementAnswerKind::Cancelled, None, None);

/// Scenario: Granted at once (a flow).
#[tokio::test(start_paused = true)]
async fn a_flow_is_granted_a_free_place_in_one_wait() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    seek(&test, "s1", &["arm64"], false).await;
    let done = seeker_state(&test, "s1").await;
    assert_eq!(done.status, FlowStatus::Done);
    let answer = done.output.unwrap();
    assert_eq!(
        (answer.kind, answer.grant, answer.node.as_deref()),
        (PlacementAnswerKind::Granted, Some(1), Some("mac-1"))
    );
    let held = &held(&test).await.holders[0];
    assert_eq!((held.to.as_str(), held.message_type.as_deref(), held.notified), ("seeker/s1", None, true));
    assert!(held.reply_request.is_some());
    assert_eq!(route_answers(&test, "s1").await, [granted(1, "mac-1")]);
    assert_eq!(watched(&test).await, ["seeker/s1"]);
}

/// Scenario: Granted from the line (a flow).
#[tokio::test(start_paused = true)]
async fn a_flow_in_the_line_gets_no_reply_while_it_waits_and_then_one_grant() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    seek(&test, "s2", &["arm64"], false).await;
    assert_eq!(seeker_state(&test, "s2").await.status, FlowStatus::Running);
    assert!(route_answers(&test, "s2").await.is_empty(), "no queued");
    assert_eq!(line(&test).await, ["s2"]);
    release(&test, "r1", 1).await;
    assert_eq!(seeker_state(&test, "s2").await.status, FlowStatus::Done);
    assert_eq!(route_answers(&test, "s2").await, [granted(2, "mac-1")]);
}

/// Scenario: Refused (a flow).
#[tokio::test(start_paused = true)]
async fn a_flow_no_node_could_meet_is_refused_with_no_node() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    seek(&test, "s1", &["gpu"], false).await;
    let answer = seeker_state(&test, "s1").await.output.unwrap();
    assert_eq!((answer.kind, answer.reason), (PlacementAnswerKind::Refused, Some(PlacementRefusal::NoNode)));
    let state = held(&test).await;
    assert!(state.holders.is_empty() && state.waiting.is_empty());
    assert!(watched(&test).await.is_empty());
}

/// Scenario: Bad needs in a flow. The builder fails in the flow, and the pool gets nothing.
#[tokio::test(start_paused = true)]
async fn a_flow_with_too_many_needs_sends_the_pool_nothing() {
    let test = node().await;
    let version = test.version(&pool()).await;
    let needs: Vec<String> = (0..33).map(|n| format!("l{n}")).collect();
    let too_many = Want { holder: "s1".into(), needs, hold: false };
    test.create(&seeker("s1"), &FlowRun::<Seeker>::initial(too_many)).await;
    test.send(&seeker("s1"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    let failed = seeker_state(&test, "s1").await;
    assert_eq!(failed.status, FlowStatus::Failed);
    assert!(failed.failure.unwrap().contains("at most 32 needs"));
    assert_eq!(test.version(&pool()).await, version);
}

/// A repeat of a waiting route ask, by `Ask` or `AskWithReply`, sends nothing; the ask keeps its place and its route.
#[tokio::test(start_paused = true)]
async fn a_repeat_of_a_waiting_route_ask_sends_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    seek(&test, "s2", &["arm64"], false).await;
    parked_seeker(&test, "s3").await;
    test.create(&run("r9"), &Answers::default()).await;
    send(&test, PlacementMsg::ask("s2", ["arm64"], &run("r9"), "Placed").unwrap()).await;
    send(&test, PlacementMsg::ask_with("s2", ["arm64"]).unwrap()(seeker_route("s3", "m1"))).await;
    assert!(answers(&test, "r9").await.is_empty());
    assert!(route_answers(&test, "s3").await.is_empty());
    assert_eq!(held(&test).await.waiting[0].to.as_str(), "seeker/s2");
    release(&test, "r1", 1).await;
    assert_eq!(route_answers(&test, "s2").await, [granted(2, "mac-1")]);
}

/// A route whose run is the pool itself is refused for good and records nothing.
#[tokio::test(start_paused = true)]
async fn a_route_ask_to_the_pool_itself_is_refused() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let itself = serde_json::from_value(json!({"run": "cicada.placement/runners", "request": "m1"})).unwrap();
    let m = send(&test, PlacementMsg::AskWithReply { holder: "p".into(), needs: vec![], reply: itself }).await;
    assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed));
    assert_eq!(failed(&test).await.last(), Some(&("AskWithReply".to_owned(), FailureCause::Refused)));
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version));
}

/// Scenario: A cleanup withdraws (a place).
#[tokio::test(start_paused = true)]
async fn a_cleanup_withdraws_a_waiting_ask_and_its_wait_ends_cancelled() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    seek(&test, "s2", &["arm64"], false).await;
    test.send(&seeker("s2"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    assert_eq!(seeker_state(&test, "s2").await.status, FlowStatus::Cancelled);
    assert_eq!(route_answers(&test, "s2").await, [CANCELLED]);
    assert!(line(&test).await.is_empty());
    release(&test, "r1", 1).await;
    assert!(holders(&test).await.is_empty(), "never granted");
}

/// Scenario: The grant crossed the cancel (a place).
#[tokio::test(start_paused = true)]
async fn a_place_granted_across_the_cancel_reaches_the_cleanup_and_its_release_frees_it() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    seek(&test, "s2", &["arm64"], false).await;
    test.system().pause_mailbox(&addr(&seeker("s2"))).await.unwrap();
    test.send(&seeker("s2"), FlowMsg::Cancel).await;
    release(&test, "r1", 1).await;
    assert_eq!(holders(&test).await, [holder("s2", 2, "mac-1")]);
    test.system().resume_mailbox(&addr(&seeker("s2"))).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(seeker_state(&test, "s2").await.status, FlowStatus::Cancelled);
    let twice = [granted(2, "mac-1"), granted(2, "mac-1")];
    assert_eq!(route_answers(&test, "s2").await, twice, "the second answers the `Withdraw`; the run ignores it");
    assert!(holders(&test).await.is_empty(), "the cleanup released grant 2");
}

/// A `Withdraw` finds the ask by its route, not by its holder id: a run that repeated the id of another run's ask is
/// answered `cancelled`, and the holder keeps its place. One out of bounds or with a route to the pool is refused.
#[tokio::test(start_paused = true)]
async fn a_withdraw_leaves_the_same_holder_id_of_another_run_alone() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    seek(&test, "s1", &["arm64"], true).await;
    parked_seeker(&test, "s2").await;
    test.send(&pool(), PlacementMsg::Withdraw { holder: "s1".into(), reply: seeker_route("s2", "m1") }).await;
    test.run_until_idle().await;
    assert_eq!(route_answers(&test, "s2").await, [CANCELLED]);
    assert_eq!(holders(&test).await, [holder("s1", 1, "mac-1")]);

    let (before, version) = (held(&test).await, test.version(&pool()).await);
    let itself = serde_json::from_value(json!({"run": addr(&pool()), "request": "m1"})).unwrap();
    for (holder, reply) in [("", seeker_route("s2", "m1")), ("s3", itself)] {
        test.send(&pool(), PlacementMsg::Withdraw { holder: holder.into(), reply }).await;
        test.run_until_idle().await;
        assert_eq!(failed(&test).await.last(), Some(&("Withdraw".to_owned(), FailureCause::Refused)));
    }
    assert_eq!((held(&test).await, test.version(&pool()).await), (before, version));
}

/// Scenario: A cancelled route (a place). The answer carries the ask's headers and correlation id, not the `Cancel`'s.
#[tokio::test(start_paused = true)]
async fn a_cancelled_route_ask_carries_the_headers_and_correlation_id_of_its_ask() {
    let test = copying_node(1).await;
    ask_as(&test, "r1", "a").await;
    parked_seeker(&test, "s3").await;
    let ask = PlacementMsg::ask_with("b", ["arm64"]).unwrap()(seeker_route("s3", "m1"));
    test.send_with(&pool(), ask, SendOptions::new().correlation_id("c-b").header("work-id", "b")).await;
    test.run_until_idle().await;
    let cancel = PlacementMsg::cancel("b").unwrap();
    test.send_with(&pool(), cancel, SendOptions::new().correlation_id("c-x").header("work-id", "x")).await;
    test.run_until_idle().await;
    let pending = test.pending(&seeker("s3")).await;
    let [answer] = pending.as_slice() else { panic!("one answer: {pending:?}") };
    assert_eq!((answer.message_type.as_str(), &answer.payload["request"]), ("Reply", &json!("m1")));
    assert_eq!(answer.payload["value"]["kind"], "cancelled");
    assert_eq!(answer.headers.get("work-id").map(String::as_str), Some("b"));
    assert_eq!(answer.correlation_id.as_deref(), Some("c-b"));
}

/// Scenario: A gone node with a route holder. Both places are freed, the actor holder gets `gone`, the run that was
/// told of its grant gets nothing more.
#[tokio::test(start_paused = true)]
async fn gone_frees_a_told_route_holder_without_an_answer() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 2).await;
    ask(&test, "r1", &["arm64"]).await;
    seek(&test, "s2", &["arm64"], true).await;
    test.advance_time_by(secs(60)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    send(&test, PlacementMsg::gone("mac-1").unwrap()).await;
    assert_eq!(answers(&test, "r1").await, [granted(1, "mac-1"), gone(1, "mac-1")]);
    assert_eq!(route_answers(&test, "s2").await, [granted(2, "mac-1")]);
    assert!(holders(&test).await.is_empty());
    assert_eq!(done(&test, "TellGone").await, 1);
}

/// Scenario: Gone before the route was told. A route holder granted from the line whose `granted` has not committed,
/// stored so, gets `gone` as its one answer, with the headers and correlation id of its ask.
#[tokio::test(start_paused = true)]
async fn gone_tells_a_route_holder_not_yet_told() {
    let test = copying_node(1).await;
    parked_seeker(&test, "s1").await;
    let mut stored = test.state_json(&pool()).await.unwrap();
    stored["nextGrant"] = json!(5);
    stored["holders"] = json!([{"holder": "s1", "needs": ["arm64"], "to": "seeker/s1", "replyRequest": "m1",
        "grant": 4, "node": "mac-1", "notified": false, "headers": {"work-id": "s"}, "correlationId": "s-ask"}]);
    stored["nodes"]["mac-1"]["status"] = json!("silent");
    (stored["armed"], stored["armedId"]) = (Value::Null, Value::Null);
    test.system().delete_actor(&addr(&pool())).await.unwrap();
    test.create(&pool(), &stored).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
    let gone_message = PlacementMsg::gone("mac-1").unwrap();
    test.send_with(&pool(), gone_message, SendOptions::new().correlation_id("op").header("work-id", "operator")).await;
    test.run_until_idle().await;
    assert!(holders(&test).await.is_empty());
    assert_eq!(route_answers(&test, "s1").await, [gone(4, "mac-1")]);
    let pending = test.pending(&seeker("s1")).await;
    assert_eq!(pending[0].payload["request"], "m1");
    assert_eq!(pending[0].headers.get("work-id").map(String::as_str), Some("s"));
    assert_eq!(pending[0].correlation_id.as_deref(), Some("s-ask"));
}

/// A `TellGone` with both or neither of `messageType` and `replyRequest` is refused for good.
#[tokio::test(start_paused = true)]
async fn a_tell_gone_with_both_or_neither_target_is_refused() {
    let test = node().await;
    let tell = |message_type: Option<&str>, reply_request: Option<&str>| PlacementMsg::TellGone {
        holder: "r1".into(),
        grant: 1,
        node: "mac-1".into(),
        to: addr(&run("r1")),
        message_type: message_type.map(str::to_owned),
        reply_request: reply_request.map(|r| MessageId::new(r).unwrap()),
    };
    for message in [tell(Some("Placed"), Some("m1")), tell(None, None)] {
        let m = send(&test, message).await;
        assert_eq!(status(&test, &m).await, Some(OutcomeStatus::Failed));
    }
    let refused = test.failures().await.into_iter().filter_map(|f| f.error).collect::<Vec<_>>();
    assert!(refused.iter().any(|e| e.contains("has both")) && refused.iter().any(|e| e.contains("has neither")));
}

/// Scenario: A run deleted after its grant (a flow). The place goes to the waiting ask.
#[tokio::test(start_paused = true)]
async fn a_deleted_route_holder_frees_its_place_for_the_line() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    seek(&test, "s1", &["arm64"], true).await;
    ask(&test, "r2", &["arm64"]).await;
    test.system().delete_actor(&addr(&seeker("s1"))).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(holders(&test).await, [holder("r2", 2, "mac-1")]);
    assert_eq!(watched(&test).await, ["cicada.placement/runners", "run/r2"]);
}

// The pool steps of a flow: `take_place`, `release` and `give_back`.

/// What the test flow `placer` does: takes a place for `needs` under `place`, sleeps `hold` seconds, and releases
/// when `release`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
struct Spot {
    needs: Vec<String>,
    hold: u64,
    release: bool,
}

/// `placer/{run}`: takes a place of the pool with `take_place` and returns the answer; its cleanup is `give_back`.
struct Placer;

impl Flow for Placer {
    const TYPE: &'static str = "placer";
    type Input = Spot;
    type Output = PlacementAnswer;

    async fn run(&self, step: &mut Step, spot: Spot) -> Result<PlacementAnswer, HandlerError> {
        let answer = step.take_place("place", &pool(), spot.needs).await?;
        if spot.hold > 0 {
            step.sleep("hold", secs(spot.hold)).await?;
        }
        if spot.release {
            step.release("place").await?;
        }
        Ok(answer)
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, _spot: Spot) -> HandlerResult {
        cleanup.give_back("place").await
    }
}

fn placer(run: &str) -> FlowRun<Placer> {
    FlowRun::named(run)
}

fn spot(needs: &[&str], hold: u64, release: bool) -> Spot {
    Spot { needs: needs.iter().map(|n| (*n).to_owned()).collect(), hold, release }
}

/// Creates the run `placer/{run}` with `spot`, starts it and runs what is due.
async fn place(test: &TestActors, run: &str, spot: Spot) {
    test.create(&placer(run), &FlowRun::<Placer>::initial(spot)).await;
    test.send(&placer(run), FlowMsg::Continue).await;
    test.run_until_idle().await;
}

async fn placer_state(test: &TestActors, run: &str) -> FlowState<Spot, PlacementAnswer> {
    test.state(&placer(run)).await
}

fn entry_ids(journal: &[JournalEntry]) -> Vec<&str> {
    journal.iter().map(JournalEntry::id).collect()
}

/// The message id of the request `place` of a journal.
fn place_request(journal: &[JournalEntry]) -> String {
    let message = journal.iter().find_map(|entry| match entry {
        JournalEntry::Send { id, message, reply: true, .. } if id == "place" => Some(message.to_string()),
        _ => None,
    });
    message.expect("the request")
}

/// The types of the messages the pool handled.
async fn pool_handled(test: &TestActors) -> Vec<String> {
    let handled =
        test.system().outcomes(&OutcomesQuery::new().prefix("cicada.placement/").limit(500)).await.unwrap().items;
    handled.into_iter().map(|o| o.envelope.message_type).collect()
}

/// Scenario: A place (`take_place`). Granted with its node; the holder id is the request's message id.
#[tokio::test(start_paused = true)]
async fn take_place_is_granted_with_its_node_under_the_requests_own_id() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    place(&test, "p1", spot(&["arm64", "arm64"], 0, false)).await;
    let done = placer_state(&test, "p1").await;
    assert_eq!(entry_ids(&done.journal), ["place", "place:wait"]);
    let request = place_request(&done.journal);
    let answer = done.output.unwrap();
    assert_eq!(
        (answer.kind, answer.grant, answer.node.as_deref(), answer.holder.as_str()),
        (PlacementAnswerKind::Granted, Some(1), Some("mac-1"), request.as_str())
    );
    let held = &held(&test).await.holders[0];
    assert_eq!((held.holder.as_str(), held.to.as_str()), (request.as_str(), "placer/p1"));
    assert_eq!(held.reply_request.as_ref().map(|m| m.to_string()), Some(request));
    assert_eq!(held.needs, ["arm64"], "sorted, each once");
}

/// `take_place` returns `refused` with its reason.
#[tokio::test(start_paused = true)]
async fn take_place_returns_refused_with_its_reason() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    place(&test, "p1", spot(&["gpu"], 0, false)).await;
    let answer = placer_state(&test, "p1").await.output.unwrap();
    assert_eq!((answer.kind, answer.reason), (PlacementAnswerKind::Refused, Some(PlacementRefusal::NoNode)));
}

/// Scenario: Bad input (`take_place`). 33 needs end the main code as failed, before anything is sent.
#[tokio::test(start_paused = true)]
async fn take_place_with_33_needs_fails_the_main_code_and_sends_nothing() {
    let test = node().await;
    let version = test.version(&pool()).await;
    let needs: Vec<String> = (0..33).map(|n| format!("l{n}")).collect();
    place(&test, "p1", Spot { needs, ..Spot::default() }).await;
    let failed = placer_state(&test, "p1").await;
    assert_eq!((failed.status, failed.journal.len()), (FlowStatus::Failed, 0));
    assert!(failed.failure.unwrap().contains("at most 32 needs"));
    assert_eq!(test.version(&pool()).await, version);
}

/// Scenario: Nothing to release. After `take_place` returned `refused`, `release` sends nothing and saves nothing.
#[tokio::test(start_paused = true)]
async fn release_after_a_refused_place_saves_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    place(&test, "p1", spot(&["gpu"], 0, true)).await;
    let done = placer_state(&test, "p1").await;
    assert_eq!((done.status, entry_ids(&done.journal)), (FlowStatus::Done, vec!["place", "place:wait"]));
    assert!(!pool_handled(&test).await.contains(&"Release".to_owned()));
}

/// `release` of a granted place frees it for the line.
#[tokio::test(start_paused = true)]
async fn release_of_a_place_frees_it_for_the_line() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    place(&test, "p1", spot(&["arm64"], 30, true)).await;
    ask(&test, "r2", &["arm64"]).await;
    test.advance_time_by(secs(30)).await;
    test.run_until_idle().await;
    assert_eq!(entry_ids(&placer_state(&test, "p1").await.journal), ["place", "place:wait", "hold", "place:release"]);
    assert_eq!(holders(&test).await, [holder("r2", 2, "mac-1")]);
}

/// Scenario: Held when cancelled. The place is released, and no `Withdraw` is sent.
#[tokio::test(start_paused = true)]
async fn give_back_of_a_held_place_releases_it_without_a_cancel() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    place(&test, "p1", spot(&["arm64"], 3600, false)).await;
    test.send(&placer("p1"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    let cancelled = placer_state(&test, "p1").await;
    assert_eq!((cancelled.status, entry_ids(&cancelled.cleanup)), (FlowStatus::Cancelled, vec!["place:release"]));
    assert!(holders(&test).await.is_empty());
    assert!(!pool_handled(&test).await.contains(&"Withdraw".to_owned()));
}

/// Scenario: A gone place. `take_place` returned `gone`; the cancelled run's `give_back` sends nothing.
#[tokio::test(start_paused = true)]
async fn give_back_after_a_gone_place_sends_nothing() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "r1", &["arm64"]).await;
    place(&test, "p2", spot(&["arm64"], 3600, false)).await;
    assert_eq!(line(&test).await.len(), 1, "p2 waits");
    // Granted from the line, its `granted` not yet told, on a silent node: as a crash between the two would leave it.
    let request = place_request(&placer_state(&test, "p2").await.journal);
    let mut stored = test.state_json(&pool()).await.unwrap();
    stored["nextGrant"] = json!(5);
    stored["waiting"] = json!([]);
    stored["holders"] = json!([{"holder": request, "needs": ["arm64"], "to": "placer/p2", "replyRequest": request,
        "grant": 4, "node": "mac-1", "notified": false}]);
    stored["nodes"]["mac-1"]["status"] = json!("silent");
    (stored["armed"], stored["armedId"]) = (Value::Null, Value::Null);
    test.system().delete_actor(&addr(&pool())).await.unwrap();
    test.create(&pool(), &stored).await;
    send(&test, PlacementMsg::gone("mac-1").unwrap()).await;
    let holding = placer_state(&test, "p2").await;
    assert_eq!(holding.output, None);
    assert_eq!(holding.selected_reply::<PlacementAnswer>("place").unwrap().unwrap().kind, PlacementAnswerKind::Gone);
    let handled = pool_handled(&test).await;
    test.send(&placer("p2"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    let cancelled = placer_state(&test, "p2").await;
    assert_eq!((cancelled.status, cancelled.cleanup.len()), (FlowStatus::Cancelled, 0));
    assert_eq!(pool_handled(&test).await, handled);
}

/// The state of a `placer` run whose take `place` was answered with `grant` on `mac-1` for `holder`, an ID that is
/// not the request's message id, as a run given its progress at the create; it holds for 30 seconds, less than the
/// pool's silence, and releases after when `release`.
fn placed_as(holder: &str, grant: u64, release: bool) -> Value {
    json!({
        "input": {"needs": ["arm64"], "hold": 30, "release": release},
        "journal": [
            {"kind": "send", "id": "place", "to": "cicada.placement/runners", "message": "m1", "reply": true},
            {"kind": "wait", "id": "place:wait", "requests": ["m1"], "mode": "all", "outcome": "received",
             "received": ["m1"]}],
        "replies": [{"request": "m1", "value":
            {"pool": "runners", "holder": holder, "kind": "granted", "grant": grant, "node": "mac-1"}}]
    })
}

/// `release` and `give_back` name the holder of the answer in the `Release`, not the request's message id.
#[tokio::test(start_paused = true)]
async fn release_and_give_back_name_the_holder_of_the_answer() {
    let test = node().await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    ask(&test, "other", &["arm64"]).await;
    assert_eq!(holders(&test).await, [holder("other", 1, "mac-1")]);
    test.create(&placer("p1"), &placed_as("other", 1, true)).await;
    test.send(&placer("p1"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    test.advance_time_by(secs(30)).await;
    test.run_until_idle().await;
    assert_eq!(placer_state(&test, "p1").await.status, FlowStatus::Done);
    assert!(holders(&test).await.is_empty(), "the release named `other`");

    ask(&test, "another", &["arm64"]).await;
    assert_eq!(holders(&test).await, [holder("another", 2, "mac-1")]);
    test.create(&placer("p2"), &placed_as("another", 2, false)).await;
    test.send(&placer("p2"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    test.send(&placer("p2"), FlowMsg::Cancel).await;
    test.run_until_idle().await;
    let cancelled = placer_state(&test, "p2").await;
    assert_eq!((cancelled.status, entry_ids(&cancelled.cleanup)), (FlowStatus::Cancelled, vec!["place:release"]));
    assert!(holders(&test).await.is_empty(), "the give back named `another`");
}

// A store error in the pool's turn, and a run created again at the address of a deleted one.

/// Creates the run `placer/{run}` with `spot` and lets it send its ask, which waits in the pool's mailbox.
async fn place_unanswered(test: &TestActors, run: &str, spot: Spot) {
    test.system().pause_mailbox(&addr(&pool())).await.unwrap();
    place(test, run, spot).await;
    test.system().resume_mailbox(&addr(&pool())).await.unwrap();
}

/// Cancels the run `placer/{run}` and runs what is due.
async fn cancel_placer(test: &TestActors, run: &str) {
    test.send(&placer(run), FlowMsg::Cancel).await;
    test.run_until_idle().await;
}

/// A pool with one place, on `mac-1`.
async fn one_place() -> TestActors {
    let test = node_with(3600, 10).await;
    offer(&test, "mac-1", &["arm64"], 1).await;
    test
}

/// The pool's turn fails once with a store error while a flow takes a place: the ask's retry grants it.
#[tokio::test(start_paused = true)]
async fn take_place_gets_its_place_after_a_store_error_in_the_pools_turn() {
    let test = one_place().await;
    place_unanswered(&test, "p1", spot(&["arm64"], 0, false)).await;
    let ask = fail_next_turn::<Placement>(&test, FailureCause::Node, true).await;
    test.run_until_idle().await;
    assert_eq!(status(&test, &ask).await, None, "pending again");
    assert_eq!(placer_state(&test, "p1").await.status, FlowStatus::Running);
    test.advance_time_by(secs(1)).await;
    let answer = placer_state(&test, "p1").await.output.expect("an answer");
    assert_eq!((answer.kind, answer.grant, answer.node), granted(1, "mac-1"));
    assert_eq!(holders(&test).await, [holder(ask.id.as_str(), 1, "mac-1")]);
}

/// A pool with a free place, one whose place `r1` holds, and one that places nothing, its only node draining.
async fn free_full_and_paused() -> [(&'static str, TestActors); 3] {
    let (free, full, paused) = (one_place().await, one_place().await, one_place().await);
    ask(&full, "r1", &["arm64"]).await;
    paused.send(&pool(), PlacementMsg::drain("mac-1").unwrap()).await;
    paused.run_until_idle().await;
    [("free", free), ("full", full), ("paused", paused)]
}

/// Creates the run `placer/{run}` whose ask fails at the pool on every attempt; returns the ask.
async fn place_failed(test: &TestActors, run: &str) -> Message {
    place_unanswered(test, run, spot(&["arm64"], 0, false)).await;
    let m1 = fail_next_turn::<Placement>(test, FailureCause::Node, true).await;
    for failures in 1..7 {
        test.system().pause_mailbox(&addr(&pool())).await.unwrap();
        test.advance_time_by(secs(1 << (failures - 1))).await;
        test.system().resume_mailbox(&addr(&pool())).await.unwrap();
        assert_eq!(fail_next_turn::<Placement>(test, FailureCause::Node, true).await.id, m1.id);
    }
    assert_eq!(status(test, &m1).await, Some(OutcomeStatus::Failed));
    m1
}

/// Lets every attempt of the ask `m1` of `placer/{run}` pass, and checks that it ended as `ended`, that the pool has
/// nothing for the run and that it granted nothing meanwhile, also with room for more.
async fn assert_withdrawn(test: &TestActors, run: &str, m1: &Message, ended: OutcomeStatus, what: &str) {
    let cancelled = placer_state(test, run).await;
    assert_eq!(cancelled.status, FlowStatus::Cancelled, "{what}, without waiting for the retry");
    assert_eq!(entry_ids(&cancelled.cleanup), ["place:cancel", "place:wait"], "nothing to release");
    let grants = held(test).await.next_grant;
    offer(test, "mac-2", &["arm64"], 2).await;
    test.advance_time_by(secs(100)).await;
    assert_eq!(status(test, m1).await, Some(ended), "{what}: it can no longer be claimed");
    let asks = test.pending(&pool()).await.into_iter().filter(|m| m.message_type != "Check").count();
    assert_eq!((asks, line(test).await.len()), (0, 0), "{what}");
    assert!(held(test).await.holders.iter().all(|h| h.holder == "r1"), "{what}");
    assert_eq!(held(test).await.next_grant, grants, "{what}: never granted");
    assert_eq!(placer_state(test, run).await.status, FlowStatus::Cancelled);
}

/// The run is cancelled while its ask waits at the pool for its retry after a store error. The `Withdraw` ends the
/// ask, so the run ends at once and nothing is granted to it later, with a free, a full and a paused pool.
#[tokio::test(start_paused = true)]
async fn give_back_of_an_ask_that_waits_for_its_retry_ends_at_once() {
    for (what, test) in free_full_and_paused().await {
        place_unanswered(&test, "p1", spot(&["arm64"], 0, false)).await;
        let m1 = fail_next_turn::<Placement>(&test, FailureCause::Node, true).await;
        assert_eq!(status(&test, &m1).await, None, "pending again");
        cancel_placer(&test, "p1").await;
        assert_withdrawn(&test, "p1", &m1, OutcomeStatus::Cancelled, what).await;
    }
}

/// The run is cancelled after its ask failed on all 7 attempts, so the pool never answers it: the run ends too.
#[tokio::test(start_paused = true)]
async fn give_back_of_an_ask_that_failed_on_every_attempt_ends_at_once() {
    for (what, test) in free_full_and_paused().await {
        let m1 = place_failed(&test, "p1").await;
        cancel_placer(&test, "p1").await;
        assert_withdrawn(&test, "p1", &m1, OutcomeStatus::Failed, what).await;
    }
}

/// `give_back` of an ask in the line takes it out, and its wait ends `cancelled`.
#[tokio::test(start_paused = true)]
async fn give_back_of_a_waiting_ask_cancels_it_and_releases_nothing() {
    let test = one_place().await;
    ask(&test, "r1", &["arm64"]).await;
    place(&test, "p1", spot(&["arm64"], 0, false)).await;
    cancel_placer(&test, "p1").await;
    let cancelled = placer_state(&test, "p1").await;
    assert_eq!(cancelled.status, FlowStatus::Cancelled);
    assert_eq!(entry_ids(&cancelled.cleanup), ["place:cancel", "place:wait"]);
    release(&test, "r1", 1).await;
    assert!(holders(&test).await.is_empty() && line(&test).await.is_empty(), "never granted");
}

/// An operator retries the failed ask of a run that has ended since: the run got `cancelled` for it, so it gives the
/// grant of the copy back.
#[tokio::test(start_paused = true)]
async fn an_ended_run_gives_back_a_place_for_the_ask_it_withdrew() {
    let test = one_place().await;
    let m1 = place_failed(&test, "p1").await;
    cancel_placer(&test, "p1").await;
    let copy = test.system().retry_message(&m1.id).await.unwrap();
    assert!(matches!(copy, RetryResult::Accepted(_)), "{copy:?}");
    test.run_until_idle().await;
    assert_eq!(held(&test).await.next_grant, 2, "the copy was granted");
    assert!(holders(&test).await.is_empty());
}

/// A run of the release before, whose cleanup saved a `Cancel` under `place:cancel` that found no ask: the cleanup
/// replays and waits, and the `Withdraw` of the upgrade guide, which an operator sends, ends it.
#[tokio::test(start_paused = true)]
async fn a_cleanup_journal_from_before_withdraw_replays_and_an_operators_withdraw_ends_it() {
    let test = one_place().await;
    let old: FlowState<Spot, PlacementAnswer> = serde_json::from_value(json!({
        "input": {}, "status": "cancelling",
        "journal": [
            {"kind": "send", "id": "place", "to": "cicada.placement/runners", "message": "m1", "reply": true},
            {"kind": "wait", "id": "place:wait", "requests": ["m1"], "mode": "all"}],
        "cleanup": [{"kind": "send", "id": "place:cancel", "to": "cicada.placement/runners", "message": "m2"}]
    }))
    .unwrap();
    test.create(&placer("p1"), &old).await;
    test.send(&placer("p1"), FlowMsg::Continue).await;
    test.run_until_idle().await;
    let replayed = placer_state(&test, "p1").await;
    let both = vec!["place:cancel", "place:wait"];
    assert_eq!((replayed.status, entry_ids(&replayed.cleanup)), (FlowStatus::Cancelling, both.clone()));

    let withdraw = json!({"type": "Withdraw", "holder": "m1", "reply": {"run": "placer/p1", "request": "m1"}});
    test.send(&pool(), serde_json::from_value::<PlacementMsg>(withdraw).unwrap()).await;
    test.run_until_idle().await;
    let cancelled = placer_state(&test, "p1").await;
    assert_eq!((cancelled.status, entry_ids(&cancelled.cleanup)), (FlowStatus::Cancelled, both));
}

/// The `Release` of the main code, and the `Withdraw` and the `Release` of the cleanup, are tried again after a store
/// error in the pool's turn.
#[tokio::test(start_paused = true)]
async fn release_and_give_back_of_a_place_survive_a_store_error_in_the_pools_turn() {
    let test = one_place().await;
    let system = test.system();
    let paused = addr(&pool());
    place(&test, "p1", spot(&["arm64"], 60, true)).await;
    place(&test, "p2", spot(&["arm64"], 0, false)).await;

    system.pause_mailbox(&paused).await.unwrap();
    cancel_placer(&test, "p2").await;
    system.resume_mailbox(&paused).await.unwrap();
    assert_eq!(fail_next_turn::<Placement>(&test, FailureCause::Node, true).await.message_type, "Withdraw");
    test.advance_time_by(secs(1)).await;
    assert_eq!(placer_state(&test, "p2").await.status, FlowStatus::Cancelled);
    assert!(line(&test).await.is_empty());

    system.pause_mailbox(&paused).await.unwrap();
    test.advance_time_by(secs(60)).await;
    system.resume_mailbox(&paused).await.unwrap();
    assert_eq!(fail_next_turn::<Placement>(&test, FailureCause::Node, true).await.message_type, "Release");
    assert_eq!(holders(&test).await.len(), 1);
    test.advance_time_by(secs(1)).await;
    assert!(holders(&test).await.is_empty(), "released by the main code");

    place(&test, "p3", spot(&["arm64"], 3600, false)).await;
    system.pause_mailbox(&paused).await.unwrap();
    cancel_placer(&test, "p3").await;
    system.resume_mailbox(&paused).await.unwrap();
    assert_eq!(fail_next_turn::<Placement>(&test, FailureCause::Node, true).await.message_type, "Release");
    assert_eq!(holders(&test).await.len(), 1);
    test.advance_time_by(secs(1)).await;
    assert!(holders(&test).await.is_empty(), "released by the cleanup");
}

/// A grant from the line whose `Notify` ends failed: for a store error the place keeps its holder, a flow run here,
/// which is told of it by another `Notify`; a refused one frees the place for the next ask.
#[tokio::test(start_paused = true)]
async fn an_undelivered_grant_keeps_its_place_after_a_store_error_and_frees_it_when_refused() {
    for (cause, kept) in [(FailureCause::Node, true), (FailureCause::Refused, false)] {
        let test = one_place().await;
        ask(&test, "r1", &["arm64"]).await;
        place(&test, "p1", spot(&["arm64"], 0, false)).await;
        ask(&test, "r2", &["arm64"]).await;
        test.send(&pool(), PlacementMsg::release("r1", 1).unwrap()).await;
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the release");
        let line_grant = holders(&test).await;
        assert_eq!(fail_next_turn::<Placement>(&test, cause, false).await.message_type, "Notify");
        test.run_until_idle().await;
        assert_eq!(failed_notifies(&test).await.len(), 1);
        let run = placer_state(&test, "p1").await;
        if kept {
            assert_eq!(holders(&test).await, line_grant);
            assert_eq!(run.output.map(|a| (a.kind, a.grant, a.node)), Some(granted(2, "mac-1")));
            assert_eq!(line(&test).await, ["r2"]);
        } else {
            assert_eq!(run.status, FlowStatus::Running, "never told");
            assert_eq!(holders(&test).await, [holder("r2", 3, "mac-1")]);
        }
    }
}

/// A run is deleted while its ask waits in the pool's mailbox, and a new run starts at the same address: the old ask
/// is granted to the new run, which gives the place back and gets its own.
#[tokio::test(start_paused = true)]
async fn a_new_life_of_a_run_gives_back_a_place_its_old_life_asked_for() {
    let test = one_place().await;
    test.system().pause_mailbox(&addr(&pool())).await.unwrap();
    place(&test, "p1", spot(&["arm64"], 0, false)).await;
    test.system().delete_actor(&addr(&placer("p1"))).await.unwrap();
    place(&test, "p1", spot(&["arm64"], 60, false)).await;
    test.system().resume_mailbox(&addr(&pool())).await.unwrap();
    test.run_until_idle().await;
    let own = place_request(&placer_state(&test, "p1").await.journal);
    assert_eq!(holders(&test).await, [holder(&own, 2, "mac-1")], "grant 1 went to the old ask and came back");
}

// Ensure: set a pool up from start-up code.

/// Scenario: A new pool. `ensure` creates it with the state, its alert target included, and arms no check.
#[tokio::test(start_paused = true)]
async fn ensure_creates_a_new_pool_with_its_state_and_no_check() {
    let test = hosts().await;
    let start = test.now();
    let mut state = PlacementState::new(secs(60), 10, 10, 10).unwrap();
    state.alerts = Some(PlacementAlerts { to: addr(&ops()), message_type: "Placement".into() });
    let api: &dyn ActorApi = test.system();
    assert!(pool().ensure(api, state.clone()).await.unwrap(), "created");
    test.run_until_idle().await;
    assert_eq!(held(&test).await, state);
    assert!(checks(&test, start).await.is_empty());
    assert!(failed(&test).await.is_empty());
}

/// Scenario: New settings. A shorter silence arms the check at the new earliest end; the node and the alert target stay.
#[tokio::test(start_paused = true)]
async fn ensure_of_an_existing_pool_configures_it_and_keeps_its_nodes_and_target() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 1).await;
    let api: &dyn ActorApi = test.system();
    let state = PlacementState::new(secs(30), 20, 5, 8).unwrap();
    assert!(!pool().ensure(api, state).await.unwrap(), "existed");
    test.run_until_idle().await;
    let state = held(&test).await;
    assert_eq!((state.silence, state.max_nodes, state.max_waiting, state.max_holders), (secs(30), 20, 5, 8));
    assert_eq!(state.armed, time::add(start, secs(30)).ok(), "the new earliest end");
    assert_eq!(checks(&test, start).await, [secs(30)], "one check armed");
    assert_eq!(status_of(&state, "mac-1"), PlacementNodeStatus::Live);
    assert_eq!(state.alerts.map(|a| a.to), Some(addr(&ops())));
    test.advance_time_by(secs(30)).await;
    assert_eq!(notices(&test).await, [("mac-1".to_owned(), PlacementNoticeKind::Silent)]);
    assert!(failed(&test).await.is_empty());
}

/// Scenario: A lost check. With the pool's own settings, `ensure` arms a purged check again at its old time.
#[tokio::test(start_paused = true)]
async fn ensure_arms_a_purged_check_again_at_its_old_time() {
    let test = node().await;
    let start = test.now();
    offer(&test, "mac-1", &["arm64"], 1).await;
    test.system().purge_mailbox(&addr(&pool())).await.unwrap();
    assert!(checks(&test, start).await.is_empty(), "purged");
    let api: &dyn ActorApi = test.system();
    assert!(!pool().ensure(api, PlacementState::new(secs(60), 10, 10, 10).unwrap()).await.unwrap());
    test.run_until_idle().await;
    assert_eq!(checks(&test, start).await, [secs(60)]);
    armed_check(&test).await;
    test.advance_time_by(secs(60)).await;
    assert_eq!(status_of(&held(&test).await, "mac-1"), PlacementNodeStatus::Silent);
}

/// Scenario: Another alert target in the state. The pool keeps the target it has.
#[tokio::test(start_paused = true)]
async fn ensure_keeps_the_alert_target_of_an_existing_pool() {
    let test = node().await;
    let mut state = PlacementState::new(secs(60), 10, 10, 10).unwrap();
    let other = Ops { id: "other".into() };
    state.alerts = Some(PlacementAlerts { to: addr(&other), message_type: "Placement".into() });
    let api: &dyn ActorApi = test.system();
    assert!(!pool().ensure(api, state).await.unwrap());
    test.run_until_idle().await;
    assert_eq!(held(&test).await.alerts.map(|a| a.to), Some(addr(&ops())));
}
