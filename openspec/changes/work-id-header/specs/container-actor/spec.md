## ADDED Requirements

### Requirement: A container job keeps its correlation id

The container actor's polls, outcome and progress messages SHALL carry the correlation id of the turn that sends them,
so they carry the correlation id of the message that last armed the poll.

#### Scenario: Outcome with the starter's correlation id

- **WHEN** a job is started by a message with correlation id `c1` and its container ends
- **THEN** the outcome sent to the requester carries correlation id `c1`

#### Scenario: A stop re-arms with its own correlation id

- **WHEN** a job started with correlation id `c1` gets a `Stop` with correlation id `c2`, and its container ends
- **THEN** the outcome carries correlation id `c2`
