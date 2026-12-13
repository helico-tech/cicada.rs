## ADDED Requirements

### Requirement: The door's MCP endpoint

The door SHALL serve MCP over HTTP at `/mcp` behind the run token, SHALL list only the run's tools of the servers its
config names, each as `<server>__<tool>` with the server's own definition, and SHALL send a call of one of them to its
server with the server's credential, answering the server's result; it SHALL refuse a tool outside the run's list,
SHALL bound each answer in size and time, and SHALL follow no redirect.

#### Scenario: The run's tools

- **WHEN** the agent asks `tools/list` and the config lets the run call `github/create_issue`
- **THEN** the door answers `github__create_issue` with GitHub's own description and input schema, and no other
  GitHub tool

#### Scenario: A call

- **WHEN** the agent calls `github__create_issue`
- **THEN** the door calls `create_issue` on GitHub's server with its credential and answers that server's result

#### Scenario: A tool outside the list

- **WHEN** the agent calls a tool the run may not call
- **THEN** the door answers JSON-RPC error `-32602` and counts the rule `mcpTool`

#### Scenario: No token

- **WHEN** a request to `/mcp` has no run token
- **THEN** the door answers `401` and counts the rule `mcpToken`

#### Scenario: A slow server

- **WHEN** a server does not answer a call within 120 seconds
- **THEN** the door answers the call as a tool error naming the time-out
