# Proposal

## Why

With the catalog's MCP servers (`sandbox-mcp-catalog`) and the door's endpoint (`sandbox-door-mcp`), a run uses them:
the node gives the door the servers, tools and credentials, and Claude Code is pointed at the door. Split on
2026-12-13 (see `sandbox-mcp-catalog`).

## What Changes

- The node writes the run's servers and tools into the door's config, and each server's credential as a secret file,
  read from the `SecretStore` by the run's `secret` step.
- The runner adds the server `door` (over HTTP, with the run token) to Claude Code's MCP config, beside `cicada`.
- E2E: a fake remote MCP server; a listed tool works, a tool outside the run's list is refused.

## Order

After `sandbox-door-mcp`. Before `sandbox-app-tools`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e.
