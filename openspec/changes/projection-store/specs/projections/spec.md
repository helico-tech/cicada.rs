## ADDED Requirements

### Requirement: An actor's rows are replaced, never by an older result

The store SHALL replace a source actor's rows of a projection version in one transaction, and SHALL refuse a
replacement whose source version is not newer than the one stored for the same actor and creation time, or whose
projection version is lower than a complete one.

#### Scenario: A newer result replaces

- **WHEN** rows for an actor at version 3 are stored and rows for version 4 arrive
- **THEN** only the version 4 rows remain, and the answer is `Replaced`

#### Scenario: An older result is refused

- **WHEN** rows for an actor at version 4 are stored and rows for version 3 arrive
- **THEN** the answer is `Stale` and the version 4 rows remain

#### Scenario: A superseded projection version

- **WHEN** version 2 of a projection is complete and rows for version 1 arrive
- **THEN** the answer is `Superseded` and nothing is written

### Requirement: The store names what a projection version is behind on

The store SHALL list, for a projection version and source types, every actor whose handled version or creation time
differs from its own, and every handled actor that is gone.

#### Scenario: New, changed and gone actors

- **WHEN** one actor was never handled, one committed since it was handled, one is unchanged and one was deleted
- **THEN** the listing holds the first two as behind and the deleted one as gone, and not the unchanged one

#### Scenario: A gone actor's rows are dropped

- **WHEN** the rows of a deleted actor are dropped
- **THEN** its rows and its handled version are gone, while a recreated actor of the same address keeps its rows

### Requirement: A complete version replaces older ones

Marking a projection version complete SHALL remove the rows and handled versions of every lower version.

#### Scenario: Completing a rebuild

- **WHEN** version 2 is marked complete while version 1 has rows
- **THEN** version 1's rows are gone and the versions list shows only version 2, complete

### Requirement: Rows are read by filters, an order and pages

The store SHALL read a projection version's rows ordered by their order value, source and key, ascending or
descending, holding every given filter value, in pages that continue from a cursor.

#### Scenario: Filter and pages

- **WHEN** 5 rows of 2 actors are stored, 3 with `state` `open`, and they are read with `state` `open` and a limit of 2
- **THEN** the first page holds the 2 lowest-ordered open rows and a cursor, and the second the third and no cursor

#### Scenario: Bounds

- **WHEN** a row holds a filter field that is not a string, or an actor gives 10,001 rows
- **THEN** the store refuses it as invalid and writes nothing
