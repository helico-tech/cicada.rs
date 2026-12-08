# Tasks

Normal lane. Version: 0.32.0. Follow `design.md`; the spec is `specs/flows`; ADR 0092 is written. From Factory's ask
of 2026-12-08 (owner: J9).

- [ ] 1. **The field and the method.** Decisions 1, 2 and 6 to 8 in `crates/cicada-actors/src/flow.rs`:
  `FlowState::rerun` (written only when true, as `replied`), `#[serde(default)]` in `RawState`, the field in the
  `TryFrom<RawState>` mapping and in `FlowState::new`, and the wire paragraph of the `FlowState` rustdoc.
  `Step::may_have_run`: a private field of `Step`, set in `FlowActor::handle` from
  `turn.message().attempt > 1 || state.rerun`, for main code and cleanup. Rustdoc with an example that moves the value
  into a find-or-create closure, the rule never to branch on it, and what it cannot see (a new life, a supervisor
  restart included; saved progress without `rerun`); `Step::run`'s rustdoc names it. Verify: `cargo test -p
  cicada-actors --lib flow` with unit tests that a state without `rerun` reads false and `rerun: false` is written
  without the field, and `cargo test -p cicada-actors --test flow` with a virtual-time test (`TestActors`,
  `#[tokio::test(start_paused = true)]`) that a run created with `rerun: true` and saved progress sees true at its
  first new step.
- [ ] 2. **The rules of the mark.** Decisions 2 to 5: the re-arm in `FlowActor::handle` sets `rerun` as
  `rerun || armed.is_some()`; `Latch::Waiting` in `settle` sets it to the execution's `may_have_run()`; a new entry, a
  closed wait (`settle` and `accept`), a park, `cancel`, `fail` and `ended` clear it. The `FlowActor` rustdoc names the
  mark where it says a replayed sleep or deadline not yet due "saves nothing", and where a public `Continue` re-arms.
  Verify: `cargo test -p cicada-actors --test flow` with the virtual-time tests of the design's Tests section
  (`claim_and_abandon`, `ActorSystem::retry_message`), the new life included: a run deleted and created again under the
  same address sees false at its first step.
- [ ] 3. **Contracts.** The files of the design's Contract files section. In
  `crates/cicada-actors/tests/wire_formats.rs`, replace `FLOW_HASH_OF_0_27_0` with `FLOW_HASH_OF_0_32_0`, the new hash,
  and its doc comment with the change of 0.32.0 (`rerun`, ADR 0092): it is asserted before the snapshot check, so the
  update variable does not rewrite it, and it changes with the intended contract. Then
  `CICADA_UPDATE_CONTRACTS=true cargo test --workspace` rewrites `crates/cicada-actors/tests/contracts/test.sign-up.json`,
  the sample service's `flows.onboarding.json` and `e2e.flow.json`, and `sample-service/tests/contract-texts.json`;
  commit what it writes. Verify: `cargo test -p cicada-actors --test wire_formats`, `cargo test -p
  cicada-sample-service --test contract_snapshots`, and `cargo test -p cicada-examples --test flow_onboarding` (the
  0.17 state fixture still reads).
- [ ] 4. **Changelog and handoff.** Lines under the `0.32.0` section of `CHANGELOG.md` (see builder.md, Version):
  `Step::may_have_run` under Added, and a **BREAKING** line for every flow's contract hash and `rerun: false` in
  `FlowState` literals, naming ADR 0092. `docs-handoff.md` from the design's Docs section: the find-or-create recipe
  (wait the outside call's request timeout plus the list delay), the flows table row, the architecture line, and the
  upgrade note (stop every old node and worker of a flow type before the new contract is registered, or use a new type
  name). No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test
  docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-actors --all-features`; `cargo test -p cicada-examples --doc`; `cargo test --workspace`;
  `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture` (the sample service's
  `e2e.flow` contract changes); `openspec validate flow-step-attempt --strict`; commit.
