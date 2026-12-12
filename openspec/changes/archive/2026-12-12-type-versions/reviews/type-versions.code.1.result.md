Verdict: pass

Reviewer: claude-opus-5-5 (same family; owner: no GPT, 2026-11-28).

## Blocking findings

None. All six tasks are ticked and in the diff. Every scenario has a test: conformance and runtime `type_versions.rs`, `registration.rs`, `api.rs`, `client.rs`, `output.rs`, the upgrade tests on both stores, and the fixtures. Migration 13 is appended. The rule is atomic: SQLite's write transaction, PostgreSQL's `FOR UPDATE` at READ COMMITTED, the memory store's lock. Every backend checks the hash inside the claim and `next_due_at` statements. Rustdoc, CHANGELOG and BREAKING lines are there. OpenAPI is regenerated; `cli.md` needs no change. Versions are 0.34.0 everywhere. No protected docs were edited. The handoff matches the code. I accept the four departures.

## Notes

1. Spec "Concurrent replaces" (and design B3) says the version-2 start fails. That holds only when 3 lands first. If 2 lands first, its start succeeds and the node then claims nothing of the type. The conformance test accepts both orders; the wording should say so.
2. `crates/cicada/src/api/mod.rs:702`: the rustdoc of `CONTRACT_CONFLICT` still says "a different contract hash; the detail names the type and both hashes". Add "that the version rule does not replace" and "and the rule".
3. Handoff caveats: an actor pinned (ADR 0052) to an old node waits until that node restarts with the new code. The `contracts.json` row in the fixtures table of `docs/guide/http.md` could mention versions.
4. The proposal's `Crates:` line omits `cicada-actors`, whose `tests/store_failure.rs` changed. `type-version-snapshots` lists that crate.
5. OpenAPI `TypeView.version` shows `minimum: 0`; `#[schemars(range(min = 1))]` would match the bound.

## Not checked

I ran no tests, gate or E2E; I relied on the builder's report. PostgreSQL locking and concurrency checked only by reading the code. Fixture hashes not recomputed by hand.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
