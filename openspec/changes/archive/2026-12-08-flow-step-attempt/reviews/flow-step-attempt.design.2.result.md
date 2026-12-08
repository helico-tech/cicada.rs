Verdict: ready for tasks

## Blocking

None. Both round-1 blockers are closed. ADR 0092 (with its row) records the mark and the break. With `rerun` in the
state schema, an old node refuses to start and an old worker's lease is refused; a maintenance window deletes the
type's actors first, so only a migrated run crosses the upgrade (Decision 8). The case analysis holds against
`flow.rs`: `armed` changes only in commits, `None` only when parked or ended; `Step::run` refuses after a latch; a
claim adds 1 to `attempt`. No false negative found.

## Notes

1. Task 3: `FLOW_HASH_OF_0_27_0` in `crates/cicada-actors/tests/wire_formats.rs` is asserted before
   `check_references`, so the update variable neither rewrites it nor reaches `test.sign-up.json`. Name the new
   constant in Task 3, or the builder may read it as editing a test to pass.
2. ADR 0092 and Decision 9 say "No old executor can then drop the mark", but the hash is checked at start and per
   lease request, not per claim (`lease_turns` rustdoc). It holds once old nodes and workers stop before the new
   registration: say so, also in the upgrade handoff.
3. Task 1 needs `may_have_run()`, which Task 2 adds: merge or reorder them. Task 1 should also name
   `TryFrom<RawState>` and the `FlowActor` rustdoc ("saves nothing").
4. Spec "A new life of a run" has no test: add one or drop it.
5. Impact: `docs/reference/contracts` holds no flow; `sample-service/tests/contract-texts.json` changes.

## Questions

- Q1: Hold 0.32.0 until `flow-journal-time` lands? `status.py` says "release now" once nothing is ready or in build,
  and that change is only a proposal, so flow users could take two breaks. My pick: yes.

## Not checked

No build or tests; only `openspec validate --strict` (valid). Not read: the PostgreSQL claim, `attempt` on HTTP
workers, and tests that compare whole states after a re-arm.
