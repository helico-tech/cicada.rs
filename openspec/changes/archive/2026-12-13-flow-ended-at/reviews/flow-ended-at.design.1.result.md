Verdict: ready for tasks

## Blocking

None. Every end goes through `ended()` in `flow.rs` (from `settle`, and from `fail` in the cleanup), so "set once, at the ending turn" is one line there. The check, the upgrade and the order hold.

## Notes

1. `proposal.md`, Impact: `Crates:` leaves out `cicada-examples`, but the base-1 upgrade test goes in `examples/tests/flow_onboarding.rs`. Its helper `an_upgraded_binary_takes_over` asserts base version 0. Name the new fixture (`examples/tests/fixtures/flows.onboarding-0.35.json`, from v0.35.0's snapshot, which is unchanged through 0.36.2) and the helper's change.
2. `design.md`, Breakage: `crates/cicada-actors/tests/wire_formats.rs` pins `FLOW_HASH_OF_0_35_0` and `assert_eq!(FLOW_VERSION, 1)`. `CICADA_UPDATE_CONTRACTS` does not rewrite these. Name them.
3. Handoff gaps:
   - `docs/guide/actors.md` around line 1312 ("0.35.0 raised `FLOW_VERSION` to 1 … `"baseVersion": 1`").
   - The per-version upgrade list in `docs/operations.md`, lines 169–171.
   - Patterns that name every field need `..` (the 0.35 upgrade note said so).
4. Spec: flow-keep MODIFIED "Run state has a stable journal representation" to list `removes_at` and its default. Do the same for `ended_at`. Also, a run that an older node ends in its last in-flight turn after the replace has no `endedAt` either. Write "ended by an earlier release", not "before this version".
5. Decision 5 is outside the Why. It follows the small-findings practice, but:
   - Name the three lines (291, 336, 365). `flow.rs` has about 35 rustdoc lines over 120 columns.
   - `Flow::keep` already says a run a flow requested arms nothing. Only the state test (`reply.run` set) is new.

## Questions for the owner

None.

## Not checked

- I built nothing and ran no tests.
- I assumed `RawState` gives the schema (`try_from`), so the field goes there too.
- I did not check the HTTP worker or the PostgreSQL path.
- I did not read the whole flow section of the actors guide.
