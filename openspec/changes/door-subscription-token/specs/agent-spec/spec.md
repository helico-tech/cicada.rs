## ADDED Requirements

### Requirement: The LLM section's kind of secret

The catalog's LLM section SHALL take an optional `keyKind`, `apiKey` (the default) or `oauthToken`, carried to the run
in `Resolved.llm` and to the door's file, where it is written only when it is `oauthToken`.

#### Scenario: A subscription's token

- **WHEN** the catalog's LLM section names `keyKind` `oauthToken`
- **THEN** a Claude Code run's door's file names `keyKind` `oauthToken`

#### Scenario: No kind

- **WHEN** the catalog's LLM section names no `keyKind`
- **THEN** the door's file has no `keyKind`, as before

#### Scenario: Another kind

- **WHEN** the catalog's LLM section names `keyKind` `password`
- **THEN** making the catalog fails, naming the kinds
