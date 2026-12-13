---
id: sandbox-door-command.code.1
kind: code
change: sandbox-door-command
round: 1
base: ecb746556073eec3bf34b5e08f8beb55ba614cc5
head: 9e30f0de09226e9eb87297edb4f0d0808dca04b2
built-by: claude-opus-5-5
requested: 2026-12-13T08:43:05+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-command.code.1 <file>`.

## Note from the requester

Version: 0.39.0 (opens the unreleased 0.39.0, BREAKING).

The builder's report (claude-opus-5-5): tasks 1 to 5 done. Checks: fmt; clippy for the workspace and with all
features for agents, sandbox and e2e; cicada-agents 246 and cicada-sandbox 249 passed with all features; cargo test
--workspace 5304 passed (before a docs/openspec-only rebase); cargo doc -D warnings; openspec --strict; after the
rebase cicada-examples --doc 103, --test docs 11, --test skill 18. E2E AgentRunDockerTest 13 passed (184.9 s) on
5d41be03, before the rebase (no Rust or e2e file changed by it); new step `a_command_runs_egress_goes_through_its_door`.
Not run: PostgreSQL tests (touched crates have none).
Departures: `tool.harness`'s message now says "only a claudeCode run's door serves tools"; the E2E's shared egress
server moved into `start_egress_target` and `remove_egress_target`.
Breaking: AGENTS_VERSION 5 (snapshots recorded again); `egress.harness` gone, `egress.door` new; `DoorFile`'s
`upstream`, `key_file`, `budget` and `prices` now `Option`s and `DoorFile::key_path` returns an `Option`;
`DoorRequest::without_llm`; an older door image fails such a run with `door` after the runner's wait.
Docs: handed off, no blockers.
