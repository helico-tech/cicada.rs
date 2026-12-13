//! The ready-made app tool (ADR 0097, part 9): [`ActorTools`], a [`ToolProvider`] whose tools are answered by actors.
//! A call becomes a message to the actor the host names, with a reply route to a [`ToolInbox`] of the call's own; the
//! first reply in that inbox is the tool's answer.

use std::time::Duration;

use async_trait::async_trait;
use cicada::message::{self, EncodedMessage};
use cicada::prelude::*;
use cicada::{CreateActorResult, OpError, SendResult};
use cicada_actors::ReplyRoute;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tools::{ToolCall, ToolDef, ToolError, ToolProvider};

/// The shortest time limit of a tool.
const MIN_LIMIT: Duration = Duration::from_secs(1);

/// The longest time limit of a tool: under the door's 120 seconds per call, so the door gets the tool's own answer.
const MAX_LIMIT: Duration = Duration::from_secs(110);

/// How long an inbox stays after its tool's limit, for a second or a late reply: ten minutes.
const INBOX_GRACE: Duration = Duration::from_secs(600);

/// How often a call reads its inbox while it waits.
const POLL: Duration = Duration::from_millis(200);

/// What a target answers a tool call with, sent through the [`ReplyRoute`] its message carries:
/// `{"type": "result", "value": …}` or `{"type": "error", "message": "…"}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToolReply {
    /// The tool's value, which the agent gets as the tool's answer.
    Result {
        /// Any JSON value: a string as text, an object also as structured content.
        value: Value,
    },
    /// The tool's error, which the agent gets as a tool error with its text.
    Error {
        /// What went wrong, for the agent to read; never a secret.
        message: String,
    },
}

/// The inbox of one tool call, `cicada.tool-inbox/<key>`: an actor that [`ActorTools`] creates at a random key for
/// each call, and whose address the target's reply route names. Hosted with `.host(ActorTools::inbox())`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolInbox {
    /// The key of the inbox: random, one per call.
    pub key: String,
}

impl ToolInbox {
    /// The inbox `key`.
    pub fn named(key: impl Into<String>) -> Self {
        Self { key: key.into() }
    }
}

impl ActorRef for ToolInbox {
    const TYPE: &'static str = "cicada.tool-inbox";
    type Message = ToolInboxMsg;
}

/// The messages of a [`ToolInbox`]: a target's [`ToolReply`], as `result` or `error`, and the inbox's own `expire`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToolInboxMsg {
    /// A target's value; kept when it is the inbox's first reply, else ignored.
    Result {
        /// The tool's value.
        value: Value,
    },
    /// A target's error; kept when it is the inbox's first reply, else ignored.
    Error {
        /// The error's text.
        message: String,
    },
    /// Stops the inbox, which [`ActorTools`] sends it delayed by the tool's limit and ten minutes.
    Expire,
}

/// The state of a [`ToolInbox`]: the first reply, none yet when `null` or absent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolInboxState {
    /// The first reply the inbox got.
    #[serde(default)]
    pub reply: Option<ToolReply>,
}

/// The inbox type: it keeps the first reply in its state and ignores later ones, and stops itself at `expire`
/// (`Turn::stop`). Nothing deletes it sooner, so a second or a late reply still finds it; a reply after its expiry is a
/// send to an absent actor, which fails the replying turn.
#[derive(Debug, Clone, Copy, Default)]
pub struct ToolInboxActor;

impl Actor for ToolInboxActor {
    type Ref = ToolInbox;
    type State = ToolInboxState;

    async fn handle(&self, turn: &mut Turn<Self>, message: ToolInboxMsg) -> HandlerResult {
        let reply = match message {
            ToolInboxMsg::Result { value } => ToolReply::Result { value },
            ToolInboxMsg::Error { message } => ToolReply::Error { message },
            ToolInboxMsg::Expire => {
                turn.stop();
                return Ok(());
            }
        };
        if turn.state().reply.is_none() {
            turn.state_mut().reply = Some(reply);
        }
        Ok(())
    }
}

/// The target's address and its encoded message, or why the closure's ref or message cannot be sent.
type Outgoing = Result<(ActorAddress, EncodedMessage), String>;

/// A tool's closure, its target's type erased.
type Build = Box<dyn Fn(&ToolCall, ReplyRoute<ToolReply>) -> Result<Outgoing, ToolError> + Send + Sync>;

/// One tool of [`ActorTools`].
struct ActorTool {
    def: ToolDef,
    limit: Duration,
    build: Build,
}

/// The ready-made [`ToolProvider`] of ADR 0097's `ActorTool`: each tool's call is a message to an actor, and that
/// actor's reply is the tool's answer, so an app offers a tool by writing an actor. Serve it with
/// [`AgentRuns::tools_router`](crate::AgentRuns::tools_router), and host its inbox type with
/// `.host(ActorTools::inbox())` on every node that runs turns.
///
/// **A call.** The tool's closure gets the [`ToolCall`] and a [`ReplyRoute<ToolReply>`] to the call's own
/// [`ToolInbox`], and gives the target, any [`ActorRef`], with its message; or a [`ToolError`], which the agent gets as
/// it is, and nothing is sent. `ActorTools` then creates the inbox and sends it `expire` delayed by the tool's limit and
/// ten minutes, the two on a task of their own, so that a request dropped in between (the door's connection closes)
/// still leaves the inbox its expiry; then it sends the target its message. It reads the inbox every 200 ms: a
/// [`ToolReply::Result`] is the tool's value, a [`ToolReply::Error`] a tool error with its text, and no reply within
/// the limit the tool error `no answer came within 30 seconds`, for a limit of 30 seconds; when the last read before
/// the limit failed, or found a state it could not decode, the error says so instead: `the tool lookup could not read
/// its call's inbox; see the node's log`, where the first failed read is logged. A create or a send that
/// fails is a tool error naming what failed (`the tool lookup could not create its inbox; see the node's log`), as is
/// a setup task that panicked; the cause is in the node's log, never in the answer.
///
/// **The inbox's life.** The inbox keeps the first reply and ignores later ones, and stops itself at its expiry; a
/// reply after that is a send to an absent actor, which fails the replying turn and everything it did. A target that
/// may reply later than the limit and ten minutes, or whose work must stand when the reply fails, commits its work and
/// replies from a turn of its own: a message to itself, whose turn sends only the reply. A dropped request sends
/// nothing more and stops reading, and its inbox ends at its expiry; but a node that stops or crashes between the
/// inbox's create and its `expire` leaves the inbox for good.
///
/// **A call may arrive twice.** An agent whose call ran past its limit may ask again: that is a second message with a
/// second inbox. Keep the target's effect safe to repeat, for example by a key the input carries; the call's `run`
/// comes along for that.
///
/// ```
/// use std::time::Duration;
///
/// use cicada::prelude::*;
/// use cicada_actors::ReplyRoute;
/// use cicada_agents::{ActorTools, ToolCall, ToolDef, ToolReply};
/// use serde::{Deserialize, Serialize};
/// use serde_json::{Value, json};
///
/// /// The order desk of the app.
/// #[derive(Clone, Serialize, Deserialize)]
/// struct OrderDesk(String);
///
/// impl ActorRef for OrderDesk {
///     const TYPE: &'static str = "shop.order-desk";
///     type Message = DeskMsg;
/// }
///
/// #[derive(Serialize, Deserialize, JsonSchema)]
/// #[serde(tag = "type")]
/// enum DeskMsg {
///     /// Looks up an order and replies with its status.
///     Lookup { input: Value, reply: ReplyRoute<ToolReply> },
/// }
///
/// /// The desk's handler answers through the route: `reply.send(turn, &ToolReply::Result { value }).await?`.
/// fn tools(system: ActorSystem) -> Result<ActorTools, String> {
///     let schema = json!({"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]});
///     ActorTools::new(system).tool(
///         ToolDef::new("lookup", "Looks up an order", schema)?,
///         Duration::from_secs(30),
///         |call: &ToolCall, reply: ReplyRoute<ToolReply>| {
///             Ok((OrderDesk("desk".into()), DeskMsg::Lookup { input: call.input.clone(), reply }))
///         },
///     )
/// }
/// # let _ = tools;
/// ```
pub struct ActorTools {
    system: ActorSystem,
    tools: Vec<ActorTool>,
}

impl std::fmt::Debug for ActorTools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let tools: Vec<(&str, Duration)> = self.tools.iter().map(|tool| (tool.def.name(), tool.limit)).collect();
        f.debug_struct("ActorTools").field("tools", &tools).finish_non_exhaustive()
    }
}

impl ActorTools {
    /// A provider without tools, whose calls go through `system`.
    pub fn new(system: ActorSystem) -> Self {
        Self { system, tools: Vec::new() }
    }

    /// The inbox type, which every node that runs turns hosts: `.host(ActorTools::inbox())`.
    pub fn inbox() -> ToolInboxActor {
        ToolInboxActor
    }

    /// Adds the tool `def`, whose call `message` turns into a target and its message, answered within `limit`. `Err`
    /// with why for a limit under 1 second or over 110 seconds, below the door's 120 seconds per call, and for a name
    /// added already.
    pub fn tool<R, F>(mut self, def: ToolDef, limit: Duration, message: F) -> Result<Self, String>
    where
        R: ActorRef,
        F: Fn(&ToolCall, ReplyRoute<ToolReply>) -> Result<(R, R::Message), ToolError> + Send + Sync + 'static,
    {
        if !(MIN_LIMIT..=MAX_LIMIT).contains(&limit) {
            return Err(format!(
                "the tool {:?} has a limit of {limit:?}; it takes 1 to 110 seconds, under the door's 120 per call",
                def.name()
            ));
        }
        if self.tools.iter().any(|tool| tool.def.name() == def.name()) {
            return Err(format!("the tool {:?} is added twice", def.name()));
        }
        let build: Build = Box::new(move |call, reply| {
            let (target, message) = message(call, reply)?;
            let address = target.address().map_err(|why| format!("the target has no address: {why}"));
            Ok(address.and_then(|address| {
                let encoded = message::encode(&message).map_err(|why| format!("the message cannot be encoded: {why}"));
                encoded.map(|encoded| (address, encoded))
            }))
        });
        self.tools.push(ActorTool { def, limit, build });
        Ok(self)
    }

    /// Waits for the first reply in `inbox` until `tool`'s limit. At the limit, a call whose last read failed says it
    /// could not read the inbox, not that no answer came.
    async fn wait(&self, tool: &ActorTool, call: &ToolCall, inbox: &ActorAddress) -> Result<Value, ToolError> {
        let deadline = tokio::time::Instant::now() + tool.limit;
        let mut logged = false;
        loop {
            let read = match self.system.get_actor(inbox).await {
                Ok(Some(snapshot)) => match serde_json::from_value::<ToolInboxState>(snapshot.state) {
                    Ok(ToolInboxState { reply: Some(ToolReply::Result { value }) }) => return Ok(value),
                    Ok(ToolInboxState { reply: Some(ToolReply::Error { message }) }) => {
                        return Err(ToolError::new(message));
                    }
                    Ok(ToolInboxState { reply: None }) => true,
                    Err(why) => log_read(&mut logged, call, inbox, &why.to_string()),
                },
                Ok(None) => {
                    let (tool, run) = (&call.tool, &call.run);
                    tracing::error!(%tool, %run, %inbox, "a tool call's inbox is gone before its reply");
                    return Err(ToolError::new(format!("the tool {tool} lost its call's inbox; see the node's log")));
                }
                Err(why) => log_read(&mut logged, call, inbox, &why.to_string()),
            };
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(ToolError::new(if read {
                    format!("no answer came within {}", seconds(tool.limit))
                } else {
                    format!("the tool {} could not read its call's inbox; see the node's log", call.tool)
                }));
            }
            tokio::time::sleep(POLL.min(deadline - now)).await;
        }
    }
}

#[async_trait]
impl ToolProvider for ActorTools {
    fn tools(&self) -> Vec<ToolDef> {
        self.tools.iter().map(|tool| tool.def.clone()).collect()
    }

    async fn call(&self, call: ToolCall) -> Result<Value, ToolError> {
        let Some(tool) = self.tools.iter().find(|tool| tool.def.name() == call.tool) else {
            return Err(ToolError::new(format!("the app has no tool {:?}", call.tool)));
        };
        let inbox = ToolInbox::named(uuid::Uuid::new_v4().simple().to_string());
        let inbox_address = inbox.address().map_err(|why| failed(&call, "name its inbox", &why.to_string()))?;
        let (target, message) = (tool.build)(&call, ReplyRoute::actor(inbox_address.clone()))?
            .map_err(|why| failed(&call, "make its message", &why))?;
        // On a task of its own, so that a dropped request cannot leave the inbox without its expiry.
        let delay = tool.limit + INBOX_GRACE;
        let setup = tokio::spawn(set_up(self.system.clone(), call.clone(), inbox, inbox_address.clone(), delay));
        match setup.await {
            Ok(set) => set?,
            Err(why) => return Err(failed(&call, "create its inbox", &why.to_string())),
        }
        let sent = self.system.send_message(&target, &message.message_type, message.payload, SendOptions::new()).await;
        if let Some(cause) = refusal(sent) {
            return Err(failed(&call, &format!("send its message to {target}"), &cause));
        }
        self.wait(tool, &call, &inbox_address).await
    }
}

/// Creates the call's `inbox`, sends it `expire` after `delay`, and deletes it when that send is refused. `call` runs
/// it on a task of its own, so that a dropped request does not stop it between the create and the send.
async fn set_up(
    system: ActorSystem,
    call: ToolCall,
    inbox: ToolInbox,
    address: ActorAddress,
    delay: Duration,
) -> Result<(), ToolError> {
    match system.create(&inbox, &ToolInboxState::default()).await {
        Ok(CreateActorResult::Created) => {}
        Ok(refused) => return Err(failed(&call, "create its inbox", &format!("{refused:?}"))),
        Err(why) => return Err(failed(&call, "create its inbox", &why.to_string())),
    }
    let expire = SendOptions::new().delay(delay);
    if let Some(cause) = refusal(system.send_with(&inbox, ToolInboxMsg::Expire, expire).await) {
        let deleted = system.delete_actor(&address).await;
        tracing::error!(
            tool = %call.tool,
            run = %call.run,
            inbox = %address,
            %cause,
            deleted = ?deleted,
            "a tool call's inbox could not get its expiry, so the call deletes it"
        );
        return Err(ToolError::new(format!("the tool {} could not start its call; see the node's log", call.tool)));
    }
    Ok(())
}

/// Logs why the call could not `step`, and answers a tool error that names the step only.
fn failed(call: &ToolCall, step: &str, cause: &str) -> ToolError {
    tracing::error!(tool = %call.tool, run = %call.run, %cause, "a tool call could not {step}");
    ToolError::new(format!("the tool {} could not {step}; see the node's log", call.tool))
}

/// Logs a failed read of `inbox`, the first per call, and answers `false`, a read that failed; the wait goes on until
/// the limit.
fn log_read(logged: &mut bool, call: &ToolCall, inbox: &ActorAddress, cause: &str) -> bool {
    if !std::mem::replace(logged, true) {
        let (tool, run) = (&call.tool, &call.run);
        tracing::warn!(%tool, %run, %inbox, %cause, "a tool call could not read its inbox; it reads on to its limit");
    }
    false
}

/// Why a send was not accepted, or `None` when it was.
fn refusal(sent: Result<SendResult, OpError>) -> Option<String> {
    match sent {
        Ok(SendResult::Accepted(_)) => None,
        Ok(SendResult::Duplicate(_) | SendResult::IdConflict(_)) => Some("the message id was taken".to_owned()),
        Ok(SendResult::NoSuchInstance) => Some("the actor does not exist".to_owned()),
        Ok(SendResult::NoSuchType) => Some("no registered type matches the actor".to_owned()),
        Ok(SendResult::UnknownType { message_type, type_name }) => {
            Some(format!("the type {type_name} does not take {message_type:?}"))
        }
        Ok(SendResult::InvalidPayload { message_type, error }) => {
            Some(format!("the payload of {message_type:?} was refused: {error}"))
        }
        Err(why) => Some(why.to_string()),
    }
}

/// `limit` in words: `1 second`, `30 seconds`, `1.5 seconds`.
fn seconds(limit: Duration) -> String {
    if limit == Duration::from_secs(1) {
        return "1 second".to_owned();
    }
    format!("{} seconds", limit.as_secs_f64())
}
