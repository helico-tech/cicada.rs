---
id: flow-runs-projection.code.1
kind: code
change: flow-runs-projection
round: 1
base: c93ad6371af9a85a6ae270503d720211425b47b9
head: d3ca152b0805116acded22ff7d65b0f4777f9799
built-by: claude-opus-5-5
requested: 2026-12-13T04:42:31+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done flow-runs-projection.code.1 <file>`.

## Note from the requester

Version: 0.37.1.

Built by a Claude builder on main 4965544a (v0.37.0), rebased by the builder onto main c93ad637 (CHANGELOG.md conflicted
with two landed 0.37.1 changes and was merged into one section; nothing else changed), head d3ca152b.

Builder's report, in short:
- Task 1: `FlowRuns` (`crates/cicada-actors/src/flow_runs.rs`), `NAME` `cicada.flow-runs`, `VERSION` 1, filters `type`
  and `status`; `FlowRunRow`, `FlowRunStatus`; the row's schema pinned with its version in
  `crates/cicada-actors/tests/contracts/cicada.flow-runs.json`, checked in `tests/wire_formats.rs` (a row change at the
  same version fails even with `CICADA_UPDATE_CONTRACTS=true`); tests in `crates/cicada-actors/tests/flow_runs.rs`.
- Departure, decided in the loop after the builder's question: the design's `FlowRuns::new()` refused at start without
  a flow needed a core check or a sentinel source; instead the first flow is given at construction,
  `FlowRuns::of::<F>().flow::<G>()`, so a list without a flow cannot be built (design decision 1 records it).
- Task 2: worked example `examples/src/flow_runs.rs` (example 23) with `examples/tests/flow_runs.rs`; the builder
  added the example's route to `skills/cicada/SKILL.md` (the brief lets the builder own skill routes).
- Task 3: `Added` entries under 0.37.1, the merged summary, `docs-handoff.md`.
- Checks: fmt; clippy -D warnings (workspace; actors and examples all features); cicada-actors all features 998
  passed; cicada-examples 281 passed (doctests, docs, skill); `cargo test --workspace` 5279 passed before the `of`
  change (not rerun after); rustdoc -D warnings; feature-builds.sh; openspec validate --strict.
- Docs: handed off, not blocked.

Do not run Docker or the E2E suite.
