Verdict: fix needed

Same-family reviewer (claude-opus-5-5; owner: no GPT).

## Blocking

1. `postgres/store.rs`, `Tx::remove_projection_data`: it is called first in `remove_tree` and in the restart loop, and takes one `pg_advisory_xact_lock` per removed instance. Advisory locks use the server's shared lock table; row locks do not. So deleting or stopping a large tree now fails, even with no projection. How to see it: on a throwaway `postgres:17.5-alpine` with default settings, one transaction got 12,000 advisory locks, but 20,000 failed with `out of shared memory` (53200). `map_error` makes that `Unavailable`, so the delete never succeeds. While it runs, it also uses up lock space that other sessions need. The same delete worked before this change. Fixed means: a removal takes a bounded number of advisory locks, whatever the tree's size. One way: bucketed source keys, taken in ascending order in one statement. This needs a design line (decisions 2 and 3) and a PostgreSQL test that removes a tree larger than the bound.

## Notes

1. `testing/memory.rs:505-506`: `superseded` now has `admitted`'s doc line, and `admitted` has no doc comment.
2. Some comments are over 120 columns: the `commit` and `replace_rows` docs in `store/mod.rs` (162 and 176 characters) and the restart-loop comment in `postgres/store.rs` (139).
3. The 16 MiB limit per source does not count filters, which can add about 25 MB at 10,000 rows. Count them, or say so.
4. PostgreSQL `read_rows`: under a generic plan, `$4 IS NULL OR (ord, source, key) > (…)` is not an index condition, so later pages filter from the start.
5. Every spec scenario has a test. Tasks, changelog, versions, OpenAPI and the handoff are correct; no protected docs were edited.

## Not checked

The tests, the gate, the race cases, and how long large tree deletes took before this change.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
