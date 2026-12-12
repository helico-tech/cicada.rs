## ADDED Requirements

### Requirement: An operator removes a projection the serving node does not declare

`DELETE /projections/{name}` SHALL remove every version of the projection and answer `200` with the count of
versions, and SHALL be refused with 409 while the serving node declares it.

#### Scenario: A projection no longer declared

- **WHEN** an operator runs `cicada delete projection old-findings` and the node does not declare it
- **THEN** its rows, source rows and versions are gone, and the command prints the count of versions removed

#### Scenario: A projection the node declares

- **WHEN** the serving node declares `code-findings` and an operator deletes it
- **THEN** the answer is 409 with the problem type `projection-declared`, and nothing is removed

#### Scenario: An unknown or malformed name

- **WHEN** no version of the name exists, or the name breaks the bounds
- **THEN** the answer is 404 with the problem type `no-such-projection`
