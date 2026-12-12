# Tasks

Normal lane. Version: 0.36.1 (nothing unreleased; a fix). Follow `design.md`; the spec is `specs/sqlite-store`.

- [x] 1. **Reproduce.** Decision 3's test of concurrent opens of new files, small by default and raised by
  `CICADA_OPEN_RACE_FILES`; child processes if one process does not show it. Run it before the fix with a large count
  (and load, if needed) and write in `design.md` which step answers busy at once and the failure count. Verify: the
  test fails before the fix.
- [x] 2. **Retry the whole open.** Decisions 1 and 2 in `SqliteStore::open`: on a busy code of any step, close the
  try's connections, pause 10 to 50 ms at random (`random_below` moved into `store::support`, the PostgreSQL store
  using it there), try again until `busy_timeout` has passed by `Instant`; other errors at once. Rustdoc of `open` and
  of `SqliteOptions::busy_timeout`. Verify: "Many opens of a new file" with the large count, 0 failures, counts in
  `design.md`; "Still busy" (an existing test or a new one); `cargo test -p cicada --features sqlite`.
- [x] 3. **Changelog, handoff and finishing checks.** A `Fixed` entry under a new `## 0.36.1 — unreleased`;
  `docs-handoff.md` with the `busy_timeout` row. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets --
  -D warnings`; `cargo test -p cicada --all-features`; `cargo check -p cicada --features sqlite` and `--features
  postgres`; `CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada` for the moved
  helper; `openspec validate sqlite-open-race --strict`. Commit.
