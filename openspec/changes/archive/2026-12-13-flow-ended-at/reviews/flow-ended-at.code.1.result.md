Verdict: pass

## Blocking findings

None.

## Notes

1. `openspec/changes/flow-ended-at/tasks.md`: task 4 is unticked because the E2E classes `SampleExecutorTest` and
   `AgentRunDockerTest` have not run. It must be ticked, with both classes passing, before landing. The batch gate
   with `--e2e` covers them.
2. `crates/cicada-actors/src/flow.rs:933`, the rustdoc of `RawState::ended_at`, says "on a run that ended before it
   was kept". Next to `keep` (ADR 0101) this reads as the removal keep. "before 0.37.0" is clearer. The text goes into
   every host's flow snapshot description, but not into the hash.
3. Commit 9a8cea4b fails the snapshot test, and 0f56e270 fixes it, so bisecting across the pair can stop there.
   Squashing or reordering them would keep every commit green.
4. Some later turns are not asserted directly. These are the end by a failing cleanup (`fail`, Phase::Cleanup), a
   late reply, and `Remove`. Since `progress()` now drops `endedAt`, the "saved data stays" asserts on ended runs no
   longer cover it either. All end paths go through `ended()`, and the `Continue` and outcome-turn cases are tested,
   so this is not a missing scenario.

Checked against the design and spec:
- `ended()` is the only place a status becomes done, cancelled or failed (`settle` and `fail`). An ended run returns
  early in `handle`, so no later turn writes `ended_at`.
- The state check matches decision 2.
- The 0.35 fixture is byte-identical to the `flows.onboarding.json` snapshot at v0.35.0 and at v0.36.2.
- All five flow contracts are at `baseVersion` 2.
- Versions are 0.37.0 everywhere.
- Only ADR files are under `docs/`.
- The handoff's places and anchors exist, and its claims match the code: for cancelled and failed runs, the time is
  the cleanup's last turn.

## Not checked

- I ran no tests, fmt, clippy or doc build. I trust the builder's run for those.
- I did not recompute `FLOW_HASH_OF_0_37_0`.
- I ran no Docker or E2E.
- I did not check gate evidence.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
