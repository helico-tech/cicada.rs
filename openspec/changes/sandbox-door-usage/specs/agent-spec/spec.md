## ADDED Requirements

### Requirement: A run's budget

A `claudeCode` spec SHALL take an optional budget in USD, above 0 and with at most 6 decimal places; the catalog SHALL
refuse one above its LLM section's `max`, or above its `default` when it has no `max`, and SHALL give the run the
spec's budget, or the `default` without one.

#### Scenario: A budget within the maximum

- **WHEN** a `claudeCode` spec asks a budget of 2.5 under a catalog whose budget `max` is 10
- **THEN** the run's door gets a budget of 2.5

#### Scenario: A budget above the maximum

- **WHEN** a `claudeCode` spec asks a budget above the catalog's `max`, or above its `default` without a `max`
- **THEN** it is refused with the rule `llm.budget`
