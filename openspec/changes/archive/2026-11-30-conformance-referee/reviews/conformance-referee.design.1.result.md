Verdict: not yet

## Blocking

1. **"Stops the worker" on a bad completion answer** (design.md, Decision 6; `unknown-variant`). ADR 0089 W6 and `executor.rs` `complete()` only abandon the *turn* on a malformed or unknown completion answer. The worker keeps leasing. Judged as a worker stop, the Rust worker fails. Fix: only a bad *lease* answer stops the worker. For a completion, judge "no further completion or release for that turn".
2. **The sibling proposal and the design disagree.** `referee-fault-scenarios` promises a renewal that gets no answer, and an actor API call answered with each class of `status.json` (W12). The design has neither, and Decision 6 limits W12 to the calls a worker makes. Add both scenarios, or cut them from the proposal.
3. **`bad-batch` demands "every lease released"**, but W10 says "best effort". The Rust worker releases in a spawned task that nobody waits for (`LeasedBatch::drop`). `cicada worker` then stops and exits, so later releases can be cut off. The in-process self-test cannot see this. Decide: a missing release is either a fail or only noted in `detail`.
4. **Fault inputs are not specified, which risks false failures:**
   - `complete-lost`: the referee cannot know the worker's time limit. The Rust worker drops the call when its budget (TTL, 2 s) runs out and never retries, so "then `LeaseLost`" is never reached. Say: hold the call until the bound, and answer any retry with `LeaseLost`.
   - `rejected-terminal`: `Fail` reports `retryable: true`, so one rejection is not terminal. It needs two steps: reject with a non-retryable failure F, then reject F.
   - `rejected` must carry a valid non-retryable failure.

## Notes

- The self-test must build its HTTP client without redirects, as `worker_client` does. The default client follows the 307. The `Launcher` trait needs a stop (the SIGTERM case) and an "ended" signal. `stop-during-sleep` names no Sleep length, but the Rust grace period of 30 s and the SIGKILL after 5 s depend on it.
- Real time inside `cargo test` adds about 2 minutes. W2 leaves about 333 ms of slack at TTL 2 s, so a loaded gate can flake.
- W2: name the judged span. The Rust worker renews during completion.
- W11: leave probe calls out. `complete-retry`: compare JSON values, not bytes.

## Questions

- With this self-test, is `referee-in-gate` still needed?

## Not checked

ADR 0088 start hooks over HTTP, the OpenAPI change, axum details.
