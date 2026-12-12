## ADDED Requirements

### Requirement: The runner points the agent at the door's proxy

With a door, the runner SHALL set `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and `http_proxy` to the door with the
run token for the agent program, and SHALL set `NO_PROXY` and `no_proxy` both to one list: the entries of an image's
own `NO_PROXY` and `no_proxy`, in that order, without duplicates or empty entries, then `localhost`, `127.0.0.1` and
`::1` when missing, then the door's host; in every Claude Code run it SHALL turn off WebFetch's preflight.

#### Scenario: A run with a door

- **WHEN** the run file has a door
- **THEN** the program sees the four proxy variables with the token, and `NO_PROXY` and `no_proxy` both the image's
  entries of the two merged, then the loopback names, then the door's host

#### Scenario: A run without a door

- **WHEN** the run file has no door
- **THEN** the program sees no proxy variable of the runner's

#### Scenario: WebFetch's preflight

- **WHEN** a Claude Code run starts, with a door or without
- **THEN** its `settings.json` sets `skipWebFetchPreflight`
