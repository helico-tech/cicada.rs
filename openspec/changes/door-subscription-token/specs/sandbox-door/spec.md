## ADDED Requirements

### Requirement: The door sends a subscription's token

A door whose file names `keyKind` `oauthToken` SHALL send its secret upstream as `Authorization: Bearer` instead of
`x-api-key`, SHALL add `oauth-2025-04-20` to the request's `anthropic-beta`, whatever the run's betas, and SHALL
otherwise check, forward and count as with a key.

#### Scenario: A request with a token

- **WHEN** the agent sends a message request with the run token to a door with `keyKind` `oauthToken`
- **THEN** the upstream gets `Authorization: Bearer` with the secret, no `x-api-key`, and an `anthropic-beta` that
  holds `oauth-2025-04-20` and the run's betas

#### Scenario: A key as before

- **WHEN** the door's file names no `keyKind`
- **THEN** the upstream gets `x-api-key` with the secret and no `Authorization`
