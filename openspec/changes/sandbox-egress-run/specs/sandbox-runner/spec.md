## ADDED Requirements

### Requirement: The runner points the agent at the door's proxy

With a door that has egress, the runner SHALL set `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and `http_proxy` to the
door with the run token for the agent program; with any door it SHALL add the door's host to `NO_PROXY` and
`no_proxy`, keeping an image's own value, and SHALL turn off Claude Code's WebFetch preflight.

#### Scenario: A run with egress

- **WHEN** the run file's door has `egress` true
- **THEN** the program sees the four proxy variables with the token, and `NO_PROXY` with the door's host

#### Scenario: A run without egress

- **WHEN** the run file's door has no `egress`
- **THEN** the program sees no proxy variable of the runner's, and `NO_PROXY` with the door's host
