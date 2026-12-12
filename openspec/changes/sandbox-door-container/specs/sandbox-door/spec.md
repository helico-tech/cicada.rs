## ADDED Requirements

### Requirement: The door listens on a name

`cicada-sandbox door --listen` SHALL take a host name as well as an address, resolve it once at start to one address
and bind it, and SHALL exit 2 before it is ready when the name does not resolve, resolves to several addresses, or to an
address it cannot bind.

#### Scenario: A name of its own

- **WHEN** the door starts with `--listen door:8080` and `door` resolves to one of its addresses
- **THEN** it listens on that address only

#### Scenario: A name it cannot use

- **WHEN** the name does not resolve, or resolves to an address the container does not have
- **THEN** the door exits 2 with the cause on stderr, before `GET /ready` answers
