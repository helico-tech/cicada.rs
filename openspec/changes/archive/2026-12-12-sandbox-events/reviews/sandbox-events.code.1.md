---
id: sandbox-events.code.1
kind: code
change: sandbox-events
round: 1
base: 1f857abd6cdd9df3dda3b41146887e3e1937059b
head: 54c6b58d0d25e9cbb5630a8975e06c9afb9f6856
built-by: claude-opus-5-5
requested: 2026-12-12T10:17:23+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-events.code.1 <file>`.

## Note from the requester

Version: 0.35.0

Builder (claude-opus-5-5) report, head 54c6b58d0d25e9cbb5630a8975e06c9afb9f6856 on feat/sandbox-events (base 1f857abd):

- Tasks 1-5 done: crate crates/cicada-sandbox with the event types, in the workspace and in dependency-trees.sh;
  Harness, RunContext, HarnessEnd, HarnessError, Command; ClaudeCode and ClaudeCodeParser; two recordings with the
  local Claude Code 2.1.346 and Haiku (empty scratchpad folder, --setting-sources project, --strict-mcp-config, empty
  MCP config, prompt on stdin, the parent session's CLAUDE* variables unset), cut and rewritten, with
  tests/recordings/README.md; a grep for user name, local paths, uid, scratchpad, plugin, MCP, credential and account
  fields finds nothing; version 0.35.0 everywhere, OpenAPI regenerated, changelog under 0.35.0 Added, handoff.
- Checks: cargo test -p cicada-sandbox --all-features 23 unit, 6 integration, 6 doc; fmt; clippy workspace -D warnings;
  crate clippy --all-features and rustdoc -D warnings; examples docs 11, skill 18; dependency-trees.sh; openspec
  validate strict. No PG or E2E (not needed).
- Departures (please judge): HarnessEnd::ended() helper for the ended draft; ClaudeCode #[non_exhaustive] with builder
  methods; an event of a known kind with wrong fields fails to decode (not kept as unknown); the parser skips empty
  stdout lines; a recording's tool input pieces split a path across lines and were merged into one piece (the note
  says so).
- Please check the recordings for anything of the recording machine (paths, names, configuration).
- Docs: handed off, no blockers.
