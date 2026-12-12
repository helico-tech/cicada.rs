## ADDED Requirements

### Requirement: An operator removes a projection no node declares

`DELETE /projections/{name}` SHALL remove every version of the projection, its rows, source rows and version rows, in
one transaction, and SHALL be refused with 409 while the serving node declares it.

#### Scenario: A projection no longer declared

- **WHEN** an operator runs `cicada delete projection old-findings` and the node does not declare it
- **THEN** its rows, source rows and versions are gone, and the command prints the count of versions removed

#### Scenario: A projection the node declares

- **WHEN** the serving node declares `code-findings` and an operator deletes it
- **THEN** the answer is 409 and nothing is removed

#### Scenario: An unknown projection

- **WHEN** no version of the name exists
- **THEN** the answer is 404

#### Scenario: A removal during a completion

- **WHEN** a removal and a completion of the same projection run at once on PostgreSQL
- **THEN** one waits for the other, and no rows of a removed version remain
