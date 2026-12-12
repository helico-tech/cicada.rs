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
