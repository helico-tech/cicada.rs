---
id: projection-remove.code.1
kind: code
change: projection-remove
round: 1
base: 37fe3a1b984dd95ae7fadf3bf78a5ca42d53fce4
head: 167ed1f5b8b7d7365817e627000c0b8dfff5629f
built-by: claude-opus-5-5
requested: 2026-12-12T20:24:49+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done projection-remove.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder claude-opus-5-5, head 167ed1f5b8b7d7365817e627000c0b8dfff5629f, 4 commits on 37fe3a1b.

Tasks: all 5. 1 remove_projection on the private Backend for SQLite, PostgreSQL (the name's exclusive advisory lock) and
the in-memory store: rows, then handled snapshots, then version records, in one transaction; Removed { versions } or
Absent; four conformance cases on the three stores; two deterministic PostgreSQL tests with a probe holding a row lock
("A write that waited on the removal", "A removal during a completion"); the 40,000-actor test calls
pg_stat_clear_snapshot() before each poll and checks is_finished(), through a shared wait_blocked helper. 2
ActorSystem::remove_projection -> RemoveProjectionResult (Removed, Absent, Declared), two TestActors tests. 3 DELETE
/projections/{name} on the full router only: 200 {versions}, 404 no-such-projection, 409 projection-declared (new
problem type), 503 store unavailable; wire type cicada::api::RemoveProjectionResponse; no-such-projection's rustdoc with
both meanings; the router table; ActorClient::remove_projection; docs/openapi.json regenerated (its component schemas
moved in order with how routes are registered). 4 `cicada delete projection NAME` prints "projection NAME removed: N
versions"; cli.md regenerated; STATE and ROW columns write DEL and the C1 controls as JSON escapes (\u007f) through a new
json_cell helper (a departure: STATE is JSON like ROW), with tests. 5 changelog and docs-handoff.md.

Checks: cargo test --workspace with PostgreSQL 4,935 passed; fmt; clippy --workspace --all-targets; cargo check of
cicada and cicada-app with each feature alone; cicada-examples docs 11, skill 18; openspec validate --strict. Not run:
E2E (ClusterApiTest).

Breaking: none. Docs: handed off, no blockers (operations guide, HTTP route table, app guide Control row, core guide).
