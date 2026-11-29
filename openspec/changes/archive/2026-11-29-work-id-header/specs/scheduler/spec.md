## ADDED Requirements

### Requirement: A schedule keeps the correlation id that armed it

The scheduler's ticks, runs and sends to the target SHALL carry the correlation id of the turn that sends them, so the
runs of a schedule carry the correlation id of the message that set it.

#### Scenario: Runs with the setter's correlation id

- **WHEN** a scheduler is started by a message with correlation id `c1` and two slots pass
- **THEN** both messages to the target carry correlation id `c1`

#### Scenario: An update re-arms with its own correlation id

- **WHEN** an `Update` with a new schedule and correlation id `c2` arrives, and the next slot passes
- **THEN** that message to the target carries correlation id `c2`
