# Proposal

## Why

A program that starts a run over HTTP and waits for its end polls the actor's state: read, check, sleep, read again,
retry what can be retried. Factory writes this by hand for its `run` command. The owner approved the ask on 2026-12-08
(J6).

## What Changes

- `ActorClient::wait_state(&ref, every, f)`: read the actor's state every `every` until `f(state)` returns `Some(t)`,
  and return `t`. Errors the client's own retry rule retries are retried; others end the wait.

## To decide

- What happens when the actor does not exist yet, or is gone.
- Whether it takes a deadline, or leaves that to the caller (`tokio::time::timeout`).

## Out of scope

- Following the change feed instead of polling.

## Order

After `flow-child-helpers`. Before `pool-ensure`.

## Impact

Crates: cicada-client.

Additive public API of `cicada-client` (E2E class of the HTTP client); the HTTP guide through the handoff.
