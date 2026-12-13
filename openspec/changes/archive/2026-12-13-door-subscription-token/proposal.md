# Proposal

## Why

The door sends the real key upstream as `x-api-key`, and the runner removes `CLAUDE_CODE_OAUTH_TOKEN`; ADR 0097 left
subscription tokens out of the first version ("an API key or a gateway key only"). Factory's local setup runs on a
developer's Claude subscription (its gap 2, asked on 2026-12-13; the owner's yes, F2, the same day), so its runs cannot
move onto the agent run there.

## What Changes

- An LLM credential kind for a subscription's OAuth token, from the host's `SecretStore` as the key is: the door sends
  it upstream as `Authorization: Bearer` with the header the API needs for it, and it never enters the container.

## Decided

- Offered, opt-in, for a developer's own runs (the owner, F2); a kind of secret, the door's headers, the check against
  the API and the version: design, decisions 1 to 6; ADR 0107.

## Order

After `run-effort`.

## Impact

Crates: cicada-agents, cicada-sandbox.
