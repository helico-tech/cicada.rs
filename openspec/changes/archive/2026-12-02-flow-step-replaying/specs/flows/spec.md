## ADDED Requirements

### Requirement: A flow can tell a replay from a first run

`Step::replaying` SHALL be true while the execution has saved journal entries ahead of it, or after any helper of this
execution suspended it (a new entry, a sleep not over, a parked wait, a failed step, a misuse), and false otherwise, so
code guarded by `!step.replaying()` runs once per point of a run, at least once.

#### Scenario: Once per point

- **WHEN** a flow logs under `!step.replaying()` before its first step, between a step and a sleep, after a wait and
  at its end, and runs over several turns, the armed `Continue` delivered early during the sleep and a public
  `Continue` while parked included
- **THEN** each line is written once

#### Scenario: A retried turn

- **WHEN** a step closure fails once with a retryable error
- **THEN** the line before that step is written twice

#### Scenario: After a suspension

- **WHEN** a flow goes on in the same execution after the suspension of a new step, or of a sleep that is not over
  as the last entry
- **THEN** `replaying()` is true
