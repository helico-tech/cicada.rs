## ADDED Requirements

### Requirement: A container job owns its networks

The container actor SHALL ensure each network of its job's `networks` before it creates the container, and SHALL remove
each after `Remove` removed the container, leaving a network that another container still uses.

#### Scenario: The network before the container

- **WHEN** a job with one network creates its container on the fake runtime
- **THEN** the runtime saw `EnsureNetwork` of that network before `Create`

#### Scenario: The last container removes the network

- **WHEN** two containers share a network and the first is removed while the second runs, then the second
- **THEN** the network remains after the first removal and is gone after the second

#### Scenario: A runtime without isolated networks

- **WHEN** `ensure_network` answers `Unsupported`, `InvalidSpec` or `Conflict`
- **THEN** the container ends `notStarted` with the runtime's message, and no container is created

#### Scenario: Used-up address pools

- **WHEN** `ensure_network` fails because the runtime has no address pool left
- **THEN** the container ends `notStarted` at once with the runtime's message

## MODIFIED Requirements

### Requirement: A deadline and errors in a row end a container

A container past its deadline SHALL be stopped and end `timedOut`. The deadline SHALL be set at its start from
`ContainerJob::timeout` (by default the settings' timeout), capped at the largest instant, and not moved. A runtime
error SHALL count in a row and delay the next poll by a growing backoff up to the settings' maximum, never failing the
turn. At the maximum errors in a row, a container in the phase `New` or `Started` SHALL end `failed` with the kind
`runtimeErrors`; a removal of the container SHALL keep trying, and once it is gone a removal of its job's networks
SHALL count its errors from 0 and at the maximum SHALL log a warning naming the network and end `Removed`. A log read for the end that fails with `Unsupported` SHALL not count: the
end SHALL be recorded at once with `(no logs: …)` and the runtime's message. At the maximum errors in a row in the phase
`Collecting`, the pending end SHALL be recorded and delivered with its outcome and the error in `outputs`.

#### Scenario: The deadline passes

- **WHEN** a container with a timeout of 60 s still runs after 60 s of virtual time
- **THEN** the actor stops it and records the end `timedOut`

#### Scenario: A timeout per request

- **WHEN** the settings' timeout is 60 s and the job returns 10 s for one request and none for another
- **THEN** the first container ends `timedOut` after 10 s, and the second still runs after 120 s

#### Scenario: Too many errors in a row

- **WHEN** every `inspect` of a started container fails with `DaemonUnavailable` and `max_errors` is 3
- **THEN** the polls wait longer after each error, and the third error records the end `failed` with the kind
  `runtimeErrors` and the last error

#### Scenario: An ended container without logs

- **WHEN** a container ends and the runtime answers its log read with `Unsupported`
- **THEN** the end is recorded in that turn with the logs `(no logs: …)`, the errors in a row are not counted, and the
  log read is not retried

#### Scenario: Errors while outputs are collected

- **WHEN** an exited container's output copy fails with `DaemonUnavailable` for `max_errors` polls in a row
- **THEN** the end is delivered as `exited` with its code, and `outputs.error` holds the error

#### Scenario: A network removal that keeps failing

- **WHEN** the container is removed and `remove_network` of its job's network then fails on every try, with
  `max_errors` 3
- **THEN** the third failure logs a warning naming the network, and the actor ends `Removed`
