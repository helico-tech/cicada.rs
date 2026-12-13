## MODIFIED Requirements

### Requirement: The door serves the LLM behind the run token with the real key

`cicada-sandbox door` SHALL forward only requests that carry the run token, with every credential header replaced by
the real secret from its key file, and SHALL never send the token upstream nor the secret in a response it makes. A
door file without `keyKind` SHALL send the secret as `x-api-key`; one with `keyKind` `oauthToken` SHALL send it as
`Authorization: Bearer`, with no `x-api-key`, and SHALL add `oauth-2025-04-20` to the betas the request sent, once
even when the request named it; it otherwise checks, forwards and counts as with a key. A door file without the LLM
part SHALL NOT name `keyKind`.

#### Scenario: The key is swapped

- **WHEN** a request with the run token as `x-api-key` reaches a door whose file names no `keyKind`
- **THEN** the upstream gets the real key as `x-api-key`, no `Authorization` and no token

#### Scenario: A subscription's token is swapped in

- **WHEN** a request with the run token as `x-api-key` and the beta `prompt-caching-scope-2026-01-05` reaches a door
  whose file names `keyKind` `oauthToken`
- **THEN** the upstream gets `Authorization: Bearer` with the secret, no `x-api-key`, no token, and an
  `anthropic-beta` holding `prompt-caching-scope-2026-01-05` and `oauth-2025-04-20` once

#### Scenario: Another token

- **WHEN** a request carries another token or none
- **THEN** the door answers 401 and sends nothing upstream

#### Scenario: A kind without the LLM part

- **WHEN** a door file without `upstream`, `keyFile`, `budget` and `prices` names `keyKind`
- **THEN** the door refuses the file at start, naming `keyKind`
