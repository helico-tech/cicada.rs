## ADDED Requirements

### Requirement: The store removes every version of a projection

`remove_projection` SHALL delete every version of a projection, its rows, source rows and version rows, in one
transaction, waiting on PostgreSQL for a completion of the same name in progress.

#### Scenario: A removal during a completion

- **WHEN** a removal and a completion of the same projection run at once on PostgreSQL
- **THEN** one waits for the other, and no rows of a removed version remain

#### Scenario: A write that waited on the removal

- **WHEN** a write of one actor's rows waits on the removal's lock on PostgreSQL
- **THEN** after the removal the version exists again, not complete, with only that actor's rows

### Requirement: A node that declares a removed projection builds it again

A node whose runner runs a projection SHALL build its version again after an operator removed it, at its next scan.

#### Scenario: Removed while another node declares it

- **WHEN** a projection is removed through a node that does not declare it while another node runs it
- **THEN** the other node's next scan builds the version again and completes it

#### Scenario: A scan across the removal

- **WHEN** a scan of that node that started before the removal completes the version after it
- **THEN** the version is complete with rows missing until that node's next scan writes them
