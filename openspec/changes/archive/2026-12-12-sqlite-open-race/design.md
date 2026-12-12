# Design

Two opens of the same new SQLite file at once can fail one at once with "database is locked", without the busy wait
(`worker-store-test-timing`: 2 to 5 in 1,000). An open is rare and short, so the fix is a retry of the whole open, not a
hunt for each step SQLite answers busy without its handler. Version: the batch's unreleased version; a bug fix.

## Decisions

1. **Find the step, then retry the whole open.** The builder first reproduces the failure with the test of decision 3
   and notes in this design which step answers `SQLITE_BUSY` at once (likely the first `PRAGMA journal_mode = WAL` of
   a fresh file, which needs an exclusive lock, or a reader's connect while another connection sets up the WAL
   index). Then `SqliteStore::open` runs its steps (the writer's connect, the migration, WAL, the readers) again, from
   a closed state, when one fails with a busy code (`is_busy`, extended codes included), until `busy_timeout` has
   passed since the open began, by real time (`std::time::Instant`, never `SqliteOptions::clock`, which a test may
   hold still), with a pause of 10 to 50 ms between tries (random, so two opens do not keep meeting: the PostgreSQL
   store's `random_below` moves into `store::support` for both). The busy check runs on the `sqlx::Error` before
   `db_error` wraps it.
   Every connection of the failed try is closed first. The migration is one transaction and WAL is idempotent, so a
   try again starts from what the file holds.

   Not taken: retrying only the failing step, which needs every such step found and leaves the next one SQLite adds;
   a lock file next to the database, which another program's open would not honour.

2. **What stays.** No try starts after `busy_timeout`; one under way may still wait (`Conn::begin` tries three
   times), so the timeout is a lower bound of the wait. An open still busy then fails with `StoreError::Unavailable`, as
   the rustdoc says; any other error fails at once, as now; a file of another program or a newer version is refused
   at the first try. The rustdoc of `open` names the retry.

3. **The test.** Opens of new files at once: 8 opens of each of a number of fresh files, all succeed and leave one
   schema. A normal `cargo test` runs a few files; `CICADA_OPEN_RACE_FILES` raises the count, as `PROPTEST_CASES`
   does. If connections of one process do not show the failure, the opens run in child processes (the test binary
   started again with an argument), as it was seen between processes and under load. The builder writes the failure
   counts before and after the fix, with the count and the load, into this design.

## Findings of the build

- **The step.** Every failed open failed at `PRAGMA journal_mode = WAL` with plain `SQLITE_BUSY` (code 5, "database is
  locked"), found by labelling each step's error for the run (the labels are not kept). No connect, migration or
  reader failed. Turning a fresh file from its rollback journal to WAL needs the file to itself, and another open's
  connection holds a lock on it at that moment; why SQLite answers that step without its busy wait was not traced
  into SQLite's source. The step is what the runs show.
- **One process shows it.** Connections of one process (8 tasks on a multi-thread runtime, one open each, started by a
  barrier) failed without added load, so the test needs no child processes.
- **Counts, before the fix** (no load, an M-series Mac with 18 cores): 200 files, 3 of 1,600 opens failed; 1,000 files,
  19 of 8,000 failed, all at WAL.
- **Counts, after the fix**: 1,000 files, 0 of 8,000 failed; 2,000 files, 0 of 16,000; 1,000 files under 24 CPU hogs
  (`yes`), 0 of 8,000.
- **The busy check.** `schema::migrate` and `Conn::connect` already wrap their errors with `db_error`, so the check
  looks at the `sqlx::Error` inside `StoreError::Unavailable` (a downcast of its source) rather than before the
  wrapping; it still reads SQLite's code, never the message. `while_busy` in `store.rs` holds the loop, so its rules
  (a busy try runs again, none starts after the timeout, other errors end at once) have tests of their own.

## Breakage

- Nothing breaks. The changelog says it under `Fixed`. Handoff: the `busy_timeout` row of `docs/reference/stores.md`
  also bounds how long an open tries again.

## Design review

Round 1 (`sqlite-open-race.design.1`, ready for tasks), notes taken: real time for the deadline, the timeout a lower
bound, a small test by default with the counts recorded, `random_below` shared, the busy check before `db_error`, the
handoff line. Q1 decided in the loop: this change moves ahead of `sandbox-changes`.
