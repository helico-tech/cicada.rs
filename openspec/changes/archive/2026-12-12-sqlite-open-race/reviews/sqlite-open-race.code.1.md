---
id: sqlite-open-race.code.1
kind: code
change: sqlite-open-race
round: 1
base: 44e12a73526bf8b013ac9eb419d8d2d085d2b07e
head: cab24e335727409a868cb4b5b65e21affe007be7
built-by: claude-opus-5-5
requested: 2026-12-12T13:20:53+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sqlite-open-race.code.1 <file>`.

## Note from the requester

Version: 0.36.1

Builder: claude-opus-5-5. Head cab24e335727409a868cb4b5b65e21affe007be7 on feat/sqlite-open-race, one commit (the
task-1 test fails until the fix is in).
- Task 1: reproduced in one process without extra load; every failure at `PRAGMA journal_mode = WAL`, plain code 5
  (found by labelling each step's error for one run; labels removed). Why SQLite skips its busy wait there is not
  traced; design.md says so.
- Task 2: `while_busy` in crates/cicada/src/store/sqlite/store.rs; random_below moved into store::support and used by
  the PostgreSQL store there; rustdoc of open, Store::sqlite and busy_timeout.
- Task 3: 0.36.1 everywhere, `## 0.36.1 — unreleased` with a Fixed entry; docs-handoff.md (the busy_timeout row).
Counts: before, 1,000 files: 19 of 8,000 opens failed; after, 1,000 files: 0 of 8,000; 2,000 files: 0 of 16,000;
1,000 files under 24 CPU hogs: 0 of 8,000.
Checks: fmt; workspace clippy -D warnings with and without --all-features; cargo check -p cicada with sqlite, postgres
and testing alone; cargo test -p cicada --all-features with PostgreSQL 2,070 passed; cicada-examples --test skill
--test docs 29; openspec validate --strict. Not run: gate, E2E.
Departure: the busy check reads the sqlx::Error inside StoreError::Unavailable, as Conn::connect and schema::migrate
already wrap their errors; it uses SQLite's code, never the message. Noted in design.md.
Breaking: none. Docs: handed off, no blockers.
