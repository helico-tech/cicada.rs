# Design

The ready-made app tool of ADR 0097 (part 9): a tool call becomes a message to an actor, and the actor's reply is the
tool's result, so an app offers a tool by writing an actor. It is a `ToolProvider` (`sandbox-app-tools`) that a host
gives to `tools_router`. Crate: `cicada-agents`, with `cicada-e2e` for its Docker step. Version: the unreleased one.

## Decisions

1. **The provider.** `ActorTools::new(system)` and, per tool,
   ```rust
   .tool(ToolDef::new("lookup", "Looks up an order", schema)?, Duration::from_secs(30),
         |call: &ToolCall, reply: ReplyRoute<ToolReply>| {
             Ok((OrderDesk::named("desk"), DeskMsg::Lookup { input: call.input.clone(), reply }))
         })
   ```
   The closure gives the target (any `ActorRef`) and its message, or a `ToolError` the agent gets as is; `ActorTools`
   keeps it boxed, so one provider holds tools of several actor types. A tool's time limit is 1 to 110 seconds, below
   the door's 120 s per call (`sandbox-door-mcp`); a tool named twice is refused where it is added. Not taken: a
   message contract fixed by Cicada, which every target would have to take into its own family; a flow per call,
   which needs a flow type per target type for the typed request.

2. **The inbox.** The reply goes to an actor of the ready-made type `cicada.tool-inbox` (`ToolInbox`, hosted with
   `.host(ActorTools::inbox())`), one per call at a random key, through `ReplyRoute::Actor` (`cicada-actors`). Per
   call, `ActorTools` creates the inbox, sends it an expiry delayed by the limit and one minute, then sends the target
   its message. The inbox keeps the first `ToolReply` (`{"result": …}` or `{"error": "…"}`) in its state and drops
   later ones; at its expiry it stops itself (`Turn::stop`). So an inbox the node left behind, or one a late reply
   reached, goes away on its own. Not taken: a waiter in memory on the node, which a reply turn on another node
   cannot reach.

3. **The wait.** The route's handler reads the inbox (`ActorSystem::get_actor`) every 200 ms until it holds a reply or
   the limit passes. A `result` is the tool's value; an `error` a `ToolError` with its text; the limit a `ToolError`
   saying no answer came within it. With a reply, `ActorTools` deletes the inbox at once; at the limit it leaves it to
   its expiry. A create or send that fails is a `ToolError` naming the cause, never the store's own text (as
   `cicada-axum` does, `transcript-failed-detail`). Not taken: the change feed, more machinery for a wait of seconds.

4. **Twice.** A call that arrives twice (the agent asks again after a limit) is two messages with two inboxes. The
   rustdoc says the target keeps its effect safe to repeat, for example by a key the input carries; `ToolCall.run`
   comes along for that.

## Tests

`cicada-agents`, on virtual time with `TestActors`: a tool's message reaches the target with the input and a reply
route; its `result` comes back as the value; its `error` as a tool error; no reply ends at the limit with a tool error
and leaves the inbox, which stops itself at its expiry; a second reply is dropped; a reply after the limit finds the
inbox and changes nothing; a closure's `ToolError` reaches the agent and sends nothing; a failing send is a tool error
without the store's text; a limit of 0 or over 110 s and a name added twice are refused; the inbox's contract is
recorded. E2E (`AgentRunDockerTest`): the test host's actor answers `app__lookup` through the door, after
`sandbox-app-tools-run`'s step.

## Breakage

- New public items: `ActorTools`, `ToolReply`, `ToolInbox` (type `cicada.tool-inbox`, its contract recorded in the
  crate's contracts). Nothing changes for hosts that do not use it.
- Handoff: the agents guide (an actor as a tool: the closure, the reply, the time limit, hosting the inbox, keeping
  an effect safe to repeat); `docs/reference/contracts` if the crate's ready-made contracts are listed there.
