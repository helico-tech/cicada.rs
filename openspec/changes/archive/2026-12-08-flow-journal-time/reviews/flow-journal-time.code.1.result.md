Verdict: pass

Reviewed a83aca28..b49c7b77 against design.md, both spec deltas and ADR 0093.

## Blocking findings

None.

- `at` is set in exactly the two places of decision 6: `settle`'s `Latch::New` (`stamp(turn.now())`) and `close` (from `settle`'s `Latch::Close` and from `accept`). `Latch::Waiting`, `Parked`, `cancel` and `fail` write no time, so a poke before a deadline and the interrupted main wait keep theirs. Replay and the checks never read `at`.
- The `rerun` rules of ADR 0092 are unchanged: the only `rerun` line in the `flow.rs` diff is the rewrapped `FlowState` rustdoc. The new test covers a closing `Reply`, a park, a timeout, a final main failure, the end of a run, and `Latch::Waiting` passing on `attempt > 1`.
- Every scenario has a test or doctest (the `at` wire form of every kind: `flow-onboarding/timed.json`; "An upgrade": `FLOW_HASH_OF_0_32_0` plus the existing contract-conflict tests).
- The tasks are ticked. The version is 0.32.0 everywhere. No protected docs are edited. The snapshots and `contract-texts.json` are regenerated. Every test the handoff names exists. The handoff's upgrade note and ADR 0093 say all three required points: the store is kept; each flow type moves to a new name or through a maintenance window; a 0.32 host or worker fails to start with `ContractConflict`. Both also cover `"rerun": true` on restore.

## Notes

1. `CHANGELOG.md` conflicts with current main: app-host-command edited the same summary paragraph and the Added list. Resolve this when landing.
2. The ADDED scenario "A behavior enabled later" states something the code does not promise. No test can check it. The text was moved unchanged from the old requirement.
3. The handoff example finds `permitted` with `journal.iter().find(..).and_then(JournalEntry::at)`. `state.at("permitted")` does the same.
4. The handoff caveat about keeping clock steps in code applies only to restored runs. Runs under a new type name never saved those steps. The note could say so.
5. In the row for ADR 0093 in `docs/adr/README.md` (already on main), "restored running runs set `rerun`" leaves out cancelling runs. The ADR itself includes them.

## Not checked

- I ran no tests and relied on the builder's report (including E2E and `openspec validate`).
- Gate evidence.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
