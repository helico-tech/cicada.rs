# Tasks

Normal lane. Version: the batch's unreleased version (`python3 scripts/status.py`'s `release:` line names it; add to its
section). Follow `design.md`; the spec is `specs/projections-http`. Builds on `app-projections`, which must be on
`main` first. ADR 0102's HTTP part is written: check it against what you build (decision 4).

- [x] 1. **The core's handle.** Decision 1: `ActorSystem::projection(name)` giving `Option<DeclaredProjection>`, with
  `rows()` as `app-projections`' query over `serde_json::Value` and `status()`. Verify: unit tests of the handle on
  `TestActors`, a declared and an undeclared name.
- [x] 2. **The routes.** Decision 2: `GET /projections`, `GET /projections/{name}` and `GET /projections/{name}/schema`
  on the full and the read-only router with the `operator` scope; the `400`, `404` `no-such-projection` and `409`
  `projection-version-changed` answers with their problem types documented; the route table in
  `crates/cicada-axum/src/lib.rs`; `docs/openapi.json` (`CICADA_UPDATE_OPENAPI=true`). Verify: "Filtered rows", "A
  field that is no filter", "A bad order or cursor", "A cursor of a replaced version", "A filter without a value", "The
  served version in the list", "A name the node does not declare", "A filter the served version lacks", "The row's
  schema", "The list".
- [x] 3. **The client.** Decision 3: `ActorClient::projections()`, `rows(name, &RowsQuery)` and
  `projection_schema(name)`, `None` for `no-such-projection` and an error for a plain `not-found`. Verify: "The client
  and a missing projection".
- [x] 4. **The commands.** Decision 3: `cicada get projections` and `cicada get rows` with `--filter`, `--desc`,
  `--limit`, `--all`, the stderr line for a page not complete, the `409` mid-way; `docs/reference/cli.md`
  (`CICADA_UPDATE_CLI=true`). Verify: "Rows from the command line", "Paging through a new version".
- [x] 5. **Changelog, handoff and finishing checks.** An `Added` entry. `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`;
  `cargo check -p cicada-app` with each feature alone; `cargo test -p cicada-examples --test docs` and `--test skill`;
  `openspec validate projection-api --strict`. The HTTP crates change: the batch gate's E2E class is `ClusterApiTest`.
  Commit.
