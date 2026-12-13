# Proposal

## Why

The ready-made app tool of ADR 0097 (part 9): `ActorTool` turns an agent's tool call into a request to an actor and
answers with its reply within a time limit, so an app offers a tool by writing an actor, not a `ToolProvider`. Split
from `sandbox-app-tools` on 2026-12-13, which brings `ToolProvider` and the node's route.

## What Changes

- `ActorTools` (ADR 0097's `ActorTool`), a `ToolProvider`: the call's input as a message to an actor the host names,
  with the run and a reply route; the actor's reply as the tool's result; a tool error after the time limit.

## Decided

In `design.md`, in the change loop (2026-12-13): the host's closure builds the target's message with a reply route to
a short-lived inbox actor of the call's own, which the route's handler reads until the limit; the inbox stops itself
after the limit and ten minutes; a call that arrives twice is two messages, which the target keeps safe to repeat.

## Order

After `docker-secret-files-start`. Before `flow-ended-at`.

## Impact

Crates: cicada-agents, cicada-e2e.

Docker tests: an actor tool answers through the door.
