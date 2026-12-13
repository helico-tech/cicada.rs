---
id: run-effort.code.1
kind: code
change: run-effort
round: 1
base: 3c27eace58ea01900e36ac8d936b2163d39bd650
head: 4a8877b58b93ab49d1777de0c6d891e350973367
built-by: claude-opus-5-5
requested: 2026-12-13T08:59:01+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done run-effort.code.1 <file>`.

## Note from the requester

Version: 0.39.0 (unreleased, opened by sandbox-door-command; BREAKING).

The builder's report (claude-opus-5-5): tasks 1 to 5 done, no departures. Replay: 122 request bodies of the first
recording through the new rule, 0 refusals (every top-level `output_config` held only `effort`); sandbox-real-run's
scratch folders kept no request bodies, so they were not replayed (the design allows it; the handoff says so).
Checks: fmt; clippy workspace and per crate with all features, -D warnings; cicada-agents 248 and cicada-sandbox 254
passed with all features (one door subprocess test timed out once on the first run, passed alone and in the full
rerun); rustdoc -D warnings; openspec --strict; cicada-examples --doc 103. Not run: E2E (dropped by the design).
Snapshots put back to before the AGENTS_VERSION 5 raise and recorded again (agent run and container changed; the
door's is unchanged). Breaking: snapshots under AGENTS_VERSION 5; both `HarnessSpec::ClaudeCode` variants gain
`effort`; the door refuses another top-level `output_config`; a spec with `effort` needs the 0.39.0 agent image (an
older runner ends `badInput`). Docs: handed off, no blockers.
