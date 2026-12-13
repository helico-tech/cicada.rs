# Docs handoff for flow-ended-at

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A flow run records when it ended (ADR 0106). **BREAKING**, 0.37.0.

- `FlowState` gains `ended_at: Option<Timestamp>`, `endedAt` on the wire as an RFC 3339 string, written only when set;
  absent reads `None`.
- The turn that moves a run to `done`, `cancelled` or `failed` sets it to that turn's time (`turn.now()`, the store
  time of its claim), once. A later turn of the ended run leaves it: a public `Continue`, a late reply, the turn that
  sends the outcome to an actor caller, and `Remove`. For a cancelled run it is the time of the cleanup's last turn,
  not of the `Cancel`; for a failed run whose main code failed, the time of the cleanup's last turn too.
- The typed state check refuses `endedAt` on a `running` or `cancelling` run, as it refuses `removesAt`. An ended run
  without it is valid: every run that ended before 0.37.0 has none, also one whose last turn ran on an older node
  during the upgrade.
- `cicada_actors::flow::FLOW_VERSION` goes from 1 to 2 (ADR 0100), so every flow type's contract (`baseVersion` 2)
  replaces its registration of 0.36 or earlier at a node's start, in a rolling upgrade, with no change in the host's
  code. From then on, older nodes claim no more flow turns, and an older worker over HTTP leases nothing, until they
  are upgraded. 0.37 reads every flow state saved since 0.17.
- Rust code that builds `FlowState` with all its fields adds `ended_at: None`, or `..`; a pattern that names every field
  adds `..`. Every flow's contract hash changes: hosts record their flow snapshots again with
  `CICADA_UPDATE_CONTRACTS=true`, and they show `"baseVersion": 2` and the field `endedAt`.
- Rustdoc only: `Flow::keep` now says that a run whose saved route belongs to a flow (`reply.run` set) has no removal
  either, and that a run that ended before 0.35.0 is deleted by hand unless its route belongs to a flow; `FlowMsg`'s
  rustdoc names `Remove`.

Proved by `every_end_records_its_time_once` in `crates/cicada-actors/tests/flow_keep.rs` (done, failed by the main
code, cancelled and failed by the cleanup, on virtual time; a later `Continue`, a late `Reply`, a `Remove` before its
time, and the later turn that sends the outcome to an actor caller),
`ended_at_belongs_to_ended_runs_and_round_trips` in `crates/cicada-actors/src/flow.rs` (absent, round trip, refusal),
`a_flow_has_its_version_and_cicadas_base_version` and `the_contract_of_a_test_flow_matches_its_fixture` in
`crates/cicada-actors/tests/wire_formats.rs`, and `an_upgraded_binary_replaces_a_registration_at_base_version_1` in
`examples/tests/flow_onboarding.rs`, with the new fixture `examples/tests/fixtures/flows.onboarding-0.35.json` (the
sample service's snapshot of 0.35.0, unchanged through 0.36), next to the cases of 0.17 and base version 0.

## 1. Upgrade to 0.37.0

**Where.** `docs/how-to/upgrading.md`, the `Upgrade to 0.37.0` section (new, above `Upgrade to 0.36.1`, or the one the
docs session writes for the batch). Links are given as code spans, relative to `docs/how-to/`.
**Text.** **Every flow's contract changes once, in a rolling upgrade.** Cicada's base version of flows
(`cicada_actors::flow::FLOW_VERSION`) goes from 1 to 2, as the flow state gains `endedAt` (ADR 0106, link
`../adr/0106-a-flow-run-records-its-end.md`). The first 0.37 node to start replaces each flow type's registration; the
host raises no `VERSION`. From then on, 0.36 nodes claim no more turns of the type, and a 0.36 worker over HTTP leases
nothing until it restarts with 0.37 (changing a contract, link `../operations.md#changing-a-contract`). 0.37 reads
every flow state saved since 0.17.

**Record the contract snapshots of flows again** with `CICADA_UPDATE_CONTRACTS=true`: they show `"baseVersion": 2` and
the field `endedAt`.

**It breaks Rust code in one place.** A `FlowState` literal with all its fields adds `ended_at: None`, or `..`, and a
pattern that names every field adds `..`.

**Runs that ended before show no end.** A run that ended before the upgrade, its last turn on a 0.36 node during the
upgrade included, has no `endedAt`; nothing fills it in.
**Caveats.** As for 0.35.0, every node must already run 0.34 or later (they check the registered hash in their claims).
The onboarding upgrade test (`examples/tests/flow_onboarding.rs`) now also takes over a registration of 0.35 at base
version 1.

## 2. The end time in the actors guide

**Where.** `docs/guide/actors.md`, `How a run ends`: after the paragraph on `state.outcome(&run_address)`, before
"An ended run keeps its state until it is deleted".
**Text.** From 0.37.0 an ended run's state holds `ended_at` (`endedAt` on the wire), the store time of the turn that
ended it: the turn that returned the output for `done`, and the cleanup's last turn for `cancelled` and `failed`. It is
saved once, so a later `Continue`, a late reply, the turn that sends the outcome to the caller and the removal leave it;
a list of runs shows a run's end from its state alone. It is `None` while the run is running or cancelling, and on a
run that ended before 0.37.0 (ADR 0106). The tests are `every_end_records_its_time_once` in
`crates/cicada-actors/tests/flow_keep.rs`.
**Caveats.** Do not read it as the time the caller got the outcome: with a caller, the outcome goes in a later turn.

## 3. FLOW_VERSION in the actors guide

**Where.** `docs/guide/actors.md`, the paragraph that starts "From 0.34.0 a flow has `const VERSION: u32`" (near line
1309).
**Text.** Replace the sentences from "0.35.0 raised `FLOW_VERSION` to 1" to "they show `"baseVersion": 1`." with:
"0.35.0 raised `FLOW_VERSION` to 1 (ADR 0101) and 0.37.0 to 2 (ADR 0106, link
`../adr/0106-a-flow-run-records-its-end.md`); each raise changes every flow's hash once, and its contract replaces the
registration in a rolling upgrade, without a change of the host's `VERSION`. Record flow snapshots again after the
upgrade: they show `"baseVersion": 2`."

## 4. Operations

**Where.** `docs/operations.md`, the per-version upgrade list, after the line on 0.35.0 (near lines 169–171).
**Text.** "Version 0.37.0 has no migration. It raises Cicada's base version of flows again, so the first 0.37 node
replaces the registration of every flow type in a rolling upgrade, and older nodes stop claiming flow turns; follow the
0.37.0 procedure" (link `how-to/upgrading.md#upgrade-to-0370`). Merge it with the batch's other 0.37.0 notes if the
docs session writes one line for the version.

## 5. Architecture

**Where.** `docs/architecture.md`, the `cicada-actors` row, in the durable-flows part after "a run a flow requested arms
nothing (ADR 0101)".
**Text.** "; an ended run keeps the store time of the turn that ended it as `endedAt`, saved once and refused on a run
that has not ended (ADR 0106)".

## Blocking

None. `cargo test -p cicada-examples --doc`, `--test docs` and `--test skill` pass without prose changes.

## Status

Base: `main` at `31ba82bb` (built on `db0e213d`). Passed: `cargo fmt --all --check`; `cargo clippy --workspace
--all-targets -- -D warnings`, and with `--all-features` for `cicada-actors`, `cicada-agents`, `cicada-sample-service`
and `cicada-examples`; `cargo test --workspace` with `CICADA_PG_URL` (4460 passed, 1 failed: the links of this handoff,
since written as code spans, and `--test docs` then passed, 11 of 11); `cargo test --all-features` of those four crates
(1532 passed); `bash scripts/ci/feature-builds.sh`; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-actors --no-deps`;
`openspec validate flow-ended-at --strict`. After code review 1: `cargo fmt --all --check`, `cargo clippy -p
cicada-actors --all-targets --all-features -- -D warnings`, `cargo test --all-features` of `cicada-actors`,
`cicada-agents` and `cicada-sample-service`, and the openspec check again. After the rebase onto `main` at `31ba82bb`:
the E2E classes `SampleExecutorTest` (7 passed, 0 failed) and `AgentRunDockerTest` (12 passed, 0 failed). All prose
above is proposed text; the docs session writes it.
