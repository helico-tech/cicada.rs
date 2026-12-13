## ADDED Requirements

### Requirement: A ready-made list of flow runs

`FlowRuns` SHALL be a projection with one row per run of the flow types a host adds to it, holding its type, status,
failure, start, end, open wait, parent and labels, filtered by type and status and ordered by start.

#### Scenario: A failed run in the list

- **WHEN** a run of a named flow fails for good and the host reads `cicada.flow-runs` with `status` `failed`
- **THEN** the run's row holds its failure, its start and its end

#### Scenario: A run waiting for a reply

- **WHEN** a run is parked in an open wait `approval`
- **THEN** its row says `waiting` `approval` and status `running`

#### Scenario: A run in a sleep

- **WHEN** a run's last journal entry is a sleep, running or ended while its next step retries
- **THEN** its row's `waiting` is null

#### Scenario: Filtered by type

- **WHEN** a host reads `cicada.flow-runs` with `type` `review`, and also hosts a flow it did not add to `FlowRuns`
- **THEN** only the runs of `review` come back, and none of the other flow

#### Scenario: Newest first

- **WHEN** a host reads the rows descending
- **THEN** the newest run comes first

#### Scenario: A run that ended before the end was recorded

- **WHEN** a run ended before `endedAt` existed
- **THEN** its row's `endedAt` is null
