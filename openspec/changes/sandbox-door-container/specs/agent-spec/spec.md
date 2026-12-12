## ADDED Requirements

### Requirement: The catalog gives the LLM

The catalog SHALL hold an optional LLM section (the door's image, upstream, key secret, egress network, models with
prices, default model, betas and budget), checked when the catalog is made by the door's own check of the `door.json`
it gives; a `claudeCode` spec SHALL be refused without it, a spec whose `model` is not one of its models SHALL be
refused, and a spec without a model SHALL run the default model.

#### Scenario: No LLM section

- **WHEN** a `claudeCode` spec is checked under a catalog without `llm`
- **THEN** it is refused with the rule `llm.missing`

#### Scenario: An unlisted model

- **WHEN** a `claudeCode` spec names a model that is not a key of the catalog's `models`
- **THEN** it is refused with the rule `llm.model`

#### Scenario: A bad LLM section

- **WHEN** the catalog's `llm` has no model, a model's `contextTokens` of 0, or a budget `default` above its `max`
- **THEN** making the catalog fails with the cause

#### Scenario: No model in the spec

- **WHEN** a `claudeCode` spec names no model
- **THEN** its run file names the catalog's `defaultModel`
