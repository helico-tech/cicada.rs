## ADDED Requirements

### Requirement: Start-up code reaches the actors through one API

The core SHALL offer an object-safe trait `ActorApi` with `node_id`, `hosted_types`, create, send, watch and
`store_node`, which `ActorSystem` implements. An existing actor and a repeated send id SHALL be success; every
refusal SHALL be an `ActorApiError`. Typed create and send SHALL work on `dyn ActorApi`.

#### Scenario: Create twice

- **WHEN** start-up code creates an actor through the trait, and then creates it again
- **THEN** the first call answers that it created the actor and the second that it existed

#### Scenario: A send repeated with its id

- **WHEN** start-up code sends a message through the trait, and then sends it again with the same id
- **THEN** both succeed, and the second receipt says it is a duplicate

#### Scenario: A refusal is an error

- **WHEN** start-up code sends to an actor that does not exist, of a registered type
- **THEN** the call fails with `NoSuchInstance`, and a message of a type the actor does not take fails with `Invalid`

#### Scenario: Store-only work

- **WHEN** start-up code asks the trait of a node on the store for `store_node()`
- **THEN** it gets that node, with the same node id and hosted types as the trait reports

### Requirement: A refusal says what failed

An `ActorApiError` SHALL have one kind, by what failed and the same in every implementation: `NoSuchType`, the type is
not registered; `NoSuchInstance`, the target instance does not exist; `Invalid`, the request is malformed or refused
by a check; `Unavailable`, a temporary failure a retry can fix; `Fatal`, a failure a retry cannot fix that is not the
caller's input.

#### Scenario: An unregistered type

- **WHEN** start-up code creates an actor of a type no node registered
- **THEN** the call fails with `NoSuchType`

#### Scenario: An unreachable store

- **WHEN** start-up code creates an actor through a node whose store is closed
- **THEN** the call fails with `Unavailable`

#### Scenario: A corrupt row

- **WHEN** start-up code creates an actor that exists with stored state that cannot be read
- **THEN** the call fails with `Fatal`

## MODIFIED Requirements

### Requirement: The host can work after the start

`App::on_start` SHALL run the host's function once after the node started, with the node as an
`Arc<dyn ActorApi>`, in `serve` before it listens and in direct-store `worker`. An error SHALL stop the node and fail
the command. HTTP mode with any on_start hook SHALL fail as a usage error before reading config or performing
network/store access, rather than silently skipping hooks.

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
`on_start` function has finished, in `serve` before it listens and in `worker`. An `App` with a task SHALL refuse to
run a worker over HTTP, and two tasks with one name SHALL refuse the command, both with exit code 2.

#### Scenario: A worker over HTTP

- **WHEN** an `App` with a task runs `worker --server <url>`
- **THEN** it exits with code 2 before it reads the config file or sends a request

#### Scenario: After on_start

- **WHEN** an `App` has an `on_start` function that creates an actor and a task that reads it
- **THEN** the task starts after `on_start` has finished and finds the actor, and `serve` listens after the task
  started

#### Scenario: Store-only work in a task

- **WHEN** a task in `serve` takes `store_node()` of its argument
- **THEN** it gets the node, and can make calls that are not on the trait
