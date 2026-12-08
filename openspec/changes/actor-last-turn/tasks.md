# Tasks

Normal lane. Version: 0.33.0 (**BREAKING**: three public structs gain a field; nothing is unreleased, so this opens the
section). Follow `design.md`; the specs are `specs/store-backends` and `specs/management-api`; ADR 0094 is written.
From Factory's ask (owner: F3 A, 2026-12-07).

- [x] 1. **The store and migration 10.** Decisions 2 and 3 and "Migration 10": `last_turn_at: Option<Timestamp>` on
  `ActorRecord` with rustdoc ("the store time of the latest commit of a turn of this actor, a claim-limit failure
  included, which runs no handler; none before the first, and for a new life"). Both SQL stores append migration 10
  (`ALTER TABLE actors ADD COLUMN last_turn_at`, nullable, no default, no index; the module docs of both `schema.rs`
  name it additive, and say that a schema-9 node's restart on PostgreSQL keeps the old life's time), set it to the
  commit's store time in the statement of every committed `commit` that releases the lease, and read it in `get` and
  `list_records`. The PostgreSQL statement that deletes and creates one address in one commit
  (`postgres/store.rs`, about line 2462) sets `last_turn_at = NULL`; check the SQLite and memory paths of the same case.
  The memory store keeps the field. Verify: a new conformance module `last_turn.rs` in
  `crates/cicada/src/tests/conformance`, listed in `for_each_case!` and `every_case_is_generated`, with the three groups
  of the design's Tests section and every scenario of `specs/store-backends`; the field added to
  `control_a_restart_of_an_actor_that_is_there_starts_a_new_life_in_every_field` and to `record()` in
  `crates/cicada/src/tests/fuzz/compare.rs`; the upgrade test
  `a_database_of_schema_version_9_is_opened_and_its_actors_have_no_last_turn` for SQLite and PostgreSQL; the existing
  `added_column` tests still pass. Run `cargo test -p cicada --all-features` with
  `CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada`.
- [x] 2. **The views and OpenAPI.** Decision 4: `last_turn_at` on `ActorSnapshot` and `ActorView` (`lastTurnAt`, the
  last field after `pinnedTo`, `#[schemars(with = "Option<Timestamp>")]`, `#[serde(default, with =
  "serde_instant::option")]`, always written), with rustdoc as in task 1 and "an older server's view reads none";
  mapped from the record wherever the snapshot and the view are built. `last_turn_at: None` in the `ActorView`
  literals of `crates/cicada-app/src/output.rs` (about line 385) and `crates/cicada-app/src/tui/ui.rs` (about line
  760). Then `CICADA_UPDATE_OPENAPI=true cargo test --workspace` rewrites `docs/openapi.json`; commit what it writes.
  Verify: in `crates/cicada/src/api/tests.rs`, `lastTurnAt` written as `null` and as an instant, and an older view
  without it read as `None`; runtime tests on virtual time (`#[tokio::test(start_paused = true)]`, `TestActors`) in
  `crates/cicada/src/tests/runtime/operations.rs`: `get_actor` and `list_actors_with_state` carry a local turn's time, a
  `complete_turn` sets it and a `release_turn` does not. Run `cargo test -p cicada --all-features` and
  `cargo test -p cicada-app --features tui`.
- [x] 3. **HTTP and client.** Every scenario of `specs/management-api`: in `crates/cicada-axum/tests/api.rs`,
  `GET /actors/{type}/{key}` and `GET /actors/states` write `lastTurnAt`, `null` before the first turn; a turn
  completed through `POST /leases/complete` sets it, one given back through `POST /leases/release` leaves it; both
  routers' documents have it as optional and nullable. In `crates/cicada-client/tests/client.rs`, `get_actor` and
  `list_actors_with_state` return it. Verify: `cargo test -p cicada-axum` and `cargo test -p cicada-client`, and the
  OpenAPI drift test.
- [x] 4. **Changelog and handoff.** A new `0.33.0` section under the `unreleased` heading of `CHANGELOG.md` (see
  builder.md, Version) with a summary line, the field under Added (naming the tests), and a **BREAKING** line naming
  ADR 0094: `last_turn_at` in literals of `ActorRecord`, `ActorSnapshot` and `ActorView` and `..` in patterns that name
  every field; migration 10 is additive, start new nodes before stopping old ones. `docs-handoff.md` (template in
  `.claude/skills/change-loop/builder.md`) from the design's Breakage section: architecture (schema version 10,
  migration 10, `lastTurnAt` in the actor views, the change-hint gap), "List actors with their state" in
  `guide/core.md` and `guide/http.md` (the field, null, older servers, a claim-limit failure counts, dashboards use it
  instead of outcomes), core's "Follow changes" (the gap), `guide/app.md` (`describe actor` and JSON show it), the
  upgrade guide for 0.33.0 and the schema paragraph of `operations.md`. No edit to `README.md`, `AGENTS.md` or the
  guides. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-examples --doc`; `cargo test --workspace` with `CICADA_PG_URL` set;
  `CICADA_E2E=1 CICADA_E2E_ONLY=ClusterApiTest cargo test -p cicada-e2e -- --nocapture` and the same with
  `CICADA_E2E_ONLY=SampleExecutorTest` (the actor views change); `openspec validate actor-last-turn --strict`; commit.
