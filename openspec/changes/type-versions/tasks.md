# Tasks

Normal lane. Version: 0.34.0 (the batch `actor-labels` opened; **BREAKING** lines are added to its section). Follow
`design.md`; the specs are `specs/type-registry`, `specs/turn-leases` and `specs/store-backends`; ADR 0100 is written.
Built after `actor-label-filter` landed: migration 13 follows its 12.

- [x] 1. **Versions in the contract.** Decision 1: `Contract` gains `version` and `base_version` with getters,
  `Contract::versioned(version, base_version)`, the JSON form with `"version"` when not 1 and `"baseVersion"` when not
  0, the hash over that form, and `from_json` reading them (absent as 1 and 0). `Actor` gains `const VERSION: u32 = 1`
  and `const BASE_VERSION: u32 = 0`, which `contract_of` uses. `TypeDef` gains `version` and `base_version`. The bounds
  of decision 1 in one check. `fixtures/contracts.json` gains cases with a version, a base version and both; every
  existing case keeps its hash. Verify: unit tests in `contract.rs` (old hashes unchanged, new ones differ, JSON round
  trip, absent fields); `cargo test -p cicada --test fixtures`. Run `cargo test -p cicada --lib contract`.
- [x] 2. **The store: migration 13, the rule and the claim.** Decisions 2, 3 and 5: both SQL stores append migration
  13 (`actor_types.version`, `actor_types.base_version`, with defaults; module docs name it additive and say a running
  0.33 node does not check hashes in its claims). `register` applies the rule of decision 2 atomically (row lock or a
  conditional update) and answers `Replaced` with the previous registration, or a conflict whose reason names the
  rule. `claim_due` and `next_due_at` take each type with the claimer's hash and admit or count only actors whose
  type's registered hash equals it, in the statement, on every backend; `lease_turns` passes its map through and its
  rustdoc drops "not atomic". Verify: a new conformance module `type_versions.rs` in
  `crates/cicada/src/tests/conformance`, listed in `for_each_case!` and `every_case_is_generated`: replace, lower,
  equal numbers with another hash, one higher and one lower, concurrent replaces (2 and 3 end at 3), a claim and
  `next_due_at` with an old hash admit and count nothing while other types go on; upgrade tests that a schema-12
  database opens at 13 with types at 1 and 0, for SQLite and PostgreSQL. Run `cargo test -p cicada --all-features`
  with `CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada`.
- [x] 3. **The start.** Decision 2's start check: a node's start (`runtime/system.rs`, about line 586) and a worker's
  (`runtime/worker.rs`, about line 369) read the registry and apply the rule to every hosted type before registering
  any; one conflict fails the start naming the type and the rule, and writes nothing; a replace is logged at info;
  versions out of bounds fail the start. `RegisterContractResult` gains `Replaced { previous }`. Verify: runtime tests
  on virtual time (`#[tokio::test(start_paused = true)]`, `TestActors`) in a new
  `crates/cicada/src/tests/runtime/type_versions.rs`: the rolling upgrade of the spec (node A at 1, node B at 2: B's
  start replaces, A claims nothing more of the type and does not spin, A's running turn commits, B runs the waiting
  messages, A's other types go on); one conflict stops the whole start; `VERSION = 0` fails. Run
  `cargo test -p cicada --all-features`.
- [ ] 4. **HTTP, client, command line and the referee.** Decision 4: `RegisterTypeRequest` gains optional `version` and
  `baseVersion` (bounds: 400), `TypeView` both, always written (`#[serde(default)]` reads an older view as 1 and 0); a
  replace answers 200, a conflict 409 with the rule in its detail; the client's `register_type` sends the versions and
  leaves them out at their defaults; `cicada get types` gains a `VERSION` column (`2`, or `2+1` with a base version);
  `cicada-conformance` takes the fields in its `TypeView` literals and its `PUT /types`. Then
  `CICADA_UPDATE_OPENAPI=true cargo test --workspace` and `CICADA_UPDATE_CLI=true cargo test -p cicada-app --features
  tui`; commit what they write. Verify: `crates/cicada-axum/tests/api.rs` (every scenario of the modified HTTP
  requirement and of "Versions on the HTTP API"); `crates/cicada-client/tests/client.rs` (a version-1 body without
  version fields, a version-2 replace); a `get types` output test in `cicada-app`; `cargo test -p cicada-conformance
  --test app_worker`.
- [ ] 5. **Changelog and handoff.** In the `0.34.0` section of `CHANGELOG.md`: versions under Added (naming the tests
  and ADR 0100), and on the **BREAKING** list `RegisterContractResult::Replaced` and the new fields of `TypeDef`,
  `TypeView` and `RegisterTypeRequest`, and "every node on 0.34 before any type raises its version".
  `docs-handoff.md` (template in `.claude/skills/change-loop/builder.md`) from the design's Breakage section. No edit
  to `README.md`, `AGENTS.md` or the guides. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-examples --doc`; `cargo test -p cicada-examples --test skill`; `cargo test --workspace` with
  `CICADA_PG_URL` set; `CICADA_E2E=1 CICADA_E2E_ONLY=ClusterApiTest cargo test -p cicada-e2e -- --nocapture` and the
  same with `CICADA_E2E_ONLY=SampleExecutorTest` (registration and the claim change); `openspec validate
  type-versions --strict`; commit.
