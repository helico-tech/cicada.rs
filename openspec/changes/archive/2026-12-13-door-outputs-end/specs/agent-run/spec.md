## ADDED Requirements

### Requirement: A run's end names its door's outputs

A run that asked for its door SHALL name the door's outputs' key in its end's `doorOutputs`, on every end that comes
after the door's request, so that a host that deletes a run's outputs by its end finds the door's too.

#### Scenario: A run with a door

- **WHEN** a Claude Code run with a door completes
- **THEN** its end's `doorOutputs` names `{prefix}door-<id>`, the key that holds the door's `/out/usage.json`, beside
  its `outputs`

#### Scenario: A run without a door

- **WHEN** a `command` run ends
- **THEN** its end has no `doorOutputs`

#### Scenario: No end in time

- **WHEN** a run with a door ends `failed` with the reason `noEnd`
- **THEN** its end's `doorOutputs` names the door's key

#### Scenario: Not started before the door

- **WHEN** a run ends `notStarted` because its permit pool did not grant
- **THEN** its end has no `doorOutputs`

#### Scenario: A container that was not made

- **WHEN** a run with a door ends `notStarted` with the reason `container`
- **THEN** its end's `doorOutputs` names the door's key
