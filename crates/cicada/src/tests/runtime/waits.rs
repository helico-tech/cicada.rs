//! `ActorSystem::send_and_wait` when the store is slow or fails in its send: one deadline for the send and the wait, and
//! an error that names the message, which may have been accepted. The other waits are in `tests/waits.rs`.

use std::time::Duration;

use super::common::*;
use crate::ActorApiError;
use crate::store::{Backend, EnqueueResult, MessageId, OutgoingMessage, Store, StoreError, StoreResult};
use async_trait::async_trait;
use tokio::time::Instant;

const SECOND: Duration = Duration::from_secs(1);

/// What a send does once the store took the message.
enum Answer {
    After(Duration),
    Never,
    Unavailable,
}

#[async_trait]
impl Faults for Answer {
    async fn enqueue(&self, inner: &dyn Backend, message: OutgoingMessage) -> StoreResult<EnqueueResult> {
        let result = inner.enqueue(message).await;
        match self {
            Answer::After(pause) => tokio::time::sleep(*pause).await,
            Answer::Never => std::future::pending().await,
            Answer::Unavailable => return Err(StoreError::unavailable("connection lost")),
        }
        result
    }
}

/// `send_and_wait` for at most 5 s on a node whose sends `answer` so and that runs no turns: the error, how long the
/// call took, and the id of the message in the store.
async fn sent(answer: Answer) -> (ActorApiError, Duration, MessageId) {
    let memory = Store::memory();
    let system = node(Faulty::new(memory.clone(), answer), "n").host(CounterActor).build();
    let counter = Counter::new("c");
    system.create(&counter, &CounterState::default()).await.unwrap();
    let started = Instant::now();
    let error = system.send_and_wait(&counter, CounterMsg::Add { n: 1 }, 5 * SECOND).await.unwrap_err();
    let took = started.elapsed();
    let mailbox = memory.pending(&counter.address(), None, 10).await.unwrap();
    let [message] = mailbox.items.as_slice() else { panic!("one message: {mailbox:?}") };
    (error, took, message.id.clone())
}

#[tokio::test(start_paused = true)]
async fn a_send_without_an_answer_ends_at_the_deadline_and_names_the_message() {
    let (error, took, id) = sent(Answer::Never).await;
    let why = format!("the send had no answer after 5s; message {id} may have been accepted");
    assert_eq!((error, took), (ActorApiError::TimedOut(why), 5 * SECOND));
}

#[tokio::test(start_paused = true)]
async fn the_time_of_a_slow_send_counts() {
    let (error, took, id) = sent(Answer::After(3 * SECOND)).await;
    let why = format!("message {id} had not ended after 5s: it is pending");
    assert_eq!((error, took), (ActorApiError::TimedOut(why), 5 * SECOND));
}

#[tokio::test(start_paused = true)]
async fn an_unavailable_send_is_not_tried_again_and_names_the_message() {
    let (error, took, id) = sent(Answer::Unavailable).await;
    let ActorApiError::Unavailable(why) = &error else { panic!("{error:?}") };
    assert!(why.ends_with(&format!("connection lost; message {id} may have been accepted")), "{why}");
    assert_eq!(took, Duration::ZERO);
}
