# Proposal

## Why

The agent sandbox (ADR 0097, parts 5, 6 and 9) gives Claude Code three built-in tools that touch only the run's own
files: `submit_result`, which checks the answer against the run's schema at once, so the agent can fix it in the same
run; `report_progress`; and `add_artifact`. They run inside the container as `cicada-sandbox mcp`, Claude Code's local
MCP server. Split from `sandbox-runner` (2026-12-12) to keep each change small.

## What Changes

- The command `cicada-sandbox mcp`: an MCP server over stdio with `submit_result` (checks its input against the run's
  output schema and writes `/out/result.json`), `report_progress` (an event the runner passes on) and `add_artifact`
  (a copy of a file from `/work` under `/out/artifacts`).
- The runner registers it in Claude Code's MCP config as `cicada`.

## Decided

In `design.md`: `report_progress` needs no channel, as Claude Code's stream holds the call; MCP by hand over
stdio; an artifact is a file from `/work` of at most 10 MiB, at most 100 a run.

## Out of scope

- MCP at the door and the host's tools: `sandbox-door-mcp`.

## Order

After `sandbox-runner`. Before `agent-spec`.

## Impact

Crates: cicada-sandbox.

The container contract of ADR 0097 (`/out/result.json`, `/out/artifacts`). The docs handoff names the tools.
