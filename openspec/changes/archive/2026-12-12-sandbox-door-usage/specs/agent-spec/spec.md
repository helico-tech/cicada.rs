## ADDED Requirements

### Requirement: A run's budget

A `claudeCode` spec SHALL take an optional budget in USD with at most 6 decimal places; the catalog SHALL refuse a
budget of 0, one above its LLM section's `max`, or above its `default` when it has no `max`, SHALL refuse to load with a
`max` below its `default`, and SHALL give the run the spec's budget, or the `default` without one.

#### Scenario: A budget within the maximum

- **WHEN** a `claudeCode` spec asks a budget of 2.5 under a catalog whose budget `max` is 10
- **THEN** the run's door gets a budget of 2.5

#### Scenario: A budget above the maximum

- **WHEN** a `claudeCode` spec asks a budget above the catalog's `max`, or above its `default` without a `max`
- **THEN** it is refused with the rule `llm.budget`

#### Scenario: A budget of 0

- **WHEN** a `claudeCode` spec asks a budget of 0
- **THEN** it is refused with the rule `llm.budget`

#### Scenario: A maximum below the default

- **WHEN** the catalog's LLM budget has a `max` below its `default`
- **THEN** making the catalog fails with the cause
