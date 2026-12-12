## ADDED Requirements

### Requirement: A node keeps a projection's rows current

A node with a store SHALL run each projection it declares: after a hint of a change to a source actor, and in a scan
at start, after every resync and every 60 seconds, it SHALL replace the rows of every source actor whose rows were not
made from its current snapshot, one actor at a time, and SHALL complete its version when a scan finds nothing behind
and no actor failing.

#### Scenario: A change reaches the rows

- **WHEN** a source actor commits a new state on a started node that declares the projection
- **THEN** the actor's rows are replaced from that state without a scan

#### Scenario: A missed change is found by the scan

- **WHEN** a source actor changed while no node ran the projection
- **THEN** the next node's first scan replaces its rows

#### Scenario: A new version is built beside the old

- **WHEN** a node declares version 2 while version 1 is complete
- **THEN** reads serve version 1 until a scan of version 2 finds nothing behind, which completes it and removes
  version 1

#### Scenario: Steady commits do not hold a rebuild back

- **WHEN** a scan of a new version replaces every actor it found behind while other source actors keep committing
- **THEN** the version is completed at the end of that scan

#### Scenario: An older node stops

- **WHEN** a node declares version 1 while version 2 is complete
- **THEN** its runner stops, writes nothing, and its status says `stopped` with version 2

### Requirement: A failing actor keeps its old rows

An error of a projection for one actor SHALL keep that actor's old rows, SHALL be tried again with a back-off from 1
second to 5 minutes, SHALL NOT hold up other actors, and SHALL keep its version from completing.

#### Scenario: One actor fails

- **WHEN** `rows` fails for one of three source actors
- **THEN** the other two get their rows, the failing one keeps its old rows, and the status counts one failing actor

#### Scenario: A key given twice

- **WHEN** `rows` gives two rows with the same key for one actor
- **THEN** that actor counts as failing and keeps its old rows, and the scan goes on with the next actor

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
- **THEN** the read fails with `OpError::Invalid`

#### Scenario: Before the first write

- **WHEN** an app reads a projection that no node has written yet
- **THEN** the page is empty and says `complete: false`

#### Scenario: Nothing complete yet

- **WHEN** an app reads a projection whose first version is still being built
- **THEN** the page holds the rows built so far and says `complete: false`

### Requirement: Tests run projections on virtual time

`TestActors::run_until_idle` SHALL run every declared projection until a scan finds nothing to do, after the turns,
in the test's task.

#### Scenario: Rows after the turns

- **WHEN** a test sends a message that changes a source actor and calls `run_until_idle`
- **THEN** the projection's rows hold the new state when it returns
