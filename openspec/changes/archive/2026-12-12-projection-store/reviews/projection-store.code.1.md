---
id: projection-store.code.1
kind: code
change: projection-store
round: 1
base: eb2b543d0a17d670be86798accc0cb46bc2366ee
head: 68436fa78a07d4dcb8c3fe9d2d6c9b08e51c822f
built-by: claude-opus-5-5
requested: 2026-12-12T18:30:28+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done projection-store.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder's report (claude-opus-5-5), head 68436fa78a07d4dcb8c3fe9d2d6c9b08e51c822f, rebased onto main at 8d38ab8b or later:

Tasks: all 4 done. Migration 14 on SQLite and PostgreSQL and the in-memory tables; the five operations as private
`Backend` methods with types and bounds in `crates/cicada/src/store/projection.rs`, bounds checked in `Store` before
any backend; an actor's projection data goes with it in every removal path, PostgreSQL's restart in place included;
PostgreSQL writes take advisory locks (name shared, then source exclusive) keyed by a 64-bit hash, name keys even and
source keys odd; changelog, version 0.36.3, docs-handoff.md. Both mid-build design changes are in: older snapshots of
the current life written (7a1c951b), the name and filter-name rules (8d38ab8b).

Checks: fmt and clippy -D warnings clean; cargo test --workspace --no-fail-fast with PostgreSQL 4,806 passed (before
the last bounds change); after it cargo test -p cicada --all-features with PostgreSQL 2,155 passed; cargo check -p
cicada with sqlite, postgres, testing alone: 0 warnings; cicada-examples --test docs 11/11, --test skill 18/18;
openspec validate --strict. Race cases rerun 5 times on every store. Not run: E2E (no task asks), gate.

Departures: rows carry their filters as a JSON object so the store can refuse a non-string value, reads take string
pairs; the two test-only fault-injecting Backend wrappers pass projections straight through; the five methods carry
allow(dead_code) outside tests until app-projections calls them.

Breaking: none. Rolling-upgrade rule: every node runs 0.36.3 (schema 14) before any node declares a projection.
Docs: handed off, no blockers (upgrading.md schema 14, architecture.md migrations paragraph, operations.md Upgrading).
