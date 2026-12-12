## ADDED Requirements

### Requirement: A run's transcript over HTTP

With the feature `http`, `AgentRuns::transcript_router` SHALL serve `GET /agent-runs/{type}/{key}/transcript` as
Server-Sent Events: each event with its `seq` as `id`, from `from` or after `Last-Event-ID`, then `end` at the
transcript's end, or `error` when the reader fails.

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

- **WHEN** the reader's stream ends with an error
- **THEN** the client gets `error` with its message, and the response ends
