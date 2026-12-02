## REMOVED Requirements

### Requirement: An early end of a task stops the node

**Reason**: Its scenario "The server fails after the tasks started" has no test that can reach it: its only test was
the failed write of `Listening on`, which no longer stops `serve`, and axum 0.8's `serve(..).with_graceful_shutdown(..)`
never errors. The requirement returns, with the same text and its two other scenarios, as "A task that ends early stops
the node".

**Migration**: None for users: an early end of a task still stops the node and fails the command with exit code 1.

## ADDED Requirements

### Requirement: A task that ends early stops the node

A task that ends, fails or panics before a stop SHALL stop the node in good order and fail the command with exit code
1 and an error that names the task. Every path that ends the command after the tasks started SHALL stop them before
the store closes.

#### Scenario: A task panics

- **WHEN** a `serve` node runs two tasks and one panics
- **THEN** the other task sees `Stopping`, the node stops, and the command fails with exit code 1 and an error naming
  the task that panicked

#### Scenario: A task returns early

- **WHEN** a task returns `Ok` while the node runs
- **THEN** the node stops, and the command fails with exit code 1 and an error saying the task ended before the stop

### Requirement: A closed output does not stop `serve`

When `serve` cannot write or flush `Listening on http://<address>`, it SHALL log a warning and go on serving. The
command SHALL still end with exit code 0 on a stop.

#### Scenario: The output fails

- **WHEN** `serve` runs with an output whose writes fail and a task
- **THEN** `GET /ready` answers `200`, the task has not seen `Stopping`, and the stop ends the command with `Ok`

#### Scenario: The binary's stdout is closed

- **WHEN** the sample binary runs `serve` with its stdout closed before the first line, and gets SIGTERM after
  `GET /ready` answered `200`
- **THEN** it ends with exit code 0
