# Proposal

## Why

The app's tools reach a run (ADR 0097, parts 7 and 9): the catalog names them with their marks, and a run gives its
door the app as the MCP server `app`, at the route `sandbox-app-tools` brings. Split from `sandbox-app-tools` after its
design review 1 (2026-12-13).

## What Changes

- The catalog's `app` section: the URL of the node's tool route, its secret and the app's tools with their marks.
- A run whose policy holds app tools gives its door the server `app` at the run's own route; the door takes plain
  HTTP for `app` alone.
- E2E: an app tool works through the door, a tool outside the run's list is refused.

## Decided

In `design.md`, in the change loop (2026-12-13): a section and a type of its own, with a required secret; plain HTTP
for the app's own node; the URL joined to the run's route.

## Order

After `sandbox-app-tools`. Before `sandbox-actor-tool`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e.

A new catalog section; a new rule of the door. Docker tests in `AgentRunDockerTest`.
