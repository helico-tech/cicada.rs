---
id: agent-inputs.code.1
kind: code
change: agent-inputs
round: 1
base: 1230f812942322c58d44081506fa07751440d1a7
head: 4e61ab6df6151c58a43f9b0dff98420f7ab78171
built-by: claude-opus-5-5
requested: 2026-12-13T02:00:46+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-inputs.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Built by a Claude subagent (opus) from `tasks.md`; head 4e61ab6d, five commits on main 1230f812. Not rebased yet: a
rebase onto the newer main (sandbox-door-mcp landed, in `cicada-sandbox` only) stops on `CHANGELOG.md` alone, which
the builder resolves before landing. Review base..head as recorded.

Builder's report, in short:
- All 5 tasks. Task 1: `StoredInput`, `RunSpec.stored_inputs` and its own check (`input.count`, `input.name`,
  `input.reserved`, `input.outputs`, `input.path`); `Limits`/`PartialLimits.input_bytes` (16 MiB when left out; 0
  allowed; `limits.input`). Task 2: `Inputs::stored`/`StoredCopy` read before anything is made, mode 0o644. Task 3:
  `/cicada/run.json` (format 1, marks) in the `check` step, the check in the design's order, the copies saved with
  it, `EndReason::OutputsUnavailable`. Task 4: a stored input adds `input <name>` to the producer's `private` and
  `untrusted` marks, never `exit`, then the trifecta rule again; E2E step `one_run_feeds_the_next` in
  `AgentRunDockerTest`. Task 5: changelog (a summary sentence, one Changed, two Added), both unreleased contract
  snapshots recorded again, `AGENTS_VERSION` stays 3, ADR 0104 accepted with its README row matching design review 2.
- Checks passed: fmt; clippy workspace and agents/containers --all-features -D warnings; `cargo test --workspace` with
  PostgreSQL 5199 passed; agents --all-features 200; containers --all-features 478; cargo doc -D warnings;
  feature-builds; openspec validate; E2E `AgentRunDockerTest` on Docker 29.4.0, 10 passed.
- Departures: `StoredCopy` derives serde/JsonSchema so `ContainerRequest.stored` reuses it. A failed stored-file read
  of kind `Invalid` ends the container `notStarted`; every other kind, `Other` included, counts and backs off, as the
  actor does for log store errors (the change loop accepts this). The test catalog gained the profile `open`.
  `Limits` now always writes `inputBytes`, so one JSON sample in `tests/catalog.rs` changed.
- Breaking: none in Rust; every run now writes one more stored file, and a store refusing it ends the run
  `notStarted` (`outputsUnavailable`). Docs: handed off, no blockers.
