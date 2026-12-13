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
