# Docs handoff for bound-post-handler-io

Version: 0.40.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

Nodes and workers bound registry waits after a handler returns. A node bounds local commits independently.
PostgreSQL and SQLite now handle cancellation even during transaction setup. No public API, configuration,
worker protocol, schema or guarantee changes.

## 1. Waiting for the store

**Where.** `docs/guide/core.md`, `Retry`, and `docs/architecture.md`, `Turn semantics`.

**Text.** After a handler returns, the node or worker checks every buffered create against the registry again.
All typed and raw creates share one window of the latest confirmed lease TTL when checks start. Pending reads
and retry delays count. With a live lease, exhaustion fails the turn with cause `node`, without effects or a
handler retry, even if the sender chose a retry policy. Raw lookups inside the handler still count toward
`MAX_TURN`.

A local commit starts its own one-TTL window. Retries of the same request and the failure commit following a
definite refusal or rejection share it. A renewal can extend the lease without extending either window. An
unanswered commit may have landed. The node stops renewing, wakes dispatch for possible effects and drops
the observer without an end. It neither releases the lease nor submits a replacement failure. If the commit
never landed, another claimant can recover the message after expiry. Its new epoch fences the old write.

**Caveats.** These bounds cover cooperative waits. Blocking code can still stall the executor. A ready reply
wins a tie with its timer. Local claim-limit commits have no keeper and cannot retry at the lease deadline.
Worker completion and the server's one-attempt rule are unchanged.

## 2. Interrupted writes

**Where.** `docs/operations.md`, `Store tuning`.

**Text.** PostgreSQL discards a connection if cancellation can leave its transaction open. SQLite queues
rollback behind the interrupted driver's work from the start of `BEGIN IMMEDIATE`. Other handles can write
after settlement even if the original handle stays idle. An uncertain SQLite commit with change hints sends
one local resync after settlement, before the next write through that handle.

**Caveats.** Keep Tokio alive for SQLite cleanup. If shutdown interrupts cleanup, the next transaction on
the connection rolls back first. A timeout alone cannot determine whether a commit applied.

## 3. Evidence

**Where.** `docs/guarantees.md`, rows `G6 No hidden retry` and `S5 Fencing`.

**Text.** Suggested references under `crates/cicada/src/tests/runtime/` for G6 are
`after_handler.rs::buffered_creates_share_one_read_budget_and_exhaustion_never_retries_the_handler`,
`remote_worker.rs::a_pending_create_check_uses_the_initial_budget_even_if_renewals_grant_a_longer_ttl`,
`lease_robustness.rs::an_unanswered_local_commit_wakes_dispatch_for_sends_without_ending_its_observer` and
`lease_robustness.rs::a_stalled_commit_or_its_fallback_is_abandoned_at_one_ttl_and_recovered_only_after_expiry`.
For S5, `lease_robustness.rs::a_stale_commit_after_a_pause_is_fenced_off_exactly_one_outcome_effects_once`
now lets a submitted write continue after the caller times out.

**Caveats.** The one-slot PostgreSQL regression is in `crates/cicada/src/store/postgres/store.rs`.
SQLite setup, pre-commit, uncertain commits, ordering and close are covered in
`crates/cicada/src/store/sqlite/change_tests.rs`.

## Blocking

None.

## Status

Proposed text for the docs session. No protected files edited.
Formatting, Clippy for all cicada targets and features, and strict OpenSpec validation passed.
With PostgreSQL enabled, all 2,240 cicada tests passed, including doctests. All 11 documentation checks
in cicada-examples passed.
