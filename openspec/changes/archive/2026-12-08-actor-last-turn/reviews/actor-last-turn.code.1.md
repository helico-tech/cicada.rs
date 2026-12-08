---
id: actor-last-turn.code.1
kind: code
change: actor-last-turn
round: 1
base: 0098e1676d21a18117db0b69c5fc67343c8a98d4
head: 1c45652609f55f90532c25872adf2aadde128007
built-by: claude-opus-5-5
requested: 2026-12-08T15:38:59+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done actor-last-turn.code.1 <file>`.

## Note from the requester

Version: 0.33.0

Builder (claude-opus-5-5) report, head 1c45652609f55f90532c25872adf2aadde128007:
- Task 1: memory, SQLite and PostgreSQL set last_turn_at in the commit that releases the lease; the PostgreSQL in-place
  restart sets it to NULL. Conformance module last_turn.rs (4 cases); the restart test and fuzz record() extended;
  schema-9 upgrade test for both SQL stores.
- Task 2: field on ActorSnapshot and ActorView (lastTurnAt); the two cicada-app literals fixed; API and runtime tests;
  version 0.33.0 everywhere; docs/openapi.json regenerated.
- Task 3: tests of the view, the state listing, /leases/complete vs /leases/release, both routers' documents, client.
- Task 4: CHANGELOG (opens 0.33.0 with a BREAKING line), docs-handoff.md.
- Departures: CreateActorResult carries #[allow(clippy::large_enum_variant)] as the store's CreateResult does (the
  bigger ActorRecord tripped the lint; boxing would change the API). The optional/nullable document test is in
  crates/cicada-axum/tests/openapi.rs, next to the other document tests, not api.rs.
- Checks: fmt; clippy --workspace --all-targets --all-features -D warnings; cargo test --workspace with PostgreSQL
  4335 passed; cicada-examples doc 77, docs 11, skill 18; E2E ClusterApiTest 11/11, SampleExecutorTest 7/7;
  openspec validate --strict.
- Note for the reviewer: main moved after the build started: give-back-check landed (2dc147ac), which also opened the
  0.33.0 section of CHANGELOG.md and set the version files. The CHANGELOG section is merged at landing; review the
  branch against its merge base.
