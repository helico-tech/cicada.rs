---
id: synchronize-mcp-capacity-test.code.1
kind: code
change: synchronize-mcp-capacity-test
round: 1
base: bacb05d1c5cc49e0b908c1982246b047e67a0ae5
head: 6270ad7341dacd86e3b3d813fb7c41ce9490df22
built-by: gpt-6.3-astra
requested: 2026-12-14T16:46:08+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done synchronize-mcp-capacity-test.code.1 <file>`.

## Note from the requester

Version: 0.40.2

Both tasks complete. Added a notification from the fake server. The test allows five seconds for exactly eight upstream calls and one waiter before releasing responses. All nine answer and usage checks remain. A temporary 150 ms delay reproduced the original failure with zero calls observed. The fix passed under the same delay. Removed the delay.
Added the test-only changelog entry and docs handoff. Retained version 0.40.2 and all batch notes.

All 50 repeated runs passed, all 17 MCP tests passed, and all 265 sandbox tests passed, including 15 doctests. Formatting, strict Clippy and strict OpenSpec validation passed. Cargo emitted three existing manifest warnings. Workspace, Docker and gate checks belong to the batch under ADR 0083.

Run the test with `cargo test -p cicada-sandbox --all-features --test mcp the_ninth_call_waits_for_a_place -- --exact`.

No design deviations, open questions, new user concepts or breaking changes. Docs handed off, no blockers.
