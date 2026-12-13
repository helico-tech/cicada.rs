## MODIFIED Requirements

### Requirement: The catalog gives the LLM

The catalog SHALL hold an optional LLM section (the door's own image, upstream, key secret, egress network, models with
prices, default model, betas, budget and door limits), checked when the catalog is made by the door's own check of the
`door.json` it gives, and carried to the run in `Resolved.llm` with every model's prices and the model the agent runs; a
spec whose `model` is not one of its models SHALL be refused, and a spec without a model SHALL run the default model;
the catalog SHALL answer its section for a `claudeCode` spec and for a `command` spec with an egress profile, resolved
as for a spec without a model or budget, and none for a `command` spec without one.

#### Scenario: An unlisted model

- **WHEN** a `claudeCode` spec names a model that is not a key of the catalog's `models`
- **THEN** it is refused with the rule `llm.model`

#### Scenario: No model in the spec

- **WHEN** a `claudeCode` spec names no model
- **THEN** its `Resolved.llm` and its run file name the catalog's `defaultModel`

#### Scenario: A bad LLM section

- **WHEN** the catalog's `llm` has no model, a model's `contextTokens` of 0, a budget of 0, a key secret's name the
  folder store refuses, an egress network's name Docker refuses, a `defaultModel` that is not one of its models, door
  limits under their floors, or an upstream the door's URL rule refuses
- **THEN** making the catalog fails with the cause

#### Scenario: Exact amounts

- **WHEN** a price of the catalog has 6 decimal places, and `Resolved` is written to the journal and read back
- **THEN** the price is the same number of micro-dollars

#### Scenario: A command spec

- **WHEN** a `command` spec with an egress profile, and one without, are checked by a catalog with an LLM section
- **THEN** the first's `Resolved.llm` holds the section with the `defaultModel` and the default budget, and the
  second's has none
