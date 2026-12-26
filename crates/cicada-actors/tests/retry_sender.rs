//! A failed message that is sent again keeps its sender (ADR 0134), on virtual time with `TestActors`: a flow that
//! waits for a flow it started takes the `Reply` of that flow, whichever way it is sent again.

use std::cell::Cell;
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::{FailureSelection, RetryResult, Worker};
use cicada::store::{Message, OutcomeStatus};
use cicada::{ActorSystem, OutcomesQuery, WatchTarget};
use cicada_actors::{
    DeadLetters, DeadLettersActor, DeadLettersMsg, DeadLettersState, Flow, FlowActor, FlowMsg, FlowOutcome, FlowRun,
    FlowState, FlowStatus, Step, Target,
};
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};

const DAY: Duration = Duration::from_secs(24 * 3600);

thread_local! {
    /// Whether the code of this node cannot read the input of a [`Parent`], so that each turn of it fails for good.
    static UNREADABLE: Cell<bool> = const { Cell::new(false) };
    /// Whether a [`Child`] fails.
    static BROKEN: Cell<bool> = const { Cell::new(false) };
}

/// The input of a [`Parent`].
#[derive(Clone, Serialize, JsonSchema)]
struct Order(String);

impl<'de> Deserialize<'de> for Order {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let order = String::deserialize(deserializer)?;
        if UNREADABLE.get() { Err(serde::de::Error::custom("no such order")) } else { Ok(Self(order)) }
    }
}

struct Child;

impl Flow for Child {
    const TYPE: &'static str = "test.child";
    type Input = String;
    type Output = String;

    async fn run(&self, _step: &mut Step, order: String) -> Result<String, HandlerError> {
        if BROKEN.get() { Err(HandlerError::permanent("no bricks")) } else { Ok(format!("{order} is built")) }
    }
}

/// Starts a [`Child`] and ends with its output.
struct Parent;

impl Flow for Parent {
    const TYPE: &'static str = "test.parent";
    type Input = Order;
    type Output = String;

    async fn run(&self, step: &mut Step, order: Order) -> Result<String, HandlerError> {
        let (run, initial) = (FlowRun::<Child>::named(&order.0), FlowState::new(order.0.clone()));
        let child = step.request_flow::<Child>("child", Target::child(&run, &initial)).await?;
        match step.wait("child-ended", &child).await? {
            FlowOutcome::FlowDone { output, .. } => Ok(output),
            other => Err(HandlerError::permanent(format!("{other:?}"))),
        }
    }
}

fn parent() -> FlowRun<Parent> {
    FlowRun::named("o1")
}

async fn state(test: &TestActors) -> FlowState<Order, String> {
    test.state(&parent()).await
}

/// A node whose parent waits for its child, and the `Reply` of that child, which failed for good and is a letter. The
/// dead letters run in a worker of their own when `remote`.
async fn waiting(remote: bool) -> (TestActors, Option<Worker>, Message) {
    let test = TestActors::builder()
        .with(move |node| {
            let node = node.host(FlowActor::new(Parent)).host(FlowActor::new(Child));
            if remote { node } else { node.host(DeadLettersActor::default()) }
        })
        .retention(DAY)
        .build()
        .await
        .unwrap();
    let worker = if remote {
        let worker = Worker::builder(test.system().clone()).host(DeadLettersActor::default()).build();
        worker.initialize().await.unwrap();
        Some(worker)
    } else {
        None
    };
    let letters = DeadLetters::default();
    test.create(&letters, &DeadLettersState::default()).await;
    let watched = WatchTarget::parse("test.parent").unwrap();
    test.system().watch(&watched, &letters.address().unwrap()).await.unwrap();

    test.create(&parent(), &FlowState::<_, String>::new(Order("o1".to_owned()))).await;
    test.send(&parent(), FlowMsg::Continue).await;
    let reply = loop {
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the parent waits and the child ends");
        match test.pending(&parent()).await.as_slice() {
            [reply] if reply.message_type == "Reply" => break reply.clone(),
            _ => {}
        }
    };
    UNREADABLE.set(true);
    run(&test, worker.as_ref()).await;
    UNREADABLE.set(false);
    let ended = test.system().outcome(&reply.id).await.unwrap().expect("an outcome");
    assert_eq!((ended.status, state(&test).await.status), (OutcomeStatus::Failed, FlowStatus::Running));
    assert_eq!(reply.from, Some(FlowRun::<Child>::named("o1").address().unwrap()));
    (test, worker, reply)
}

/// Runs every due turn, those of the dead letters in their worker too.
async fn run(test: &TestActors, worker: Option<&Worker>) {
    loop {
        test.run_until_idle().await;
        match worker {
            Some(worker) if worker.run_due_turns(10).await.unwrap() > 0 => {}
            _ => return,
        }
    }
}

async fn redrive(test: &TestActors, worker: Option<&Worker>, failed: &Message) -> Message {
    let letters = DeadLetters::default();
    test.system().pause_mailbox(&failed.to).await.unwrap();
    test.send(&letters, DeadLettersMsg::Redrive { message_id: failed.id.clone() }).await;
    run(test, worker).await;
    let sent = test.state::<_, DeadLettersState>(&letters).await.letters[&failed.id].redriven_as.clone();
    let sent = sent.expect("a redrive sent it");
    let pending = test.pending_at(&failed.to).await;
    test.system().resume_mailbox(&failed.to).await.unwrap();
    pending.into_iter().find(|m| m.id == sent).expect("it waits")
}

#[tokio::test(start_paused = true)]
async fn a_parent_ends_with_the_reply_of_its_child_that_failed_and_was_sent_again() {
    for way in ["by id", "by ids", "by filter", "redrive", "redrive in a worker"] {
        let (test, worker, reply) = waiting(way == "redrive in a worker").await;
        let system: &ActorSystem = test.system();
        match way {
            "by id" => {
                let RetryResult::Accepted(copy) = system.retry_message(&reply.id).await.unwrap() else {
                    panic!("{way}")
                };
                assert_eq!((&copy.from, copy.caused_by.as_ref()), (&reply.from, Some(&reply.id)));
            }
            "by ids" | "by filter" => {
                let selection = match way {
                    "by ids" => FailureSelection::Ids(vec![reply.id.clone()]),
                    _ => FailureSelection::Matching(OutcomesQuery::new().prefix("test.parent/")),
                };
                assert_eq!(system.bulk_retry(selection).await.unwrap().affected, 1, "{way}");
            }
            _ => {
                let copy = redrive(&test, worker.as_ref(), &reply).await;
                assert_eq!(copy.from, reply.from, "{way}");
                let failed = system.outcome(&reply.id).await.unwrap().expect("its outcome is kept");
                assert_eq!(failed.retried_by, Some(copy.id), "{way}: no longer an open failure");
            }
        }
        run(&test, worker.as_ref()).await;
        let ended = state(&test).await;
        assert_eq!((ended.status, ended.output.as_deref()), (FlowStatus::Done, Some("o1 is built")), "{way}");
    }
}

/// A letter outlives the outcome of its message. Without it nothing proves who sent the message: the redrive comes from
/// the dead letters, and the run ignores it.
#[tokio::test(start_paused = true)]
async fn a_redrive_after_the_outcome_is_gone_comes_from_the_dead_letters() {
    let (test, _, reply) = waiting(false).await;
    test.advance_time_by(2 * DAY).await;
    assert_eq!(test.system().outcome(&reply.id).await.unwrap(), None);
    let copy = redrive(&test, None, &reply).await;
    assert_eq!(copy.from, Some(DeadLetters::default().address().unwrap()));
    run(&test, None).await;
    assert_eq!(state(&test).await.status, FlowStatus::Running);
}

/// The reply of a child that failed is refused too, and somebody retries the child before that reply is sent again. The
/// run cannot see that the reply is outdated, so it fails with it; one retry of the parent, when the child has ended or
/// while it runs, repairs that. In the order of the guide, the reply first and then the parent, nobody retries the
/// child by hand.
#[tokio::test(start_paused = true)]
async fn an_outdated_reply_of_a_child_fails_the_parent_and_a_retry_of_the_parent_repairs_it() {
    for way in ["child first, ended", "child first, running", "reply first"] {
        BROKEN.set(true);
        let (test, _, reply) = waiting(false).await;
        BROKEN.set(false);
        let run = parent().handle(test.system());
        let child = FlowRun::<Child>::named("o1");
        if way != "reply first" {
            test.system().pause_mailbox(&child.address().unwrap()).await.unwrap();
            child.handle(test.system()).retry().await.unwrap();
        }
        let selection = FailureSelection::Matching(OutcomesQuery::new().prefix("test.parent/"));
        assert_eq!(test.system().bulk_retry(selection).await.unwrap().affected, 1, "{way}: {}", reply.id);
        test.run_until_idle().await;
        let failed = state(&test).await;
        assert_eq!(failed.status, FlowStatus::Failed, "{way}");
        assert!(failed.failure.as_deref().is_some_and(|f| f.contains("no bricks")), "{way}: {:?}", failed.failure);

        if way == "child first, ended" {
            test.system().resume_mailbox(&child.address().unwrap()).await.unwrap();
            test.run_until_idle().await;
            assert_eq!(state(&test).await.status, FlowStatus::Failed, "{way}: its wait was decided");
        }
        run.retry().await.unwrap();
        test.run_until_idle().await;
        if way == "child first, running" {
            test.system().resume_mailbox(&child.address().unwrap()).await.unwrap();
            test.run_until_idle().await;
        }
        let ended = state(&test).await;
        assert_eq!((ended.status, ended.output.as_deref()), (FlowStatus::Done, Some("o1 is built")), "{way}");
    }
}
