# Tasks

Normal lane. Version: 0.34.0 (the batch `actor-labels` opened; **BREAKING** lines are added to its section). Follow
`design.md`; the spec is `specs/actor-labels`. Built after `actor-labels` landed: it reads the `labels` column. The
owner split this change off `actor-labels` on 2026-12-12 (S).

- [x] 1. **`ActorFilter`, the store and migration 12.** Decisions 1–3 and 6: `cicada::ActorFilter` at the crate root
  (not the prelude) with `new()`, `prefix(..)`, `label(name, value)` (replaces a name given before), public `prefix`
  and `labels`, `#[non_exhaustive]`, `From<&str>`, `From<&String>`, `From<String>`, and a crate-private check (the
  label bounds of `runtime/limits.rs`, at most 16). The private store trait's `list` and `list_records` take
  `&ActorFilter`. PostgreSQL appends migration 12 (`CREATE INDEX actors_labels ON actors USING gin (labels
  jsonb_path_ops)`) and adds `labels @> $n::jsonb` only when labels are given; SQLite appends an empty migration 12
  with a comment and adds `json_extract(labels, ?) = ?` per label with the path bound; the memory store compares maps.
  The module docs of both `schema.rs` files name migration 12 additive and say the PostgreSQL index holds writes to
  `actors` while it builds. Verify: a new conformance module `label_filter.rs` in
  `crates/cicada/src/tests/conformance`, listed in `for_each_case!` and `every_case_is_generated`, with the scenarios
  of the spec's first requirement (across types, every label must match, pages with a filter, a value with `=`, a
  name with dots, no labels lists as before); upgrade tests that a schema-11 database opens at 12 for SQLite and
  PostgreSQL. Run `cargo test -p cicada --all-features` with
  `CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada`.
- [x] 2. **`ActorSystem` and HTTP.** Decisions 2, 4 and 5: `ActorSystem::list_actors` and `list_actors_with_state`
  take `filter: impl Into<ActorFilter>` and refuse a bad one with `OpError::Invalid`. `GET /actors` and
  `GET /actors/states` read `label` repeated, split at the first `=`, refuse a malformed one, a name twice or more than
  16 with 400, and write `Cicada-Label-Filter: applied` when the request had a `label`. The rustdoc of
  `ActorSystem::get_actor` names `labels` among the snapshot's fields (review note 4 of `actor-labels`). Both OpenAPI documents name
  the parameter (repeated) and the header; then `CICADA_UPDATE_OPENAPI=true cargo test --workspace`, and commit what
  it writes. Verify: runtime tests on virtual time (`#[tokio::test(start_paused = true)]`, `TestActors`) in
  `crates/cicada/src/tests/runtime/labels.rs` for both system listings and a bad filter; in
  `crates/cicada-axum/tests/api.rs`, every scenario of the spec's second requirement and the header present with
  labels and absent without. Run `cargo test -p cicada --all-features` and `cargo test -p cicada-axum`.
- [x] 3. **The client.** Decisions 2 and 5: the client's `list_actors` and `list_actors_with_state` take
  `impl Into<ActorFilter>`, send each label as `label=name=value` (percent-encoded), and with labels fail with a
  `ClientError` that says the server ignored the label filter when the answer lacks the header. Verify: in
  `crates/cicada-client/tests/client.rs`, a filtered listing against a real router, and against a stub server that
  answers 200 without the header (the error), and a listing without labels against that stub (no error). Run
  `cargo test -p cicada-client`.
- [x] 4. **The command line.** Decision 4: `cicada get actors --label name=value`, repeated; a bad one is a usage
  error (exit 2); the client's error exits 1. From the review of `actor-labels` (notes 1 and 2): `create actor --label`
  and `get actors --label` parse through one helper that uses the public label constants of the core instead of
  literals, and refuse a name given twice (exit 2); the help says so. Then
  `CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui`;
  commit `docs/reference/cli.md`. Verify: parse tests in `cli.rs`; an operator test in `crates/cicada-app/tests/`
  that `get actors --label` lists only the matching actors, and parse tests that a name twice exits 2 for both
  commands. Run `cargo test -p cicada-app --features tui`.
- [x] 5. **Changelog and handoff.** In the `0.34.0` section of `CHANGELOG.md`: the filter under Added (naming the
  tests), and on the **BREAKING** list the calls that stop compiling (design, Breakage) and "upgrade every server
  before a client filters by labels". `docs-handoff.md` (template in `.claude/skills/change-loop/builder.md`) from the
  design's Breakage section. No edit to `README.md`, `AGENTS.md` or the guides. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-examples --doc`; `cargo test -p cicada-examples --test skill`; `cargo test --workspace` with
  `CICADA_PG_URL` set; `CICADA_E2E=1 CICADA_E2E_ONLY=ClusterApiTest cargo test -p cicada-e2e -- --nocapture` (the
  listings change); `openspec validate actor-label-filter --strict`; commit.
