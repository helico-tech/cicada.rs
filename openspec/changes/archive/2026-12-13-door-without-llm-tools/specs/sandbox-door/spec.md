## ADDED Requirements

### Requirement: A door without the LLM is ready

A door whose file has no LLM part SHALL answer `GET /ready` once it listens, as a door with it does.

#### Scenario: Ready without the LLM

- **WHEN** a door starts from a `door.json` with only `format`, `token` and `egress`
- **THEN** `GET /ready` answers 204 once it listens, and it read no key file
