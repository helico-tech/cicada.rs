# Tasks

Normal lane. Version: 0.36.3 (nothing is unreleased: add the section to `CHANGELOG.md` under `unreleased`). Follow
`design.md`; the spec is `specs/projections`. Store tests go through the conformance suite
(`crates/cicada/src/tests/conformance`), run on the in-memory store, SQLite and PostgreSQL
(`CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada`).

- [x] 1. **Migration 14 and the model.** Decision 1 on SQLite and PostgreSQL (`schema.rs` of each, appended; migration
  14's notes say every node runs schema 14 before any node declares a projection, as Breakage says), the in-memory
  store's tables, and the private `Backend` trait's five operations with their answers (`Replaced`, `Stale`, `Gone`,
  `Superseded`, `Completed`) and the bounds of decision 7 in `Store` as `StoreError::Invalid`. Verify: the schema tests
  of both stores (a fresh store and an upgrade from 13); unit tests of each bound, duplicate keys and NUL included.
- [x] 2. **Writes.** Decisions 2, 3 and 5 on the three stores: `replace_rows` with PostgreSQL's advisory locks (keys of
  decision 3), `complete_projection`, `projection_versions`, and the end of an actor's life removing its projection
  data in every path decision 2 names, PostgreSQL's restart in place included. Verify: the scenarios of the first and
  third requirements and "Deleted and created in one commit", "A deleted and recreated actor", in a new conformance
  module `projections.rs`.
- [x] 3. **Reads and races.** Decisions 4 and 6: `projection_lag` and `read_rows` with filters, both orders, the
  cursor and `Superseded`; on PostgreSQL the races "A write against a delete", "A write against a completion" and "Two
  writers of one snapshot" with two connections. Verify: the remaining scenarios in `projections.rs`, on the three
  stores.
- [x] 4. **Changelog, handoff and finishing checks.** An `Added` entry (the store side of projections, migration 14,
  the rule for a rolling upgrade). `docs-handoff.md` as the design's Breakage says. `cargo fmt --all --check`;
  `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace` with `CICADA_PG_URL` set;
  `cargo check -p cicada` with each of `sqlite`, `postgres`, `testing` alone; `cargo test -p cicada-examples --test
  docs`; `openspec validate projection-store --strict`. Commit.
