## ADDED Requirements

### Requirement: The agent gets the door, not the key

A `claudeCode` run with a door SHALL write the door's URL `http://door:8080` and the run token its `secret` step saved
into the agent's run file, and SHALL put no part of the real key in the agent's request, environment or files.

#### Scenario: The run file names the door

- **WHEN** a `claudeCode` run with a door starts its agent, and when its flow runs again
- **THEN** the agent's `/in/run.json` names `http://door:8080` and the same token each time

#### Scenario: Through the door with the token

- **WHEN** the agent asks the door with the run token for a path the door refuses, and with another token
- **THEN** the door answers `404` to the first and `401` to the second, and the agent has no key of its own

#### Scenario: A request saved before the upgrade

- **WHEN** an agent's request saved without a door token is replayed
- **THEN** its run file names no door, and Claude Code starts as before
