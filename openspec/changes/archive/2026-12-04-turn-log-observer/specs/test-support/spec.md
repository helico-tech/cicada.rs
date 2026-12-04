## ADDED Requirements

### Requirement: A test node can register a type it does not host

`TestActorsBuilder::register::<A>()` SHALL register the contract of `A` on the test node without hosting `A`.

#### Scenario: Create without hosting

- **WHEN** a test registers `A` and creates an `A`
- **THEN** the create succeeds, and no turn of `A` runs on the test node

#### Scenario: A conflicting contract

- **WHEN** a test registers `A` on a store that holds another contract of the name of `A`
- **THEN** `build` fails with a `StartError` that names the type
