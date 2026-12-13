# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (a minor; add to its
section, the breaking entry under its `Changed`). Follow `design.md`; the spec is `specs/flows`.

- [x] 1. **The field and its check.** Decisions 1 and 2: `FlowState::ended_at` (`endedAt`), set once in `ended()` by
  every end, unchanged by later turns; the state check. Verify: "A run that ends" (done, cancelled, failed) on
  virtual time, "A run that ended before", "A running run with an end", the journal requirement's scenarios.
- [x] 2. **`FLOW_VERSION` 2 and ADR 0106.** Decisions 3 and 4: the constant and its rustdoc; ADR 0106 accepted, with
  its row in `docs/adr/README.md`; the pinned values of `crates/cicada-actors/tests/wire_formats.rs`; the fixture
  `examples/tests/fixtures/flows.onboarding-0.35.json` and the base-version argument of
  `an_upgraded_binary_takes_over`. Verify: "An upgrade from base version 1", "An upgrade" from base 0 still passing.
- [x] 3. **`flow-keep`'s notes.** Decision 5, rustdoc only, in `crates/cicada-actors/src/flow.rs`. Verify:
  `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-actors --no-deps`.
- [ ] 4. **Snapshots, changelog, handoff and finishing checks.** The contract snapshots of the Breakage section written
  again (`CICADA_UPDATE_CONTRACTS=true`; an unreleased one the tool refuses deleted and recorded again; the agent
  run's `AGENTS_VERSION` stays at the unreleased 0.37.0's 3); the **BREAKING** entry and the upgrade notes;
  `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets
  -- -D warnings`; `cargo test --workspace` with PostgreSQL; `bash scripts/ci/feature-builds.sh`; `openspec validate
  flow-ended-at --strict`; the E2E classes whose flows run on the new version, `SampleExecutorTest` and
  `AgentRunDockerTest`. Commit.
