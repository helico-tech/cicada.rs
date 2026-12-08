## ADDED Requirements

### Requirement: A receiver reads the slot of a delivery

`SLOT_HEADER` SHALL be the name of the header in which the scheduler writes a delivery's slot. `Scheduler::slot` SHALL
return the slot a message carries in that header, whoever set it, and SHALL return none when the header is absent or
not exactly in the form the scheduler writes: UTC to the second, as `2026-11-13T02:00:00Z`.

#### Scenario: A scheduled delivery

- **WHEN** a target handles the delivery of a scheduler with the schedule `daily(2, 0)` for 02:00
- **THEN** `Scheduler::slot` of its message gives 02:00 of that day

#### Scenario: A run sent by an operator

- **WHEN** a target handles the delivery of a `Run` that a client sent without a slot
- **THEN** `Scheduler::slot` of its message gives none

#### Scenario: Another form

- **WHEN** a message carries `cicada-slot` with `tomorrow`, `2026-11-13T02:00:00+00:00`, `2026-11-13T02:00:00.5Z`,
  `2026-11-13T2:0:0Z` or `2026-12-31T23:59:60Z`
- **THEN** `Scheduler::slot` of it gives none
