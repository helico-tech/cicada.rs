## ADDED Requirements

### Requirement: A Claude Code run starts its door first

A run of the `claudeCode` harness SHALL start the door in a container of its own before its agent, on the run's network
with the alias `door` and on the catalog's egress network, with `/in/door.json` and the real key as secret files read
from the secret store at create time, and SHALL stop and remove the door after its agent; a `command` run SHALL have no
door.

#### Scenario: The door before the agent

- **WHEN** a `claudeCode` run starts on the fake runtime
- **THEN** the door container is created and started before the agent's, joins the run's network as `door` and the
  egress network, and its secret files hold `door.json` and the key

#### Scenario: No key in the store

- **WHEN** a `claudeCode` run has started its door
- **THEN** no request, state or journal entry of the run or its containers holds the key

#### Scenario: A missing secret

- **WHEN** the secret store has no secret of the catalog's `keySecret`
- **THEN** the run ends `notStarted` with the reason `door` naming the secret, and no agent is created

#### Scenario: The door after the agent

- **WHEN** the agent of a `claudeCode` run ends, or the run is cancelled
- **THEN** the run stops the door, removes the agent, then the door

#### Scenario: A command run

- **WHEN** a `command` run starts
- **THEN** no door is created
