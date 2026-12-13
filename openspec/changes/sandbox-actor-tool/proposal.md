# Proposal

## Why

The ready-made app tool of ADR 0097 (part 9): `ActorTool` turns an agent's tool call into a request to an actor and
answers with its reply within a time limit, so an app offers a tool by writing an actor, not a `ToolProvider`. Split
from `sandbox-app-tools` on 2026-12-13, which brings `ToolProvider` and the node's route.

## What Changes

- `ActorTool`, a `ToolProvider` tool: the call's input as a message to an actor the host names, with the run and a
  reply route; the actor's reply as the tool's result; a tool error after the time limit.

## To decide

- How the route's handler, which is no actor, waits for a reply: a short-lived inbox actor per call, a flow per call,
  or a reply actor per node.
- How a call that may arrive twice is kept safe to repeat: an id per call the actor can deduplicate on.
- The message's contract: what the actor gets (the run's address, the tool, the input) and replies.

## Order

After `sandbox-app-tools-run`. Before `agent-inputs`.

## Impact

Crates: cicada-agents.

Docker tests: an actor tool answers through the door.
