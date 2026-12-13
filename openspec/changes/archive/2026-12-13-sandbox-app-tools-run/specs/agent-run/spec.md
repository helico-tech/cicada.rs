## ADDED Requirements

### Requirement: A run gives its door the app's tools

A run whose policy holds the app's tools SHALL give its door the server `app` at the route of the run's own address,
with the app's secret as its credential, and its check SHALL refuse with `tool.invalid` an app section that breaks the
catalog's rules.

#### Scenario: The app's server

- **WHEN** a run of `agent-run/r1` may call `app/lookup` and the catalog's app URL is `http://node:8080/`
- **THEN** the door's config names `app` at `http://node:8080/agent-runs/agent-run/r1/mcp` with the tool `lookup`

#### Scenario: A host policy's bad app section

- **WHEN** a host's own policy gives a run an app section without a secret, or with a URL that has a query
- **THEN** the run ends at its check with `tool.invalid`, before any container
