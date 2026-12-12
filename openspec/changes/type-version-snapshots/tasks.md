# Tasks

Normal lane. Version: 0.34.0 (the batch `actor-labels` opened). Follow `design.md`; the spec is `specs/test-support`.
Built only after `type-versions` landed: it uses `Actor::VERSION`, `Actor::BASE_VERSION` and the versions of
`Contract`.

- [x] 1. **The snapshot check.** Decisions 1 and 2: `cicada_test::version_problem(old: &Contract, new: &Contract) ->
  Option<String>` (public, rustdoc with the rule) and `check_contracts` applying it when a hash differs: a raise is
  recorded only in update mode, any other change fails also in update mode, with the sentences of decision 2. Verify:
  tests in `crates/cicada-test` for every scenario of the first requirement (same version, raised, lower, one higher
  and one lower, a missing snapshot written, an equal hash passes, a snapshot without version fields reads as 1 and
  0). Run `cargo test -p cicada-test`.
- [x] 2. **Flows and the ready-made references.** Decisions 3, 4 and 6: `Flow::VERSION` (default 1) and
  `cicada_actors::flow::FLOW_VERSION` (0, rustdoc of decision 4), set as `FlowActor`'s `VERSION` and `BASE_VERSION`;
  `check_references` in `crates/cicada-actors/tests/wire_formats.rs` refuses, also with update, a changed hash that is
  not a raise, through `version_problem`. Verify: a flow test that a flow without `VERSION` keeps its hash (the
  reference files stay byte for byte) and one with `VERSION = 2` has version 2 and base 0; a test of
  `check_references` on a temporary folder for the same-version case with update. Run `cargo test -p cicada-actors`.
- [x] 3. **Container jobs.** Decision 5: `ContainerJob::VERSION` (default 1) and `cicada_containers::CONTAINER_VERSION`
  (0, rustdoc as for flows), set as `ContainerActor`'s `VERSION` and `BASE_VERSION`; `check_fixture` in
  `crates/cicada-containers/tests/actor.rs` goes through `version_problem`. Verify: the job fixture keeps its hash; a
  job with `VERSION = 2` has version 2 and base 0. Run `cargo test -p cicada-containers --features testing`.
- [ ] 4. **Changelog and handoff.** In the `0.34.0` section of `CHANGELOG.md`: the versions of flows and container jobs
  under Added, and under Changed that `CICADA_UPDATE_CONTRACTS=true` no longer records a changed contract at the same
  version. `docs-handoff.md` (template in `.claude/skills/change-loop/builder.md`) from the design's Breakage section,
  the skill's section 6 included. No edit to `README.md`, `AGENTS.md`, the guides or the skills. Verify:
  `cargo test -p cicada-examples --test docs` and `--test skill`.
- [ ] 5. **Review notes of `type-versions`.** The rustdoc of `CONTRACT_CONFLICT` in `crates/cicada/src/api/mod.rs`
  says the version rule refused a replace and the detail names the rule. `TypeView.version` gets the bound of 1 in its
  schema (`#[schemars(range(min = 1))]`), and `docs/openapi.json` is regenerated with `CICADA_UPDATE_OPENAPI=true`.
  Verify: `cargo test -p cicada-axum`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-examples --doc`; `cargo test --workspace`; `openspec validate type-version-snapshots
  --strict`; commit.
