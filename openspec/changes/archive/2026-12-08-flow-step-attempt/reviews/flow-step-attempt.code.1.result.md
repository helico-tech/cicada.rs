Verdict: pass

Reviewed 58ea3b0f..c6de245d against design.md, the spec and ADR 0092.

## Blocking findings

None.

The mark follows the design on every path that changes `armed` (`crates/cicada-actors/src/flow.rs`):
- re-arm in `handle`: sets it only when something was armed, keeps it otherwise;
- `settle`: a new entry or park clears it, `Latch::Waiting` sets it to `step.may_have_run`, Close and Parked clear it;
- `accept` clears it only when the wait closes;
- `cancel` (also through `fail` in main) and `ended` clear it;
- `send_outcome` runs only on ended runs.

`may_have_run` is set once per execution, in main and in the cleanup.

`attempt` goes up at every claim in memory, SQLite and PostgreSQL, `release` keeps it, and the HTTP lease body carries it. `retry_message` and redrive send new ids, so they go through the re-arm. I found no false negative.

Every scenario has a test. "An upgrade" is covered by `FLOW_HASH_OF_0_32_0` together with the existing contract-conflict start tests.

Tasks are ticked, the versions are 0.32.0, no protected docs were edited, and the handoff matches the code. Its target anchors exist.

## Notes

1. `CHANGELOG.md` names the test flow's hash `sha256:2295ccd2…`. `flow-journal-time` changes the same contract in 0.32.0, so the change that lands second must update that line and the doc comment of `FLOW_HASH_OF_0_32_0`.
2. No test runs the clear paths with the mark set: a closing `Reply`, a deadline timeout, a park, a main failure for good, an end. No test covers `Latch::Waiting` passing on `attempt > 1` without the mark either. A missing clear would only be a false positive. One test that creates a run with `rerun: true` would cover these.
3. The recipe sleeps 30 s inside the closure. That time counts against the turn's lease and maximum duration, and the guide could say so.

## Not checked

- No tests were run; I relied on the builder's report.
- Gate evidence was not checked.
- Merge interplay with `flow-journal-time` on main was not checked.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
