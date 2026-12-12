# agent-run Specification

## Purpose
A host runs an agent as a durable flow: `AgentRuns` checks a `RunSpec` against its policy, takes the pools' places,
starts the runner's container, waits for its end, reads `/out` and answers one flat `RunEnd`, and gives everything back
when the run ends or is cancelled.

## Requirements

### Requirement: A run answers once with how its agent container ended

An agent run SHALL check its spec with the policy, run one container with no network as its child, and answer once
with a `RunEnd` whose outcome follows the container's end, the runner's `end.json` and the result checked again on the
node.

#### Scenario: A completed command run

- **WHEN** a run of a `command` spec with an output schema ends with exit 0, `end.json` `completed` and a valid
  `result.json`
- **THEN** the run answers `completed` with the result, the usage, the session, the output store's key and `lastSeq`,
  and the container, keyed by the run's saved random id, is removed

#### Scenario: A refused spec

- **WHEN** the policy refuses the spec
- **THEN** the run answers `refused` with the rule, and no container is created

#### Scenario: A result the agent changed

- **WHEN** `end.json` says `completed` but `result.json` does not match the schema, holds a NUL character, or is over
  64 KiB
- **THEN** the run answers `invalidOutput`, and the run's commit succeeds

#### Scenario: No answer from the policy or the store

- **WHEN** the policy answers `Unavailable`, or the output store fails when the run reads `/out`
- **THEN** the run answers `notStarted` with the reason `policyUnavailable`, or, after three reads, `failed` with the
  reason `outputs`

#### Scenario: A reused run key

- **WHEN** a run ends, is deleted, and a new run with the same key runs whose container writes no `end.json`
- **THEN** the new run answers `failed` and reads nothing of the old run's outputs

#### Scenario: Ends of the container

- **WHEN** the container ends `failed` as `notStarted`, `timedOut`, or exits 3 with `end.json` `programFailed`
- **THEN** the run answers `notStarted`, `timedOut`, or `failed` with the reason `programFailed`

#### Scenario: No end file

- **WHEN** the container exits 6 and `/out` holds no `end.json`
- **THEN** the run answers `failed` with the reason `noEndFile`, code 6 and the log tail

#### Scenario: An end file the agent wrote

- **WHEN** the container exits 6 and `/out/end.json` says `completed`
- **THEN** the run answers `failed` with the reason `endMismatch`

#### Scenario: No end in time

- **WHEN** the container's end does not come within the time limit plus 90 minutes
- **THEN** the run answers `failed` with the reason `noEnd`, sends the container `Remove`, and gives the pools back

### Requirement: The container is a hardened child with the run's inputs

The run's container SHALL have no network, the resolved image, mounts and limits, no capabilities, and `/in/run.json`
with the spec's files under `/in`.

#### Scenario: The container's spec

- **WHEN** a run starts on the fake runtime
- **THEN** the created spec has network none, the mounts read-only, the limits, dropped capabilities and
  `no_new_privileges`, and the inputs hold `/in/run.json` in `RunFile` format 1 and each instruction, skill and input

### Requirement: Pools and cancel

A run with pools SHALL hold a permit and a place for the container's life and pin it to the place's node, with the
pools saved in its journal at its start; a cancelled run SHALL stop its container and give both back after its end.

#### Scenario: A placed run

- **WHEN** a host gives a permit pool and a placement pool
- **THEN** the container is pinned to the granted node, and the permit and place are given back after its removal

#### Scenario: A refused pool

- **WHEN** the permit pool refuses the run
- **THEN** the run answers `notStarted`, and no container is created

#### Scenario: Pools added while a run waits

- **WHEN** a host restarts with pools while a run without pools waits for its container
- **THEN** that run goes on without pools and answers as before

#### Scenario: A cancelled run

- **WHEN** a running run is cancelled
- **THEN** its container gets `Stop`, the place and permit are given back only after its end, and the run ends
  cancelled

#### Scenario: A cancel whose container never ends

- **WHEN** a run is cancelled and its container's end does not come within the time limit plus 90 minutes
- **THEN** the cleanup sends `Remove`, gives the pools back, and the run ends cancelled
