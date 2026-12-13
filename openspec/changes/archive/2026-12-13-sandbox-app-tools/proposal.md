# Proposal

## Why

An app offers its agents its own tools, for bespoke talk between the agent and the app (ADR 0097, parts 7 and 9).
They run on the app's node, behind the door. Split on 2026-12-13 (see `sandbox-mcp-catalog`); after its design review
1, split again: this change brings the provider and the route that serves it; `sandbox-app-tools-run` names the
app's tools in the catalog and gives them to a run's door; `sandbox-actor-tool` brings `ActorTool`.

## What Changes

- `ToolProvider`, the node-side trait for the app's tools, and a route a host merges that serves them as MCP over
  HTTP, one run at a time, behind a secret.

## Decided

In `design.md`, in the change loop (2026-12-13): the app is one more MCP server to the door, named `app`, at a route
the host merges as it does the transcript's, with the run in its path; one secret is the route's bearer, read by the
node for the door and by the route to check it.

## Out of scope

- The catalog's `app` section and the run's wiring (`sandbox-app-tools-run`); `ActorTool` (`sandbox-actor-tool`).
- MCP servers that run as local programs.
- A login per author (OAuth): ADR 0097 keeps one credential per server.

## Order

After `sandbox-mcp-run`. Before `sandbox-app-tools-run`.

## Impact

Crates: cicada-agents.

A new route a host merges; new public items in `cicada-agents`.
