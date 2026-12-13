# Proposal

## Why

The door sends the real key upstream as `x-api-key`, and the runner removes `CLAUDE_CODE_OAUTH_TOKEN`; ADR 0097 left
subscription tokens out of the first version ("an API key or a gateway key only"). Factory's local setup runs on a
developer's Claude subscription (its gap 2, asked on 2026-12-13), so its runs cannot move onto the agent run there.

## What Changes

- An LLM credential kind for a subscription's OAuth token, from the host's `SecretStore` as the key is: the door sends
  it upstream as `Authorization: Bearer` with the header the API needs for it, and it never enters the container.

## To decide

- Whether Cicada offers it at all (the owner): a subscription is for one person's own use, which the door cannot see; a
  node that runs others' specs on one person's token is not what it is for. If yes, how the guide says so.
- The headers the API needs with such a token, checked by a recorded run as `sandbox-real-run` did for the key.
- What the budget means: the door still counts at API prices, a usage cap rather than a bill.
- An ADR amending ADR 0097's list of what is left out.

## Order

After `run-effort`.

## Impact

Crates: cicada-agents, cicada-sandbox.
