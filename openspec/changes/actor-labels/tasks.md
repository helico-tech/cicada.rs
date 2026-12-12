# Tasks

Normal lane. Version: 0.34.0 (**BREAKING**: `CreateOptions` becomes `#[non_exhaustive]` and five public structs gain
a field; nothing is unreleased, so this opens the section). Follow `design.md`; the spec is `specs/actor-labels`;
ADR 0098 is written. The owner agreed the picks on 2026-12-12 (S, L1–L9).

- [x] 1. **Options, checks and the turn.** Decisions 1, 3 and 5: `CreateOptions` gains `labels: BTreeMap<String,
  String>` and `label(name, value)` and becomes `#[non_exhaustive]`; one check of the bounds in
  `runtime/limits.rs` (name as the type-name rule, at most 100 characters; value 1 to 100 characters, no control
  character; at most 16), called by `CreateOptions::check` and by `support::check_creates` (`StoreError::Invalid` for
  a commit or remote report, before the store is read). `ActorCreate` gains `labels` (its own). Two creates of one
  address in one turn with different labels are `TurnError::Invalid` at the second call, as different pins are. A
  flow's `Target` gains `label(name, value)` beside `pinned_to` (`crates/cicada-actors/src/flow.rs`): it fails the
  turn permanently on `Target::existing`, and nothing of it goes into the journal. Verify: unit tests of the bounds
  in `limits.rs`; runtime tests on virtual time (`#[tokio::test(start_paused = true)]`, `TestActors`) in a new
  `crates/cicada/src/tests/runtime/labels.rs` for the bounds and the conflict in a turn; a flow test in
  `crates/cicada-actors/tests/flow.rs` that `Target::child(..).label(..)` creates a labelled child and `existing`
  with a label fails. Run `cargo test -p cicada --all-features` and `cargo test -p cicada-actors`.
- [x] 2. **The store and migration 11.** Decisions 4 and 7, and decision 8's module docs: `labels` on `ActorRecord`.
  Both SQL stores append migration 11 (`actors.labels`: `jsonb NOT NULL DEFAULT '{}'` on PostgreSQL, `TEXT NOT NULL
  DEFAULT '{}'` on SQLite; no index); the module docs of both `schema.rs` files name it additive and say that a
  version-10 node creates actors without labels and that its in-place restart on PostgreSQL keeps the old life's
  labels. Every backend writes a create's labels (outside a turn too) and, for a child create, merges the committing
  actor's stored labels with the child's own (own wins) in the commit's transaction; a merge over 16 makes the commit
  `CommitResult::Rejected` whether the child exists or not; an actor that exists keeps its labels; a restart in one
  commit writes the new create's labels. `get` and `list_records` read them; the memory store keeps a map. Verify: a
  new conformance module `labels.rs` in `crates/cicada/src/tests/conformance`, listed in `for_each_case!` and
  `every_case_is_generated`, with every scenario of the spec's first two requirements (create, keep, inherit and
  override, grandchild, independent, merge over 16 with and without an existing child, restart, delete and create);
  `labels` added to the restart test in `control.rs` and to `record()` in `crates/cicada/src/tests/fuzz/compare.rs`;
  upgrade tests `a_database_of_schema_version_10_is_opened_and_its_actors_have_no_labels` for SQLite and PostgreSQL;
  the `added_column` tests still pass. Run `cargo test -p cicada --all-features` with
  `CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada`.
- [x] 3. **Views, wire, fixtures and the client.** Decisions 6 and 9: `labels` on `ActorSnapshot` and `ActorView`
  (after `pinned_to`/`pinnedTo`, always written, `#[serde(default)]` so an older view reads `{}`); optional `labels` on
  `CreateActorRequest` and `ActorCreateView` (left out when empty; `{}` and `null` read as none), mapped to and from
  `ActorCreate`; the `PUT` handler and the client's `create_actor_with` carry them. `fixtures/leases.json` gains the
  cases of decision 6 (a `valid` report with labels, `accepted` `{}` and `null` naming the valid report without
  labels, `invalid` bad name, empty value, control character, 17 labels); the existing bytes stay. Then
  `CICADA_UPDATE_OPENAPI=true cargo test --workspace`; commit what it writes. Verify: `crates/cicada/src/api/tests.rs`
  and `crates/cicada/src/api/leases/tests.rs` (round trips, old bytes, `{}`/`null`, an older view without labels);
  `crates/cicada-axum/tests/api.rs` (a `PUT` with labels, a bad label is 400, `GET` shows them, a child created through
  `POST /leases/complete` inherits); `crates/cicada-client/tests/client.rs`; `cargo test -p cicada --test fixtures`;
  `cargo test -p cicada-conformance --test app_worker`.
- [x] 4. **The command line.** Decision 9: `cicada create actor --label name=value`, repeated, split at the first
  `=`, a bad one a usage error (exit 2); `ActorView` literals in `crates/cicada-app/src/output.rs` and
  `crates/cicada-app/src/tui/ui.rs` gain `labels`. No new table column or TUI fact. Then
  `CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui`; commit `docs/reference/cli.md`. Verify: parse
  tests in `cli.rs` (repeated labels, a value with `=`, a missing `=` and a bad name exit 2); an operator test in
  `crates/cicada-app/tests/` that `create actor --label` then `get actor -o json` shows them. Run
  `cargo test -p cicada-app --features tui`.
- [ ] 5. **Changelog and handoff.** A new `0.34.0` section under the `unreleased` heading of `CHANGELOG.md` (see
  builder.md, Version) with a summary line, the labels under Added (naming the tests), and a **BREAKING** line naming
  ADR 0098: `CreateOptions` is `#[non_exhaustive]` (use `new()` and the builders), `labels` in literals of
  `ActorRecord`, `ActorSnapshot`, `ActorView` and `ActorCreate`, `..` in patterns that name every field; migration 11
  is additive, upgrade servers before clients and workers that send labels. `docs-handoff.md` (template in
  `.claude/skills/change-loop/builder.md`) from the design's Breakage section. No edit to `README.md`, `AGENTS.md` or
  the guides. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-examples --doc`; `cargo test -p cicada-examples --test skill`; `cargo test --workspace` with
  `CICADA_PG_URL` set; `CICADA_E2E=1 CICADA_E2E_ONLY=ClusterApiTest cargo test -p cicada-e2e -- --nocapture` and the
  same with `CICADA_E2E_ONLY=SampleExecutorTest` (the HTTP create and the actor views change);
  `openspec validate actor-labels --strict`; commit.
