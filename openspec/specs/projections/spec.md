# projections Specification

## Purpose
The store keeps the rows that an app shapes from its actors' states (ADR 0102): per projection name and version, the
rows of each source actor with their key, order and filter fields, written only from the actor's current life and
removed with it, and read a page at a time from the version that is complete.

## Requirements

### Requirement: An actor's rows are replaced, never by an older result

The store SHALL replace a source actor's rows of a projection version in one transaction only when they were made
from the actor's current life, from a version not above the actor's and not below the one last written for that life,
and SHALL refuse them when a higher version of the projection is complete.

#### Scenario: A current result replaces

- **WHEN** rows for an actor at version 3 are stored, the actor commits version 4, and rows for version 4 arrive
- **THEN** only the version 4 rows remain, and the answer is `Replaced`

#### Scenario: An older result is refused

- **WHEN** rows made from version 4 of an actor were written and rows made from its version 3 arrive
- **THEN** the answer is `Stale` and nothing is written

#### Scenario: A busy actor

- **WHEN** rows made from version 2 were written, the actor is at version 5, and rows made from its version 4 arrive
- **THEN** they replace the rows, the answer is `Replaced`, and the actor is still listed as behind

#### Scenario: Another life

- **WHEN** rows made from an actor's earlier life arrive after it was deleted and created again
- **THEN** the answer is `Stale` and nothing is written

#### Scenario: Rows of a deleted actor

- **WHEN** rows made from an actor arrive after it was deleted
- **THEN** the answer is `Gone` and nothing is written

#### Scenario: Two writers of one snapshot

- **WHEN** two connections write the rows of the same snapshot at once on PostgreSQL
- **THEN** both answer `Replaced`, and one set of rows remains

#### Scenario: A superseded projection version

- **WHEN** version 2 of a projection is complete and rows for version 1 arrive
- **THEN** the answer is `Superseded` and nothing is written

### Requirement: The store names what a projection version is behind on

The store SHALL list, for a projection version and source types, every actor whose handled version or creation time
differs from its own, and SHALL remove an actor's projection data in the transaction that deletes the actor.

#### Scenario: New, changed and unchanged actors

- **WHEN** one actor was never handled, one committed since it was handled and one is unchanged
- **THEN** the listing holds the first two and not the third

#### Scenario: Deleted and created in one commit

- **WHEN** a commit removes a handled actor and creates it again at the same address
- **THEN** its old rows are gone, on every store

#### Scenario: A write against a delete on PostgreSQL

- **WHEN** a delete of an actor and a write of its rows run at once
- **THEN** either the write answers `Gone` or the delete removes the written rows; no row of it remains

#### Scenario: A write against a completion on PostgreSQL

- **WHEN** version 2 completes while rows of version 1 are written
- **THEN** either the write answers `Superseded` or the completion removes them; no version 1 row remains

#### Scenario: A deleted and recreated actor

- **WHEN** a handled actor is deleted and created again at the same address and the same store time
- **THEN** its old rows are gone, and the listing holds the new actor

### Requirement: A complete version replaces older ones

Marking a projection version complete SHALL remove the rows and handled versions of every lower version, and SHALL
be refused for a version below a complete one.

#### Scenario: Completing a rebuild

- **WHEN** version 2 is marked complete while version 1 has rows
- **THEN** version 1's rows are gone and the versions list shows only version 2, complete

#### Scenario: A lower completion

- **WHEN** version 2 is complete and version 1 is marked complete
- **THEN** the answer is `Superseded` and nothing changes

#### Scenario: A projection over no actors

- **WHEN** a version with no rows is marked complete
- **THEN** the versions list shows it complete

### Requirement: Rows are read by filters, an order and pages

The store SHALL read a projection version's rows ordered by their order value, source and key, ascending or
descending, holding every given filter value, in pages that continue from a cursor.

#### Scenario: Filter and pages

- **WHEN** 5 rows of 2 actors are stored, 3 with `state` `open`, and they are read with `state` `open` and a limit of 2
- **THEN** the first page holds the 2 lowest-ordered open rows and a cursor, and the second the third and no cursor

#### Scenario: A removed version

- **WHEN** a reader holds a cursor of version 1 and version 2 completes
- **THEN** the next page answers `Superseded`

#### Scenario: Bounds

- **WHEN** a row holds a filter field that is not a string, an actor gives 10,001 rows or more than 16 MiB, or two
  rows of one call share a key
- **THEN** the store refuses it as invalid and writes nothing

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
