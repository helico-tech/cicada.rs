## ADDED Requirements

### Requirement: The runner points the agent at the door's proxy

With a door, the runner SHALL set `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and `http_proxy` to the door with the
run token for the agent program, and SHALL add the door's host to `NO_PROXY` and `no_proxy`, keeping an image's own
value; in every Claude Code run it SHALL turn off WebFetch's preflight.

#### Scenario: A run with a door

- **WHEN** the run file has a door
- **THEN** the program sees the four proxy variables with the token, and `NO_PROXY` with the door's host after the
  image's own value

#### Scenario: A run without a door

- **WHEN** the run file has no door
- **THEN** the program sees no proxy variable of the runner's

#### Scenario: WebFetch's preflight

- **WHEN** a Claude Code run starts, with a door or without
- **THEN** its `settings.json` sets `skipWebFetchPreflight`
