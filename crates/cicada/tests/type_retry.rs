//! The retry policy of an actor type (ADR 0119): what a message without a policy of its own follows, on virtual time.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::actor::contract_of;
use cicada::prelude::*;
use cicada::runtime::RetryResult;
use cicada::store::{MessageStatus, OutcomeRecord, OutcomeStatus};
use cicada::testing::TestActors;
use cicada::time;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Mailer(String);

impl ActorRef for Mailer {
    const TYPE: &'static str = "mailer";
    type Message = MailerMsg;
}

fn mailer() -> Mailer {
    Mailer("m".into())
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum MailerMsg {
    /// Fails while fewer than `times` runs failed.
    Mail { times: u32 },
    /// Fails for good at the first run.
    Refuse,
    /// Takes an hour at the first run, longer than a turn may take.
    Hang,
    /// Sends `Mail` to this actor, without a policy.
    Pass { times: u32 },
    /// Watches the actor `mailer/{0}`.
    Watch { id: String },
    /// A watched actor's message failed: fails once too.
    Failed(cicada::Failed),
    /// A watched actor went away.
    Stopped(cicada::Stopped),
}

/// The seconds since the start of the test at which each run of a handler began, with the message type.
type Runs = Arc<Mutex<Vec<(String, u64)>>>;

async fn mail<A: Actor>(runs: &Runs, turn: &mut Turn<A>, message: MailerMsg) -> HandlerResult {
    assert_eq!(turn.message().retry, None, "what the sender attached, not what the type says");
    let since = time::between(cicada::testing::default_start(), turn.now()).as_secs();
    runs.lock().unwrap().push((turn.message().message_type.clone(), since));
    let failures = turn.message().failures;
    match message {
        MailerMsg::Mail { times } if failures < times => Err(HandlerError::msg(format!("failure {}", failures + 1))),
        MailerMsg::Failed(_) if failures < 1 => Err(HandlerError::msg("not told")),
        MailerMsg::Refuse => Err(HandlerError::permanent("no such address")),
        MailerMsg::Hang if failures < 1 => {
            tokio::time::sleep(secs(3600)).await;
            Ok(())
        }
        MailerMsg::Pass { times } => {
            turn.send_raw(&mailer().address()?, "Mail", serde_json::json!({ "times": times }), SendOptions::new())
                .await?;
            Ok(())
        }
        MailerMsg::Watch { id } => {
            turn.watch(&Mailer(id))?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Three runs, five seconds apart.
struct Patient(Runs);

impl Actor for Patient {
    type Ref = Mailer;
    type State = NoState;
    const MAX_TURN: Option<Duration> = Some(Duration::from_secs(60));

    fn retry() -> RetryPolicy {
        RetryPolicy::fixed(3, secs(5))
    }

    async fn handle(&self, turn: &mut Turn<Self>, message: MailerMsg) -> HandlerResult {
        mail(&self.0, turn, message).await
    }
}

/// The same type without a policy.
struct Plain(Runs);

impl Actor for Plain {
    type Ref = Mailer;
    type State = NoState;
    const MAX_TURN: Option<Duration> = Some(Duration::from_secs(60));

    async fn handle(&self, turn: &mut Turn<Self>, message: MailerMsg) -> HandlerResult {
        mail(&self.0, turn, message).await
    }
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

struct Harness {
    test: TestActors,
    runs: Runs,
}

impl Harness {
    async fn new<A: Actor<Ref = Mailer, State = NoState>>(actor: fn(Runs) -> A) -> Self {
        let runs = Runs::default();
        let hosted = actor(runs.clone());
        let test = TestActors::builder().with(|node| node.host(hosted)).build().await.unwrap();
        test.create(&mailer(), &NoState {}).await;
        Self { test, runs }
    }

    /// Sends `message`, lets ten minutes pass, and gives its record.
    async fn record(&self, message: MailerMsg) -> OutcomeRecord {
        let sent = self.test.send(&mailer(), message).await;
        self.test.advance_time_by(secs(600)).await;
        self.test.outcome(&sent).await.expect("it ended")
    }

    /// When each run of a message of type `name` began.
    fn runs(&self, name: &str) -> Vec<u64> {
        self.runs.lock().unwrap().iter().filter(|(of, _)| of == name).map(|(_, at)| *at).collect()
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_without_a_policy_is_tried_as_its_type_says_and_then_fails() {
    let h = Harness::new(Patient).await;
    let sent = h.test.send(&mailer(), MailerMsg::Mail { times: 9 }).await;
    h.test.run_until_idle().await;
    let Some(MessageStatus::Pending(waiting)) = h.test.system().status(&sent.id).await.unwrap() else {
        panic!("it waits for its second run")
    };
    assert_eq!((waiting.failures, waiting.last_error.as_deref()), (1, Some("failure 1")));
    assert_eq!(time::between(h.test.now(), waiting.deliver_at), secs(5));

    h.test.advance_time_by(secs(600)).await;

    assert_eq!(h.runs("Mail"), [0, 5, 10]);
    let record = h.test.outcome(&sent).await.unwrap();
    assert_eq!((record.status, record.error.as_deref()), (OutcomeStatus::Failed, Some("failure 3")));
    assert_eq!((record.envelope.failures, record.envelope.retry), (2, None));
}

#[tokio::test(start_paused = true)]
async fn a_policy_of_the_sender_wins_over_the_type() {
    for (policy, runs, error) in [
        (RetryPolicy::none(), 1, "run 1"),
        (RetryPolicy::fixed(2, secs(1)), 2, "run 2"),
        (RetryPolicy::fixed(6, secs(1)), 6, "run 6"),
    ] {
        let test = TestActors::builder().with(|node| node.host(Hopeless)).build().await.unwrap();
        test.create(&Hopeful, &NoState {}).await;
        let sent = test.send_with(&Hopeful, HopefulMsg::Try, SendOptions::new().retry(policy.clone())).await;
        test.advance_time_by(secs(600)).await;
        let record = test.outcome(&sent).await.unwrap();
        assert_eq!((record.status, record.error.as_deref()), (OutcomeStatus::Failed, Some(error)));
        assert_eq!((record.envelope.attempt, record.envelope.retry), (runs, Some(policy)));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Hopeful;

impl ActorRef for Hopeful {
    const TYPE: &'static str = "hopeful";
    type Message = HopefulMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum HopefulMsg {
    Try,
}

/// Fails at every run, with a type policy of three runs.
struct Hopeless;

impl Actor for Hopeless {
    type Ref = Hopeful;
    type State = NoState;

    fn retry() -> RetryPolicy {
        RetryPolicy::fixed(3, secs(5))
    }

    async fn handle(&self, turn: &mut Turn<Self>, _: HopefulMsg) -> HandlerResult {
        Err(HandlerError::msg(format!("run {}", turn.message().failures + 1)))
    }
}

#[tokio::test(start_paused = true)]
async fn a_type_without_a_policy_runs_a_message_once() {
    let h = Harness::new(Plain).await;
    let record = h.record(MailerMsg::Mail { times: 1 }).await;
    assert_eq!((record.status, record.error.as_deref()), (OutcomeStatus::Failed, Some("failure 1")));
    assert_eq!((h.runs("Mail"), record.envelope.failures), (vec![0], 0));
}

/// What a sender's policy does not repeat, a type's does not either; a timeout both do.
#[tokio::test(start_paused = true)]
async fn a_permanent_failure_ends_the_message_at_once_and_a_timeout_is_tried_again() {
    let h = Harness::new(Patient).await;
    let refused = h.record(MailerMsg::Refuse).await;
    assert_eq!((refused.status, h.runs("Refuse").len()), (OutcomeStatus::Failed, 1));
    let hung = h.record(MailerMsg::Hang).await;
    assert_eq!((hung.status, hung.envelope.last_error.as_deref()), (OutcomeStatus::Done, Some("timeout")));
    assert_eq!(h.runs("Hang"), [600, 665], "a minute and the pause later");
}

#[tokio::test(start_paused = true)]
async fn the_policy_covers_sends_of_a_turn_the_copy_of_an_operator_and_notifications() {
    let h = Harness::new(Patient).await;
    h.record(MailerMsg::Pass { times: 1 }).await;
    assert_eq!(h.runs("Mail"), [0, 5], "a send of a turn");

    let failed = h.record(MailerMsg::Mail { times: 9 }).await;
    let RetryResult::Accepted(copy) = h.test.system().retry_message(&failed.message_id).await.unwrap() else {
        panic!("the copy is sent")
    };
    h.test.advance_time_by(secs(600)).await;
    let record = h.test.outcome(&copy).await.unwrap();
    assert_eq!((record.status, record.envelope.failures), (OutcomeStatus::Failed, 2), "the copy of an operator");

    let other = Mailer("other".into());
    h.test.create(&other, &NoState {}).await;
    h.record(MailerMsg::Watch { id: "other".into() }).await;
    h.test.send(&other, MailerMsg::Refuse).await;
    h.test.advance_time_by(secs(600)).await;
    assert_eq!(h.runs("Failed").len(), 2, "a notification that failed once");
}

#[test]
fn the_contract_and_its_hash_do_not_change_with_a_policy() {
    let (with, without) = (contract_of::<Patient>().unwrap(), contract_of::<Plain>().unwrap());
    assert_eq!((with.to_json(), with.hash()), (without.to_json(), without.hash()));
}
