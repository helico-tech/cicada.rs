# Proposal

## Why

Two notes of `sandbox-actor-tool`'s code review 1 (2026-12-13), not blocking, in `ActorTools::call` and `wait`
(`crates/cicada-agents/src/actor_tools.rs`):

- **An inbox without its end.** `call` creates the call's inbox and then sends it `expire`, delayed by the limit plus
  ten minutes. When the request's future is dropped between the two (the door's connection closes, the node stops),
  the inbox is never told to stop and stays for good. The handling of a refused `expire` (the inbox is deleted) does
  not cover it.
- **A failure that reads as silence.** When every read of the inbox fails, or its state cannot be decoded, the agent
  gets "no answer came within N seconds", as if the target had not answered; the cause is only in the node's log, once.

## What Changes

- The inbox's create and its `expire` run so that dropping the request cannot split them: on a task of their own that
  `call` waits for, or by another way the design picks.
- When the wait ends at the limit after failed reads, the tool error says the inbox could not be read and points to the
  node's log, as a lost inbox does; a target that did not answer keeps today's text.

## Order

After `flow-runs-projection`. Before `transcript-failed-detail`.

## Impact

Crates: cicada-agents.

No public API, wire format or contract changes.
