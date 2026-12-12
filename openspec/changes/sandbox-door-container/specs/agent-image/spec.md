## ADDED Requirements

### Requirement: An image target for the door

`images/agent/Dockerfile` SHALL have a target `door` that runs `cicada-sandbox door` as user 10001 with CA certificates
and the tools secret files need.

#### Scenario: The door image

- **WHEN** the target `door` is built and run with a `door.json` and a key in `/in`
- **THEN** the door answers `GET /ready` on its listen address, as user 10001
