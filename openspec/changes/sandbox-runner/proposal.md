# Proposal

## Why

The agent sandbox (ADR 0097) needs one program inside the agent's container that prepares the run, runs the harness
and leaves its results in a fixed place, so any image with the agent program and this binary works.

## What Changes

- The binary `cicada-sandbox` with two commands: `run` and `mcp`.
- `run` reads `/in/run.json`; checks out a Git commit from a read-only mount into `/work` when the spec names one;
  writes the instructions and skills where the agent program reads them; for Claude Code, writes its settings (no
  permission prompts, `--setting-sources user`, the local MCP server `cicada`, non-essential traffic off); runs the
  harness; writes each event as one JSON line on stdout and every event whole to `/out/transcript.jsonl`; keeps the
  agent program's session file in `/out`; checks `/out/result.json` against the schema; exits.
- `mcp` is the local MCP server: `submit_result` (checks against the schema and writes `/out/result.json`),
  `report_progress` and `add_artifact`.
- A documented Dockerfile stage that builds the binary from the same tag.

## To decide

- The size cap of a stdout line, and how a cut payload is marked.
- Where Claude Code reads skills, and how a repository's `CLAUDE.md` comes in.
- When the spec asks for it: a Git bundle and a patch of the changes in `/work`, here or later.

## Out of scope

- The door and everything that reaches outside: `sandbox-door-llm`, `sandbox-door-egress`, `sandbox-door-mcp`.
- Inputs by reference: `agent-inputs`.

## Order

After `sandbox-events`. Before `agent-run`.

## Impact

Crates: cicada-sandbox.

The container contract of ADR 0097 (`/in`, `/work`, `/out`). The docs handoff carries the image stage for the guide.
