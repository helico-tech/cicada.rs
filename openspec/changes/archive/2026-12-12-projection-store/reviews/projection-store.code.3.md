---
id: projection-store.code.3
kind: code
change: projection-store
round: 3
base: 291135f776fbd82ad57e0c33f60fb78730693a4f
head: 183b4010de7e558576da459cfd7a01986ff1a19b
built-by: claude-opus-5-5
previous: 966337ffd783e44ff689d8c677f10093a9e58959
requested: 2026-12-12T18:53:34+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done projection-store.code.3 <file>`.

## Note from the requester

Version: 0.36.3

Rebase round (builder claude-opus-5-5), head 183b4010de7e558576da459cfd7a01986ff1a19b. Round 2 passed; this round is
the rebase the landing asked for, with round 2's notes.

Rebase: the only conflict was CHANGELOG.md in the "Set the version to 0.36.3" commit: one `0.36.3 — unreleased`
section whose summary covers the transcripts, their router and the store side of projections; under Added the two
cicada-agents entries, then the cicada projections entry.

Round 2 notes: docs-handoff.md Status updated; the two "One statement" comments in read_rows merged; the
40,000-actor test now counts the delete's granted advisory locks (a probe holds FOR UPDATE on the child's
projection_rows row, finds the waiting backend with pg_blocking_pids, counts its advisory locks in pg_locks, asserts
1..=256, then lets the delete finish and checks nothing is left). With one lock per actor put back for a moment it
failed on the compose database ("the delete holds 40001 advisory locks"); code restored.

Checks on the new head: fmt; clippy -p cicada --all-targets --all-features; cargo test -p cicada --all-features with
PostgreSQL 2,156 passed; cicada-examples --test docs 11.
