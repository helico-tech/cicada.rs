## ADDED Requirements

### Requirement: Hints after the served rows changed

`GET /projections/{name}/changes` SHALL stream `resync` first, then `changed` with a source's address only after that
source's rows in the version reads serve were replaced or removed with it, and `resync` after a completion or a
resync of the actor feed, without `id` or replay. A stream SHALL end when the projection's runner or the node stops.

#### Scenario: A change after the write

- **WHEN** a source actor commits a new state and the node's runner of the served version replaces its rows
- **THEN** the stream sends `changed` with that address, and a read after it holds the new rows

#### Scenario: A deleted source

- **WHEN** a source actor is deleted
- **THEN** the stream sends `changed` with its address, and a read after it holds none of its rows

#### Scenario: A version that builds beside the served one

- **WHEN** the node's runner builds version 2 while version 1 is complete and served
- **THEN** its writes send no `changed`, and its completion sends `resync`

#### Scenario: A stale result

- **WHEN** the runner's write answers `Stale`
- **THEN** the stream sends nothing for it, and sends `changed` after the newer state's write

#### Scenario: No runner

- **WHEN** a client asks for the stream while the node is not started or its runner has stopped
- **THEN** the answer is 200 and the stream ends at once

#### Scenario: The node stops

- **WHEN** the node stops while a client follows the stream
- **THEN** the stream ends
