# Tasks

Normal lane. Version: 0.32.0. Follow `design.md`; the specs are `specs/flows` and `specs/flow-replies`; ADR 0093 is
written. From Factory's ask of 2026-12-08 (owner: J4). Builds on `flow-step-attempt` (`FlowState::rerun`,
`FLOW_HASH_OF_0_32_0`), which lands first.

- [ ] 1. **The field.** Decisions 1 to 7 in `crates/cicada-actors/src/flow.rs`: `at: Option<Timestamp>` on each
  `JournalEntry` variant, `#[serde(default, skip_serializing_if = "Option::is_none")]`, with rustdoc;
  `pub fn at(&self) -> Option<Timestamp>` next to `id()`. Set `at` to `turn.now()` at the push of `Latch::New` in
  `settle` and in `close` (a time argument, from `settle`'s `Latch::Close` and from `accept`). The wire paragraph of
  the `FlowState` rustdoc names `at`; the `FlowActor` rustdoc says the reply turn records its claim time and still
  decides without the clock. Update the literals and full patterns in `crates/cicada-actors/tests` (`reply_route.rs`
  and `flow.rs` match `Step { id, result }`). Verify: `cargo test -p cicada-actors --lib flow` with unit tests that an
  entry without `at` reads `None` and is written without it, and that replay ignores `at`; `cargo test -p
  cicada-actors --test flow` with virtual-time tests (`TestActors`, `#[tokio::test(start_paused = true)]`) of every
  scenario of "A journal entry keeps the time of its turn" and of the reply race in `specs/flow-replies`.
- [ ] 2. **The readers.** Decision 8: `FlowState::at`, `FlowState::selected_reply` and `FlowState::open_wait`, each with
  a rustdoc example. Verify: `cargo test -p cicada-actors --doc flow` and `cargo test -p cicada-actors --test flow`
  with virtual-time tests of every scenario of the three reader requirements: a cleanup wait that selects a main
  request (a probe that answers `cancelled`), a first wait's loser, a reply kept before its wait, a request of the
  wrong type, a parked run, a wait with a deadline, a cancelling run parked in its cleanup, an ended run.
- [ ] 3. **Other tests and contracts.** `at: None` in the `JournalEntry` literals of `examples/tests/samples.rs`
  (lines about 195-210) and `sample-service/tests/state_samples.rs`; the time in the literal of
  `examples/tests/flow_onboarding.rs:87`; a state sample with times in `sample-service/tests/states/flow-onboarding/`,
  the old samples kept. Replace the value and doc comment of `FLOW_HASH_OF_0_32_0` in
  `crates/cicada-actors/tests/wire_formats.rs` (`at`, ADR 0093): the update variable does not rewrite it. Then
  `CICADA_UPDATE_CONTRACTS=true cargo test --workspace` rewrites
  `crates/cicada-actors/tests/contracts/test.sign-up.json`, `sample-service/tests/contracts/e2e.flow.json` and
  `flows.onboarding.json`, and
  `sample-service/tests/contract-texts.json`; commit what it writes. Update the test flow's hash named in the
  `0.32.0` changelog line of `flow-step-attempt` (`sha256:2295ccd2…`) to the new one. From the code review of
  `flow-step-attempt`: one virtual-time test that creates a run with `rerun: true` and checks that a closing `Reply`,
  a deadline that runs out, a park, a final main failure and the end of the run each clear it, and that a sleep not yet
  due on a second claim passes on `may_have_run()` without the mark. Verify: `cargo test -p cicada-actors --test
  wire_formats`; `cargo test -p cicada-sample-service --test contract_snapshots --test state_samples`; `cargo test -p
  cicada-examples --test samples --test flow_onboarding` (the 0.17 state fixture still reads).
- [ ] 4. **Changelog and handoff.** Lines under the `0.32.0` section of `CHANGELOG.md` (see builder.md, Version): the
  field `at` with `JournalEntry::at`, and `FlowState::at`, `selected_reply` and `open_wait`, under Added; a
  **BREAKING** line naming ADR 0093: every flow's contract hash changes again (with ADR 0092's), `at: None` in
  `JournalEntry` literals and `..` in patterns that name every field. `docs-handoff.md` (template in
  `.claude/skills/change-loop/builder.md`) from the design's Docs section, with the upgrade note of its Upgrade
  section: a new host or worker over HTTP fails to start with `ContractConflict`, an old worker left running gets
  `ContractMismatch`; a new type name or a maintenance window, the store kept; restored running and cancelling runs set
  `"rerun": true`. No edit to `README.md`, `AGENTS.md` or the guides. Verify: `cargo test -p cicada-examples --test
  docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-actors --all-features`; `cargo test -p cicada-examples --doc`; `cargo test --workspace`;
  `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture` (the sample service's
  `e2e.flow` contract changes); `openspec validate flow-journal-time --strict`; commit.
