## MODIFIED Requirements

### Requirement: The door starts and stops cleanly

The door SHALL answer `GET /ready` only once it listens with its config read, and its key when the config has the
LLM part, SHALL exit 2 before listening on
bad input, and SHALL stop on SIGTERM after the requests under way.

#### Scenario: Ready

- **WHEN** the door has read its config, and its key when the config has the LLM part
- **THEN** `GET /ready` answers 204 without a token

#### Scenario: A bad config

- **WHEN** `door.json` has an unknown field, only part of `upstream`, `keyFile`, `budget` and `prices`, `betas` or
  `serverTools` without them, no model in `prices`, a price without `contextTokens`, or an empty token
- **THEN** the door exits 2 with the cause on stderr and never listens

#### Scenario: SIGTERM

- **WHEN** the door gets SIGTERM with one response under way
- **THEN** it stops accepting, waits up to 5 seconds and exits 0

### Requirement: The door writes its usage

The door SHALL write `/out/usage.json` before it is ready, after each counted answer and refusal, and at SIGTERM,
and SHALL start no request after SIGTERM.

#### Scenario: An output folder that cannot be written

- **WHEN** `/out` cannot be written
- **THEN** the door exits 2 before `GET /ready` answers

#### Scenario: SIGTERM

- **WHEN** the door gets SIGTERM with one response under way
- **THEN** it stops accepting, waits up to 5 seconds, writes the usage file and exits 0

#### Scenario: A later write that fails

- **WHEN** a write of the usage file fails after the door is ready
- **THEN** the door logs it on stderr, goes on serving, and the next write puts the whole usage in the file

#### Scenario: A request that waits at SIGTERM

- **WHEN** a request waits for a place when the door gets SIGTERM
- **THEN** it answers 503 and is never sent upstream

#### Scenario: SIGTERM with an answer that does not end

- **WHEN** an answer is still under way 5 seconds after SIGTERM
- **THEN** the usage file counts it as a cut, and the door exits 0

#### Scenario: A final write that fails

- **WHEN** the usage file cannot be written at SIGTERM
- **THEN** the door exits 1

#### Scenario: A bad budget

- **WHEN** `door.json` has the other LLM fields and no `budget`, or a `budget` of 0 or below
- **THEN** the door exits 2 with the cause on stderr and never listens

## ADDED Requirements

### Requirement: A door without the LLM

A door whose file has no LLM part SHALL serve `/ready` and its proxy, SHALL answer the LLM endpoints with 404, SHALL
read no key and SHALL write a usage with no request and cost 0; a file with only part of the LLM fields SHALL refuse to
start, naming the missing field.

#### Scenario: Only the proxy

- **WHEN** a door's file has hosts and no `upstream`, `keyFile`, `budget` or `prices`
- **THEN** it tunnels to an allowed host, answers `POST /v1/messages` with 404, and its `usage.json` counts the tunnel
  and no request

#### Scenario: Part of the LLM

- **WHEN** a door's file has `upstream` and no `keyFile`
- **THEN** the door does not start, naming `keyFile`
