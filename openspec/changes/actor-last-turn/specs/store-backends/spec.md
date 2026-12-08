## ADDED Requirements

### Requirement: A commit of an actor's turn records its time

Every backend SHALL set an actor's `last_turn_at` to the store time of each commit of the actor's own turn that does
not stop it, whatever the commit ends with: done, failed, cancelled or rescheduled, a claim-limit failure included. The
time SHALL equal the `finished_at` of the outcome that commit writes. `get` and `list_records` SHALL return it.

#### Scenario: A turn that ends

- **WHEN** a turn of the actor commits `done` at store time T
- **THEN** its record's last turn time is T, the `finished_at` of the message's outcome, in `get` and `list_records`

#### Scenario: A retried attempt

- **WHEN** a turn commits a reschedule at T
- **THEN** the last turn time is T, though the message has no outcome

#### Scenario: A failure and a cancelled turn

- **WHEN** a turn commits `failed`, or an operator's cancel of the running turn commits `cancelled`, at T
- **THEN** the last turn time is T

### Requirement: Only a commit of the actor's turn changes the time

A claim, a renewal, a release, a lost claim, a fenced or rejected commit, a cancel of a pending message, an
operator's or another actor's pause, resume or purge, and another actor's turn SHALL NOT change an actor's
`last_turn_at`; a turn of the actor that pauses, resumes or purges itself commits, and so sets it. A new actor, and a
new life of an address, also one that a commit deletes and creates in one go, SHALL have none.

#### Scenario: A new actor

- **WHEN** an actor is created and no turn of it has committed
- **THEN** its record has no last turn time

#### Scenario: Work that is no turn of the actor

- **WHEN** a claim is released, a lease runs out and is claimed again, a commit is fenced or rejected, a pending
  message is cancelled, an operator purges the mailbox, or another actor's turn pauses the actor
- **THEN** its last turn time stays as it was

#### Scenario: A new life

- **WHEN** an actor with a last turn time is deleted and created again, also in one commit, as a supervisor's restart
  of a failed child does
- **THEN** the new actor has none

### Requirement: Migration 10 adds the last turn time

Both SQL stores SHALL append migration 10, which adds the nullable column `actors.last_turn_at` and fills nothing.
Existing actors SHALL have no last turn time until a turn of theirs commits. The migration SHALL be additive: running
schema-9 nodes keep working with the columns they name, and a schema-9 binary SHALL still refuse the migrated store.

#### Scenario: Upgrade an existing store

- **GIVEN** a schema-9 store with an actor whose message has a `done` outcome
- **WHEN** the new implementation opens it
- **THEN** the actor keeps its state, version and mailbox and has no last turn time
- **AND** its next committed turn sets it

#### Scenario: An old binary

- **WHEN** a schema-9 implementation opens the migrated store
- **THEN** it refuses it as newer than it supports
