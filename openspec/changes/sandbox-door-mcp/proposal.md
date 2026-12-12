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

## To decide

- Whether the door keeps one session per remote server for the run, or opens one per call.
- How a remote server's notifications and long calls are bounded.
- How the door names `<server>/<tool>` in its one list, within the API's limit on tool names (Claude Code adds
  `mcp__door__`); `sandbox-mcp-catalog` keeps server names to 32 plain characters and tool names to 64.

## Order

After `sandbox-mcp-catalog`. Before `sandbox-mcp-run`.

## Impact

Crates: cicada-sandbox.
