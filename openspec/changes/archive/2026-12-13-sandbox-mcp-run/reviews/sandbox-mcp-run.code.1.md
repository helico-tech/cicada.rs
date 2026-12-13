---
id: sandbox-mcp-run.code.1
kind: code
change: sandbox-mcp-run
round: 1
base: a493fd3d8368fda85a5519f2f1eedc283a3b80c9
head: d4f03692281626cee8758bbd2a00534cf60bfc3e
built-by: claude-opus-5-5
requested: 2026-12-13T02:29:44+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-mcp-run.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Built by a Claude subagent (opus) from `tasks.md`; head f0b5e206 on main c2aee04a, rebased cleanly by the change loop
onto main a493fd3d (only `openspec/changes/` moved; the branch's own diff is unchanged), now d4f03692.

Builder's report, in short:
- Task 1: Claude Code 2.1.346 reaches the listener's `/mcp` directly with `Authorization: Bearer <token>`, no proxy;
  asks protocol 2025-11-25 and accepts 2025-06-18; takes 405 on `GET /mcp`; sends `server/discover` first and takes
  -32601; waits for `tools/list` before its first turn; the tool call reached `/mcp`. In `recording.md`, with no
  prompt, key or raw record.
- Tasks 2-5: the `secret` step reads each server's secret; `DoorRequest.mcp` into `door.json`, each credential as
  `/in/mcp-<server>.key` trimmed at both ends; the 1 MiB inputs bound checked in the `secret` step; a server or tool
  given twice refused `tool.invalid`; the runner adds the `door` server; `RunEnd.mcp` (calls and errors per tool); a
  new E2E step; changelog and handoff. The unreleased door and run contract snapshots (version 4) were deleted and
  recorded again, as the tool refused them.
- Checks passed: fmt; clippy workspace -D warnings and cicada-agents/cicada-sandbox --all-features; `cargo test
  --workspace` with PostgreSQL 5231 passed; feature-builds; openspec validate; `AgentRunDockerTest` 11 passed (a first
  run failed because a `COPY --chmod` in a Dockerfile made a folder unreadable; fixed and run again).
- Departure: to end the run `notStarted` when the door's inputs are too large, the `secret` step builds the door's
  files once and drops them; `DoorContainer` builds them again at create, with the same code.
- Breaking: new public items `DoorRequest.mcp`, `RunEnd.mcp`, `RunMcp`, `ToolCalls`; the door and agent images rebuilt
  together; every node hosting runs needs each MCP server's secret. Docs: handed off, no blockers.

From the change loop, for the reviewer: Claude Code asks 2025-11-25, which the door does not speak; check the door
answers `initialize` with a version it speaks, as the recording says Claude Code then accepts, and that the door's
`MCP-Protocol-Version` check (400 for a version it does not speak, from sandbox-door-mcp) does not refuse Claude
Code's later requests. Check which Dockerfile the `COPY --chmod` fix touched.
