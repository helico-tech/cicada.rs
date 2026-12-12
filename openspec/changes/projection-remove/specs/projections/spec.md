## ADDED Requirements

### Requirement: The store removes every version of a projection

`remove_projection` SHALL delete every version of a projection, its rows, source rows and version rows, in one
transaction, waiting on PostgreSQL for a completion of the same name in progress.

#### Scenario: A removal during a completion

- **WHEN** a removal and a completion of the same projection run at once on PostgreSQL
- **THEN** one waits for the other, and no rows of a removed version remain

#### Scenario: Removed while another node declares it

- **WHEN** a projection is removed through a node that does not declare it while another node runs it
- **THEN** the other node's next scan builds the version again and completes it
