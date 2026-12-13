# 0107. A subscription token at the door

Date: 2026-12-13

## Status

Accepted (2026-12-13, `door-subscription-token`, 0.39.0). Amends [ADR 0097](0097-an-agent-sandbox.md)'s list of what the first version
leaves out: subscription tokens at the door.

## Context

ADR 0097 gave the door an API key or a gateway key only. Factory, a host moving its runs onto the agent run, runs on a
developer's Claude subscription on that developer's own machine, so it cannot use the agent run there. Claude Code
itself takes a subscription's OAuth token (`CLAUDE_CODE_OAUTH_TOKEN`) and then sends it as `Authorization: Bearer` with
an OAuth beta. A subscription is for its holder's own use, which the door cannot see; whether a use is allowed is
between the holder and Anthropic.

## Decision

The catalog's LLM section names the kind of its secret, `keyKind`: `apiKey` (the default, as today) or `oauthToken`.
With `oauthToken` the door sends the secret upstream as `Authorization: Bearer` with the OAuth beta instead of
`x-api-key`, and lets that beta through when a request names it, even when the section's `betas` do not list it;
everything else stays: the agent has only the run token, the secret never enters the agent's container, and the door
checks and counts as for a key. The guide documents it as opt-in, for a developer's own runs on their own machine, not
for a node that runs other people's specs.

## Consequences

- A budget on a subscription counts at the API's prices: a cap on use, not a bill.
- A token that expires or is revoked fails the run's requests as a bad key does (401 from upstream).
- Cicada does not tell a holder's own use from another's; the host's operator does.
