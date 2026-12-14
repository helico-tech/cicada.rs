# Docs handoff for finish-interrupted-shutdown

Version: 0.40.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

Once `ActorSystem` or `Worker` enters `Stopping`, a Tokio task finishes shutdown even when all callers drop their
`stop()` or `stop_with_grace()` futures. The first stop fixes the grace period. Later stops wait for the same cleanup.
No new public items or changes to the protocol.

Paused-time tests in `crates/cicada/src/tests/runtime/projections.rs` cover node cleanup without waiters
(`shutdown_without_waiters_stops_the_runner_and_the_node_heartbeat`) and a later zero-grace stop
(`a_second_stop_waits_for_the_original_grace_after_the_first_waiter_left`). In `remote_worker.rs`,
`shutdown_without_waiters_drains_a_new_workers_manual_batch_and_retains_completion` and
`concurrent_waiters_share_the_first_grace_even_when_the_first_caller_leaves` cover manual and polling workers.

## 1. Waiting for node shutdown

**Where.** `docs/guide/core.md`, `Open a store and run a node`, beside the caller's ownership of the store.

**Text.** Once the node reaches `Stopping`, you can time out while waiting for `stop()` or `stop_with_grace()`.
The node keeps shutting down while the Tokio runtime runs. Call `stop()` again to wait for completion before you
close the store. A later call cannot change the grace period.

**Caveats.** Dropping the future before shutdown begins can leave the node running. Blocking work and a stalled
driver can outlast the grace period. A node stop leaves store change streams open. The node's manual
`run_due_turns()` has its own cancellation.

## 2. Waiting for a worker

**Where.** `docs/guide/core.md`, `Run actors in a worker`, and `docs/guide/http.md`, `Run a worker over HTTP`.

**Text.** A worker in `Stopping` keeps draining even if every caller stops waiting. This includes manual batches on a
worker that never started polling. All calls to `stop()` and `stop_with_grace()` share the first grace period. Keep
the runtime and source available until the worker stops. Even late calls to `stopped()` return the first error
that triggered automatic shutdown, or `None` for a requested stop.

**Caveats.** The worker leaves its source running. Cancellation and the limits on waiting for a turn are unchanged.

## Blocking

None.

## Status

The guide text is proposed for the docs session. No protected files changed.

Both new node tests reproduced the failure before the fix. The focused node checks passed 45 tests and the worker
and shutdown checks passed 50 unit and 18 integration tests. `cargo check -p cicada`, formatting, Clippy with all
targets and features and warnings denied, and strict OpenSpec validation passed. All 2,230 `cicada` tests passed
with all features and PostgreSQL. OpenAPI generation and the separate drift check each passed 16 tests, and all
18 consumer skill tests passed.
