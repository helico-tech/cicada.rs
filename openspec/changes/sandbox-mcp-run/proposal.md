# Proposal

## Why

With the catalog's MCP servers (`sandbox-mcp-catalog`) and the door's endpoint (`sandbox-door-mcp`), a run uses them:
the node gives the door the servers, tools and credentials, and Claude Code is pointed at the door. Split on
2026-12-13 (see `sandbox-mcp-catalog`).

## What Changes

- The node writes the run's servers and tools into the door's config, and each server's credential as a secret file,
  read from the `SecretStore` by the run's `secret` step.
- The runner adds the server `door` (over HTTP, with the run token) to Claude Code's MCP config, beside `cicada`.
- The run's end reports the door's MCP usage (`DoorUsage.mcp`: calls and errors per tool), as `RunEnd.egress` does
  the egress (`sandbox-door-mcp`'s design review 1).
- A recording of the pinned Claude Code's MCP client against a local listener, with no key.
- E2E: the wiring, against a server at a `.invalid` host: the door lists no tool of it, a call of the listed tool is a
  tool error, a tool outside the run's list is refused. A working call is the door's own tests' (`sandbox-door-mcp`),
  as a fake server in Docker would need TLS the door trusts.

## Decided

In `design.md`, in the change loop (2026-12-13): the credentials read by the `secret` step and written as secret
files; `door` in Claude Code's MCP config for every run with a door, no run-file flag; the end's own `mcp`; the E2E
checks the wiring against a server that does not resolve, as a fake server would need a certificate the door trusts.

## Order

After `sandbox-door-mcp`. Before `sandbox-app-tools`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e.
