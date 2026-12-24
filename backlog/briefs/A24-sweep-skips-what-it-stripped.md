# A24 — A sweep does not read what it stripped before

Source: the reviewer of A18, 2026-12-24; timed with the SQL by hand on PostgreSQL.

## Problem

A sweep strips the hidden outcomes (`visible_until` is over) and leaves the minimal records until the retention ends. It
finds them through `outcomes_visible_until`, an index on all outcomes that have a `visible_until`, stripped or not. Each
sweep starts at the oldest, so its first part walks over every record that is stripped already. With 2,000,000 of them
and nothing to do:

| `visible_until` | Before A18 | Since A18 |
| --- | --- | --- |
| equal to `finished_at` | 0.2 s | 0.35 s |
| five `keep_for` ages | 0.2-0.3 s | 1.1 s |
| random within a day | 0.3 s | 3-4 s |

That part is not bounded by its 5,000 records, so a very large store could still reach the 30 seconds of a transaction.
SQLite uses the same index (`crates/cicada/src/store/sqlite/schema.rs`) while it holds the writer.

## Change

An appended migration on both SQL stores replaces `outcomes_visible_until` by an index on the outcomes that are hidden
and not stripped yet (`WHERE NOT stripped`, on SQLite `WHERE stripped = 0`). First grep every other reader of the old
index. The upgrade guide has one line on migrations of `outcomes` in 0.41.0: say it there once for all of them.

## Done when

- [ ] A test on both SQL stores: the plan of the strip names the new index.
- [ ] Measured, in the report: a sweep with nothing to do over 1,000,000 stripped records, before and after, on both.
- [ ] A database of 0.40.2 opens after the migration, and the conformance suite passes on every store.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features
```

## Out of scope

The interval of the sweep and its parts.
