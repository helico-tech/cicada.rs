# Tasks

Normal lane. Version: the batch's unreleased version (`python3 scripts/status.py`'s `release:` line names it; add to its
section). Follow `design.md`; the spec is `specs/projections`. Builds on `projection-store`'s store operations, which
must be on `main` first; drop their `allow(dead_code)` as this change calls them.

- [x] 1. **The trait and its declaration.** Decision 1: the module `cicada::projection` with `Projection`, `Rows`,
  `SourceActor`; `ActorSystemBuilder::project` and `App::project`; the start refusals of the core and of `App`; the
  pool warning (decision 5). Verify: "Start refusals".
- [x] 2. **The scan.** Decisions 2 and 3: one runner per declared projection on a node with a store, the scan
  (`projection_versions`, `projection_lag` in pages of 100, `get_actor`, `rows` in a task of its own with 60 s and its
  panic caught, `replace_rows`), completion, the stop on `Superseded`, `stop` aborting `rows`. Verify: "A missed change
  is found by the scan", "A new version is built beside the old", "Steady commits do not hold a rebuild back", "An
  older node stops", "A busy actor", "An actor gone during the call", "Stop", "A panic in rows", on virtual time.
- [x] 3. **Hints and errors.** Decision 2's hints, taken in batches of what is received, each address once; `Resync`
  adding one scan; decision 4's actor errors with their back-off, the failing set, and a store error ending in a scan.
  Verify: "A change reaches the rows", "A busy actor does not hold up another", "Hints faster than a scan", "One actor
  fails", "A store error while a hint is handled", "A corrupt actor", "A key given twice", "A time-out and an outage",
  "A failing actor holds back completion".
- [x] 4. **The read.** Decision 5: `system.rows::<P>()`, `RowsPage`, `ProjectedRow`, `RowsError` with its retries
  and the cursor's version. Verify: "Filtered and paged", "An undeclared filter", "Before the first write", "Read
  errors", "Nothing complete yet", on SQLite and, with `CICADA_PG_URL`, PostgreSQL.
- [x] 5. **Status and tests.** Decisions 6 and 7: `system.projections()` with `ProjectionStatus`; `TestActors` running
  the scans in `run_until_idle`, declared through `TestActorsBuilder::with`. Verify: "The status", "Rows after the
  turns", "A failing actor in a test".
- [ ] 6. **Rustdoc, changelog, handoff and finishing checks.** The rustdoc of decisions 5 and the Breakage section
  (`ActorSystem`'s "send-only" line, `--types none`'s help, `CICADA_UPDATE_CLI=true` for `docs/reference/cli.md`). An
  `Added` entry. `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace
  --all-targets -- -D warnings`; `CICADA_PG_URL=… cargo test --workspace`; `cargo check -p cicada` and `-p
  cicada-app` with each feature alone; `cargo test -p cicada-examples --test docs` and `--test skill`;
  `openspec validate app-projections --strict`. `serve` starts the runners: the batch gate's E2E class for it is
  `ClusterApiTest`. Commit.
