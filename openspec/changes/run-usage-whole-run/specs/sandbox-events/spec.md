## ADDED Requirements

### Requirement: A Claude Code run's usage covers the whole run

The `usage` event of a Claude Code run SHALL take its token counts from the sum over the result's `modelUsage`, which
covers every request of the run, the side requests included, when the result has it, and from the result's `usage`
otherwise; its cost stays the result's `total_cost_usd`.

#### Scenario: A run with a side request

- **WHEN** the result's `usage` counts 443 output tokens, and its `modelUsage` counts 443 for one model and 353 for
  another
- **THEN** the `usage` event counts 796 output tokens, and each other kind summed the same way

#### Scenario: A result without modelUsage

- **WHEN** the result has `usage` and no `modelUsage`
- **THEN** the `usage` event counts the result's `usage`, as before
