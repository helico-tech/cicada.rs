Verdict: not yet

## Blocking

1. **The actors around a removed run** (decision 5). A send to a removed run rejects the sender's commit (S2). `Cleanup::cancel_flow` sends `Cancel` to a child run when no closed wait kept its outcome (a timed-out wait, a lost join, a reply not yet waited for). So a child that removed itself leaves its parent stuck in `cancelling`. A run can also end while its children still work (a timed-out child "goes on"), and `Turn::stop` kills them without cleanup. Decide both. My pick: a child run never arms; it goes with its parent (this needs a core parent accessor).
2. **Spec contradictions.** These must be MODIFIED in `specs/flows`: "Completed and stalled runs use ordinary controls", "A run starts with one typed call" (repeat-safe; runs once) and both "An upgrade" scenarios (they say a conflict). There is no upgrade scenario. Base 0 covers every flow ever registered, so 0.35 replaces a 0.17 registration. That breaks `examples/tests/flow_onboarding.rs::a_new_type_name_runs_next_to_a_registration_of_0_17…` and promises that 0.35 reads those states.
3. **Error paths.**
   - A purged `Remove` leaves `removes_at` set, and decision 4 never arms it again. Re-arm at the saved time.
   - A `Remove` sent by hand drops an outcome not yet sent. Act only when `removes_at` is set.
   - `now + keep` past `MAX_INSTANT` has no rule.

## Notes

1. A `delay` counts from the commit, so use `.at(now + keep)`. Say that the saved time decides when `keep` changes.
2. A container actor removed before its `output_retention` leaves its outputs, which contradicts Out of scope. Reusing a key clashes with the containers guide's "Never reuse a key". Both go in the handoff.
3. Rustdoc to change: `start*`, `FlowStatus` and `FlowActor`. Add a typed check for `removesAt`. Hosts record their snapshots again.
4. `docs/reference/contracts` has no flows; the snapshots are `test.sign-up.json` and sample-service's.
5. Simpler decision 4: hosts delete their old runs themselves.

## Questions

- Q1: Should a child run remove itself at all?
- Q2: Must 0.35 read flow states back to 0.17?

## Not checked

No build or test run. Not checked: how older states decode, and the flows of the e2e suite and the conformance app.
