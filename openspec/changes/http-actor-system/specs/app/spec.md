## ADDED Requirements

### Requirement: A worker over HTTP runs the start hooks and tasks

`worker --server` SHALL run each `on_start` function, in order, with an `HttpActorApi` of its client and worker,
after the worker started, then the tasks with it and their `Stopping`. A hook error SHALL stop the worker and exit 1;
a stop during a hook SHALL exit 0. At a stop the worker and the tasks SHALL stop together within the grace period. A
task that ends early, or a worker that stops by itself during a hook or the tasks, SHALL stop the rest and exit 1.

#### Scenario: A hook that creates, sends and watches

- **WHEN** an `App` whose `on_start` creates an actor of a hosted type, sends it a message and sets a watch runs
  `worker --server` with a worker token
- **THEN** the hook runs after the worker registered its contracts, the actor exists, the message is handled and the
  watch is stored

#### Scenario: A task over HTTP

- **WHEN** an `App` with a task runs `worker --server` and gets SIGTERM
- **THEN** the task started after every `on_start` function, gets its `Stopping`, and the command exits with code 0

#### Scenario: A hook that fails

- **WHEN** an `on_start` function returns an error in `worker --server`
- **THEN** the worker is stopped and the command exits with code 1 and that error

#### Scenario: The worker stops by itself during a hook

- **WHEN** the server refuses the worker's leases with `403` while an `on_start` function waits
- **THEN** the hook is dropped and the command exits with code 1 and the worker's error

#### Scenario: The worker stops by itself during the tasks

- **WHEN** the server refuses the worker's leases with `403` while a task runs
- **THEN** the task gets its `Stopping` and the grace period, and the command exits with code 1

#### Scenario: Store-only work over HTTP

- **WHEN** a hook in `worker --server` asks its argument for `store_node()`
- **THEN** it gets `None`

### Requirement: HTTP workers take local execution settings and leave leases to the server

HTTP mode SHALL map node id, concurrency, poll interval, max turn and shutdown grace to WorkerConfig with flag over
environment over host over default precedence. Host shutdown_cancel_timeout SHALL be retained. Types and observers
SHALL reach the Worker. Store configuration and lease policy SHALL remain server-owned.

#### Scenario: Applicable settings

- **WHEN** --concurrency overrides CICADA_CONCURRENCY and the host's NodeConfig value
- **THEN** the Worker uses the flag's value, with equivalent precedence for id/poll/max-turn/grace
- **AND** the selected --types/CICADA_TYPES and every App observer are used
- **AND** --types none remains a usage error and node_command recognizes an HTTP worker invocation

#### Scenario: Explicit server settings

- **WHEN** HTTP mode includes --store-schema, --store-pool-size, --retention, --lease-ttl,
  --heartbeat-interval or --max-lost-claims
- **THEN** it fails with exit 2 naming the offending server-owned setting
- **AND** it does not silently accept a flag the remote worker cannot honor

#### Scenario: Ignored settings cannot break HTTP execution

- **WHEN** the corresponding environment variables contain malformed values, or host NodeConfig has invalid unused
  lease/heartbeat/sweep/claim-limit fields, or CICADA_LISTEN is invalid
- **THEN** HTTP mode does not read/validate those values
- **AND** applicable WorkerConfig validation still applies, with parse failures as exit 2 and start failures as exit 1

#### Scenario: No database dependency

- **WHEN** an HTTP worker has an invalid PostgreSQL address in CICADA_STORE, or a SQLite path that does not exist
- **THEN** it completes work through HTTP without opening that database or creating that file
- **AND** the HTTP execution path compiles without sqlite/postgres features of cicada-app

#### Scenario: Startup hooks run over HTTP

- **WHEN** the App has an on_start hook or a task and HTTP worker mode is selected
- **THEN** the command is not refused and runs them through an `HttpActorApi`
- **AND** App::http remains serve-only and does not create a listener for either worker mode

## MODIFIED Requirements

### Requirement: The host can work after the start

`App::on_start` SHALL run the host's function once after the node started, with the node as an
`Arc<dyn ActorApi>`, in `serve` before it listens, in direct-store `worker`, and in `worker --server` after the worker
started. An error SHALL stop the node or worker and fail the command.

#### Scenario: An actor that must exist

- **WHEN** the host creates the actor `dead-letters/_` in `on_start`
- **THEN** the actor exists when the first request is served

#### Scenario: In a worker

- **WHEN** a binary with an `on_start` function runs a direct-store `worker`
- **THEN** the function runs once, after the node started

#### Scenario: The function fails

- **WHEN** the function returns an error
- **THEN** the command fails with that error, the node is stopped and nothing listens

### Requirement: A host's background task starts with its node

`App::task(name, f)` SHALL start `f` with the node as an `Arc<dyn ActorApi>` and a `Stopping` signal after every
`on_start` function has finished, in `serve` before it listens, in direct-store `worker` and in `worker --server`. Two
tasks with one name SHALL refuse the command with exit code 2.

#### Scenario: A worker over HTTP

- **WHEN** an `App` with a task runs `worker --server <url>`
- **THEN** the task starts after the worker started and every `on_start` function has finished, with an
  `HttpActorApi` whose `store_node()` is `None`

#### Scenario: After on_start

- **WHEN** an `App` has an `on_start` function that creates an actor and a task that reads it
- **THEN** the task starts after `on_start` has finished and finds the actor, and `serve` listens after the task
  started

#### Scenario: Store-only work in a task

- **WHEN** a task in `serve` takes `store_node()` of its argument
- **THEN** it gets the node, and can make calls that are not on the trait

### Requirement: The App worker client preserves authentication and disables redirects

The internal worker-client constructor SHALL use existing context headers and sensitive bearer authentication,
disable redirects and add no retry of its own: the actor API adds none, and sends keep ActorClient's same-id retry
of three attempts. Its 30s total HTTP timeout SHALL coexist with ActorClient's 10s turn timeout. Existing operator
clients SHALL retain their behavior.

#### Scenario: Redirect refusal

- **WHEN** the server answers a lease call with 307
- **THEN** the client does not follow it or resend the POST, and Worker's Fatal handling stops the command with exit 1

#### Scenario: Credentials and diagnostics

- **WHEN** the host layer requires the resolved bearer token or context header
- **THEN** the worker sends it to type registration/listing and lease routes, and to the create, send and watch
  routes its start hooks and tasks call
- **AND** documented permissions include GET /types/{name}, used to obtain an existing contract after a conflict
- **AND** Target/settings Debug omits token/header values and hides URL passwords
- **AND** new App diagnostics do not intentionally print raw credentials or request headers

#### Scenario: Documentation and generated CLI

- **WHEN** CLI reference and examples are checked
- **THEN** docs/reference/cli.md matches the new worker help and a compiled app-guide example shows HTTP execution
- **AND** the guide states mode precedence, ignored/refused settings, how start hooks and tasks run, auth route
  coverage, timeouts and stop/error behavior

## REMOVED Requirements

### Requirement: HTTP workers use local execution settings and server lease policy

**Reason**: Its scenario "Startup hooks require an ActorSystem" refuses hooks over HTTP, which ADR 0088 ends; the
requirement returns, without that refusal, as "HTTP workers take local execution settings and leave leases to the
server".

**Migration**: None for users: the settings rules are unchanged, and an `App` with hooks or tasks that was refused
now runs.
