# Proposal

## Why

An app offers its agents its own tools, for bespoke talk between the agent and the app (ADR 0097, parts 7 and 9).
They run on the app's node, behind the door. Split on 2026-12-13 (see `sandbox-mcp-catalog`).

## What Changes

- `ToolProvider`, the node-side trait for the app's tools, and a node route the door calls for them.
- `ActorTool`: a tool call becomes a request to an actor, answered with its reply within a time limit.
- The catalog names the app's tools with their marks, as it does a remote server's.

## To decide

- How the door reaches the node, and with which token (scoped tokens, ADR 0087).
- How a call that may arrive twice is kept safe to repeat in `ActorTool`.

## Out of scope

- MCP servers that run as local programs.
- A login per author (OAuth): ADR 0097 keeps one credential per server.

## Order

After `sandbox-mcp-run`. Before `agent-inputs`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-axum.

A new node route. Docker tests: an app tool works, a tool outside the run's list is refused.
