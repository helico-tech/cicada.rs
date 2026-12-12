---
id: type-versions.code.1
kind: code
change: type-versions
round: 1
base: 7dc43b1ddd5e94c6478fb2dc91847e30fa1cbd29
head: e3ba4d0a9ab32eeb90c5dfff565038e12f016d9e
built-by: claude-opus-5-5
requested: 2026-12-12T09:11:49+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done type-versions.code.1 <file>`.

## Note from the requester

Version: 0.34.0

Builder (claude-opus-5-5) report, head e3ba4d0a9ab32eeb90c5dfff565038e12f016d9e on feat/type-versions:

- Tasks 1-6 done: contract versions; migration 13, registration rule and claim check on every store; start checks
  every hosted type first (rolling upgrade tested on virtual time); HTTP, client, VERSION column in `get types`,
  referee, OpenAPI regenerated; CHANGELOG and docs handoff; finishing checks.
- Checks: cargo test --workspace with PG --no-fail-fast 4513 passed; clippy --all-features -D warnings clean; fmt;
  per-feature cargo check; examples doc 81, docs 11, skill 18; app_worker 1; E2E ClusterApiTest 11/11,
  SampleExecutorTest 7/7; openspec validate strict. Not run: full E2E, cargo deny (no dependency change).
  docs/reference/cli.md unchanged.
- Departures (please judge):
  1. `RegisterContractResult::Replaced` carries `registered` as well as `previous`, so HTTP replace answers 200 with
     the new type.
  2. `Conflict` gains `reason`, so the 409 detail names the rule (extra breaking change).
  3. crates/cicada-actors/tests/store_failure.rs (11 tests) renamed `actor_types` to make the registry fail; the claim
     now reads that table, so the tests swap in a view of `name, contract_hash` and assert "no such column: contract".
  4. Two app tests expect the extra registry read at start (node.rs list count 2, worker_http.rs no PUT).
- Docs: handed off, no blockers.
