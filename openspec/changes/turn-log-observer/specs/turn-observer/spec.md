## ADDED Requirements

### Requirement: A ready observer logs every turn

`cicada::observer::TurnLog` SHALL log each turn under the target `cicada::turns`: `debug` at its start, for each
send and when it ended without a commit, `info` when it is done, retried or cancelled, `warn` when it failed. It SHALL run each
handler in the span `turn` with the actor and the message type, and SHALL never log a payload or a state.

#### Scenario: A done turn

- **WHEN** a node observed by `TurnLog` runs a turn that sends one message
- **THEN** a `debug` line says it started, a `debug` line names the send, an `info` line says it is done with `sent=1`,
  and no line holds the payload

#### Scenario: A failed turn and a lost turn

- **WHEN** a turn fails for good, and another observed turn is dropped without its commit
- **THEN** a `warn` line holds the error, and a `debug` line says the turn ended without a commit

#### Scenario: A retried and a cancelled turn

- **WHEN** a turn fails with a retry, and another turn is cancelled
- **THEN** an `info` line holds the error and the time of the retry, and an `info` line says the turn was cancelled

#### Scenario: The span

- **WHEN** a handler logs a line of its own
- **THEN** the line carries the span `turn` with the actor and the message type
