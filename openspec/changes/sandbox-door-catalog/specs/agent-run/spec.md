## ADDED Requirements

### Requirement: A Claude Code run needs a good LLM

A run SHALL, in its `check` step and whatever the policy, refuse a `claudeCode` spec when the policy's answer has no
LLM section, and SHALL check the section it has with the door's own check, refusing a bad one.

#### Scenario: No LLM section

- **WHEN** a `claudeCode` spec is run under a catalog without `llm`
- **THEN** the run answers `refused` with the rule `llm.missing`, and no container is created

#### Scenario: A host policy's bad section

- **WHEN** a host's own policy answers with an LLM section whose model has no price
- **THEN** the run answers `refused` with the rule `llm.invalid` and the cause, and no container is created

### Requirement: Secrets come from a secret store

A host SHALL give `AgentRuns` a secret store that answers a secret by its name, without blocking for long; the
folder store SHALL read the file of that name in its folder, answer none for a missing file, refuse a name outside
`[A-Za-z0-9._-]` or `.` and `..`, and a secret SHALL never print its bytes.

#### Scenario: A missing secret file

- **WHEN** the folder store is asked for a name with no file in its folder
- **THEN** it answers none

#### Scenario: A bad name

- **WHEN** the folder store is asked for `../key`
- **THEN** it answers an error, and reads no file

#### Scenario: A secret in a log

- **WHEN** a secret is formatted with `Debug`
- **THEN** the text is `Secret(..)`
