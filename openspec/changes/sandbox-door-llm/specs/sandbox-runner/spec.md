## ADDED Requirements

### Requirement: Claude Code talks to the LLM through the door

When the run file names a door, the runner SHALL wait for the door's `GET /ready` to answer `204` before it starts the
program, for at most 5 minutes, and SHALL start Claude Code with `ANTHROPIC_BASE_URL` at the door and
`ANTHROPIC_AUTH_TOKEN` set to the run token, and without `ANTHROPIC_API_KEY` or `CLAUDE_CODE_OAUTH_TOKEN`.

#### Scenario: The door becomes ready

- **WHEN** the run file names a door that answers `503`, then `204`
- **THEN** the runner starts Claude Code after the `204`, with the door's URL and the token, and no other key

#### Scenario: A door that never answers

- **WHEN** the door does not answer `204` within the time-out
- **THEN** the run ends `runnerFailed` with the cause on stderr, and the program never starts

#### Scenario: A bad door URL

- **WHEN** the run file's door URL is `https` or has a path
- **THEN** the run ends `badInput`

#### Scenario: No door

- **WHEN** the run file names no door
- **THEN** the runner starts the program as before
