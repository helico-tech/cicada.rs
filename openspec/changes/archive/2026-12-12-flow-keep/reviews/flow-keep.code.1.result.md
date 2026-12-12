Verdict: fix needed

## Blocking

1. `openspec/changes/flow-keep/docs-handoff.md`, section 1, the sweep of old runs. It deletes every ended run of the type, including an ended child that a running parent requested with `request_flow(Target::child)`. That parent's cleanup `cancel_flow` still sends the child `Cancel` when its main wait closed without the outcome; `a_run_a_flow_requested_arms_nothing_and_its_callers_cleanup_can_still_cancel_it` shows this. Per the `cancel_flow` rustdoc that send fails the commit, so the parent stays cancelling for good. Decision 3 exists to prevent this. Fixed: the sweep skips runs whose `reply` is a flow's route (`reply.run` set).

## Notes

1. Handoff caveat: a run with an actor route (`start_child_in`) removes itself. So does a child that a flow started with a plain `send(Target::child, …)`, which has no route. A later send to it rejects the sender's commit.
2. Departures: sending `Remove` with `F::retry()` is fine. Keeping a removal armed before a flow `Start` is acceptable, but the stated reason is not exact. `cancel_flow` checks the journal's `create: Child`, not whether the run already existed. (Contrived case.)
3. A late actor-route `Start` arms a removal on a run that ended before 0.35 (decision 2). So "nothing arms them" (decision 5) holds only for `Continue`, which is what the changelog says.
4. `flow.rs` lines 291, 336 and 365 are rustdoc lines of 138 to 149 columns, not rewrapped.
5. ADR 0101 still says "Proposed". The type-level rustdoc of `FlowMsg` does not name `Remove`.

## Not checked

- I ran no tests; I relied on the builder's report.
- Nobody ran E2E `SampleExecutorTest`.
- I did not check the removal on PostgreSQL or over an HTTP worker.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
