## ADDED Requirements

### Requirement: A client waits for an actor's state

`ActorClient::wait_state(r, every, until)` SHALL read the state of `r`, call `until` with it, and return `Some` of the
first value `until` gives, reading again every `every` until then. It SHALL return `None` when the actor does not exist
at a read. It SHALL ask again after `every` on a transport error that is not a request-building error and on `408`, `429`,
`502`, `503` or `504`, and SHALL return any other error at once. An `every` of zero SHALL be refused before any request.

#### Scenario: The state reaches the wanted value

- **WHEN** a caller waits for a counter to reach 2 and two sends raise it from 0
- **THEN** the call returns `Some` of the value its closure gave for the state with 2

#### Scenario: The actor does not exist

- **WHEN** a caller waits on an address with no actor, or the actor is deleted between two reads
- **THEN** the call returns `None`

#### Scenario: A node that does not answer for a while

- **WHEN** the server answers `503`, then the response of the next read breaks off, and then it gives the state
- **THEN** the call reads again after `every` each time and returns the closure's value

#### Scenario: Other errors end the wait

- **WHEN** the state does not decode as the type asked, the server answers `500`, or the base URL is not http or
  https
- **THEN** the call returns that error without reading again

#### Scenario: A zero interval

- **WHEN** a caller passes an `every` of zero
- **THEN** the call returns an `Invalid` error and sends no request
