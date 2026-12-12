# Design

The store side of projections (ADR 0102, proposed here): three tables and five operations of the private `Backend`
trait, implemented by SQLite, PostgreSQL and the in-memory store, and checked by the conformance suite. Nothing public
calls them yet; `app-projections` does. Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **Migration 14, additive**, on both stores, with the same columns as the labels have (JSON as `TEXT` on SQLite,
   `jsonb` on PostgreSQL; `name`, `source` and `key` `COLLATE "C"` on PostgreSQL, as `actors.address`, so both stores
   sort alike):
   - `projections (name, version, complete, created_at)`, key `(name, version)`;
   - `projection_sources (name, version, source, source_created_at, source_version)`, key `(name, version, source)`,
     and an index on `source`: what a version has handled of each source actor;
   - `projection_rows (name, version, source, key, ord, filters, row)`, key `(name, version, source, key)`, an index
     `(name, version, ord, source, key)` for the order and one on `source`; PostgreSQL adds a GIN index on `filters`
     (`jsonb_path_ops`) as for labels.

   A row is named by its source and its key, so two actors never collide on a key (the proposal said unique in the
   projection; per actor keeps one actor's rows from failing another's).

2. **The end of an actor's life removes its projection data**, in the same transaction, wherever a life ends: SQLite's
   delete of an actor, the in-memory store's removal, and on PostgreSQL both `remove_tree` and the restart in place of
   an instance a commit removes and creates again (`store.rs`, the `again` loop, which keeps the row; round 2 B1).
   Each deletes the source's `projection_rows`, then its `projection_sources`, the order `complete_projection` keeps
   too; on PostgreSQL it first takes the exclusive advisory locks of its sources' stripes (decision 3): the distinct
   stripes of the actors it removes, in ascending order, so a removal holds at most 256 advisory locks however large
   the tree (code review 1, B1: one lock per actor ran PostgreSQL's shared lock table out of memory at 20,000 actors,
   and the delete failed as `Unavailable`). A completion (the name's lock)
   and an actor's delete (the source's) share no lock and can still deadlock on PostgreSQL, through different indexes
   over the same lower-version rows: the store's re-run of a transaction that fails on a deadlock (8 tries) covers it
   (round 3, note 1).
   The rows go with the actor (H1) at once. One case stays: a result made from an old life's first snapshot `(t, 0)`
   and written after a delete and a create at the same store time `t` is taken for the new life's first snapshot,
   until the new life's next commit: with a frozen store clock, under `TestActors`' paused virtual time, or after a
   SQLite clock that stepped back.

3. **`replace_rows(name, version, source, created_at, source_version, rows)`** writes only a result of the actor's
   current life that is not older than the last it wrote, in one transaction, in this order (review B1):
   1. PostgreSQL: transaction advisory locks, keyed by a hash of the schema, the kind (`name` or `source`) and the
      value, so a name and a source never share a key, always in this order: `name` shared
      (`complete_projection` takes it exclusive), then the source's stripe exclusive (an actor's delete takes it too).
      A stripe is one of 256 keys, the source's hash modulo 256 (code review 1, B1). So writers of one source go one
      at a time, and a delete waits for a write in progress or the write sees the delete; two sources of one stripe
      also wait for each other, for one short write. A large removal holds every stripe it took until it commits, so
      the projection writes of those stripes wait for it (about 8 seconds for a tree of 40,000 actors). 256 is above
      PostgreSQL's default `max_locks_per_transaction` of 64, which sizes a shared table of 64 per connection, so a
      removal fits beside the others; fewer stripes would make unrelated writes wait more (code review 2, notes 2
      and 3). The
      actor's row is not locked: every write of an actor takes it `FOR UPDATE` and claims skip locked rows, so a lock
      there would hold up the actor;
   2. `Superseded`, writing nothing, when a higher version of `name` is complete;
   3. the actor, read after the locks: `Gone` when absent; `Stale` when its `created_at` is not the one given, when
      the version given is above the actor's, or when it is below the version the source row recorded for that
      life. A result of an older snapshot of the current life is written (`app-projections` round 2, B1): an actor
      that commits faster than its `rows` runs would otherwise never get fresh rows. Its rows then lag by one call,
      and `projection_lag` lists it until a call catches its current version. A commit just after the read is
      harmless: its hint or the next scan redoes the actor;
   4. otherwise `(name, version)` into `projections` when absent, the source row upserted, the source's rows deleted
      and the new ones inserted (PostgreSQL: one `INSERT … SELECT FROM unnest(…)` with arrays, as 10,000 rows pass
      the 65,535 parameters of a statement), `Replaced`.

   So any node may write (ADR 0102: no lease); two nodes with the same snapshot write the same rows one after the
   other; a result older than one already written never lands after it. SQLite (`BEGIN IMMEDIATE`) and the in-memory store (one lock)
   run writes one at a time.

4. **`projection_lag(name, version, types, cursor, limit)`**, one read, in address order: each actor of `types` whose
   source row is missing or differs in `created_at` or version, with its `created_at` and version. A restart, a missed
   hint and a new version all show here.

5. **`complete_projection(name, version)`**, under the exclusive lock on PostgreSQL: `Superseded` when a higher
   version is complete; otherwise inserts `(name, version)` when absent (a projection over no actors completes too),
   marks it complete, and deletes the rows, then the source rows, then the `projections` rows of every lower version,
   `Completed`.
   `projection_versions(name)` lists the versions with their `complete`.

6. **`read_rows(name, version, filters, descending, cursor, limit)`**: in one statement (a separate check first
   would see the version before a completion and its rows after it), `Superseded` when `version` is
   not in `projections` (a completion removed it between pages; the reader picks again); else rows `{source, key,
   ord, row}` by `(ord, source, key)`, ascending or descending, whose `filters` hold every given field with that
   value. The cursor encodes the last `(ord, source, key)`. SQLite tests each filter with `json_extract` in the
   version's range; PostgreSQL uses `filters @> $n::jsonb`.

7. **Bounds**, checked in `Store` before any backend, as `StoreError::Invalid`: a name of 1–128 characters matching
   the type-name rule `[a-z][a-z0-9._-]*`, so a URL or a command line cannot misread it (`.`, `..`, a leading `-`;
   `projection-api` round 3, note 4); a version from 1; a key of 1–256 bytes without NUL, unique within one call (a duplicate is `Invalid`, not a
   constraint error the runner would take for an outage; round 3, B2); at most 10,000 rows per source (a CVE list holds up to
   5,000) and at most 16 MiB of rows per source, their filter fields counted, so a delete never waits long on a write; a row of at most 64 KiB of canonical JSON, nested at most `MAX_DEPTH`, without NUL; at most 8 filter
   fields per row, each named by 1–64 characters matching `[a-zA-Z][a-zA-Z0-9_]*`, so a camelCase field such as
   `endedAt` can be one (the SQLite path is built from it; `app-projections` round 3, note 4) with a string
   value of at most 256 bytes without NUL; `ord` an `i64`.

## Not done

- No lease for which node runs a projection: the conditional write makes each node safe, at the cost of each node
  doing the work. A lease can come later without a schema change to rows.
- Removing a projection the app no longer declares: `projection-remove`.

## Breakage

- Nothing breaks. Schema version 14; a node of version 13 ignores the new tables, and so deletes an actor without its
  projection data, whose rows then stay until a higher version completes (round 3, B1). So every node runs schema 14
  before any node declares a projection, as 0.34's rule for type versions: migration 14's notes in `schema.rs` say so.
- Handoff: the three tables and schema 14 where the docs name the schema (the migrations paragraph of
  `docs/architecture.md`, `docs/how-to/upgrading.md`, the "Upgrading" section of `docs/operations.md`), and the rule
  above in the upgrade guide.

## Design review

After `app-projections` round 2 (B1, reopened while in build): a result of an older snapshot of the current life is
written unless older than the last written (decision 3).
Round 3 (`projection-store.design.3`, not yet): B1 older nodes delete without the projection data: every node runs
schema 14 before any declares a projection (Breakage, option (a); (b) would bring back the gone case); B2 duplicate
keys are `Invalid` (decision 7). Notes taken: the deadlock left to the re-run, the locks' key spaces, no NUL, the
handoff's places; the snapshot fields the scan misses go to `app-projections`.
Round 1 (`projection-store.design.1`, not yet): B1 advisory locks in one order on PostgreSQL, not the actor's row,
and the actor's current snapshot decides (decision 3); B2 an actor's delete removes its projection data, so `drop_source` and the gone case go (decision 2); B3
the answers of a lower completion, a completion without rows and a read of a removed version (decisions 5 and 6).
Round 2 (`projection-store.design.2`, not yet): B1 the restart in place on PostgreSQL also ends a life (decision 2).
Notes taken: rows before sources in both deletes; one statement for a read; the frozen clock's case stated; 16 MiB
per source; race scenarios. Round 1 notes taken: the operations counted, `COLLATE "C"`, bounded filter names, `unnest` for large writes, the
architecture's migration paragraph.

Code review 1 (`projection-store.code.1`, fix needed): B1 one advisory lock per removed actor; the source locks are
now 256 stripes, a removal taking the distinct ones in order. Notes taken: a doc comment, long comments, the filters
counted in the 16 MiB, the plan of `read_rows`' cursor checked. Code review 2
(`projection-store.code.2`, pass): notes taken: the test counts the delete's advisory locks, a large removal's wait
and the stripe count stated, the handoff's checks, two comments merged.
