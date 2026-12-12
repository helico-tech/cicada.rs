# Proposal

## Why

An app gives its agents tools: its own, for bespoke talk between the agent and the app, and other MCP servers such as
GitHub's. A tool that needs a credential or the outside world must never run in the agent's container (ADR 0097).

## What Changes

- The door serves MCP over HTTP behind the run token. It lists only the run's tools, calls remote MCP servers with
  their credentials, and calls the node for the app's own tools.
- `ToolProvider`, the node-side trait for the app's tools, and a node route the door calls.
- `ActorTool`: a tool call becomes a request to an actor, answered with its reply within a time limit.
- The catalog's MCP servers: URL, secret name, tools and their trifecta marks.
- The runner adds the server `door` to Claude Code's MCP config.
- The LLM half of the door refuses `mcp_servers` in a request (`sandbox-door`), and keeps doing so: Claude Code
  reaches the door's MCP server directly on the run network, not through the API.

## To decide

- How the door reaches the node, and with which token (scoped tokens, ADR 0087).
- How a call that may arrive twice is kept safe to repeat in `ActorTool`.

## Out of scope

- MCP servers that run as local programs.
- A login per author (OAuth): ADR 0097 keeps one credential per server.

## Order

After `sandbox-server-tools`. Before `agent-transcripts`.

## Impact

Crates: cicada-sandbox, cicada-agents.

A new node route. Docker tests: a listed tool works, a tool outside the run's list is refused.
