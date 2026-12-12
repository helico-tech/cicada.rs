## ADDED Requirements

### Requirement: The catalog gives the LLM

The catalog SHALL hold an optional LLM section (the door's image, upstream, key secret, egress network, models with
prices, betas and budget), checked when the catalog is made; a `claudeCode` spec SHALL be refused without it, and a spec
whose `model` is not one of its models SHALL be refused.

#### Scenario: No LLM section

- **WHEN** a `claudeCode` spec is checked under a catalog without `llm`
- **THEN** it is refused with the rule `llm`

#### Scenario: An unlisted model

- **WHEN** a `claudeCode` spec names a model that is not a key of the catalog's `models`
- **THEN** it is refused with the rule `model`

#### Scenario: A bad LLM section

- **WHEN** the catalog's `llm` has no model, a model's `contextTokens` of 0, or a budget `default` above its `max`
- **THEN** making the catalog fails with the cause
