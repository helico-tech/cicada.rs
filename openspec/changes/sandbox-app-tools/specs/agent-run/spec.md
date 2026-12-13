## ADDED Requirements

### Requirement: A node serves the app's tools

A host SHALL be able to merge a route that serves a tool provider's tools as MCP over HTTP for one run at a time,
named in the route's path; the route SHALL check its bearer against the secret the host names, trimmed, SHALL call
the provider with the run's address, and SHALL answer a provider's error as a tool error.

#### Scenario: A call

- **WHEN** the door calls `lookup` on the route of the run `agent-run/r1` with the right bearer
- **THEN** the provider gets the call with the run `agent-run/r1`, and its value comes back as the tool's result

#### Scenario: A provider's error

- **WHEN** the provider answers a call with an error
- **THEN** the route answers the call with `isError: true` and the error's text

#### Scenario: A wrong bearer

- **WHEN** a request to the route has no bearer, or one that is not the secret
- **THEN** the route answers `401` and calls nothing

#### Scenario: No usable secret

- **WHEN** the secret store fails, has no such secret, or holds one under 32 characters
- **THEN** the route answers `503`, logs the cause without the value, and calls nothing
