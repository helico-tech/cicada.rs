## ADDED Requirements

### Requirement: A spec asks for changes only with a checkout

A `RunSpec` with `changes: true` SHALL be refused with `changes.checkout` when it has no checkout.

#### Scenario: Changes without a checkout

- **WHEN** a spec sets `changes: true` and no checkout
- **THEN** its check refuses it with `changes.checkout`
