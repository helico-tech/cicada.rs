## ADDED Requirements

### Requirement: The scheduler's tick leaves no outcome when done

The scheduler SHALL send its `Tick` with `Retention::REMOVE_ON_DONE`, and its `Run` as before.

#### Scenario: A tick

- **WHEN** a scheduler's `Tick` fires and its `Run` delivers the scheduled message
- **THEN** the scheduler's outcomes list the `Run` and not the `Tick`
