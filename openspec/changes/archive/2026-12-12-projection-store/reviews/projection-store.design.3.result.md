Verdict: not yet

## Blocking

B1. Old nodes leave rows. design.md "Breakage" says a schema-13 node ignores the new tables. But one still running in a rolling deploy deletes actors without their projection data. `projection_lag` lists only existing actors, so those rows stay until a higher version completes. This breaks ADR 0102 ("every delete ... deletes its projection data") and is missing from migration 14's note.
- (a) Name it in Breakage, both `schema.rs` notes and the upgrade handoff: "every node runs schema 14 before any node declares a projection" (like 0.34's version rule). Prose only.
- (b) The scan also lists source rows without an actor and removes them. Restores round 1's gone case.
My pick: (a).

B2. Duplicate keys in one `replace_rows` have no rule (decision 7, Bounds). PostgreSQL's 23505 becomes `Unavailable` in `map_error`, so the runner retries forever. SQLite too; in-memory likely keeps the last. Decide `Invalid`, checked in `Store`, with a scenario.

## Notes

1. Decision 2 says the deletes "cannot deadlock". A completion (name lock) and an actor delete (source lock) share no advisory lock. They delete the same lower-version rows through different indexes, so they can deadlock; the 8-try re-run covers it. Say so, and name each lock's key space.
2. Keys and filter values need "without NUL", like labels: PostgreSQL refuses NUL as `Invalid`, SQLite stores it.
3. Handoff: operations.md has no list of what the store holds. Schema 13 appears in architecture.md:113, upgrading.md:6 and operations.md "Upgrading".
4. For app-projections: the version rises only with a new state, so the scan misses `paused` and `last_turn_at`. The same-time case also happens under paused TestActors time and after a SQLite clock step back.

## Owner questions

None; the change loop picks B1 (a) or (b).

## Not checked

Builds, tests, a deadlock repro.
