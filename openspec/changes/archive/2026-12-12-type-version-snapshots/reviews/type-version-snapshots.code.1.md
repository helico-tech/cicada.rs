---
id: type-version-snapshots.code.1
kind: code
change: type-version-snapshots
round: 1
base: 89c3ab4df956d90cb068cd31e8a3175c59b23b44
head: 916475fcea3982212ae6efdffe057334e2b7f33b
built-by: claude-opus-5-5
requested: 2026-12-12T09:30:43+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done type-version-snapshots.code.1 <file>`.

## Note from the requester

Version: 0.34.0

Builder (claude-opus-5-5) report, head 916475fcea3982212ae6efdffe057334e2b7f33b on feat/type-version-snapshots:

- Tasks 1-6 done: version_problem public and used by check_contracts; Flow::VERSION, flow::FLOW_VERSION = 0,
  check_references refuses with update; ContainerJob::VERSION, CONTAINER_VERSION = 0 (crate root), check_fixture via
  version_problem; changelog and handoff; review notes of type-versions (CONTRACT_CONFLICT rustdoc, TypeView.version
  minimum 1, openapi regenerated); finishing checks.
- Checks: cargo test --workspace with PG 4524 passed; fmt; clippy workspace -D warnings; clippy --all-features for
  cicada, cicada-axum, cicada-test, cicada-actors, cicada-containers; --all-features tests of those crates pass;
  examples docs 11, skill 18; openspec validate strict. Not run: gate, E2E.
- Departures: four existing tests changed by design (two in crates/cicada-test/tests/snapshots.rs use a type at
  version 2; the supervisor reference test expects "raise VERSION to 2"); check_references prints the update hint
  only when some problem update mode can fix.
- Docs: handed off, no blockers.
