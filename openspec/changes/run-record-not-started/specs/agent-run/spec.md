## ADDED Requirements

### Requirement: A run that does not start leaves no record

A run that ends `notStarted` after its check wrote its record, or whose cleanup runs (a cancel, or its main code
failing for good) before it asked for its agent container, SHALL remove the record from the output store as the last
step of that path and of its cleanup; when the store fails to remove it, a `notStarted` end SHALL name the outputs' key
in `outputs`, and the failure SHALL be logged. The agent types' version SHALL rise, so that nodes without the step stop
claiming their runs.

#### Scenario: A pool that does not grant

- **WHEN** a run's check resolves and its permit pool answers that it does not grant
- **THEN** the run ends `notStarted` with the reason `pool`, its outputs' key holds no file, and its end has no
  `outputs`

#### Scenario: A missing secret

- **WHEN** a run's check resolves and the secret of its door is missing
- **THEN** the run ends `notStarted` with the reason `door`, its outputs' key holds no file, and its end has no
  `outputs`

#### Scenario: A container that is not made

- **WHEN** a run's container cannot be created
- **THEN** the run ends `notStarted` with the reason `container` after it gave its pools back, its outputs' key holds
  no file, and its end has no `outputs`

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

#### Scenario: A rolling upgrade

- **WHEN** nodes of the previous version and of this one run together
- **THEN** the agent run, container and door types' version is one higher, and only the nodes of this version claim
  their turns once one has registered
