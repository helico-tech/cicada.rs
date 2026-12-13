---
id: sandbox-mcp-catalog.code.1
kind: code
change: sandbox-mcp-catalog
round: 1
base: fd457347ea65b35422a81eab099c9581866dfcc0
head: 2628c48560626816d7662e1f8313f5dc22c238b3
built-by: claude-opus-5-5
requested: 2026-12-13T01:17:24+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-mcp-catalog.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Built by a Claude subagent (opus) from `tasks.md`; head d2cfb2e2 on main ca774cc3, rebased by the change loop onto
main fd457347 (only `openspec/changes/` moved; the branch's own diff is unchanged), now 2628c485.

Builder's report, in short:
- Tasks 1-4 in one commit: new module `crates/cicada-agents/src/mcp.rs`; edits to `catalog.rs`, `spec.rs`, `policy.rs`,
  `run.rs`, `lib.rs`. Task 5: the 0.37.0 summary sentence and an `Added` entry; the run and agent-container contract
  snapshots deleted and recorded again (unreleased); `docs-handoff.md`.
- A mid-build design change (from sandbox-door-mcp's design review 1): server names allow no `_`;
  `a_bad_server_fails_to_load` checks `git_hub`.
- Checks passed: `cargo fmt --all --check`; clippy workspace and cicada-agents --all-features with -D warnings;
  `cargo test --workspace` with PostgreSQL, 5166 passed; `cargo test -p cicada-agents --all-features`, 174 passed;
  `cargo doc -p cicada-agents` -D warnings; `scripts/ci/feature-builds.sh`; `openspec validate --strict`. No E2E (no
  task asks for it).
- Choices: `ResolvedServer.tools` in the catalog's order; the run's `tool.invalid` check runs for both harnesses, after
  `egress.invalid`.
- Breaking: none; four new refusal rules `tool.name`, `tool.harness`, `tool.unknown`, `tool.invalid`.
- Docs: handed off, no blockers.
