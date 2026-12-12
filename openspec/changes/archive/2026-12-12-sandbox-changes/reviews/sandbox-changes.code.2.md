---
id: sandbox-changes.code.2
kind: code
change: sandbox-changes
round: 2
base: a3e0682ed8b83ed1fa538191c2c1bd645c2ad42a
head: 756f123dfad5c9c0181bc70f38bdb215daeb7b8d
built-by: claude-opus-5-5
previous: 82b2365e03f1f22e02382809565b4c66f0a534f6
requested: 2026-12-12T19:16:57+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-changes.code.2 <file>`.

## Note from the requester

Version: 0.36.3

Rebase round (builder claude-opus-5-5), head 756f123dfad5c9c0181bc70f38bdb215daeb7b8d on main a3e0682e. Round 1 passed;
this round is the rebase the landing asks for after a conflict, with round 1's notes.

Rebase: the only conflict was CHANGELOG.md: one `0.36.3 — unreleased` section; Added holds the transcript items, then
projection-store's migration 14, then the changes item; one Changed section; the summary covers all three, with
projection-store's warning kept in bold (every node runs 0.36.3 before any node declares a projection).

Round 1 notes (commit 756f123d): mcp.rs top_level_id and fn error each with their own doc; spec.rs doc line wrapped at
120; docs-handoff.md item 3 opens its caveats with the CRLF note. Not taken: the two PatchState enums, the second kill
of an empty process group.

Checks on the new head: fmt; clippy -p cicada-sandbox -p cicada-agents --all-targets --all-features; cargo test -p
cicada-sandbox -p cicada-agents 192 passed; cicada-examples --test docs 11. Not run again after the rebase: the full
workspace tests (4769 before) and the E2E class (6 before); the batch gate runs both.
