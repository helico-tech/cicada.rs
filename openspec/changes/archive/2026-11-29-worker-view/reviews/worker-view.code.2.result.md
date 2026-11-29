Verdict: pass

## Blocking

None. Round 1's finding 1 is fixed: `record_worker` is now synchronous and spawns the write, so `lease_turns` has no await between `batch.take()` and its return (`system.rs` 927-930). A dropped `POST /leases` can no longer strand claims, and the rustdoc promise holds again. `a_lease_returns_its_turns_without_waiting_for_a_slow_worker_record` proves it: with a 60 s write the lease returns at elapsed zero, so there is no drop window.

The spawned task holds `Arc<Inner>`, so the store lives until the write ends. `stop()` does not close the store. A write that meets `Store::close` fails and is logged; it is a worker row and does not touch the node row or the leases. Untracked `tokio::spawn` for best-effort store calls is the existing pattern (`claim_batch`, the background releases). Only one test fault is taken by "the next write": the SQLite `commit_fault`, taken in `write()` at transaction start. Its only lease-then-arm user, `a_completion_cancelled_at`, now waits until the row is visible, so the record's transaction has already taken `None`. The `Chaos` and `Faults` commit hooks do not see `record_worker`.

The test changes hide nothing. With a paused clock, a 1 ms sleep runs every ready task (memory store, no real I/O) before time moves. `a_polling_worker…` still catches a write at 5 s, because that write would have landed by the check at 10 s. The failing-record test needs the sleep for a real reason: the slot comes back only once the write has failed.

Round 1's notes 2 and 3 are fixed (line widths, the `workers()` return type in the handoff).

## Notes

1. `remote_completion.rs` ~501: the polling loop runs in real time (`#[tokio::test]`) with no bound. If the row never lands, the test hangs instead of failing. Wrap it in a `timeout`.
2. ADR 0084 (still Proposed) and design decisions 1-2 do not say that the write runs in its own task and that the answer does not wait for it. The rustdoc and handoff say so. One clause in the ADR would keep them in line.

## Not checked

I ran no tests or builds. I did not re-review the parts of the change outside the round-2 diff.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
