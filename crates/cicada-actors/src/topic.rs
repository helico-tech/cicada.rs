//! The topic (ADR 0028): an actor that keeps subscribers and sends each published message to all of them, each in a
//! turn of its own.

use cicada::message::MessageFamily;
use cicada::prelude::*;
use cicada::turn::TurnError;
use cicada::{Failed, FailureCause, Stopped};
use serde::{Deserialize, Serialize};

use crate::supervisor::retry_policy;
use crate::{EncodeError, StoredMessage};

/// A topic, `cicada.topic/<name>`: the name of the topic.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Topic {
    /// The name of the topic: the key of its address.
    pub name: String,
}

impl Topic {
    /// The topic named `name`.
    pub fn named(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl ActorRef for Topic {
    const TYPE: &'static str = "cicada.topic";
    type Message = TopicMsg;
}

/// The messages of a [`Topic`]. `Deliver` is its own: it acts on one only when it sent it itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
pub enum TopicMsg {
    /// Adds a subscriber, and watches the topic itself. A subscriber already there keeps its place, and its retry policy
    /// becomes this one.
    Subscribe {
        /// The subscriber.
        subscriber: ActorAddress,
        /// The retry policy of each delivery to it; absent: that of its actor type, one attempt unless it says
        /// otherwise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry: Option<RetryPolicy>,
    },
    /// Removes a subscriber, with its retry policy.
    Unsubscribe {
        /// The subscriber.
        subscriber: ActorAddress,
    },
    /// Sends the topic one `Deliver` for each subscriber, with the correlation id of the publish, and watches the topic
    /// itself when it has a subscriber.
    Publish {
        /// The message for the subscribers.
        message: StoredMessage,
    },
    /// Sends the message to one subscriber, when it is still a subscriber. Sent by the topic to itself, with a retry
    /// policy.
    Deliver {
        /// The subscriber.
        subscriber: ActorAddress,
        /// The message.
        message: StoredMessage,
    },
    /// A message of the topic itself ended `failed`: a `Deliver` whose commit was rejected drops its subscriber, which
    /// is not there. Only a notification that the store wrote counts: one that a client sent drops nobody.
    Failed(Failed),
    /// Ignored.
    Stopped(Stopped),
}

impl TopicMsg {
    /// A `Subscribe` of `subscriber` without a retry policy: a delivery follows the policy of its actor type
    /// ([`Actor::retry`]), one attempt unless it says otherwise.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::TopicMsg;
    ///
    /// let subscribe = TopicMsg::subscribe(ActorAddress::parse("worker/a")?);
    /// assert_eq!(serde_json::to_value(&subscribe)?, serde_json::json!({"type": "Subscribe", "subscriber": "worker/a"}));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn subscribe(subscriber: ActorAddress) -> Self {
        TopicMsg::Subscribe { subscriber, retry: None }
    }

    /// A `Subscribe` of `subscriber` whose deliveries carry `policy`, so a failed turn of one is tried again.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use cicada::prelude::*;
    /// use cicada_actors::TopicMsg;
    ///
    /// let policy = RetryPolicy::fixed(3, Duration::from_secs(5));
    /// let subscribe = TopicMsg::subscribe_with_retry(ActorAddress::parse("outlet/jira")?, policy);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn subscribe_with_retry(subscriber: ActorAddress, policy: RetryPolicy) -> Self {
        TopicMsg::Subscribe { subscriber, retry: Some(policy) }
    }

    /// A `Publish` of `message`, a message of some family. A value that serde cannot encode, or that has no JSON Schema,
    /// does not compile; a value that is not a message family (an enum with `#[serde(tag = "type")]`) is refused with
    /// [`EncodeError`]. The families of the subscribers cannot be known.
    ///
    /// ```
    /// # use cicada::prelude::*;
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    /// # #[serde(tag = "type")]
    /// # enum OrderMsg { Shipped { id: u32 } }
    /// use cicada_actors::TopicMsg;
    ///
    /// let publish = TopicMsg::publish(OrderMsg::Shipped { id: 7 })?;
    /// # Ok::<(), cicada_actors::EncodeError>(())
    /// ```
    ///
    /// A value without serde and a schema does not compile:
    ///
    /// ```compile_fail
    /// use cicada_actors::TopicMsg;
    ///
    /// struct Shipped {
    ///     id: u32,
    /// }
    ///
    /// let publish = TopicMsg::publish(Shipped { id: 7 });
    /// ```
    pub fn publish<M: MessageFamily>(message: M) -> Result<Self, EncodeError> {
        Ok(TopicMsg::Publish { message: StoredMessage::of(&message)? })
    }
}

/// The state of a [`Topic`]: its subscribers, in the order they subscribed, each once, and the retry policy of each
/// that has one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TopicState {
    /// The subscribers.
    #[serde(default)]
    pub subscribers: Vec<ActorAddress>,
    /// The retry policy of each subscriber that gave one, at most one entry per subscriber.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retries: Vec<SubscriberRetry>,
}

impl TopicState {
    /// The retry policy of `subscriber`'s deliveries, if it has one.
    pub fn retry_of(&self, subscriber: &ActorAddress) -> Option<&RetryPolicy> {
        self.retries.iter().find(|r| &r.subscriber == subscriber).map(|r| &r.retry)
    }

    /// Sets the policy of `subscriber`, or removes it for `None`.
    fn set_retry(&mut self, subscriber: &ActorAddress, retry: Option<RetryPolicy>) {
        self.retries.retain(|r| &r.subscriber != subscriber);
        if let Some(retry) = retry {
            self.retries.push(SubscriberRetry { subscriber: subscriber.clone(), retry });
        }
    }

    /// Removes `subscriber` and its policy.
    fn remove(&mut self, subscriber: &ActorAddress) {
        self.subscribers.retain(|s| s != subscriber);
        self.retries.retain(|r| &r.subscriber != subscriber);
    }
}

/// The retry policy of one subscriber's deliveries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubscriberRetry {
    /// The subscriber.
    pub subscriber: ActorAddress,
    /// The retry policy of each delivery to it.
    pub retry: RetryPolicy,
}

/// The topic type. It delivers to each subscriber in a turn of its own, so a subscriber that is gone fails its own
/// delivery and nobody else's; it drops that subscriber when it is told of the failure through the watch on itself,
/// which each `Subscribe` and each `Publish` to somebody sets, so the subscribers of its first state are dropped too.
/// It does not watch its subscribers. A delivery whose send is refused at the call (no registered type, or a type that
/// does not take the message) is refused for good, sends nothing and keeps the subscriber; one whose read of the store
/// fails is tried again. One subscriber gets the messages in the order they were published, but for a delivery that was
/// tried again.
///
/// A subscriber may give a retry policy in its `Subscribe`; each delivery to it is sent with that policy, read when the
/// delivery runs, so its failed turns are tried again before the message ends `failed`. Without one, the policy of
/// the subscriber's type ([`Actor::retry`]) counts, one attempt unless it says otherwise. A retried turn runs later, so
/// later deliveries can overtake it at the subscriber.
#[derive(Debug, Clone, Copy, Default)]
pub struct TopicActor;

impl Actor for TopicActor {
    type Ref = Topic;
    type State = TopicState;

    async fn handle(&self, turn: &mut Turn<Self>, message: TopicMsg) -> HandlerResult {
        match message {
            TopicMsg::Subscribe { subscriber, retry } => {
                let state = turn.state();
                let known = state.subscribers.contains(&subscriber);
                if !known || state.retry_of(&subscriber) != retry.as_ref() {
                    let state = turn.state_mut();
                    if !known {
                        state.subscribers.push(subscriber.clone());
                    }
                    state.set_retry(&subscriber, retry);
                }
                let itself = turn.self_address().clone();
                turn.watch(&itself)?;
            }
            TopicMsg::Unsubscribe { subscriber } => {
                let state = turn.state();
                if state.subscribers.contains(&subscriber) || state.retry_of(&subscriber).is_some() {
                    turn.state_mut().remove(&subscriber);
                }
            }
            TopicMsg::Publish { message } => {
                let correlation_id = turn.message().correlation_id.clone();
                // A topic created with its subscribers handled no `Subscribe`, so nothing else set this watch.
                if !turn.state().subscribers.is_empty() {
                    let itself = turn.self_address().clone();
                    turn.watch(&itself)?;
                }
                for subscriber in turn.state().subscribers.clone() {
                    let mut options = SendOptions::new().retry(retry_policy());
                    options.correlation_id = correlation_id.clone();
                    turn.send_self_with(TopicMsg::Deliver { subscriber, message: message.clone() }, options)?;
                }
            }
            TopicMsg::Deliver { subscriber, message } => {
                let own = turn.message().from.as_ref() == Some(turn.self_address());
                if own && turn.state().subscribers.contains(&subscriber) {
                    deliver(turn, &subscriber, message).await?;
                }
            }
            TopicMsg::Failed(failed) if turn.message().notification => dropped(turn, &failed),
            TopicMsg::Failed(_) => {}
            TopicMsg::Stopped(_) => {}
        }
        Ok(())
    }
}

/// Sends `message` to `subscriber` with its retry policy, read now, and this delivery's correlation id.
async fn deliver(turn: &mut Turn<TopicActor>, subscriber: &ActorAddress, message: StoredMessage) -> HandlerResult {
    let mut options = SendOptions::new();
    options.retry = turn.state().retry_of(subscriber).cloned();
    options.correlation_id = turn.message().correlation_id.clone();
    match turn.send_raw(subscriber, &message.message_type, message.payload, options).await {
        Ok(_) => Ok(()),
        // Tried again by the retry policy of the delivery.
        Err(e @ TurnError::Store(_)) => Err(e.into()),
        // A publisher's mistake must not drop the subscriber: refused for good, and shown.
        Err(e) => Err(HandlerError::permanent_from(e)),
    }
}

/// Drops the subscriber of a `Deliver` that the topic sent itself and whose commit was rejected: it is not there.
fn dropped(turn: &mut Turn<TopicActor>, failed: &Failed) {
    let itself = turn.self_address();
    if &failed.actor != itself || failed.from.as_ref() != Some(itself) || failed.cause != FailureCause::Commit {
        return;
    }
    let Ok(TopicMsg::Deliver { subscriber, .. }) =
        cicada::message::decode::<TopicMsg>(&failed.message_type, &failed.payload)
    else {
        return;
    };
    let state = turn.state();
    if state.subscribers.contains(&subscriber) || state.retry_of(&subscriber).is_some() {
        turn.state_mut().remove(&subscriber);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cicada::retry::Backoff;

    use super::*;

    fn at(name: &str) -> ActorAddress {
        ActorAddress::parse(name).unwrap()
    }

    fn policy(attempts: u32) -> RetryPolicy {
        RetryPolicy::new(attempts, Backoff::Fixed { delay: Duration::from_secs(1) }).unwrap()
    }

    #[test]
    fn a_policy_is_set_replaced_and_removed_per_subscriber() {
        let mut state = TopicState { subscribers: vec![at("worker/a"), at("worker/b")], retries: Vec::new() };
        state.set_retry(&at("worker/a"), Some(policy(3)));
        state.set_retry(&at("worker/b"), Some(policy(2)));
        state.set_retry(&at("worker/a"), Some(policy(5)));
        assert_eq!(state.retries.len(), 2, "one entry per subscriber");
        assert_eq!(state.retry_of(&at("worker/a")), Some(&policy(5)));
        state.set_retry(&at("worker/b"), None);
        assert_eq!(state.retry_of(&at("worker/b")), None);
        state.remove(&at("worker/a"));
        assert_eq!((state.subscribers, state.retries), (vec![at("worker/b")], vec![]));
    }

    #[test]
    fn state_and_subscribe_without_a_policy_decode_and_encode_as_before() {
        let old = serde_json::json!({"subscribers": ["worker/a"]});
        let state: TopicState = serde_json::from_value(old.clone()).unwrap();
        assert!(state.retries.is_empty() && state.retry_of(&at("worker/a")).is_none());
        assert_eq!(serde_json::to_value(&state).unwrap(), old);
        let subscribe = serde_json::json!({"type": "Subscribe", "subscriber": "worker/a"});
        let decoded: TopicMsg = serde_json::from_value(subscribe.clone()).unwrap();
        assert_eq!(decoded, TopicMsg::subscribe(at("worker/a")));
        assert_eq!(serde_json::to_value(&decoded).unwrap(), subscribe);
    }
}
