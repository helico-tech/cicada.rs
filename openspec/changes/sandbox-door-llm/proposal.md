# Proposal

## Why

With the door running beside it (`sandbox-door-container`), the agent must reach the LLM through the door, with the
run token as its key, and never hold the real key (Factory's issues 0098 and 0099). Narrowed on 2026-12-12, in the
change loop: the network, the door's container and the usage are changes of their own.

## What Changes

- The run file tells the runner the door's URL and the run token; the runner waits for the door's `GET /ready`, then
  starts Claude Code with `ANTHROPIC_BASE_URL` at the door and the token as its key, and nothing of the real key.
- An E2E test of a Claude Code run through the door: a refused endpoint with the token, a token of another run.

## Decided

In `design.md`, in the change loop (2026-12-12): no fake upstream in Docker, the E2E proves the token and the door's
refusals instead; the runner waits up to 5 minutes for `/ready` and ends `runnerFailed` without it; Claude Code gets
the token as `ANTHROPIC_API_KEY`, with `ANTHROPIC_AUTH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN` removed. The recorded
run against the real API follows the landing, with the owner's yes (R1).

## Out of scope

A fake upstream in Docker and a `caFile`; the usage in the run's end (`sandbox-door-usage`); server tools
(`sandbox-door-egress`).

## Order

After `sandbox-door-container`. Before `sandbox-door-usage`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e.

A field of the run file; the runner's start of Claude Code. The docs handoff carries the setup for the agents guide.
