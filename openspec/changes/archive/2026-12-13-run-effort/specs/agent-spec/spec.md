## ADDED Requirements

### Requirement: A Claude Code spec's effort

A `claudeCode` spec SHALL take an optional `effort`, one of `low`, `medium`, `high`, `xhigh` and `max`, and the run
SHALL give it to Claude Code; without it, Claude Code's own default.

#### Scenario: An effort

- **WHEN** a `claudeCode` spec names `effort` `high`
- **THEN** its run file's harness names `effort` `high`

#### Scenario: No effort

- **WHEN** a `claudeCode` spec names no `effort`
- **THEN** its run file's harness has no `effort`, as before

#### Scenario: A level Claude Code does not take

- **WHEN** a spec names `effort` `extreme`
- **THEN** the spec does not parse, naming the levels
