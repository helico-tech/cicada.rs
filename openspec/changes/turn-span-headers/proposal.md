# Proposal

## Why

Factory puts its business work id on every log line as a `tracing` span field. In 0.27.0 a handler runs in no
`tracing` span, and a `TurnObserver` gets only the synchronous `turn_started`, so it cannot wrap the handler's future.
`CopyHeaders` (0.27.0) already carries the `work-id` header through every send, but nothing puts it on the log lines
of the turns. Factory asked on 2026-11-29 (its stories 0009/12 and 0011/01).

## What Changes

- A turn observer can hand the node a `tracing` span for the turn (`TurnStart::set_span`), and the node runs the
  turn's handler inside it. A host builds that span from the message's headers, so every `tracing` line of the
  handler and of the code it calls carries for example `work_id=jira:ABC-123`.
- HTTP workers do the same for the turns they run: they share the executor.

The design explains why the node does not build the span from a list of header names (`tracing` fixes field names at
compile time).

## Out of scope

- Log formats and subscribers: the host sets up `tracing` as it likes.
- Copying headers to sends (that is `CopyHeaders`).

## Order

After `container-network-inspect`. Before `answer-keeps-request-headers`.

## Impact

Crates: cicada.

`crates/cicada/src/observer.rs` and the executor in `crates/cicada/src/runtime/executor.rs`, which runs the turns of
nodes and HTTP workers alike; the worker parity tests in `crates/cicada/src/tests/runtime/worker_parity.rs`. Docs handoff: the core guide's observability part and the operations
guide's logging part.
