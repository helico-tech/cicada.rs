## MODIFIED Requirements

### Requirement: Event-turn failures commit no partial fan-out

Call-level create/send rejection SHALL fail publication permanently; store errors SHALL follow its envelope policy.
Any failure SHALL leave all of that turn's creates and sends uncommitted. Core terminal failure notifications SHALL
apply. A stale subscription SHALL block publication until corrected. No event or target watch SHALL be installed
automatically; later flow failures SHALL NOT roll back a successful publication.

#### Scenario: Stale subscription after a valid one

- **WHEN** publication buffers one valid run then encounters an unregistered subscribed type
- **THEN** it fails permanently and creates/starts neither run
- **WHEN** that subscription is removed and the failed event is retried
- **THEN** the new publication starts only the remaining subscribed types

#### Scenario: Store outage

- **WHEN** a publication with retry cannot read the registry, and the store recovers before its next attempt
- **THEN** no partial runs exist from the failure and retry starts each subscribed run once

#### Scenario: Failure after publication

- **WHEN** publication commits but one run's flow code fails on every attempt of its continuation
- **THEN** the publication remains done and that run ends `failed` with the error as its reason (ADR 0080)
- **WHEN** one run's continuation fails terminally through a refusal, a killed turn or a panic
- **THEN** the publication remains done and the host recovers the run through Continue or its own watcher
