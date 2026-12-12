## MODIFIED Requirements

### Requirement: A run answers once with how its agent container ended

An agent run SHALL check its spec with the policy, run one container on its own network as its child, and answer once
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

The run's container SHALL be on its run's own `internal`, `isolated` network and no other, with the resolved image,
mounts and limits, no capabilities, and `/in/run.json` with the spec's files under `/in`; the network SHALL be removed
with the container.

#### Scenario: The container's spec

- **WHEN** a run starts on the fake runtime
- **THEN** the created spec attaches the alias `agent` to the network named after the run and to no other, the job's
  networks give that network `internal` and `isolated` with the label `cicada.agent-run`, the mounts are read-only,
  with the limits, dropped capabilities and `no_new_privileges`, and the inputs hold `/in/run.json` in `RunFile`
  format 1 and each instruction, skill and input

#### Scenario: No way out

- **WHEN** a command run on Docker opens a TCP connection to a public address
- **THEN** its container is attached to its run's network and no other, the connection fails, and after the run the
  network is gone

#### Scenario: A run saved before the upgrade

- **WHEN** a node of this version takes over a run whose container request was saved without a network
- **THEN** the container keeps no network, and no network is ensured or removed
