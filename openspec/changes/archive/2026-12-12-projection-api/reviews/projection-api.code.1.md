---
id: projection-api.code.1
kind: code
change: projection-api
round: 1
base: 6003dfe07315e38e5381f35d5d6a97d033dec5ca
head: d49a4356cae4aa60dd4882a9543ac9e6a9ea67b6
built-by: claude-opus-5-5
requested: 2026-12-12T19:56:28+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done projection-api.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder claude-opus-5-5, head d49a4356cae4aa60dd4882a9543ac9e6a9ea67b6.

Tasks: all 5. 1 ActorSystem::projection(name) -> Option<DeclaredProjection> (name, version, filters, sources, schema(),
rows() as RowsQuery<Value>, status()); RowsQuery carries its projection's name, version and filters; an undeclared
filter fails naming the declared ones. 2 the three routes on both routers, problem types no-such-projection and
projection-version-changed, the route table in cicada-axum's lib.rs, docs/openapi.json regenerated. 3 client
projections(), rows(name, &RowsQuery), projection_schema(name), a new cicada_client::RowsQuery. 4 `get projections` and
`get rows`; docs/reference/cli.md regenerated. 5 changelog, handoff, checks.

Checks: cargo test --workspace with PostgreSQL 5153 passed; new tests: 1 in crates/cicada/tests/projections.rs, 8 in
crates/cicada-axum/tests/projections.rs (every HTTP scenario, both routers), 2 in crates/cicada-client/tests/projections.rs,
2 in crates/cicada-app/tests/cli.rs, 1 unit; workspace clippy -D warnings; fmt --check; cargo check -p cicada-app with each
feature alone; cicada-examples docs 11 and skill 18; openspec validate --strict. Not run: E2E ClusterApiTest.

Departures: none; ADR 0102's HTTP part matches, unchanged. The stderr line for a version still being built uses eprintln!
inside run_with (which has only `out`), tested through a unit test of its text. "Paging through a new version" fakes the
409 with a middleware on later pages instead of completing a real version.

Breaking: none. Docs: handed off, no blockers; depends on the core guide's projections section from app-projections, not
yet written.
