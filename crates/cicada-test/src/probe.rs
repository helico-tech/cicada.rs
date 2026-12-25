//! [`Probe`]: a fake actor for tests, which records what it receives and can answer with a reply.

use std::fmt;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, MutexGuard};

use cicada::message::{self, EncodedMessage, MessageError};
use cicada::store::Message;
use cicada::{Actor, ActorAddress, ActorRef, HandlerError, HandlerResult, SendOptions, Turn};
use serde::Serialize;

type Reply<M> = dyn Fn(&Received<M>) -> Option<ProbeReply> + Send + Sync;

/// A fake actor that stands in for the type of `R` in a test: host it in place of the real actor, with
/// `node.host(probe.clone())`, and read what reached it with [`Probe::received`].
///
/// Its state is a `serde_json::Value` that it never writes, so any initial state is accepted and a test keeps the real
/// actor's `create` calls. Clones share one record, kept in memory next to the test rather than in the store. A message
/// that cannot be decoded as `R::Message` never reaches a handler, so it is not recorded.
///
/// ```
/// # use cicada::prelude::*;
/// # use cicada_test::{Probe, ProbeReply, TestActors};
/// # use serde::{Deserialize, Serialize};
/// # #[derive(Debug, Clone, Serialize, Deserialize)]
/// # struct Pricing;
/// # impl ActorRef for Pricing { const TYPE: &'static str = "pricing"; type Message = PricingMsg; }
/// # #[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
/// # #[serde(tag = "type")]
/// # enum PricingMsg { QuoteRequest { sku: String } }
/// # #[tokio::main(flavor = "current_thread", start_paused = true)]
/// # async fn main() {
/// let pricing = Probe::<Pricing>::new();
/// let probe = pricing.clone();
/// let test = TestActors::builder().with(move |node| node.host(probe)).build().await.unwrap();
/// test.create(&Pricing, &NoState {}).await;
/// test.send(&Pricing, PricingMsg::QuoteRequest { sku: "apple".into() }).await;
/// test.run_until_idle().await;
/// assert_eq!(pricing.received()[0].message, PricingMsg::QuoteRequest { sku: "apple".into() });
/// # }
/// ```
pub struct Probe<R: ActorRef> {
    record: Arc<Mutex<Vec<Message>>>,
    reply: Option<Arc<Reply<R::Message>>>,
    _ref: PhantomData<fn() -> R>,
}

impl<R: ActorRef> Probe<R> {
    /// A probe that records each message and sends nothing.
    pub fn new() -> Self {
        Self { record: Arc::default(), reply: None, _ref: PhantomData }
    }

    /// A probe that records each message and answers it with the reply `reply` returns, if any. The reply is sent in
    /// the probe's turn and committed with it; a reply that cannot be sent fails the turn (see [`ProbeReply`]).
    pub fn replying(reply: impl Fn(&Received<R::Message>) -> Option<ProbeReply> + Send + Sync + 'static) -> Self {
        Self { record: Arc::default(), reply: Some(Arc::new(reply)), _ref: PhantomData }
    }

    /// The messages that reached the probe, one entry per message in order of first arrival, decoded as
    /// `R::Message`. A message handled again (a turn that did not commit) keeps its place.
    pub fn received(&self) -> Vec<Received<R::Message>> {
        self.lock()
            .iter()
            .map(|message| Received {
                message: message::decode(&message.message_type, &message.payload)
                    .expect("a recorded message was decoded at delivery"),
                from: message.from.clone(),
                to: message.to.clone(),
                correlation_id: message.correlation_id.clone(),
            })
            .collect()
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Message>> {
        self.record.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn record(&self, message: &Message) {
        let mut record = self.lock();
        match record.iter_mut().find(|m| m.id == message.id) {
            Some(entry) => *entry = message.clone(),
            None => record.push(message.clone()),
        }
    }
}

impl<R: ActorRef> Default for Probe<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: ActorRef> Clone for Probe<R> {
    fn clone(&self) -> Self {
        Self { record: self.record.clone(), reply: self.reply.clone(), _ref: PhantomData }
    }
}

impl<R: ActorRef> fmt::Debug for Probe<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Probe")
            .field("type", &R::TYPE)
            .field("received", &self.lock().len())
            .field("replying", &self.reply.is_some())
            .finish()
    }
}

impl<R: ActorRef> Actor for Probe<R> {
    type Ref = R;
    type State = serde_json::Value;

    async fn handle(&self, turn: &mut Turn<Self>, message: R::Message) -> HandlerResult {
        let envelope = turn.message().clone();
        self.record(&envelope);
        let Some(reply) = &self.reply else { return Ok(()) };
        let received = Received {
            message,
            from: envelope.from.clone(),
            to: envelope.to.clone(),
            correlation_id: envelope.correlation_id.clone(),
        };
        let Some(answer) = reply(&received) else { return Ok(()) };
        let to = match answer.to {
            Target::Sender => received.from.clone().ok_or_else(|| {
                HandlerError::msg(format!(
                    "Probe reply to the sender of message {} ({}): the message has no sender",
                    envelope.id, envelope.message_type
                ))
            })?,
            Target::Address(address) => address,
        };
        let encoded =
            answer.message.map_err(|e| HandlerError::msg(format!("Probe reply to {to} cannot be encoded: {e}")))?;
        let correlation_id = answer.correlation_id.or(received.correlation_id);
        let options = SendOptions { correlation_id, ..SendOptions::new() };
        turn.send_raw(&to, &encoded.message_type, encoded.payload, options)
            .await
            .map_err(|e| HandlerError::msg(format!("Probe reply to {to} refused: {e}")))?;
        Ok(())
    }
}

/// A message as a [`Probe`] received it.
#[derive(Debug, Clone, PartialEq)]
pub struct Received<M> {
    /// The message, decoded as the probe's message family.
    pub message: M,
    /// The sending instance, or `None` for a send from outside an actor.
    pub from: Option<ActorAddress>,
    /// The probe instance that received it.
    pub to: ActorAddress,
    /// The message's correlation id.
    pub correlation_id: Option<String>,
}

/// The reply a [`Probe`] sends for a message: a value of a message family (an enum with `#[serde(tag = "type")]`) and
/// where it goes. It carries the request's correlation id unless [`Self::correlation_id`] sets one.
///
/// A reply that cannot be sent fails the probe's turn with an error naming the cause, and the message stays recorded:
/// a value that does not encode as a message family, [`Self::to_sender`] for a message without a sender, or an address
/// whose type is not registered or does not accept the value's type. A reply to an absent instance fails the turn at
/// commit, unless its type has a first state ([`Actor::create_on_send`]): then the reply creates it, as any send does.
#[derive(Debug, Clone)]
pub struct ProbeReply {
    to: Target,
    message: Result<EncodedMessage, MessageError>,
    correlation_id: Option<String>,
}

#[derive(Debug, Clone)]
enum Target {
    Sender,
    Address(ActorAddress),
}

impl ProbeReply {
    /// `value` for the sender of the received message.
    pub fn to_sender<M: Serialize>(value: &M) -> Self {
        Self { to: Target::Sender, message: message::encode(value), correlation_id: None }
    }

    /// `value` for `address`, such as one the received message carries.
    pub fn to<M: Serialize>(address: ActorAddress, value: &M) -> Self {
        Self { to: Target::Address(address), message: message::encode(value), correlation_id: None }
    }

    /// Sends the reply with `id` as its correlation id instead of the request's.
    pub fn correlation_id(mut self, id: impl Into<String>) -> Self {
        self.correlation_id = Some(id.into());
        self
    }
}
