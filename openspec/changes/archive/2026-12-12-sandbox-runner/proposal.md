# Proposal

## Why

The agent sandbox (ADR 0097) needs one program inside the agent's container that prepares the run, runs the harness
and leaves its results in a fixed place, so any image with the agent program and this binary works.

## What Changes

- The binary `cicada-sandbox` with its first command, `run` (`mcp` follows in `sandbox-mcp`).
- `run` reads `/in/run.json`; checks out a Git commit from a read-only mount into `/work` when the spec names one;
  writes the instructions and skills where the agent program reads them; for Claude Code, writes its settings (no
  permission prompts, `--setting-sources user`, non-essential traffic off); runs the
  harness; writes each event as one JSON line on stdout and every event whole to `/out/transcript.jsonl`; keeps the
  agent program's session file in `/out`; checks `/out/result.json` against the schema; exits.
- A documented Dockerfile stage that builds the binary from the same tag.

## Decided

In `design.md`: the line cap and the `cut` mark; Claude Code's own config folder for instructions and skills, and the
checkout's `CLAUDE.md`; split on 2026-12-12: the MCP server is `sandbox-mcp`, the Git bundle and patch
`sandbox-changes` (after `agent-run`).

## Out of scope

- The door and everything that reaches outside: `sandbox-door-llm`, `sandbox-door-egress`, `sandbox-door-mcp`.
- Inputs by reference: `agent-inputs`.
- The built-in MCP tools: `sandbox-mcp`. The changes in `/work` as a bundle and a patch: `sandbox-changes`.

## Order

After `worker-store-test-timing`. Before `sandbox-mcp`.

## Impact

Crates: cicada-sandbox.

The container contract of ADR 0097 (`/in`, `/work`, `/out`). The docs handoff carries the image stage for the guide.
