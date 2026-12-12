# Tasks

Normal lane. Version: the batch's unreleased version (`python3 scripts/status.py`'s `release:` line names it; add to its
section). Follow `design.md`; the specs are `specs/projections` and `specs/projections-http`. Builds on
`app-projections` and `projection-api`, which must be on `main` first (the problem type `no-such-projection` and the
projection routes are theirs).

- [x] 1. **The store's removal.** Decision 1: `remove_projection(name)` on the private `Backend` for SQLite,
  PostgreSQL (under the name's exclusive advisory lock) and the in-memory store, in `Store` with the name check,
  answering `Removed { versions }` or `Absent`; the conformance suite on the three stores, a writer that waits on the
  lock included. Take the proposal's "Findings to take" in the 40,000-actor test of
  `crates/cicada/src/tests/postgres/store.rs` (`pg_stat_clear_snapshot()` before each poll, or `pg_locks`; and
  `deleting.is_finished()` in the loop). Verify: "A removal during a completion", "A write that waited on the removal",
  "A scan across the removal".
- [x] 2. **The core.** Decision 1: `ActorSystem::remove_projection(name)` in `cicada::projection`, answering
  `RemoveProjectionResult` (`Removed { versions }`, `Absent`, `Declared` while this node declares the name, a bad name
  `Absent` before the store). Verify: "A projection the node declares" and "Removed while another node declares it"
  on `TestActors`.
- [ ] 3. **The route and the client.** Decision 3: `DELETE /projections/{name}` on the full router only, scope
  `operator`: `200 {"versions": n}`, `404` `no-such-projection`, `409` `projection-declared`, `503` for a time-out;
  `no-such-projection`'s rustdoc with both meanings; the route in the table of `crates/cicada-axum/src/lib.rs`;
  `docs/openapi.json` (`CICADA_UPDATE_OPENAPI=true`); `ActorClient::remove_projection(name)`, telling the problem
  types apart from a plain `not-found`. Verify: "A projection no longer declared", "A projection the node declares",
  "An unknown or malformed name".
- [ ] 4. **The command.** Decision 3: `cicada delete projection <name>`, printing the count of versions removed;
  `docs/reference/cli.md` (`CICADA_UPDATE_CLI=true`). From `projection-api`'s code review: the STATE column of the
  wide actor listing in `crates/cicada-app/src/output.rs` prints the state without the `escaped` helper, so DEL and
  the C1 controls reach the terminal; pass it through the helper, with a test. The helper writes `\u{7f}`, which is
  not JSON inside the ROW column's JSON: write `\u007f` there (`projection-api`'s code review 2). Verify: a command
  test against an in-process server, and the STATE column's escaping.
- [ ] 5. **Changelog, handoff and finishing checks.** An `Added` entry. `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace` with
  PostgreSQL; `cargo check -p cicada` and `-p cicada-app` with each feature alone; `cargo test -p cicada-examples
  --test docs` and `--test skill`; `openspec validate projection-remove --strict`. The HTTP crates change: the batch
  gate's E2E class is `ClusterApiTest`. Commit.
