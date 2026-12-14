## ADDED Requirements

### Requirement: Interrupted SQL operations leave no open transaction for the next writer

The PostgreSQL backend SHALL discard a pooled connection when its transaction may remain open.
While the runtime runs, the SQLite backend SHALL settle an interrupted write from the start of
BEGIN onward without requiring a later call to the same handle. An unanswered COMMIT may still land.

#### Scenario: An interrupted PostgreSQL transaction

- **WHEN** a caller cancels an operation after a write before COMMIT on a pool with one slot
- **THEN** the next operation can commit its own changes and a separate connection sees no partial write

#### Scenario: A SQLite writer is interrupted early

- **WHEN** a write is cancelled during setup or before COMMIT and the handle then stays idle
- **THEN** a peer handle can write to the same file and sees no uncommitted changes

#### Scenario: An uncertain SQLite commit

- **WHEN** a caller leaves while COMMIT is queued or in the driver
- **THEN** a peer can write after settlement and at most one set of committed effects is visible
- **AND** a local resync is emitted after settlement for an uncertain commit with collected hints
