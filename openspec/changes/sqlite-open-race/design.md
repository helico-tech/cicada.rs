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
   passed since the open began, with a pause of 10 to 50 ms between tries (random, so two opens do not keep meeting).
   Every connection of the failed try is closed first. The migration is one transaction and WAL is idempotent, so a
   try again starts from what the file holds.

   Not taken: retrying only the failing step, which needs every such step found and leaves the next one SQLite adds;
   a lock file next to the database, which another program's open would not honour.

2. **What stays.** An open that is still busy at the end of `busy_timeout` fails with `StoreError::Unavailable`, as
   the rustdoc says; any other error fails at once, as now; a file of another program or a newer version is refused
   at the first try. The rustdoc of `open` names the retry.

3. **The test.** Opens of new files at once: 8 opens of each of 100 fresh files, all succeed and leave one schema. If
   connections of one process do not show the failure, the test runs the opens in child processes (the test binary
   started again with an argument), as the failure was seen between processes.

## Breakage

- Nothing breaks. No handoff: the rustdoc covers it; the changelog says it under `Fixed`.
