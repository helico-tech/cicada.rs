## ADDED Requirements

### Requirement: A Claude Code run's usage covers the whole run

The `usage` event of a Claude Code run, and the usage of its end, SHALL take their token counts from the sum over the
result's `modelUsage`, which covers every request of the run, the side requests included, when it is an object with
at least one model, and from the result's `usage` otherwise; the cost stays the result's `total_cost_usd`.

#### Scenario: A run with a side request

- **WHEN** the result's `usage` counts 443 output tokens, and its `modelUsage` counts 443 for one model and 353 for
  another
- **THEN** the `usage` event and the end count 796 output tokens, and each other kind summed the same way

#### Scenario: One model past its main loop

- **WHEN** the result's `usage` counts 443 output tokens, and its `modelUsage` counts 796 for its one model
- **THEN** the `usage` event and the end count 796 output tokens

#### Scenario: A result without modelUsage

- **WHEN** the result has `usage`, and its `modelUsage` is absent, `null` or `{}`
- **THEN** the `usage` event counts the result's `usage`, as before
