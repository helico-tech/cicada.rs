## ADDED Requirements

### Requirement: A run reports what its door counted

A run with a door SHALL read the door's `usage.json` after the door's end into its end, and SHALL end `budgetExceeded`,
with every field of the end it replaces but its reason, when the door refused for the budget and the run would
otherwise end `failed` with the reason `programFailed`, or `invalidOutput`; every other end SHALL keep its outcome and
reason; a missing or unreadable file SHALL leave the end as it would be, without the door's usage.

#### Scenario: A spent budget

- **WHEN** the agent's program fails after its door refused a request for the budget
- **THEN** the run ends `budgetExceeded` with no reason, the agent's code, log tail, outputs and changes, and the
  door's usage

#### Scenario: Another failure past the budget

- **WHEN** the agent's container runs out of memory after its door refused a request for the budget
- **THEN** the run ends `failed` with the reason `container`, and the door's usage says `budgetExceeded`

#### Scenario: A completed run past its budget

- **WHEN** the agent completes after its door refused a request for the budget
- **THEN** the run ends `completed` with its result and the door's usage, which says `budgetExceeded`

#### Scenario: No usage file

- **WHEN** the door's outputs hold no readable `usage.json`
- **THEN** the run ends as it would, without the door's usage

#### Scenario: A run set up before the usage

- **WHEN** a run set up by a version without the usage read is replayed
- **THEN** it ends without reading the door's usage, as it started
