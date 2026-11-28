## ADDED Requirements

### Requirement: Two builders work on changes that share no crate

`scripts/status.py` SHALL name up to two changes to build: those in build, and for a free slot the first ready change
in the order whose `Crates:` line meets no crate of a change in build; a ready change without that line SHALL be built
only when no other build runs, and two changes in build that share a crate SHALL be listed as a problem.

#### Scenario: A placement change and a telemetry change

- **WHEN** a change in build names `Crates: cicada-actors` and the next ready one `Crates: cicada-otel`
- **THEN** the `build:` line names both

#### Scenario: A shared crate

- **WHEN** the change in build and the next ready change both name `cicada-actors`, and a later ready change names
  `Crates: none`
- **THEN** the `build:` line names the change in build and the later one

#### Scenario: A change without a Crates line

- **WHEN** the next ready change has no `Crates:` line and another change is in build
- **THEN** it is not started until that build ends

#### Scenario: Landing out of order

- **WHEN** the second of two built changes lands first and is archived
- **THEN** `status.py` still shows the open changes as one line and reports no problem

## REMOVED Requirements

### Requirement: Two builders when their changes share no crate

**Reason**: Renamed to "Two builders work on changes that share no crate", whose scenario names no tray.

**Migration**: None.

### Requirement: GUI changes name their screens and boards

**Reason**: The owner removed the tray and the inspector (2026-11-28); no GUI is left, so its rules go.

**Migration**: None.

### Requirement: GUI changes are built and reviewed against their boards

**Reason**: The owner removed the tray and the inspector (2026-11-28); no GUI is left, so its rules go.

**Migration**: None.

### Requirement: A changed board is settled before landing

**Reason**: The owner removed the tray and the inspector (2026-11-28); no GUI is left, so its rules go.

**Migration**: None.
