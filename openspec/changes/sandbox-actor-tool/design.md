# Design

The ready-made app tool of ADR 0097 (part 9): a tool call becomes a message to an actor, and the actor's reply is the
tool's result, so an app offers a tool by writing an actor. It is a `ToolProvider` (`sandbox-app-tools`) that a host
gives to `tools_router`. Crate: `cicada-agents`, with `cicada-e2e` for its Docker step. Version: the unreleased one.

## Decisions

1. **The provider.** `ActorTools::new(system)` (ADR 0097's `ActorTool`, named for the several tools it holds) and,
   per tool,
   ```rust
   .tool(ToolDef::new("lookup", "Looks up an order", schema)?, Duration::from_secs(30),
         |call: &ToolCall, reply: ReplyRoute<ToolReply>| {
             Ok((OrderDesk::named("desk"), DeskMsg::Lookup { input: call.input.clone(), reply }))
         })?
   ```
   The closure gives the target (any `ActorRef`) and its message, or a `ToolError` the agent gets as is; `ActorTools`
   keeps it boxed, so one provider holds tools of several actor types. `.tool` returns a `Result`: a limit under 1
   second or over 110 seconds (any `Duration` between, below the door's 120 s per call, `sandbox-door-mcp`) and a
   name added twice are an error (round 1, N2). Not taken: a message contract fixed by Cicada, which every target
   would have to take into its own family; a flow per call, which needs a flow type per target type for the typed
   request; a provider that joins several, as `tools_router` takes one and `ActorTools` holds many.

2. **The inbox.** The reply goes to an actor of the ready-made type `cicada.tool-inbox` (`ToolInbox`, hosted with
   `.host(ActorTools::inbox())`), one per call at a random key, through `ReplyRoute::Actor` (`cicada-actors`), which
   sends a family tagged by `type` (round 1, B1). `ToolReply`, what a target sends, has the types `result` (`{"type":
   "result", "value": …}`) and `error` (`{"type": "error", "message": "…"}`); the inbox's family takes both and its
   own `expire` (`{"type": "expire"}`), which only `ActorTools` sends. Per call, `ActorTools` creates the inbox, sends
   it `expire` delayed by the limit and ten minutes, then sends the target its message. If the delayed send fails it
   deletes the inbox, logs both, and answers a tool error, so no inbox is left without an expiry (B4). The inbox keeps
   the first reply in its state and ignores later ones; at `expire` it stops itself (`Turn::stop`). Nothing deletes
   it sooner (B2, Q1, the reviewer's pick): a send to an absent actor fails the sender's whole turn (the failure
   table of `docs/architecture.md`), so the inbox stays for a second or late reply until its expiry. The rustdoc and
   the handoff tell a target that may reply later than that, or whose work must stand when the reply fails, to commit
   its work and reply from a turn of its own (a message to itself). Not taken: a waiter in memory on the node, which
   a reply turn on another node cannot reach.

3. **The wait.** The route's handler reads the inbox (`ActorSystem::get_actor`) every 200 ms until it holds a reply or
   the limit passes. A `result` is the tool's value; an `error` a `ToolError` with its message; the limit a
   `ToolError` saying no answer came within it. A create or send that fails is a `ToolError` naming what failed,
   never the store's own text, which is logged (N4), as `cicada-axum` does. Not taken: the change feed, more
   machinery for a wait of seconds.

4. **Twice.** A call that arrives twice (the agent asks again after a limit) is two messages with two inboxes. The
   rustdoc says the target keeps its effect safe to repeat, for example by a key the input carries; `ToolCall.run`
   comes along for that.

5. **The contract.** The inbox's contract is a generated reference like every `cicada.*` type's:
   `docs/reference/contracts/cicada.tool-inbox.json`, written by `CICADA_UPDATE_CONTRACTS=true` and checked for drift
   by a test in `cicada-agents`, as `crates/cicada-actors/tests/wire_formats.rs` checks the others (B3).

## Tests

`cicada-agents`, on virtual time with `TestActors`: a tool's message reaches the target with the input and a reply
route; its `result` comes back as the value; its `error` as a tool error; no reply ends at the limit with a tool error;
a second reply and a reply after the limit are ignored by the inbox, which stops itself at its expiry; a reply after
the expiry fails the target's turn, as the rustdoc says; a closure's `ToolError` reaches the agent and sends nothing; a
failing target send is a tool error without the store's text, which is logged; a failing `expire` send deletes the
inbox; a limit under 1 s or over 110 s and a name added twice are refused; the inbox's contract matches its
reference. E2E (`AgentRunDockerTest`): the test host's provider becomes an `ActorTools` whose `echo` a test actor
answers, so `sandbox-app-tools-run`'s step runs through it unchanged, and a `lookup` whose error reply reaches the
agent as a tool error (N3).

## Breakage

- New public items: `ActorTools`, `ToolReply`, `ToolInbox` (type `cicada.tool-inbox`, its contract in
  `docs/reference/contracts`). Nothing changes for hosts that do not use it.
- Handoff: the agents guide (an actor as a tool: the closure, the reply, the time limit, hosting the inbox, the
  inbox's life and replying from a turn of its own, keeping an effect safe to repeat); the list of ready-made types
  wherever the guides name them.

## Design review

Round 1 (`sandbox-actor-tool.design.1`, not yet): B1 the reply's family tagged by `type`, `result`, `error` and the
inbox's `expire`; B2 and Q1 (the reviewer's pick) no delete before the expiry, now the limit and ten minutes, and the
advice to reply from a turn of its own; B3 the contract in `docs/reference/contracts` with a drift test; B4 the inbox
deleted when its expiry cannot be sent. Notes taken: the Order, `ActorTools` named and `.tool`'s errors, the E2E's
provider, the store's error logged.
