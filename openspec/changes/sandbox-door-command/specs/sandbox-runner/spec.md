## MODIFIED Requirements

### Requirement: Claude Code talks to the LLM through the door

When the run file names a door, the runner SHALL wait for the door's `GET /ready` to answer `204` before it starts the
program, whatever the harness, for at most 5 minutes, and SHALL start Claude Code with `ANTHROPIC_BASE_URL` at the
door and `ANTHROPIC_API_KEY` set to the run token, and without `ANTHROPIC_AUTH_TOKEN` or `CLAUDE_CODE_OAUTH_TOKEN`.

#### Scenario: The door becomes ready

- **WHEN** the run file names a door that answers `503`, then `204`
- **THEN** the runner starts Claude Code after the `204`, with the door's URL and the token as its key, and no other
  key

#### Scenario: A door that never answers

- **WHEN** the door does not answer `204` within the time-out
- **THEN** the run ends `runnerFailed` with the cause on stderr, and the program never starts

#### Scenario: A stop while waiting

- **WHEN** the runner gets SIGTERM while it waits for the door
- **THEN** the run ends `stopped`, and the program never starts

#### Scenario: A command run with a door

- **WHEN** a `command` run's file names a door
- **THEN** the runner waits for the door, and starts the program without `ANTHROPIC_BASE_URL` or `ANTHROPIC_API_KEY`,
  with the proxy variables pointing at the door with the run token

#### Scenario: A bad door URL

- **WHEN** the run file's door URL is `https` or has a path
- **THEN** the run ends `badInput`

#### Scenario: No door

- **WHEN** the run file names no door
- **THEN** the runner starts the program as before
