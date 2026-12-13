## ADDED Requirements

### Requirement: A run that does not start leaves no record

A run that ends `notStarted` after its check wrote its record and before it asked for its agent container, or whose
cleanup runs before it asked for it, SHALL remove the record as the last step of that path and of its cleanup; when
the store fails to remove it, a `notStarted` end SHALL name the outputs' key in `outputs`, and the failure SHALL be
logged.

#### Scenario: A pool that does not grant

- **WHEN** a run's check resolves and its permit pool answers that it does not grant
- **THEN** the run ends `notStarted` with the reason `pool`, its outputs' key holds no file, and its end has no
  `outputs`

#### Scenario: A missing secret

- **WHEN** a run's check resolves and the secret of its door is missing
- **THEN** the run ends `notStarted` with the reason `door`, its outputs' key holds no file, and its end has no
  `outputs`

#### Scenario: Failed for good before its container

- **WHEN** a run's main code fails for good after its check and before it asked for its container
- **THEN** its cleanup removes the record, and its outputs' key holds no file

#### Scenario: The store cannot remove it

- **WHEN** a run's placement pool does not grant and the output store fails to remove the record
- **THEN** the run ends `notStarted` with the reason `pool`, its end's `outputs` names the key, and the node logs the
  store's error

#### Scenario: Cancelled while it waits for a permit

- **WHEN** a run whose check resolved is cancelled while it waits for its permit
- **THEN** its cleanup gives the pools back and then removes the record, and its outputs' key holds no file

#### Scenario: Cancelled between its door and its container

- **WHEN** a run is cancelled after it asked for its door and before it asked for its agent container
- **THEN** its cleanup stops and removes the door, and removes the record

#### Scenario: The store cannot remove it on a cancel

- **WHEN** a run is cancelled while it waits for its permit and the output store fails to remove the record
- **THEN** the run ends cancelled, and the node logs the store's error with the run's address

#### Scenario: A run that started

- **WHEN** a run is cancelled after it asked for its agent container
- **THEN** its cleanup leaves the record, which goes with the container's outputs as today

### Requirement: A container that was not made names its outputs

A `notStarted` end whose agent container was not made SHALL name the outputs' key in `outputs`, and the agent types'
version SHALL rise with this change, so that nodes without its new step stop claiming their runs.

#### Scenario: A container that is not made

- **WHEN** a run's container cannot be created
- **THEN** the run ends `notStarted` with the reason `container`, and its end's `outputs` names the key, which still
  holds the record

#### Scenario: A rolling upgrade

- **WHEN** nodes of the previous version and of this one run together
- **THEN** the agent run, container and door types' version is one higher, and only the nodes of this version claim
  their turns once one has registered
