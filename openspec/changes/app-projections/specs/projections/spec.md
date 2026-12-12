## ADDED Requirements

### Requirement: A node keeps a projection's rows current

A node with a store SHALL run each projection it declares: after a hint of a change to a source actor, and in a scan
at start, after every resync and every 60 seconds, it SHALL replace the rows of every source actor whose rows were not
made from its current snapshot, one actor at a time, and SHALL complete its version after a scan that went through
all its pages with no actor failing.

#### Scenario: A change reaches the rows

- **WHEN** a source actor commits a new state on a started node that declares the projection
- **THEN** the actor's rows are replaced from that state without a scan

#### Scenario: A missed change is found by the scan

- **WHEN** a source actor changed while no node ran the projection
- **THEN** the next node's first scan replaces its rows

#### Scenario: A new version is built beside the old

- **WHEN** a node declares version 2 while version 1 is complete
- **THEN** reads serve version 1 until a scan of version 2 goes through all its pages with no actor failing, which
  completes it and removes version 1

#### Scenario: Steady commits do not hold a rebuild back

- **WHEN** a scan of a new version replaces every actor it found behind while other source actors keep committing
- **THEN** the version is completed at the end of that scan

#### Scenario: An older node stops

- **WHEN** a node declares version 1 while version 2 is complete
- **THEN** its runner stops, writes nothing, and its status says `stopped` with version 2

#### Scenario: A busy actor

- **WHEN** a source actor commits every second and its `rows` takes three seconds
- **THEN** its rows are replaced after each call, from the snapshot that call read, and the version completes

#### Scenario: Start refusals

- **WHEN** a node declares a projection with `VERSION` 0, a filter name with a `-`, or a name another declared
  projection has, or an `App` declares one whose source no `App::host` names
- **THEN** the node does not start, with an error that names the projection

#### Scenario: A busy actor does not hold up another

- **WHEN** actor A commits every second while its `rows` takes 3 seconds, and actor B commits once
- **THEN** B's rows are written within one call of A's, not after A's queued hints

#### Scenario: An actor gone during the call

- **WHEN** a source actor is deleted while its `rows` call runs
- **THEN** the write answers `Gone`, the actor has no rows, and it is not failing

#### Scenario: Stop

- **WHEN** the system stops while a `rows` call runs
- **THEN** the runner ends and the call is aborted

#### Scenario: The status

- **WHEN** a node builds version 2 while version 1 is complete, with 3 actors behind and one failing
- **THEN** `projections()` says version 2, served version 1, state `building`, 3 behind and the failing actor with its
  error and next try

### Requirement: A failing actor keeps its old rows

An error of a projection for one actor SHALL keep that actor's old rows, SHALL be tried again with a back-off from 1
second to 5 minutes, SHALL NOT hold up other actors, and SHALL keep its version from completing.

#### Scenario: One actor fails

- **WHEN** `rows` fails for one of three source actors
- **THEN** the other two get their rows, the failing one keeps its old rows, and the status counts one failing actor

#### Scenario: Hints faster than a scan

- **WHEN** a source actor commits every 100 ms during a scan of 300 actors and `rows` takes 50 ms
- **THEN** the scan reaches its last page and completes the version

#### Scenario: A panic in rows

- **WHEN** `rows` panics for one actor
- **THEN** that actor is failing with the panic as its error, its old rows stay, and the runner goes on with the
  others

#### Scenario: A store error while a hint is handled

- **WHEN** the store fails while the runner handles a hint
- **THEN** the runner runs a scan after its back-off, which writes the hinted actor's rows

#### Scenario: A failing actor in a test

- **WHEN** a test's projection has one actor whose `rows` fails
- **THEN** `run_until_idle` returns with the actor failing, and after the actor is fixed `advance_time_by(1 s)` writes
  its rows

#### Scenario: A corrupt actor

- **WHEN** the store reads a source actor as `Corrupt`
- **THEN** that actor is failing with the error, its old rows stay, and the others are written

#### Scenario: A key given twice

- **WHEN** `rows` gives two rows with the same key for one actor
- **THEN** that actor counts as failing and keeps its old rows, and the scan goes on with the next actor

#### Scenario: A time-out and an outage

- **WHEN** `rows` takes more than 60 seconds for one actor, and later the store is unavailable during a scan
- **THEN** the first counts as that actor's failure, and the second ends the scan, which starts again after the
  back-off

#### Scenario: A failing actor holds back completion

- **WHEN** a new version's scan finds nothing behind but one actor failing
- **THEN** the version is not completed, and reads still serve the older complete version

### Requirement: An app reads the rows in code

`ActorSystem::rows` SHALL read the highest complete version of a projection, or the declared version as far as it is
built when none is complete, filtered on declared fields by equality, in its order, paged.

#### Scenario: Filtered and paged

- **WHEN** an app reads with `filter("repo", "monorepo")` and `limit(2)` over five matching rows
- **THEN** it gets two rows in `(ord, source, key)` order and a cursor that gives the next two

#### Scenario: An undeclared filter

- **WHEN** an app reads with a filter name the projection does not declare
- **THEN** the read fails with `RowsError::Invalid`

#### Scenario: Before the first write

- **WHEN** an app reads a projection that no node has written yet
- **THEN** the page is empty and says `complete: false`

#### Scenario: Read errors

- **WHEN** a read uses a cursor of a version no longer read, finds a row that does not decode as the projection's row,
  or gets `Superseded` three times in a row
- **THEN** they fail with `RowsError::VersionChanged`, `RowsError::Invalid` and `RowsError::Store` of the store's
  `Unavailable`

#### Scenario: Nothing complete yet

- **WHEN** an app reads a projection whose first version is still being built
- **THEN** the page holds the rows built so far and says `complete: false`

### Requirement: Tests run projections on virtual time

`TestActors::run_until_idle` SHALL run every declared projection until a scan writes no rows and completes nothing,
after the turns,
in the test's task.

#### Scenario: Rows after the turns

- **WHEN** a test sends a message that changes a source actor and calls `run_until_idle`
- **THEN** the projection's rows hold the new state when it returns
