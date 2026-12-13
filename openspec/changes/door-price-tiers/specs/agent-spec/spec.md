## ADDED Requirements

### Requirement: The catalog's prices name their step

A model's prices in the catalog's LLM section MAY name `above` (`tokens` and the five token prices), which the
catalog SHALL carry to the run and to the door's file, and SHALL refuse a step whose `tokens` is 0 or not below the
model's `contextTokens`, or whose price of a kind is lower than the model's own.

#### Scenario: Haiku's step

- **WHEN** the catalog prices `claude-haiku-5-5` with `above = { tokens = 100000, input = 0.5, … }`
- **THEN** a run on that model has a door whose file names the step

#### Scenario: A step that is no step

- **WHEN** a step's `tokens` is at least the model's `contextTokens`, or its `input` is lower than the model's
- **THEN** making the catalog fails, naming the model and `above`
