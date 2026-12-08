## ADDED Requirements

### Requirement: A placement pool can be ensured

`Placement::ensure` SHALL create the pool with the given state, or, when it exists, send it `Configure` with the
state's silence, node limit, line limit and holder limit, and SHALL then send `Rearm`. It SHALL return true only when
it created the pool. Each call resets the four settings, also ones an operator set. An existing pool SHALL keep the
rest of its state: a state's alert target SHALL count only at the create. A refused create or send SHALL be the error
of the call.

#### Scenario: A new pool

- **WHEN** `ensure` runs for a pool that does not exist
- **THEN** it returns true, the pool has the given settings, and no check is armed

#### Scenario: New settings

- **WHEN** `ensure` runs with a silence of 30 seconds for a pool of 60 seconds with a live node and an alert target
- **THEN** it returns false, the silence is 30 seconds, the check is armed at the new earliest end, and the node and
  the alert target stay

#### Scenario: A lost check

- **WHEN** the armed check of a pool with a live node was purged, and `ensure` runs with the pool's own settings
- **THEN** one check is armed again at its old time

#### Scenario: Another alert target in the state

- **WHEN** `ensure` runs for an existing pool with a state whose `alerts` names another target
- **THEN** the pool keeps its alert target
