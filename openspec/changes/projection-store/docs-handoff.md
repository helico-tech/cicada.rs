# Docs handoff for projection-store

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The store side of projections (ADR 0102); nothing public calls it yet (`app-projections` adds the trait, the runner
and the reads). Users see one thing now: the schema.

- Migration 14 (SQLite and PostgreSQL, additive) adds three tables: `projections` (name, version, complete,
  created_at), `projection_sources` (the creation time and version each projection version handled of each source
  actor) and `projection_rows` (name, version, source, key, ord, filters, row). On PostgreSQL `filters` has a GIN index
  (`jsonb_path_ops`), as `actors.labels` has; names, sources and keys sort with `COLLATE "C"`.
- Every removal of an actor (a delete, a stop, a delete and create of one address in one commit) removes its
  projection rows and handled snapshots in the same transaction.
- A node of 0.36.2 or earlier (schema 13) ignores the new tables and so deletes an actor without its projection data,
  whose rows then stay until a higher version of the projection completes. So every node runs 0.36.3 before any node
  declares a projection.
- Proof: the conformance cases `projections_*` in `crates/cicada/src/tests/conformance/projections.rs` (all stores),
  the upgrade tests `a_database_of_schema_version_13_is_opened_and_its_actors_get_projection_rows` of
  `store/sqlite/upgrade_tests.rs` and `store/postgres/upgrade_tests.rs`, the bounds' unit tests in
  `crates/cicada/src/store/projection.rs`.

## 1. The schema is at version 14

**Where.** `docs/how-to/upgrading.md`, the paragraph before the first `Upgrade to` heading ("Stores write schema
version 13 …").
**Text.** "Stores write schema version 14 …".
**Caveats.** None.

## 2. Migration 14 in the architecture

**Where.** `docs/architecture.md`, the migrations paragraph ("is at version 13", and the sentence after "Migration 13
adds `actor_types.version` …").
**Text.** The schema is at version 14. Migration 14 adds the tables of projections
(ADR 0102, linked as `adr/0102-projections-rows-an-app-shapes.md` from the architecture): `projections`, `projection_sources` and `projection_rows`,
with indexes in read order `(name, version, ord, source, key)` and by `source`, and on PostgreSQL a GIN index on the
rows' `filters`. It is additive: a schema-13 node never reads or writes them, but it deletes actors without their
projection data, so every node runs schema 14 before any node declares a projection.
**Caveats.** The architecture's description of projections themselves (the runner, reads) waits for
`app-projections`.

## 3. Upgrade to 0.36.3

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.36.3` heading above `Upgrade to 0.36.1`.
**Text.** Version 0.36.3 breaks no Rust code, and the HTTP API and the guarantees do not change. Its migration 14 adds
the tables of projections and is additive: start new nodes first, then stop old ones, and do not restart 0.36.2 nodes
against the migrated schema. **Every node runs 0.36.3 before any node declares a projection** (a later release adds
them): an older node deletes an actor without its projection rows, which then stay until a higher version of the
projection completes.
**Caveats.** Nothing declares a projection in 0.36.3 itself; the rule matters for the release that adds them.

## 4. Operations: upgrading

**Where.** `docs/operations.md`, `Upgrading`, after the paragraph on "Version 0.34.0's schemas 11 to 13".
**Text.** Version 0.36.3's schema 14 adds the tables `projections`, `projection_sources` and `projection_rows`; it is
additive: start new nodes first, then stop old ones, and do not restart 0.36.2 nodes against the migrated schema. Every
node runs 0.36.3 before any node declares a projection; follow the 0.36.3 procedure (a link to `how-to/upgrading.md#upgrade-to-0363`).
**Caveats.** The anchor exists once item 3 is written.

## Blocking

None.

## Status

All text above is proposed; none of it is written. Checks run on the branch: `cargo fmt --all --check`; `cargo clippy
--workspace --all-targets -- -D warnings`; `cargo test --workspace --no-fail-fast` with `CICADA_PG_URL` (4,806 passed,
0 failed, before the last change of the name bounds); after it, `cargo test -p cicada --all-features` with PostgreSQL
(2,155 passed); `cargo check -p cicada` with each of `sqlite`, `postgres`, `testing` alone (no warnings);
`cargo test -p cicada-examples --test docs` and `--test skill`; `openspec validate projection-store --strict`.
