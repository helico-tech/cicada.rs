## ADDED Requirements

### Requirement: A step can tell that its point may have run before

`Step::may_have_run` SHALL return true when the armed `Continue` running the execution was claimed before
(`attempt > 1`) or the run's state holds `rerun`, and false otherwise. It SHALL be the same for the whole execution,
in main code and in a cleanup. Within one life of a run, it SHALL NOT be false when an earlier execution reached the
same new step and did not commit.

#### Scenario: A first run

- **WHEN** a run executes several steps without a failure
- **THEN** each closure sees false

#### Scenario: A retried step

- **WHEN** a step closure fails once with a retryable error
- **THEN** its retry sees true, and the next step sees false

#### Scenario: A lost claim

- **WHEN** a node claims the armed `Continue` and dies before its commit
- **THEN** the claim that replaces it sees true

#### Scenario: The cleanup

- **WHEN** a cleanup step closure fails once with a retryable error
- **THEN** its retry sees true
- **AND** the cleanup's first step sees false after a `Cancel`

#### Scenario: A new life of a run

- **WHEN** a run is deleted and created again under the same address, as a supervisor restart does
- **THEN** its first step sees false, as the old life left nothing to read

### Requirement: A re-arm marks the run

When a public `Continue` or `Start` re-arms a running or cancelling run that has an armed `Continue`, its turn SHALL
set `rerun`; with nothing armed it SHALL keep it. A turn that runs flow code, saves nothing and arms again SHALL set it
to what `may_have_run` returned. A turn that saves an entry, closes a wait, parks, cancels, fails the main code for
good or ends the run SHALL clear it.

#### Scenario: Recovery after a refused result

- **WHEN** a step closure runs, its result holds a NUL so the turn fails for good, and a public `Continue` then
  recovers the run
- **THEN** the state holds `rerun`, and the closure's next run sees true

#### Scenario: An operator retry

- **WHEN** an operator retries that failed `Continue`
- **THEN** the closure's next run sees true

#### Scenario: A re-arm during a sleep

- **WHEN** a public `Continue` reaches a run during a sleep
- **THEN** `rerun` stays until the step after the sleep commits, that step sees true, and the step after it sees false

#### Scenario: A parked wait

- **WHEN** a public `Continue` reaches a parked run and the reply then closes the wait
- **THEN** the step after the wait sees false

### Requirement: The mark is part of every flow's contract

`FlowState` SHALL hold `rerun`, written only when true; a state saved without it SHALL read as false. The field SHALL
be in the state schema, so every flow type's contract hash changes and strict hash equality keeps hosts and workers
with the old contract from running a flow type next to ones with the new.

#### Scenario: An old state

- **WHEN** a state saved by an earlier release, without `rerun`, is read
- **THEN** it decodes with `rerun` false, and a state with `rerun` false is written without the field

#### Scenario: An upgrade

- **WHEN** a flow type is registered with its contract of an earlier release, and a host of this release starts with
  the same type name
- **THEN** its start fails with a contract conflict, so old and new code never run the type together
