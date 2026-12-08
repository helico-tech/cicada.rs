Verdict: not yet

## Blocking

1. **The worker upgrade answer is wrong** (design, Upgrade; ADR 0093, Consequences). A 0.32 worker over HTTP registers at start (`Worker::initialize` → `PUT /types/{name}`, `turns.rs` 140-160). A 409 there gives `StartProblem::ContractConflict` (`worker.rs` ~373-392), so it fails to start the same way a host does. `ContractMismatch` comes only from `lease_turns` (`system.rs` 921-930). It goes to a worker that is already running when its type's registration is deleted or replaced, so an old worker left running gets it and stops. 0.18.0's upgrade text has it right. Fix it before the ADR is accepted.
2. **Restoring runs breaks ADR 0092's promise.** The upgrade offers export and re-create. A re-created run is a new life, so `may_have_run()` is false at its first new step unless the state sets `rerun`. In the same release, say: restore running or cancelling runs with `"rerun": true`.
3. **`reply` has two readings** (specs/flows): "once a closed main wait selected it" versus "None … while no closed wait selected". A cleanup wait can select a main request (ADR 0091: the cleanup waits on `permit` for `cancelled`). Pick one and add a scenario.

## Notes

- The Crates line leaves out `cicada-examples`. `examples/tests/samples.rs` 195-210 builds `JournalEntry` literals, and `flow_onboarding.rs:87` compares an entry the runner wrote with a literal. Both break, and status.py uses the Crates line to pick parallel builds.
- `FLOW_HASH_OF_0_32_0` in `wire_formats.rs` (from flow-step-attempt) is not rewritten by the update variable. Name it.
- Nothing holds 0.32.0 back: "described" is not busy, so status.py can say "release now" before these tasks exist. That gives two breaks.
- The method `FlowState::reply` has the same name as the field `reply` (the caller's route).
- The MODIFIED requirement drops "stored reply values" and "Each later behavior SHALL be enabled separately".

## Questions

- Q1: Hold 0.32.0 until this change lands? My pick: yes.
- Q2: Rename `reply` to `selected_reply`? My pick: yes.

## Not checked

No tests run. Schemars output for `at` not checked. E2E not checked. `openspec validate --strict`: both valid.
