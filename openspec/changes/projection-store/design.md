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
   Each deletes the source's `projection_rows`, then its `projection_sources` (the order `complete_projection` keeps
   too, so the two cannot deadlock); on PostgreSQL it first takes the source's exclusive advisory lock (decision 3).
   The rows go with the actor (H1) at once. One case stays: a result made from an old life's first snapshot `(t, 0)`
   and written after a delete and a create at the same store time `t` is taken for the new life's first snapshot,
   until the new life's next commit.

3. **`replace_rows(name, version, source, created_at, source_version, rows)`** writes only the result of the actor's
   current snapshot, in one transaction, in this order (review B1):
   1. PostgreSQL: transaction advisory locks, keyed by the schema and the value, always in this order: `name` shared
      (`complete_projection` takes it exclusive), then `source` exclusive (an actor's delete takes it too). So writers
      of one source go one at a time, and a delete waits for a write in progress or the write sees the delete. The
      actor's row is not locked: every write of an actor takes it `FOR UPDATE` and claims skip locked rows, so a lock
      there would hold up the actor;
   2. `Superseded`, writing nothing, when a higher version of `name` is complete;
   3. the actor, read after the locks: `Gone` when absent, `Stale` when its `created_at` or version is not the one
      given. A commit just after the read is harmless: its hint or the next scan redoes the actor;
   4. otherwise `(name, version)` into `projections` when absent, the source row upserted, the source's rows deleted
      and the new ones inserted (PostgreSQL: one `INSERT … SELECT FROM unnest(…)` with arrays, as 10,000 rows pass
      the 65,535 parameters of a statement), `Replaced`.

   So any node may write (ADR 0102: no lease); two nodes with the same snapshot write the same rows one after the
   other; an older result never lands after a newer one. SQLite (`BEGIN IMMEDIATE`) and the in-memory store (one lock)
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

7. **Bounds**, checked in `Store` before any backend, as `StoreError::Invalid`: a name of 1–128 characters of `a-z`,
   `0-9`, `.`, `-`, `_`; a version from 1; a key of 1–256 bytes; at most 10,000 rows per source (a CVE list holds up to
   5,000) and at most 16 MiB of rows per source, so a delete never waits long on a write; a row of at most 64 KiB of canonical JSON, nested at most `MAX_DEPTH`, without NUL; at most 8 filter
   fields per row, each named by 1–64 characters of `a-z`, `0-9`, `_` (the SQLite path is built from it) with a string
   value of at most 256 bytes; `ord` an `i64`.

## Not done

- No lease for which node runs a projection: the conditional write makes each node safe, at the cost of each node
  doing the work. A lease can come later without a schema change to rows.
- Removing a projection the app no longer declares: an operator command in `projection-api`.

## Breakage

- Nothing breaks. Schema version 14; a node of version 13 ignores the new tables.
- Handoff: the three tables in the operations guide's list of what the store holds, and migration 14 in the
  migrations paragraph of `docs/architecture.md`.

## Design review

Round 1 (`projection-store.design.1`, not yet): B1 advisory locks in one order on PostgreSQL, not the actor's row,
and the actor's current snapshot decides (decision 3); B2 an actor's delete removes its projection data, so `drop_source` and the gone case go (decision 2); B3
the answers of a lower completion, a completion without rows and a read of a removed version (decisions 5 and 6).
Round 2 (`projection-store.design.2`, not yet): B1 the restart in place on PostgreSQL also ends a life (decision 2).
Notes taken: rows before sources in both deletes; one statement for a read; the frozen clock's case stated; 16 MiB
per source; race scenarios. Round 1 notes taken: the operations counted, `COLLATE "C"`, bounded filter names, `unnest` for large writes, the
architecture's migration paragraph.
