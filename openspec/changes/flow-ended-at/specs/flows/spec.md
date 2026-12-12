## ADDED Requirements

### Requirement: An ended run records its end

A flow run SHALL record the store time of the turn that ended it as `endedAt`, once, and the state check SHALL refuse
`endedAt` on a run that has not ended.

#### Scenario: A run that ends

- **WHEN** a run is done, cancelled or failed
- **THEN** its state holds `endedAt`, the time of that turn, and a later turn does not change it

#### Scenario: A run that ended before

- **WHEN** a run that ended before this version is read
- **THEN** it has no `endedAt` and the state check accepts it

#### Scenario: A running run with an end

- **WHEN** a state says `running` and holds `endedAt`
- **THEN** the state check refuses it

#### Scenario: An upgrade from base version 1

- **WHEN** a node of this version starts on a store whose flow type was registered with base version 1
- **THEN** it replaces the registration and reads the saved runs
