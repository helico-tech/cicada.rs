## ADDED Requirements

### Requirement: A ready-made list of flow runs

`FlowRuns::of(types)` SHALL be a projection with one row per run of the named flow types, holding its type, status,
failure, start, end, open wait, parent and labels, filtered by type and status and ordered by start.

#### Scenario: A failed run in the list

- **WHEN** a run of a named flow fails for good and the host reads `flow-runs` with `status` `failed`
- **THEN** the run's row holds its failure, its start and its end

#### Scenario: A run waiting for a reply

- **WHEN** a run is parked in an open wait `approval`
- **THEN** its row says `waiting` `approval` and status `running`

#### Scenario: Newest first

- **WHEN** a host reads the rows descending
- **THEN** the newest run comes first

### Requirement: An ended run records its end

A flow run SHALL record the store time of the turn that ended it as `endedAt`, once.

#### Scenario: A run that ends

- **WHEN** a run is done, cancelled or failed
- **THEN** its state holds `endedAt`, and a later turn does not change it

#### Scenario: A run that ended before

- **WHEN** a run that ended before this version is read
- **THEN** it has no `endedAt`, and its row's `endedAt` is null
