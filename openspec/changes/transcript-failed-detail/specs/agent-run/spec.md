## MODIFIED Requirements

### Requirement: A run's transcript over HTTP

`AgentRuns::transcript_router` SHALL serve `GET /agent-runs/{type}/{key}/transcript` as
Server-Sent Events: each event with its `seq` as `id`, from `from` or after `Last-Event-ID`, then `end` at the
transcript's end, or `failed` when the reader or the run's lookup fails. A `failed` event SHALL name only the kind of
failure, never the error's own text, and the route SHALL log the error with the run's type and address.

#### Scenario: A late viewer

- **WHEN** a client asks for an ended run's transcript from `seq` 1
- **THEN** it gets every event with its `seq` as `id`, then `end`, and the response ends

#### Scenario: Resuming

- **WHEN** a client connects again with `Last-Event-ID: 7`
- **THEN** the first event it gets is the one after `seq` 7

#### Scenario: A running run

- **WHEN** a client follows a running run's transcript and the agent writes an event
- **THEN** the event arrives on the open stream

#### Scenario: An absent run

- **WHEN** a client asks for a run that does not exist
- **THEN** the answer is 404

#### Scenario: A reader error

- **WHEN** the reader's stream ends with an error of the output store whose text names the store's bucket
- **THEN** the client gets `failed` with `{"message": "the output store failed; see the node's log"}`, the response
  ends, and the node's log holds the error's text with the run's type and address

#### Scenario: The lookup fails

- **WHEN** the store answers `Unavailable` while the route looks up the run
- **THEN** the answer is 200 with one `failed` event, `{"message": "the actors' store failed; see the node's log"}`,
  the response ends, and the node's log holds the error with the run's address

#### Scenario: Bad numbers

- **WHEN** `from` or `Last-Event-ID` is not a whole number
- **THEN** the answer is 400

#### Scenario: A key the run type refuses

- **WHEN** a client asks for the transcript of the key `.`, or of a key that does not decode such as `%FF`
- **THEN** the answer is 404 with the problem type `not-found`

#### Scenario: A client that goes away

- **WHEN** a client following a running run's transcript on its node closes the response
- **THEN** the reader is dropped and its follow place is free for another viewer

#### Scenario: An encoded key

- **WHEN** a run's key holds `/` and the client asks with it percent-encoded once
- **THEN** the route finds the run, as `/actors/{type}/{key}` would