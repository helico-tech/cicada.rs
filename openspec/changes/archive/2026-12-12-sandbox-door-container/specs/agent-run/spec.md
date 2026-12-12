## ADDED Requirements

### Requirement: A Claude Code run starts its door first

A run of the `claudeCode` harness SHALL start the door in a container of its own before its agent, on the run's network
with the alias `door` and on the catalog's egress network, with `/in/door.json` and the real key as secret files read
from the secret store at create time, and SHALL stop and remove the door after its agent; a `command` run SHALL have no
door.

#### Scenario: The door before the agent

- **WHEN** a `claudeCode` run starts on the fake runtime
- **THEN** the run's journal holds the `door` step before `start`, the door container joins the run's network as `door`
  and the egress network, and its secret files hold `door.json` and the key

#### Scenario: No key in the store

- **WHEN** a `claudeCode` run has started its door
- **THEN** no request, state or journal entry of the run or its containers holds the key

#### Scenario: A missing secret

- **WHEN** the secret store has no secret of `Resolved.llm`'s key secret, the run has no secret store, or the store
  answers an error
- **THEN** the run ends `notStarted` with the reason `door` naming the secret and the error, gives its pools back, and
  no container is created

#### Scenario: A cancel before the agent

- **WHEN** a `claudeCode` run is cancelled after its door started and before its agent
- **THEN** the run stops and removes the door, and gives its pools back

#### Scenario: A door that does not end

- **WHEN** the door has not ended 2 minutes after the run sent it `Stop`
- **THEN** the run removes both containers and answers

#### Scenario: A run set up before the upgrade

- **WHEN** a run set up by a version without the door's steps is replayed with an LLM section in its journal
- **THEN** it runs without a door, as it started

#### Scenario: The door after the agent

- **WHEN** the agent of a `claudeCode` run ends, the run has no end in time, or the run is cancelled
- **THEN** the run stops the door, waits for its end, then removes the agent and the door

#### Scenario: A door that ends by itself

- **WHEN** the door ends `exited`, `failed` or `timedOut` before the run stopped it, and the agent then ends without
  completing, not `notStarted`, and in time
- **THEN** the run ends `failed` with the reason `door`, the door's code, kind, message and log tail, and the agent's
  outputs, session, usage, model and changes

#### Scenario: A command run

- **WHEN** a `command` run starts, also under a host's own policy that answers an LLM section for it
- **THEN** no door is created

#### Scenario: The same token on every turn

- **WHEN** a `claudeCode` run's flow runs again after its `secret` step
- **THEN** it reads the run token that step saved, and the door's request holds that token

#### Scenario: The door's own prefix

- **WHEN** a host runs an `OrphanWatch` of the agent type while a `claudeCode` run's door lives
- **THEN** the watch does not report the door's container, named `<prefix>door-<id>`

## MODIFIED Requirements

### Requirement: A run answers once with how its agent container ended

An agent run SHALL check its spec with the policy, run its agent container on its own network as its child (and, for a
`claudeCode` run, its door before it), and answer once with a `RunEnd` whose outcome follows the container's end, the
runner's `end.json` and the result checked again on the node.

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
