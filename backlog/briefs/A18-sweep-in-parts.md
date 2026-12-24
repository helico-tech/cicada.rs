# A18 — A sweep of a large backlog gets done

Source: the builder of A02, 2026-12-24. From reading, not measured.

## Problem

A sweep strips the hidden records and removes the expired ones with one `UPDATE` and one `DELETE` in one transaction
(`sweep_expired`: `crates/cicada/src/store/postgres/store.rs:2270`, `crates/cicada/src/store/sqlite/store.rs:2161`).
Nothing bounds how many rows they touch.

Since A02 a node sweeps when it starts. A store that was not swept for a long time, because its node never ran for an
hour at a stretch, has its whole backlog removed at the first start of the new version.

- PostgreSQL: a transaction may take 30 seconds. A sweep that needs more fails, is rolled back, and fails again at
  each start and each hour. The table only grows.
- SQLite: the sweep holds the one writer. Every commit of the node waits for it.

## Change

1. A sweep works in parts: each transaction strips or removes at most a fixed number of records (for example 5,000),
   oldest first, and the sweep goes on until a part comes back short. Between two parts other writes get their turn.
2. A sweep that fails half way has done its earlier parts; the next one goes on.
3. The number that `sweep_expired` reports stays the number of all removed records.
4. Two nodes that sweep at once do not wait for each other for long and do not fail.
5. Decide where the loop lives: in the store, or in the runtime with a store call per part. Shutdown must not wait for
   a whole backlog.

## Done when

- [ ] Measure first: the time of today's sweep over 1,000,000 expired records on SQLite and on PostgreSQL, in the
      report, with the time after the change.
- [ ] A test on both SQL stores: with more expired records than one part holds, one sweep removes them all, and no
      transaction touches more than a part.
- [ ] A test: a commit of an actor gets through while a long sweep runs on SQLite.
- [ ] A test: a node that stops during a long sweep stops in time.
- [ ] The conformance suite passes on every store.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features
```

## Out of scope

The retention window and the interval of the sweep.
