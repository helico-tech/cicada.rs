## ADDED Requirements

### Requirement: A run uses its tools

A run with tools SHALL read each server's credential from the host's secret store before its pools and SHALL end
`notStarted` with the reason `door` when one is missing; it SHALL give its door the servers, their tools and each
credential as a secret file, never in its journal, and SHALL report in its end the calls and errors per tool.

#### Scenario: The door gets the servers

- **WHEN** a Claude Code run's spec asks for `github/create_issue` and the node's secret store holds GitHub's secret
- **THEN** the door's config names the server with that tool and its credential file, which holds the secret

#### Scenario: A missing credential

- **WHEN** the secret store does not hold a server's secret
- **THEN** the run ends `notStarted` with the reason `door`, naming the secret, before it takes a pool's permit

#### Scenario: The end reports the calls

- **WHEN** the door's usage counts two calls of `github/create_issue`, one a tool error
- **THEN** the run's end holds two calls and one error for that tool

#### Scenario: A server without a secret

- **WHEN** the run's server has no secret in the catalog
- **THEN** the door's config names it without a credential file, and the run reads no secret for it
