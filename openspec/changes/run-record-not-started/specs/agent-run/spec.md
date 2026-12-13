## ADDED Requirements

### Requirement: A run that does not start leaves no record

A run that ends `notStarted` after its check wrote its record, or is cancelled before it asked for its container,
SHALL remove the record from the output store; when the store fails to remove it, a `notStarted` end SHALL name the
outputs' key in `outputs`, and the failure SHALL be logged.

#### Scenario: A pool that does not grant

- **WHEN** a run's check resolves and its permit pool answers that it does not grant
- **THEN** the run ends `notStarted` with the reason `pool`, its outputs' key holds no file, and its end has no
  `outputs`

#### Scenario: A missing secret

- **WHEN** a run's check resolves and the secret of its door is missing
- **THEN** the run ends `notStarted` with the reason `door` and its outputs' key holds no file

#### Scenario: The store cannot remove it

- **WHEN** a run's placement pool does not grant and the output store fails to remove the record
- **THEN** the run ends `notStarted` with the reason `pool`, its end's `outputs` names the key, and the node logs the
  store's error

#### Scenario: Cancelled while it waits for a permit

- **WHEN** a run whose check resolved is cancelled while it waits for its permit
- **THEN** its cleanup removes the record, and its outputs' key holds no file

#### Scenario: A run that started

- **WHEN** a run is cancelled after it asked for its container
- **THEN** its cleanup leaves the record, which goes with the container's outputs as today
