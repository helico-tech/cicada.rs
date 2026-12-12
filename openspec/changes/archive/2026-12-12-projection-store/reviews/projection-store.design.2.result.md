Verdict: not yet

Round 1: B1 (locks), B3 (answers) fixed. B2 fixed on SQLite and in memory, not on PostgreSQL (below).

## Blocking

1. **PostgreSQL has a second end of a life** (design decision 2; spec "A deleted and recreated actor"). Decision 2 says "each store's one delete of an actor". On PostgreSQL, a commit that deletes and creates one address does not delete the row. It restarts the row in place (`postgres/store.rs` 2537-2570, `again`; it skips `remove_tree`). A hook in `remove_tree` or on `DELETE FROM actors` misses it. The old rows then stay until the lag redoes the actor, which breaks H1 "at once". If the server clock steps back, they stay for good. That commit is also the only way to get "the same store time" on PostgreSQL, whose clock is `clock_timestamp()`. Fix: name both paths and take the source lock in both. Add the scenario "deleted and created in one commit".

## Notes

- Lock order checked: `replace_rows` never waits on an actor row lock or a projection row that the delete holds. Taking the source lock after `FOR UPDATE` cannot deadlock. `complete_projection` and `replace_rows` are serialised by the name lock.
- `complete_projection` and an actor's delete share no advisory lock. Both delete rows of the same lower version and source, in different scan and table orders, so they can deadlock. The retry covers it, but only after `deadlock_timeout`, with the actor rows locked. Fix the table order in both, or say this is accepted.
- Decision 6: "one read" holds only as one `SELECT` on PostgreSQL (READ COMMITTED). Two statements, the check first, bring back round 1's empty page. Say "one statement", as `architecture.md` does.
- Frozen clock: a result still in progress from an old life at `(t, 0)` is accepted for a new life at `(t, 0)`. "Whatever the clock" claims too much: weaken it or list it in ADR 0102's "Not promised".
- The design's intro says "four operations"; it names five. The spec has no PostgreSQL race scenario for a write against a delete or a completion. 10,000 × 64 KiB means a delete can wait on about 640 MiB.

Questions for the owner: none.

## Not checked

`projection_lag` cost; the full Backend trait; nothing run.
