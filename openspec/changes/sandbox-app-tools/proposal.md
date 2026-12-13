# Proposal

## Why

An app offers its agents its own tools, for bespoke talk between the agent and the app (ADR 0097, parts 7 and 9).
They run on the app's node, behind the door. Split on 2026-12-13 (see `sandbox-mcp-catalog`); `ActorTool`, the
ready-made tool that asks an actor, is split again into `sandbox-actor-tool`.

## What Changes

- `ToolProvider`, the node-side trait for the app's tools, and a route a node serves them on, as MCP over HTTP.
- The catalog names the app's tools with their marks, as it does a remote server's; the run gives the door the app as
  the server `app`.

## Decided

In `design.md`, in the change loop (2026-12-13): the app is one more MCP server to the door, named `app`, at a route
the host merges as it does the transcript's, with the run in its path; one secret of the catalog is the route's
bearer, read by the node for the door and by the route to check it; the door allows plain HTTP for `app` alone.

## Out of scope

- `ActorTool` (`sandbox-actor-tool`).
- MCP servers that run as local programs.
- A login per author (OAuth): ADR 0097 keeps one credential per server.

## Order

After `sandbox-mcp-run`. Before `sandbox-actor-tool`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e.

A new route a host merges. Docker tests: an app tool works, a tool outside the run's list is refused.
