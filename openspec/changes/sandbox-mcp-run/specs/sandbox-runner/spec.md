## ADDED Requirements

### Requirement: The runner gives Claude Code the door's MCP server

With a door, the runner SHALL add the MCP server `door` to Claude Code's config, at the door's `/mcp` with the run
token as its bearer, beside `cicada`.

#### Scenario: A run with a door

- **WHEN** the run file has a door at `http://door:8080`
- **THEN** Claude Code's MCP config holds `door` of type `http` at `http://door:8080/mcp` with
  `Authorization: Bearer <token>`, and `cicada`

#### Scenario: A run without a door

- **WHEN** the run file has no door
- **THEN** Claude Code's MCP config holds only `cicada`
