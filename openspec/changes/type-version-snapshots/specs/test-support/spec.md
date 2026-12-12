## ADDED Requirements

### Requirement: A contract snapshot asks for a raised version

`cicada_test::check_contracts` and `assert_contracts_match` SHALL compare a contract whose hash differs from its
snapshot by version and base version, through the public `cicada_test::version_problem(old, new)`. A raise (none
lower, at least one higher) SHALL be recorded only in update mode; any other change SHALL fail, also in update mode.
The ready-made references and the container job fixtures SHALL follow the same rule.

#### Scenario: A changed contract with the same version

- **WHEN** a type's state gains a field and its `VERSION` stays 1
- **THEN** the check fails with a sentence that says to raise `VERSION` to 2 or give the type a new name
- **AND** with `CICADA_UPDATE_CONTRACTS=true` it fails the same way and writes nothing

#### Scenario: A raised version

- **WHEN** the same change comes with `VERSION = 2`
- **THEN** the check fails without update mode and names version 2, and with update mode records the snapshot

#### Scenario: A lower version

- **WHEN** a snapshot records version 2 and the type now declares 1
- **THEN** the check fails, also in update mode

#### Scenario: One number higher and one lower

- **WHEN** a snapshot records version 1 and base version 1, and the contract now has version 2 and base version 0
- **THEN** the check fails, also in update mode, naming both pairs

#### Scenario: A ready-made reference changed at the same version

- **WHEN** a ready-made actor's contract changes and its version stays, and the reference check runs with update
- **THEN** it fails with the same sentence and leaves the file in `docs/reference/contracts` as it was

### Requirement: Flows and container jobs have a version and Cicada's base version

`Flow` and `ContainerJob` SHALL have `const VERSION: u32 = 1`, used as the type's version. Every flow type SHALL have
`cicada_actors::flow::FLOW_VERSION`, and every container job type `cicada_containers::CONTAINER_VERSION`, both 0 in
this release, as its base version.

#### Scenario: Hashes stay

- **WHEN** a flow or a container job without a `VERSION` is registered
- **THEN** its contract hash equals the hash of the same type in the previous release

#### Scenario: A host raises a flow's version

- **WHEN** a flow declares `VERSION = 2`
- **THEN** its contract has version 2 and base version 0
