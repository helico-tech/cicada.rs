## ADDED Requirements

### Requirement: The catalog gives the LLM

The catalog SHALL hold an optional LLM section (the door's image, upstream, key secret, egress network, models with
prices, default model, betas, budget and door limits), checked when the catalog is made by the door's own check of the
`door.json` it gives, and carried to the run in `Resolved.llm`; a spec whose `model` is not one of its models SHALL be
refused, and a spec without a model SHALL run the default model.

#### Scenario: An unlisted model

- **WHEN** a `claudeCode` spec names a model that is not a key of the catalog's `models`
- **THEN** it is refused with the rule `llm.model`

#### Scenario: No model in the spec

- **WHEN** a `claudeCode` spec names no model
- **THEN** its `Resolved.llm` names the catalog's `defaultModel`

#### Scenario: A bad LLM section

- **WHEN** the catalog's `llm` has no model, a model's `contextTokens` of 0, a budget `default` above its `max`, a
  `defaultModel` that is not one of its models, or an upstream the door's URL rule refuses
- **THEN** making the catalog fails with the cause

### Requirement: A Claude Code run needs an LLM

A run SHALL refuse a `claudeCode` spec in its `check` step when the policy's answer has no LLM section, whatever the
policy.

#### Scenario: No LLM section

- **WHEN** a `claudeCode` spec is run under a catalog without `llm`
- **THEN** the run answers `refused` with the rule `llm.missing`, and no container is created
