Verdict: not yet

## Blocking

1. **Wrong counter** (design D3, flows spec). `attempt` counts claims, crash recoveries included. Retries go by `failures + 1` against the message's `retry` (`retries_after`). A lost claim fails a run one attempt early. Use those two.
2. **No `Failed` notice** (proposal Impact, D3, ADR). The last attempt returns `Ok`, so the message ends done: no notice, no dead letter, no supervisor, no operator retry. The actors guide says to watch flow types for failures. Name this break and say how hosts learn of a failed run.
3. **Not "upgrade together"** (Impact, D6, ADR). A new hash is a `ContractConflict`. operations.md "Changing a contract" needs a versioned type or a window that deletes every run. Say so.
4. **Classes conflict** (D2 vs D4, "Stalled continuation"). An output that fails the check ends the run failed. A step result that fails the same check (`Latch::Permanent`) is a refusal. `apply` failures and rejected child creates have no class. The spec names only "a refusal", not panics or kills. Pick one rule.
5. **Reason not storable** (D3). Error text with a NUL makes the state unstorable, so the run stays running. There is no length bound either. Replace NUL, cut the text, and add a scenario.
6. **ADR 0080 "Adds to"** but it changes rules of ADR 0031 and ADR 0044 (failures stay recoverable). Write "Partly supersedes" in the ADR and its README row.

## Notes

- Crates: add cicada-examples, cicada-sample-service (snapshot, so E2E) and cicada-otel.
- Under BREAKING, add `FlowState::new(x)` with an unconstrained `O` (event.rs:210) and matches on `FlowStatus`.
- The handoff should name docs/architecture.md's flow paragraph.

## Owner questions

- Q1: Release flow-ends and flow-request-target together, so contracts break once? Pick: yes.
- Q2: Accept no `Failed` notice for a flow failure?

## Not checked

Code beyond flow.rs, and E2E. `openspec validate --strict` passes.
