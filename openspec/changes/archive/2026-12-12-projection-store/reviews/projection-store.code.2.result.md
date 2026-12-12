Verdict: pass

Same-family reviewer (claude-opus-5-5; owner: no GPT). Read `2b258cb8..966337ff` (the fix commit after the rebase; the range-diff of the earlier commits shows only the CHANGELOG merge) and the design update `26051ae6`.

## Blocking

None. B1 of round 1 is fixed. Every removal takes the stripes of its actors in one statement, ascending, at most 256. `commit` takes the stripes of all of `removed` (deletes, restarts in place, a stop's tree) after its row locks and before the first removal. The later calls are subsets, so they take no lock. `delete` takes its stripes once, after its row locks. `replace_rows` takes the name, then one stripe, and no actor row lock. So no new lock-order cycle. A retry builds a new `Tx`, so `stripes` starts empty. Notes 1–4 of round 1 are taken.

## Notes

1. `tests/postgres/store.rs`, the 40,000-actor test: on the compose database (500 connections) it passes with one lock per actor too, so the gate would not catch a regression. A check that counts the delete's advisory locks in `pg_locks` would. For example, while the delete waits behind a stripe that another connection holds.
2. A removal of a large tree holds all 256 stripes until it commits, so every projection write waits for it (about 8 s at 40,000 actors). The design's "for one short write" covers only a write waiting for a write. Worth one sentence in the design.
3. 256 locks in one transaction is 4× PostgreSQL's default `max_locks_per_transaction` (64). Many large removals at the same time can still fill a default server's lock table. 64 stripes would fit that budget, at the cost of more waiting between writes.
4. The Status of `docs-handoff.md` still lists round 1's checks (2,155 passed).
5. `read_rows`: two comments in a row both start "One statement". Merge them.

## Not checked

Tests, the gate, the race cases, and whether the new test fails before the fix on a default `postgres:17.5-alpine` (I took the builder's word for it).

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
