Verdict: not yet

## Blocking

1. **No PostgreSQL locks** (design 2, 4, 5). Under READ COMMITTED, Decision 2's order (check, rows, source row last) fails: two nodes writing one snapshot, the normal case, give a primary-key error; two versions leave both results' rows under either version, which the lag never repairs. `complete_projection` misses an uncommitted lower-version write, whose rows then stay unlisted. A `drop_source` deleting rows before its source row leaves rows the lag cannot see. Fix: lock the name (shared for `replace_rows`/`drop_source`, exclusive for `complete_projection`), then the source row first (`INSERT … ON CONFLICT DO UPDATE … WHERE older RETURNING`; `DELETE … RETURNING`), then rows. Test the races on PostgreSQL; SQLite's `BEGIN IMMEDIATE` already serialises writes.
2. **`created_at` is not unique per life** (2, 3). `VirtualClock`, paused `TokioClock` and SQLite after a clock step back stand still, so a restart keeps `created_at` at version 0: the new life is `Stale` until it passes the old version, the lag says `Behind` every scan (hot loop), old rows are served. A deleted life's slow writer also overwrites the new life's rows. Fix: `replace_rows` reads the actor row in its transaction; the actor's current `(created_at, version)` always wins; no such actor answers `Gone`.
3. **Undecided answers** (5, 6): `complete_projection` below a complete version, or before any row (an empty source type never completes); `read_rows` on a version removed mid-paging returns an empty page meaning "no rows"; answer `Superseded`, or resolve the newest complete version in the read and carry it in the cursor.

## Notes

- "Five operations", six named; the proposal lists four.
- `COLLATE "C"` on name, source, key, or pages differ between stores.
- Bound filter field names; SQLite builds `$."name"`.
- 10,000 × 64 KiB per transaction; PostgreSQL's 65,535 parameters need chunked inserts.
- A recreated address is both `Behind` and `Gone`; `Behind` suffices. Handoff: `architecture.md`'s migration paragraph too.

Questions for the owner: none.

## Not checked

The full Backend trait and conformance suite; lag cost. Nothing run.
