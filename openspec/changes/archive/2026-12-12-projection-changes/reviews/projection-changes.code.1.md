---
id: projection-changes.code.1
kind: code
change: projection-changes
round: 1
base: 87787539ec438add2836eb420169fd8cf5d668c2
head: a5c312b6ea539274ff77e26a5abcd72bfb65b28b
built-by: claude-opus-5-5
requested: 2026-12-12T20:50:46+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done projection-changes.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder claude-opus-5-5, head a5c312b6ea539274ff77e26a5abcd72bfb65b28b, three commits on main 87787539.

Tasks: all 4. 1 the hub and hints in crates/cicada/src/projection/changes.rs, runner.rs and system.rs; 2 streams end when
the runner or node stops, an empty stream with no runner, TestActors opens the hints; 3 the route on both routers, the
route table and the "Change hints" paragraph, docs/openapi.json regenerated, ActorClient::projection_changes; 4
changelog under 0.36.3, docs-handoff.md, finishing checks.

Checks: cargo test --workspace with PostgreSQL 4,988 passed (with cicada-examples docs and skill); fmt; clippy
--workspace --all-targets; per-crate clippy with all features for cicada, cicada-axum, cicada-client; cargo check of
cicada (no features, sqlite), cicada-axum, cicada-client; openspec validate --strict. New tests: 12 core in
src/tests/runtime/projection_changes.rs (one per scenario), 2 hub unit, 2 axum plus the 404, 1 client plus None and a
plain 404, 1 parser unit. Not run: E2E (ClusterApiTest).

Departures: a deleted source can send `changed` twice (its hint and a scan that listed it before the delete; pages
debounce, the test allows it); the first scan after a start always sends `resync` (no earlier note); three client tests
name their channel type (mpsc::channel::<ChangeResult>(1)) as the parser became generic; no assertion changed.

Breaking: none. Docs: handed off, no blockers (HTTP guide, core guide, operations "Streams and proxies", architecture's
HTTP contract).
