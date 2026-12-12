## ADDED Requirements

### Requirement: Hints after the served rows changed

`GET /projections/{name}/changes` SHALL stream `resync` first, then `changed` with a source's address only after that
source's rows in the version reads serve changed, and `resync` when a scan finds that the version reads serve or its
completeness changed, without `id` or replay. A stream SHALL end when the projection's runner or the node stops.

#### Scenario: A change after the write

- **WHEN** a source actor commits a new state and the node's runner of the served version replaces its rows
- **THEN** the stream sends `changed` with that address, and a read after it holds the new rows

#### Scenario: A deleted source

- **WHEN** a source actor is deleted, whether or not the runner's own version is the one reads serve
- **THEN** the stream sends `changed` with its address, and a read after it holds none of its rows

#### Scenario: A version that builds beside the served one

- **WHEN** the node's runner builds version 2 while version 1 is complete and served
- **THEN** its writes send no `changed`, and its completion sends `resync`

#### Scenario: A stale result

- **WHEN** the runner's write answers `Stale`
- **THEN** the stream sends nothing for it, and sends `changed` after the newer state's write

#### Scenario: A first build

- **WHEN** no version is complete and the node's runner replaces a source's rows
- **THEN** the stream sends `changed` with that address

#### Scenario: Another node completes the version

- **WHEN** another node completes the version this node's runner builds
- **THEN** the stream sends `resync` at the start of this node's next scan

#### Scenario: Another version becomes the served one

- **WHEN** no version was complete, and another node completes a lower version during this node's first build
- **THEN** the stream sends `resync` after this node's next scan, and sends no `changed` for this node's writes after
  it

#### Scenario: Another node writes a failing actor

- **WHEN** this node's `rows` fails for actor X while another node writes X's current rows into the served version,
  and this node's next full scan no longer finds X behind
- **THEN** the stream sends `changed` with X's address

#### Scenario: An operator removes the projection

- **WHEN** an operator removes the projection while a client follows the stream
- **THEN** the stream sends `resync` at the start of this node's next scan

#### Scenario: A name the node does not declare

- **WHEN** a client asks for the changes of a projection the node does not declare
- **THEN** the answer is 404 with the problem type `no-such-projection` before any stream, and the client answers
  `None`

#### Scenario: A store error

- **WHEN** a store error ends a scan and the scan after it finds nothing behind
- **THEN** the stream sends `resync`

#### Scenario: A newer version takes over

- **WHEN** a newer version completes and this node's runner stops
- **THEN** the stream sends `resync` and ends

#### Scenario: No runner

- **WHEN** a client asks for the stream while the node is not started or its runner has stopped
- **THEN** the answer is 200 and the stream ends at once without an event

#### Scenario: Hints in a test

- **WHEN** a test follows a projection's changes and `run_until_idle` replaces a source's rows
- **THEN** the stream sends `changed` with that address

#### Scenario: The node stops

- **WHEN** the node stops while a client follows the stream
- **THEN** the stream ends
