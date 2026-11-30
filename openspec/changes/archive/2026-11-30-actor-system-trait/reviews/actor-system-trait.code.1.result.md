Verdict: pass

## Blocking findings

None. Tasks 1, 2, 3 and 5 are ticked and done in the diff. Task 4 is left unticked, as builder.md says it must be while the handoff is blocked. Every scenario in `specs/app/spec.md` has a test. The store mapping matches decision 4. `SendReceipt` has the same fields and derives as the client's. No protected doc was edited. The version is 0.29.0 in Cargo.toml, both skills and plugin.json. The two Blocking replacements fit the code: `ActorSystem::now() -> Result<Timestamp, OpError>`, `PlacementMember::run(self, ActorSystem, stop)`, and `anyhow` is a dependency of cicada-examples.

## Notes

1. Landing: main already has a `## 0.29.0 — unreleased` section in CHANGELOG.md and a 0.29.0 section in `docs/how-to/upgrading.md`, both from container-start-reply-route. This branch adds a second CHANGELOG heading with the same title. Merge the two into one section with one summary and both BREAKING lines. Handoff item 6 should say "add to the existing 0.29.0 section".
2. `impl From<OpError> for ActorApiError` (`crates/cicada/src/runtime/actor_api.rs`) is public API that the design, ADR 0086 and the CHANGELOG do not name. Name it in the changelog, or make it a private function.
3. The CHANGELOG says "a watcher without `Failed`", but the check needs both `Failed` and `Stopped`.
4. The handoff says the sample hook has "no behaviour change". In fact, a refused dead-letters watch now fails the start, where before it was ignored. This cannot happen today, because the catalog creates that singleton first.
5. The scenario "Startup hooks require an ActorSystem" (`openspec/specs/app/spec.md:467`, `crates/cicada-app/tests/worker_http.rs:461`) has a stale name now. http-actor-system can rename it.

## Not checked

I ran no tests, doctests or E2E; I relied on the builder's recorded checks. I did not compile the two proposed guide replacements; I checked them against the signatures by reading. I did not check the HTTP status mapping, which belongs to http-actor-system.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
