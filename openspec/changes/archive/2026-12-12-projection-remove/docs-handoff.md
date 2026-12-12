# Docs handoff for projection-remove

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

An operator removes a projection that the app no longer declares (ADR 0102). All additive; nothing breaks. It builds
on the prose `app-projections` and `projection-api` handed off; write those first.

- Core: `ActorSystem::remove_projection(name) -> Result<RemoveProjectionResult, OpError>`, with the new
  `cicada::projection::RemoveProjectionResult`: `Removed { versions: u64 }`, `Absent` (no version stored, or a name
  that breaks the rule of `Projection::NAME`) and `Declared` (this node declares it; nothing is removed). The store
  deletes the rows, the handled snapshots and the record of every version of the name in one transaction.
- HTTP, on `actor_api` only (the read-only router has no delete), `operator` scope: `DELETE /projections/{name}`
  answers `200 {"versions": n}` (`cicada::api::RemoveProjectionResponse`), `404 no-such-projection` when no version is
  stored (a malformed name included), `409` with the new problem type `urn:cicada:problem:projection-declared` while
  the serving node declares it, and `503` when the store is unavailable, a transaction that timed out included; that
  removes nothing. `no-such-projection` now has two meanings: for a read, the node declares no such projection; for a
  delete, nothing is stored. `docs/openapi.json` has `removeProjection`.
- Client: `ActorClient::remove_projection(name) -> ClientResult<RemoveProjectionResult>`; a server without the route
  (a plain `404`) is an error.
- Command line: `cicada delete projection NAME` prints `projection NAME removed: 1 version` (or `N versions`); with
  `-o json`, `{"name", "versions"}`. It fails with `projection NAME not found` and `projection NAME is declared by the
  server; remove it from the app on every node first`. `docs/reference/cli.md` is regenerated.
- The STATE column of `cicada get actors -o wide`, and the ROW column of `cicada get rows`, write DEL and the C1
  controls as JSON escapes (`\u007f`), so the cell stays JSON and no control reaches the terminal. Before, ROW wrote
  them as `\u{7f}` and STATE not at all.
- Proof: the conformance cases `projections_a_removal_takes_every_version`,
  `projections_a_scan_across_the_removal_completes_with_rows_missing`,
  `projections_a_removal_against_a_completion_leaves_no_removed_row` and
  `projections_a_write_against_a_removal_records_only_its_rows` (memory, SQLite and PostgreSQL); the PostgreSQL tests
  `a_write_that_waited_on_a_removal_records_the_version_again_with_its_rows` and
  `a_completion_that_waited_on_a_removal_completes_without_the_removed_rows` (`crates/cicada/src/tests/postgres/store.rs`);
  `crates/cicada/tests/projections.rs` (`a_node_does_not_remove_a_projection_it_declares`,
  `a_projection_removed_through_another_node_is_built_again_by_the_node_that_runs_it`);
  `crates/cicada-axum/tests/projections.rs`; `crates/cicada-client/tests/projections.rs`; `crates/cicada-app/tests/cli.rs`
  (`delete_projection_removes_what_the_server_does_not_declare_and_prints_the_count`).
- Rustdoc: the route in the table of the crate docs of `cicada-axum`.

## 1. Removing a projection in the operations guide

**Where.** `docs/operations.md`, a new subsection `Remove a projection` near the other operator tasks on the store (or
after the projections' section, once written).
**Text.** A projection the app no longer declares keeps its rows in the store: no node runs it, and nothing removes
it. Remove it once every node runs without it (after the rollout that dropped `App::project`):

```text
cicada delete projection old-findings
projection old-findings removed: 2 versions
```

Every version goes, with its rows and what each version had handled, in one transaction: on PostgreSQL it must end
within the 30-second socket time-out; on SQLite it holds the only writer while it runs. One that times out removes
nothing and answers `503`: run it again. The server refuses (`409 projection-declared`) while it declares the
projection itself; a name with no version stored is `404 no-such-projection`.
**Caveats.** The store does not record which nodes declare a projection, so only the serving node's declaration is
checked. Another node that still declares it is not stopped: its next scan, within 60 seconds, finds every actor behind
and builds the version again (a rebuild; nothing is lost). A node whose runner had stopped because a newer version
completed rebuilds only after it restarts. A scan of such a node that ran across the removal may still mark its version
complete: readers then get `complete: true` with rows missing until that node's next scan writes them. So: remove
only after every node runs without the projection.

## 2. The route in the HTTP guide

**Where.** `docs/guide/http.md`, the route table (the row of the projection routes from `projection-api`'s handoff).
**Text.** Add `DELETE /projections/{name}` (full router only): `200 {"versions": n}`, `404 no-such-projection` when
nothing is stored, `409 projection-declared` while the serving node declares it. From Rust,
`ActorClient::remove_projection(name)` answers `RemoveProjectionResult::{Removed { versions }, Absent, Declared}`.
**Caveats.** As in section 1: another node that declares it builds it again.

## 3. The command in the app guide

**Where.** `docs/guide/app.md`, the command table, the "Control" row.
**Text.** Add `delete projection NAME` next to `delete type NAME`: removes every stored version of a projection the
server does not declare, and prints the count of versions removed. With `-o json` it prints `{"name", "versions"}`;
the other `delete` commands ignore `-o`.

## 4. The core guide

**Where.** `docs/guide/core.md`, the projections section (from `app-projections`' handoff), after the versions.
**Text.** One paragraph: `ActorSystem::remove_projection(name)` removes every stored version of a projection this node
does not declare (`RemoveProjectionResult::Declared` otherwise, `Absent` when none is stored); the rule of section 1
applies.

## Blocking

None.

## Status

Checks run and passing: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
`cargo test --workspace` with PostgreSQL; `cargo check -p cicada` and `-p cicada-app` with each feature alone;
`cargo test -p cicada-examples --test docs` and `--test skill`; `openspec validate projection-remove --strict`. All
prose above is proposed text; none is written yet.
