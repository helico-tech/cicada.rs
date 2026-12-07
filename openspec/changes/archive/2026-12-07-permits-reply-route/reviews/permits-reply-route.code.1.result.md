Verdict: pass

Reviewer: claude-opus-5-5 (same family; owner: no GPT, 2026-11-28).

## Blocking findings

None. All tasks are ticked and in the diff. Every scenario of both deltas has a test. Version, CHANGELOG (breaking), regenerated contracts and the ADR row are in order. No protected docs are edited.

## Notes

1. Builder's question: "Gone before told" can be reached through messages. A Release grants on a node still stored `live` (`free_places` reads the stored status). Then a due `Check` marks it silent and an operator's `Gone` runs, both before the grant's `Notify`, when the pool is paused or backlogged. So the seeded-state test covers a real path. A test driven by messages (pause the pool, Release, advance past the silence, Gone, resume) would be stronger.
2. The handoff Status says a doc-comment change alters the hashes. Not true: `Contract::hash` strips descriptions (`crates/cicada/src/contract.rs:72`).
3. Handoff part 5, the rollback caveat: the reason is off. A 0.30 node refuses these types after 0.31 registers them, whether or not a flow holds anything. The hazard specific to flows: a pool state with a route entry (no `messageType`) does not decode on 0.30.
4. The doctests and handoff blocks use `acquire_with(id)?`. `From<E> for HandlerError` is not permanent (`crates/cicada/src/turn.rs:89`), so the Continue's policy retries a bad id before the run fails. The tests' `.map_err(HandlerError::permanent)?` fits the examples better.
5. Rare race: a run created again at the same address can lose its entries, even with a fresh request ID, to a delayed `Stopped` of the old run (only if that `Stopped` turn is retried). Placement already has this for every target. The rustdoc names only the case where the ID is the same.

## Not checked

No tests run (suite, gate, E2E). I did not recompute the CHANGELOG contract hashes or run `openspec validate`.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
