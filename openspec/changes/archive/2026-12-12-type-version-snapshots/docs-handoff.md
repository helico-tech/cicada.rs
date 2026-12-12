# Docs handoff for type-version-snapshots

Version: 0.34.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The contract snapshots ask for a raised version (ADR 0100). `cicada_test::check_contracts` and `assert_contracts_match`
compare a contract whose hash differs from its snapshot by version and base version, through the new public
`cicada_test::version_problem(old, new) -> Option<String>`:

- The same version and base version with another hash fails, also with `CICADA_UPDATE_CONTRACTS=true`, and writes
  nothing: `snap: the contract changed and its version did not; raise VERSION to 2, or give the type a new name (delete
  the snapshot to record a new type)`.
- A lower version or base version, or one number higher and one lower, fails also in update mode and names both
  pairs: `snap: the contract went from version 2 and base version 0 to version 1 and base version 0; neither number may
  go down`.
- A raise (none lower, at least one higher) fails without update mode: `snap: the contract changed with version 2; run
  with CICADA_UPDATE_CONTRACTS=true to record it` (`version 2 and base version 1` when the base version is not 0).
  Update mode records it; the snapshot then holds `"version": 2`.
- A missing snapshot is still written, an equal hash still passes, and a snapshot without version fields (every
  snapshot written before 0.34.0) reads as version 1 and base version 0. Each failure still lists what changed (state
  schema, messages added, removed or changed).

The loss for hosts: update mode no longer records a changed contract at the same version. Raise `VERSION` first.

Flows and container jobs get versions. `Flow::VERSION` and `ContainerJob::VERSION` (default 1) are the host's version
of the type, used as its `Actor::VERSION`. `cicada_actors::flow::FLOW_VERSION` and
`cicada_containers::CONTAINER_VERSION` (both 0) are the version of Cicada's part of the contract (a flow's messages and
its state besides the host's input and output, such as the journal; a container job's `ContainerMsg` and
`ContainerState` besides the host's request), set as each type's `Actor::BASE_VERSION`. Cicada raises its number in the
release that changes its part, so the host never raises its own `VERSION` for that. Every flow and container job keeps
its hash. The ready-made actors keep version 1 until their contract next changes.

The checks of `docs/reference/contracts` (`cicada-actors/tests/wire_formats.rs`) and of the container job fixture
follow the same rule.

Also: the rustdoc of `CONTRACT_CONFLICT` says the version rule refused a replace and the detail names the rule;
`TypeView.version` has `minimum: 1` in `docs/openapi.json`.

Proved by the version tests in `crates/cicada-test/tests/snapshots.rs`
(`a_changed_contract_with_the_same_version_fails_also_in_update_mode_and_writes_nothing`,
`a_raised_version_is_recorded_only_in_update_mode`, `a_raised_base_version_is_named_and_recorded`, `a_lower_version_fails_also_in_update_mode`,
`one_number_higher_and_one_lower_fails_naming_both_pairs`,
`a_snapshot_without_version_fields_reads_as_version_1_and_base_0`, `version_problem_follows_the_rule`),
`a_flow_has_its_version_and_cicadas_base_version` and
`a_changed_reference_at_the_same_version_fails_with_update_and_stays` in `crates/cicada-actors/tests/wire_formats.rs`,
and `a_container_job_has_its_version_and_cicadas_base_version` in `crates/cicada-containers/tests/actor.rs`.

## 1. What the contract snapshot check asks

**Where.** `docs/guide/core.md`, `Contract snapshots`.
**Text.** After "Missing snapshots are written; commit them.": a changed contract must come with a raised version.
When a hash differs and the type's `VERSION` (and base version) stayed, the check fails, also with
`CICADA_UPDATE_CONTRACTS=true`, and says to raise `VERSION` to the next number or give the type a new name. A lower
number fails the same way. With a raised `VERSION` the check fails until you record the snapshot with
`CICADA_UPDATE_CONTRACTS=true`; review the listed changes first. `cicada_test::version_problem(old, new)` gives the
same sentence for your own checks. Snapshots written before 0.34.0 read as version 1.
**Caveats.** Raising `VERSION` is a promise that the new code reads every state and message older versions stored
(state samples check the state). A snapshot is the record of the registered contract: never hand-edit its
`version`.

## 2. A flow's version and Cicada's

**Where.** `docs/guide/actors.md`, `Flows` (a short paragraph, or a sub-heading such as `Changing a flow's contract`).
**Text.** From 0.34.0 a flow has `const VERSION: u32` (default 1), its type's version: raise it when `Input` or
`Output` changes, so a node with the new code takes the type over (ADR 0100). Cicada's own part of the contract, the
messages and the journal in the state, has its own number, `cicada_actors::flow::FLOW_VERSION`, the type's base
version; Cicada raises it when that part changes, and a host never does. A flow written before keeps its hash.
```rust
impl Flow for Onboarding {
    const TYPE: &'static str = "onboarding";
    const VERSION: u32 = 2; // Input gained a field
    // ...
}
```
(The test flow `RaisedSignUpFlow` in `crates/cicada-actors/tests/wire_formats.rs` is the compiled form.)
**Caveats.** A changed step order or id still breaks the replay of running runs without changing the contract; a
version does not help there (drain the runs, or a new type name).

## 3. A container job's version and Cicada's

**Where.** `docs/guide/containers.md`, `Define a job` (or `Rules for hosts`).
**Text.** From 0.34.0 a `ContainerJob` has `const VERSION: u32` (default 1): raise it when `Request` changes.
`cicada_containers::CONTAINER_VERSION` is the base version, the version of Cicada's part (`ContainerMsg` and
`ContainerState`); Cicada raises it, a host never does. A job written before keeps its hash. Compiled form:
`RaisedJob` in `crates/cicada-containers/tests/actor.rs`.
**Caveats.** As for flows.

## 4. Upgrade to 0.34.0

**Where.** `docs/how-to/upgrading.md`, `Upgrade to 0.34.0` (with the notes of `type-versions`).
**Text.** `CICADA_UPDATE_CONTRACTS=true` no longer records a changed contract at the same version: the snapshot test
fails and says to raise `VERSION`. Raise it (and keep the old state readable), or give the type a new name and delete
the old snapshot. Existing snapshots need no change. Flows and container jobs keep their hashes; their versions are
`Flow::VERSION` and `ContainerJob::VERSION`.
**Caveats.** Every node runs 0.34 before any type raises its version (from `type-versions`).

## 5. Consumer skill, Verify

**Where.** `skills/cicada/SKILL.md`, `6. Verify`.
**Text.** Replace "add or update its contract snapshot" with: "add its contract snapshot, or, when it changes a type's
contract, raise the type's `VERSION` first and then update the snapshot (`CICADA_UPDATE_CONTRACTS=true` refuses a
change at the same version)".
**Caveats.** The skill's routes are unchanged; `cargo test -p cicada-examples --test skill` passes as is.

## Blocking

None.

## Status

Ran `cargo test -p cicada-examples --test docs` and `--test skill`, and `cargo test --workspace` with PostgreSQL
(4524 passed, 0 failed; the doctests of the guides included): all pass without prose changes. All prose above is proposed text; nothing written in protected files.
