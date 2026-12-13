# Proposal

## Why

The door serves MCP over HTTP behind the run token, so the agent reaches remote MCP servers without their credentials
(ADR 0097, part 7). Split on 2026-12-13 (see `sandbox-mcp-catalog`): this change is the door's MCP endpoint for remote
servers.

## What Changes

- The door serves MCP over streamable HTTP at `/mcp` behind the run token: `initialize`, `tools/list` with only the
  run's tools, and `tools/call`, forwarded to the remote server with its credential from a secret file beside the
  door's config.
- `DoorFile` gains the run's servers and tools; answers are bounded in size and time.
- The LLM half keeps refusing `mcp_servers` in a request: Claude Code reaches the door's MCP endpoint directly.

## Decided

In `design.md`, in the change loop (2026-12-13): one MCP session per server for the run, opened on first use and once
more on `404`; JSON answers only, no `GET` stream; tools named `<server>__<tool>`, their definitions from the server;
4 MiB and 120 s per call; no redirects.

## Order

After `sandbox-mcp-catalog`. Before `sandbox-mcp-run`.

## Impact

Crates: cicada-sandbox.
