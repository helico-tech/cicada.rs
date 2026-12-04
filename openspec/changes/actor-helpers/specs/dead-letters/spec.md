## ADDED Requirements

### Requirement: Dead letters can be ensured

`DeadLetters::ensure` SHALL create the dead-letters actor and watch every actor, keeping what exists.

#### Scenario: Twice

- **WHEN** `ensure` runs twice and an actor then fails
- **THEN** one dead-letters actor and one watch exist, and the failure reaches it
