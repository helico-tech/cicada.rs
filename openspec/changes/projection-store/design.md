# Design

The store side of projections (ADR 0102, proposed here): three tables and five operations of the private `Backend`
trait, implemented by SQLite, PostgreSQL and the in-memory store, and checked by the conformance suite. Nothing public
calls them yet; `app-projections` does. Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **Migration 14, additive**, on both stores, with the same columns as the labels have (JSON as `TEXT` on SQLite,
   `jsonb` on PostgreSQL):
   - `projections (name, version, complete, created_at)`, key `(name, version)`;
   - `projection_sources (name, version, source, source_created_at, source_version)`, key `(name, version, source)`:
     what a version has handled of each source actor;
   - `projection_rows (name, version, source, key, ord, filters, row)`, key `(name, version, source, key)`, and an
     index `(name, version, ord, source, key)` for the order; PostgreSQL adds a GIN index on `filters`
     (`jsonb_path_ops`) as for labels.

   A row is named by its source and its key, so two actors never collide on a key (the proposal said unique in the
   projection; per actor keeps one actor's rows from failing another's).

2. **`replace_rows(name, version, source, created_at, source_version, rows)`**, one transaction: inserts
   `(name, version)` into `projections` when absent; answers `Superseded` when a higher version of `name` is complete;
   `Stale` when the stored source has the same `created_at` and a `source_version` at least as high; otherwise deletes
   the source's rows, inserts the new ones and upserts its source row, `Replaced`. So every node that runs a projection
   may write, and an older result never replaces a newer one (ADR 0102: no lease).

3. **`projection_lag(name, version, types, cursor, limit)`**, one read, in address order: `Behind {address,
   created_at, version}` for each actor of `types` whose source row is missing or differs in `created_at` or version,
   and `Gone {address, created_at}` for each source row with no actor of that address and `created_at`. A restart, a
   missed hint and a new version all show here.

4. **`drop_source(name, version, source, created_at)`**: deletes the source row and its rows when the stored
   `created_at` is the one given and no actor of that address and `created_at` exists; else nothing. A deleted actor's
   rows go here, not in the delete's transaction: every delete path stays as it is, and the rows go at the next scan
   (H1, eventually).

5. **`complete_projection(name, version)`**: marks the version complete, and deletes the rows, source rows and
   `projections` rows of every lower version of `name`, in one transaction. `projection_versions(name)` lists the
   versions with their `complete`, so a reader picks the newest complete one.

6. **`read_rows(name, version, filters, descending, cursor, limit)`**: rows `{source, key, ord, row}` by `(ord,
   source, key)`, ascending or descending, whose `filters` hold every given field with that value; one read per page;
   the cursor encodes the last `(ord, source, key)`. SQLite tests each filter with `json_extract` in the version's
   range; PostgreSQL uses `filters @> $n::jsonb`.

7. **Bounds**, checked in `Store` before any backend, as `StoreError::Invalid`: a name of 1–128 characters of `a-z`,
   `0-9`, `.`, `-`, `_`; a version from 1; a key of 1–256 bytes; at most 10,000 rows per source (a CVE list holds up to
   5,000); a row of at most 64 KiB of canonical JSON, nested at most `MAX_DEPTH`, without NUL; at most 8 filter
   fields per row, each a string of at most 256 bytes; `ord` an `i64`.

## Not done

- No lease for which node runs a projection: the conditional write makes each node safe, at the cost of each node
  doing the work. A lease can come later without a schema change to rows.
- Removing a projection the app no longer declares: an operator command in `projection-api`.

## Breakage

- Nothing breaks. Schema version 14; a node of version 13 ignores the new tables.
- Handoff: the three tables in the operations guide's list of what the store holds.
