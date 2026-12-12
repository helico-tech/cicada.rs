# Proposal

## Why

Found by `worker-store-test-timing` (2026-12-12): when two processes open the same new SQLite file at the same moment,
one `Store::sqlite` can fail at once with "database is locked", without waiting for `SqliteOptions::busy_timeout`
(5 s). Two opens of a new file failed 2 to 5 times in 1,000; of an existing file, 0 times. The likely spot is the first
setup of a fresh file (`PRAGMA journal_mode = WAL` in `crates/cicada/src/store/sqlite/store.rs`, then the migrations),
where SQLite returns `SQLITE_BUSY` without calling the busy handler. The rustdoc says the open fails with `Unavailable`
when the file is locked, so it is documented; but two nodes, or a node and an operator command, that start together on
a fresh file can see one fail.

## What Changes

- Find which step of the open fails without the busy wait, and retry the whole open within the busy timeout, so two
  opens of a new file both succeed.
- A test of many concurrent opens of a new file.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes: retry the whole open within the busy timeout
(`design.md`).

## Order

After `agent-image`. Before `sandbox-changes`.

## Impact

Crates: cicada.
