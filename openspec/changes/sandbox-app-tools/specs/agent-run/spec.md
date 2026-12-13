## ADDED Requirements

### Requirement: A node serves the app's tools

A host that sets a tool provider SHALL be able to merge a route that serves the provider's tools as MCP over HTTP
for one run at a time, named in the route's path; the route SHALL check its bearer against the secret the host names,
SHALL call the provider with the run's address, and SHALL answer a provider's error as a tool error.

#### Scenario: A call

- **WHEN** the door calls `lookup` on the route of the run `agent-run/r1` with the right bearer
- **THEN** the provider gets the call with the run `agent-run/r1`, and its value comes back as the tool's result

#### Scenario: A wrong bearer

- **WHEN** a request to the route has no bearer, or one that is not the secret
- **THEN** the route answers `401` and calls nothing

### Requirement: A run gives its door the app's tools

A run whose policy holds the app's tools SHALL give its door the server `app` at the route of the run's own address,
with the app's secret as its credential.

#### Scenario: The app's server

- **WHEN** a run of `agent-run/r1` may call `app/lookup` and the catalog's app URL is `http://node:8080`
- **THEN** the door's config names `app` at `http://node:8080/agent-runs/agent-run/r1/mcp` with the tool `lookup`
