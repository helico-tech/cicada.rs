## ADDED Requirements

### Requirement: The app's server may be plain HTTP

The door SHALL accept plain HTTP to any host for the MCP server named `app`, the app's own node, and SHALL keep the
upstream's rule, `https` or `http` to a loopback address, for every other server.

#### Scenario: The app over HTTP

- **WHEN** the door's config names the server `app` at `http://node:8080/agent-runs/agent-run/r1/mcp`
- **THEN** the door starts

#### Scenario: Another server over HTTP

- **WHEN** the door's config names the server `github` at `http://example.com/mcp`
- **THEN** the door exits 2 before it is ready
