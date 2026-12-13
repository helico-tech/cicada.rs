## ADDED Requirements

### Requirement: The runner gives Claude Code its effort

When the run file's Claude Code harness names `effort`, the runner SHALL start Claude Code with `--effort` and that
level; without it, with no `--effort`.

#### Scenario: High effort

- **WHEN** a run file's harness is `{"kind": "claudeCode", "effort": "high"}`
- **THEN** Claude Code's arguments hold `--effort high`

#### Scenario: No effort

- **WHEN** a run file's harness names no `effort`
- **THEN** Claude Code's arguments hold no `--effort`
