# Docs handoff for sqlite-open-race

Version: 0.36.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A bug fix of the SQLite store; no public item, wire format, schema, guarantee, CLI or HTTP route changes.

Several opens of the same new SQLite file at the same moment, in one process or in several, could fail one of them at
once with "database is locked", without waiting `SqliteOptions::busy_timeout`: SQLite answers
`PRAGMA journal_mode = WAL` on a fresh file busy without its busy wait. `Store::sqlite` now tries the whole open again
when any step answers busy: it closes what it opened, pauses 10 to 50 ms at random and starts again, until the busy
timeout has passed since the open began (by real time, not the store clock). No try starts after that; a try under
way may still wait for a lock, so an open that fails as locked can take longer than the busy timeout. It then fails
with `StoreError::Unavailable`, as before. Other errors (a file of another program, one of a newer schema version, a
migration's constraint) fail at the first try, as before.

The rustdoc of `Store::sqlite`, `SqliteStore::open` and `SqliteOptions::busy_timeout` says so. Tests:
`crates/cicada/src/tests/sqlite/open_race.rs` (`opens_of_a_new_file_at_once_all_succeed`, 8 opens of each of 10 new
files, `CICADA_OPEN_RACE_FILES` raises the count; `a_busy_try_runs_again_and_none_starts_after_the_timeout`;
`an_error_that_is_not_busy_ends_the_tries_at_once`; `an_open_of_a_file_locked_past_the_busy_timeout_fails_as_unavailable`).

## 1. The busy timeout also bounds the open's tries

**Where.** `docs/reference/stores.md`, the `busy_timeout` row of the SQLite options.
**Text.** Add to the row: "Also how long opening the store keeps trying again when a step of the open is busy, as when
several nodes or commands open the same new file at once. A try under way may still wait for a lock, so a failing open
can take longer."
**Caveats.** The timeout is a lower bound of how long a failing open takes, not an upper one.

## Blocking

None. No protected file changes; no doctest, link, guarantee row or skill route depends on this change.

## Status

Checks run: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings` and with
`--all-features`; `cargo check -p cicada` with `sqlite`, `postgres` and `testing` alone;
`CICADA_PG_URL=… cargo test -p cicada --all-features` (2,070 passed, 0 failed); `cargo test -p cicada-examples --test
skill --test docs` (29 passed); `openspec validate sqlite-open-race --strict`. Before the fix the race test failed 19
of 8,000 opens (1,000 files); after it 0 of 8,000, 0 of 16,000, and 0 of 8,000 under 24 CPU hogs (counts in
`design.md`). Section 1 is proposed text; nothing protected was edited.
