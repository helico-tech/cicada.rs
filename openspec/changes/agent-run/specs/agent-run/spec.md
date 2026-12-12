## ADDED Requirements

### Requirement: A run answers once with how its agent container ended

An agent run SHALL check its spec with the policy, run one container with no network as its child, and answer once
with a `RunEnd` whose outcome follows the container's end, the runner's `end.json` and the result checked again on the
node.

#### Scenario: A completed command run

- **WHEN** a run of a `command` spec with an output schema ends with exit 0, `end.json` `completed` and a valid
  `result.json`
- **THEN** the run answers `completed` with the result, the usage, the session, the output store's key and `lastSeq`,
  and the container is removed

#### Scenario: A refused spec

- **WHEN** the policy refuses the spec
- **THEN** the run answers `refused` with the rule, and no container is created

#### Scenario: A result the agent changed

- **WHEN** `end.json` says `completed` but `result.json` does not match the schema
- **THEN** the run answers `invalidOutput`

#### Scenario: Ends of the container

- **WHEN** the container ends `failed` as `notStarted`, `timedOut`, or exits 3 with `end.json` `programFailed`
- **THEN** the run answers `notStarted`, `timedOut`, or `failed` with the reason `programFailed`

#### Scenario: No end file

- **WHEN** the container exits 6 and `/out` holds no `end.json`
- **THEN** the run answers `failed` with code 6 and the log tail

### Requirement: The container is a hardened child with the run's inputs

The run's container SHALL have no network, the resolved image, mounts and limits, no capabilities, and `/in/run.json`
with the spec's files under `/in`.

#### Scenario: The container's spec

- **WHEN** a run starts on the fake runtime
- **THEN** the created spec has network none, the mounts read-only, the limits, dropped capabilities and
  `no_new_privileges`, and the inputs hold `/in/run.json` in `RunFile` format 1 and each instruction, skill and input

### Requirement: Pools and cancel

A run with pools SHALL hold a permit and a place for the container's life and pin it to the place's node; a cancelled
run SHALL remove its container and give both back.

#### Scenario: A placed run

- **WHEN** a host gives a permit pool and a placement pool
- **THEN** the container is pinned to the granted node, and the permit and place are given back after its removal

#### Scenario: A cancelled run

- **WHEN** a running run is cancelled
- **THEN** its container gets `Remove`, and the permit and place are given back
