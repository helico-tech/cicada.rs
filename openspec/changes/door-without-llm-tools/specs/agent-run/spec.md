## MODIFIED Requirements

### Requirement: A run checks its resolved tools again

A `claudeCode` run SHALL check the servers and tools its policy resolved with the catalog's rules, the reserved name
`app` included, and SHALL refuse a bad one with `tool.invalid` before its door starts. A `command` run SHALL drop the
servers and the app section its policy resolved, unchecked, before its check is saved, keeping the marks the policy
gave, so its door serves no tools and its secret step reads no tool's secret.

#### Scenario: A host's policy gives a bad server

- **WHEN** a host's own policy resolves, for a `claudeCode` spec, a server named `app`, or one whose URL the door
  would refuse
- **THEN** the run is refused with the rule `tool.invalid` before its door starts

#### Scenario: A host's policy gives a command run tools

- **WHEN** a host's own policy answers a `command` spec with an egress profile with an MCP server and an app section
- **THEN** the run's saved check has neither, its door's request has no `mcp`, and its secret step reads no secret of
  that server or of the app

#### Scenario: A command run's bad server

- **WHEN** a host's own policy resolves a server named `app` for a `command` spec
- **THEN** the run's check passes with no server and no app section saved

### Requirement: A run gives its door the app's tools

A `claudeCode` run whose policy holds the app's tools SHALL give its door the server `app` at the route of the run's
own address, with the app's secret as its credential, and its check SHALL refuse with `tool.invalid` an app section
that breaks the catalog's rules. A `command` run SHALL drop the app section its policy holds, unchecked, before its
check is saved.

#### Scenario: The app's server

- **WHEN** a run of `agent-run/r1` may call `app/lookup` and the catalog's app URL is `http://node:8080/`
- **THEN** the door's config names `app` at `http://node:8080/agent-runs/agent-run/r1/mcp` with the tool `lookup`

#### Scenario: A host policy's bad app section

- **WHEN** a host's own policy gives a `claudeCode` spec's run an app section without a secret, or with a URL that has
  a query
- **THEN** the run ends at its check with `tool.invalid`, before any container
