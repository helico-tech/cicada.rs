## ADDED Requirements

### Requirement: A spec asks for changes only with a checkout

A `RunSpec` with `changes: true` SHALL be refused with `changes.checkout` when it has no checkout, and a run that asks
SHALL answer the parsed `changes.json` in its `RunEnd`.

#### Scenario: Changes without a checkout

- **WHEN** a spec sets `changes: true` and no checkout
- **THEN** its check refuses it with `changes.checkout`

#### Scenario: The changes in the answer

- **WHEN** a run that asked for changes completes with a `changes.json`
- **THEN** its `RunEnd` holds it as `changes`, with a file the output store does not hold reported `lost`
