# Tasks

Normal lane. **BREAKING**. Version: the next minor after 0.34.0 (0.35.0) unless the loop names another. Follow
`design.md` and ADR 0101; the spec is `specs/flows`. Built only after 0.34.0 is released and `type-version-snapshots`
landed: it raises `cicada_actors::flow::FLOW_VERSION`.

- [x] 1. **The contract.** Decision 8: `FlowMsg::Remove`; `FlowState::removes_at` and `RawState`'s `removesAt` (an
  instant, left out when null), refused by the typed check on a run that has not ended; `FLOW_VERSION` 1, its rustdoc
  saying what 1 added. Rustdoc of `FlowMsg`, `FlowStatus` and `FlowActor` names the removal. Verify: a state with and
  without `removesAt` round-trips; one with it on a running run is refused; `Remove` encodes as `{"type":"Remove"}`.
  Run `cargo test -p cicada-actors`.
- [x] 2. **Keep and arm.** Decisions 1 to 3: `Flow::keep` (default `None`, rustdoc with the rule and an example);
  the outcome's turn of a run with an actor route, and the ending turn of a run without a route, send `Remove`
  `.at(now + keep)` and save `removes_at`; a flow route, `None` or an end past `MAX_INSTANT` arm nothing. Verify:
  tests for every scenario of "An ended run removes itself after its keep", on virtual time with `TestActors`, the
  parent's `cancel_flow` to an ended child of a flow with a keep included.
- [x] 3. **Remove.** Decision 4: `Remove` stops the run only when `removes_at` is set and due; otherwise nothing.
  Decision 7: the rustdoc of `FlowRun::key`, `start`, `start_in` and `start_child_in`. Verify: tests for every
  scenario of "Remove acts only when it is due" and "Started again after the removal".
- [x] 4. **Upgrade and snapshots.** Decision 8: rewrite the snapshots the design names with
  `CICADA_UPDATE_CONTRACTS=true` (each shows base version 1); change the 0.17 test in
  `examples/tests/flow_onboarding.rs` so a binary of this release takes over the registration of 0.17 and finishes the
  old run after a host `Continue`, and add a test that a registration at base version 0 is replaced. If a saved state
  of an earlier release does not decode, stop and report. `CHANGELOG.md`: a section for this version, **BREAKING**,
  with the upgrade order (every node on 0.34 first). The three messages of the proposal's Findings to take, in `crates/cicada-test` and
  `crates/cicada-actors/tests/wire_formats.rs`. `docs-handoff.md` from the design's Breakage section. Run
  `cargo test -p cicada-examples --doc`, `--test docs`, `--test skill`; a guide block that breaks is named as blocking.
- [x] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test --workspace` with `CICADA_PG_URL`; `openspec validate flow-keep --strict`. The sample service changes:
  E2E class `SampleExecutorTest` is affected (`e2e.flow` over HTTP); the batch gate runs the suite. Commit.
