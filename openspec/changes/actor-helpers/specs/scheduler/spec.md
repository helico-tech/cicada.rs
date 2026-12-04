## ADDED Requirements

### Requirement: A scheduler can be ensured

`Scheduler::ensure` SHALL create the scheduler with the given state, or update an existing one to its schedule,
target, message and retry, and SHALL then start it.

#### Scenario: A changed target

- **WHEN** `ensure` runs for a new scheduler, and again with another target
- **THEN** the scheduler is created and started, and its next `Run` goes to the new target

#### Scenario: Retry turned off

- **WHEN** a scheduler has a retry policy and `ensure` runs with a state without one
- **THEN** the next `Run` is delivered with one attempt
