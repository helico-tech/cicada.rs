## ADDED Requirements

### Requirement: A door without the LLM

A door whose file has no LLM part SHALL serve `/ready` and its proxy, SHALL answer the LLM endpoints with 404, SHALL
read no key and SHALL write a usage with no request and cost 0; a file with only part of the LLM fields SHALL refuse to
start, naming the missing field.

#### Scenario: Only the proxy

- **WHEN** a door's file has hosts and no `upstream`, `keyFile`, `budget` or `prices`
- **THEN** it tunnels to an allowed host, answers `POST /v1/messages` with 404, and its `usage.json` counts the tunnel
  and no request

#### Scenario: Part of the LLM

- **WHEN** a door's file has `upstream` and no `keyFile`
- **THEN** the door does not start, naming `keyFile`
