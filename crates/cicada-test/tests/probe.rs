//! `Probe`: a fake actor that records what it receives and answers with a reply chosen by a closure (spec
//! `test-support`).

use std::time::Duration;

use cicada::prelude::*;
use cicada::store::OutcomeStatus;
use cicada_test::{Probe, ProbeReply, Received, TestActors};
use serde::{Deserialize, Serialize};

/// The type a probe stands in for.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Target {
    id: String,
}

impl ActorRef for Target {
    const TYPE: &'static str = "target";
    type Message = TargetMsg;
}

fn target(id: &str) -> Target {
    Target { id: id.into() }
}

#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum TargetMsg {
    /// Answered to the sender.
    Ask { tag: String },
    /// Answered to `reply_to` with `correlation`, as an actor route.
    Route { tag: String, reply_to: String, correlation: String },
}

/// A caller that asks the target and keeps the answers it gets.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Caller {
    id: String,
}

impl ActorRef for Caller {
    const TYPE: &'static str = "caller";
    type Message = CallerMsg;
}

fn caller(id: &str) -> Caller {
    Caller { id: id.into() }
}

#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CallerMsg {
    /// Sends `Ask { tag }` to `target/t` with `correlation`.
    Call { tag: String, correlation: Option<String> },
    /// An answer: kept in the state with its correlation id.
    Answer { tag: String },
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
struct CallerState {
    answers: Vec<Answer>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Answer {
    tag: String,
    correlation_id: Option<String>,
}

struct CallerActor;

impl Actor for CallerActor {
    type Ref = Caller;
    type State = CallerState;

    async fn handle(&self, turn: &mut Turn<Self>, message: CallerMsg) -> HandlerResult {
        match message {
            CallerMsg::Call { tag, correlation } => {
                let options = SendOptions { correlation_id: correlation, ..SendOptions::new() };
                turn.send_with(&target("t"), TargetMsg::Ask { tag }, options)?;
            }
            CallerMsg::Answer { tag } => {
                let correlation_id = turn.message().correlation_id.clone();
                turn.state_mut().answers.push(Answer { tag, correlation_id });
            }
        }
        Ok(())
    }
}

async fn harness(probe: Probe<Target>) -> TestActors {
    let test = TestActors::builder().with(move |node| node.host(probe).host(CallerActor)).build().await.unwrap();
    test.create(&target("t"), &NoState {}).await;
    for id in ["a", "b"] {
        test.create(&caller(id), &CallerState::default()).await;
    }
    test
}

fn call(tag: &str, correlation: Option<&str>) -> CallerMsg {
    CallerMsg::Call { tag: tag.into(), correlation: correlation.map(Into::into) }
}

fn ask(tag: &str) -> TargetMsg {
    TargetMsg::Ask { tag: tag.into() }
}

fn address(r: &impl ActorRef) -> ActorAddress {
    r.address().unwrap()
}

/// A probe that answers each `Ask` to its sender and each `Route` to the route's address.
fn answering() -> Probe<Target> {
    Probe::replying(|r: &Received<TargetMsg>| match &r.message {
        TargetMsg::Ask { tag } => Some(ProbeReply::to_sender(&CallerMsg::Answer { tag: tag.clone() })),
        TargetMsg::Route { tag, reply_to, correlation } => Some(
            ProbeReply::to(ActorAddress::parse(reply_to).unwrap(), &CallerMsg::Answer { tag: tag.clone() })
                .correlation_id(correlation.clone()),
        ),
    })
}

async fn answers(test: &TestActors, id: &str) -> Vec<Answer> {
    test.state::<_, CallerState>(&caller(id)).await.answers
}

mod recording {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn messages_from_two_senders_and_from_outside_are_recorded_in_arrival_order() {
        let probe = Probe::<Target>::new();
        let test = harness(probe.clone()).await;
        test.send(&caller("a"), call("first", Some("c1"))).await;
        test.run_until_idle().await;
        test.send(&caller("b"), call("second", None)).await;
        test.run_until_idle().await;
        test.send_with(&target("t"), ask("third"), SendOptions::new().correlation_id("c3")).await;
        test.run_until_idle().await;

        let entry = |tag: &str, from: Option<&Caller>, correlation_id: Option<&str>| Received {
            message: ask(tag),
            from: from.map(address),
            to: address(&target("t")),
            correlation_id: correlation_id.map(Into::into),
        };
        assert_eq!(
            probe.received(),
            vec![
                entry("first", Some(&caller("a")), Some("c1")),
                entry("second", Some(&caller("b")), None),
                entry("third", None, Some("c3")),
            ]
        );
        assert!(test.failures().await.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn clones_share_one_record_across_instances() {
        let probe = Probe::<Target>::new();
        let test = harness(probe.clone()).await;
        test.create(&target("u"), &serde_json::json!({ "any": ["state", 1] })).await;
        test.send(&target("t"), ask("one")).await;
        test.send(&target("u"), ask("two")).await;
        test.run_until_idle().await;

        let mut seen: Vec<(String, TargetMsg)> =
            probe.clone().received().into_iter().map(|r| (r.to.to_string(), r.message)).collect();
        seen.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(seen, vec![("target/t".into(), ask("one")), ("target/u".into(), ask("two"))]);
        assert_eq!(test.state_json(&target("u")).await, Some(serde_json::json!({ "any": ["state", 1] })));
    }

    #[tokio::test(start_paused = true)]
    async fn a_probe_without_a_reply_sends_nothing() {
        let probe = Probe::<Target>::new();
        let test = harness(probe.clone()).await;
        test.send(&caller("a"), call("quiet", Some("c1"))).await;
        // The call and the probe's turn; no answer follows.
        assert_eq!(test.run_until_idle().await, 2);
        assert_eq!(probe.received().len(), 1);
        assert!(answers(&test, "a").await.is_empty());
        assert!(test.failures().await.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_message_handled_twice_is_recorded_once() {
        let probe = answering();
        let test = harness(probe.clone()).await;
        let retry = RetryPolicy::new(2, Backoff::fixed(Duration::from_secs(1)).unwrap()).unwrap();
        // From outside an actor, so the reply to the sender fails both turns.
        let message = test.send_with(&target("t"), ask("twice"), SendOptions::new().retry(retry)).await;
        test.run_until_idle().await;
        test.advance_time_by(Duration::from_secs(2)).await;

        let outcome = test.outcome(&message).await.expect("the message finished");
        assert_eq!(outcome.status, OutcomeStatus::Failed);
        assert_eq!(outcome.envelope.attempt, 2);
        assert_eq!(probe.received().into_iter().map(|r| r.message).collect::<Vec<_>>(), vec![ask("twice")]);
    }
}

mod replies {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_reply_goes_to_the_sender_with_the_request_correlation_id() {
        let test = harness(answering()).await;
        test.send(&caller("a"), call("quote", Some("c1"))).await;
        test.run_until_idle().await;
        assert_eq!(answers(&test, "a").await, vec![Answer { tag: "quote".into(), correlation_id: Some("c1".into()) }]);
        assert!(test.failures().await.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_reply_goes_to_an_address_taken_from_the_message_with_its_own_correlation_id() {
        let test = harness(answering()).await;
        let route = TargetMsg::Route { tag: "routed".into(), reply_to: "caller/b".into(), correlation: "r7".into() };
        test.send_with(&target("t"), route, SendOptions::new().correlation_id("ignored")).await;
        test.run_until_idle().await;
        assert_eq!(answers(&test, "b").await, vec![Answer { tag: "routed".into(), correlation_id: Some("r7".into()) }]);
        assert!(answers(&test, "a").await.is_empty());
    }

    /// Sends `ask` from outside an actor to a probe answering with `reply`, and returns the failure's reason.
    async fn failure_of(reply: impl Fn() -> ProbeReply + Send + Sync + 'static) -> String {
        let probe = Probe::<Target>::replying(move |_| Some(reply()));
        let test = harness(probe.clone()).await;
        let message = test.send(&target("t"), ask("broken")).await;
        test.run_until_idle().await;

        assert_eq!(probe.received().into_iter().map(|r| r.message).collect::<Vec<_>>(), vec![ask("broken")]);
        let outcome = test.outcome(&message).await.expect("the message finished");
        assert_eq!(outcome.status, OutcomeStatus::Failed);
        assert!(answers(&test, "a").await.is_empty());
        outcome.error.expect("a failure has an error")
    }

    #[tokio::test(start_paused = true)]
    async fn a_reply_to_a_missing_sender_fails_the_turn() {
        let error = failure_of(|| ProbeReply::to_sender(&CallerMsg::Answer { tag: "x".into() })).await;
        assert!(error.contains("the message has no sender"), "{error}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_reply_that_does_not_encode_fails_the_turn() {
        // A struct is not a message family.
        let error =
            failure_of(|| ProbeReply::to(address(&caller("a")), &Answer { tag: "x".into(), correlation_id: None }))
                .await;
        assert!(error.contains("cannot be encoded") && error.contains("is not a message family"), "{error}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_reply_to_an_address_the_registry_refuses_fails_the_turn() {
        let to_unknown_type = failure_of(|| {
            ProbeReply::to(ActorAddress::parse("nobody/x").unwrap(), &CallerMsg::Answer { tag: "x".into() })
        })
        .await;
        assert!(
            to_unknown_type.contains("refused") && to_unknown_type.contains("No registered actor type nobody"),
            "{to_unknown_type}"
        );

        let not_accepted = failure_of(|| ProbeReply::to(address(&caller("a")), &ask("x"))).await;
        assert!(not_accepted.contains("does not accept message type 'Ask'"), "{not_accepted}");
    }
}
