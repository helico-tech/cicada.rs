# Proposal

## Why

With the door running beside it (`sandbox-door-container`), the agent must reach the LLM through the door, with the
run token as its key, and never hold the real key (Factory's issues 0098 and 0099). Narrowed on 2026-12-12, in the
change loop: the network, the door's container and the usage are changes of their own.

## What Changes

- The run file tells the runner the door's URL and the run token; the runner waits for the door's `GET /ready`, then
  starts Claude Code with `ANTHROPIC_BASE_URL` at the door and the token as its key, and nothing of the real key.
- An E2E test of a Claude Code run through the door to a fake upstream: a refused endpoint, a token of another run.

## To decide

- How the Docker test reaches a fake upstream: the door takes plain `http` only to a loopback address, so a test CA
  the door trusts (a `caFile` in `door.json`, useful for a private gateway too) or a fake that listens with TLS.
- How long the runner waits for `GET /ready`, and how a run ends when the door never answers.

## Findings to take

From `sandbox-door`'s round 9 (Q1) and its build: the block keys and betas were checked against a fake upstream's
answers only; one recorded run against the real API with the owner's key (the owner's yes needed: it spends money)
checks the keys the API puts in its answers, before the catalog's lists are final.

## Order

After `sandbox-door-container`. Before `sandbox-door-usage`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e.

A field of the run file; the runner's start of Claude Code. The docs handoff carries the setup for the agents guide.
