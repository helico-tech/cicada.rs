## MODIFIED Requirements

### Requirement: A separate sample definition runs without bootstrap

The sample package and image SHALL provide cicada-sample-executor using the shared actor catalog and App command
lifecycle without on_start hooks. The original sample SHALL keep its bootstrap, also as a worker over HTTP, where
its start hook SHALL also create `e2e.counter/started-<worker id>` and send it one step with that id when it hosts
`e2e.counter`; store nodes SHALL NOT. App's target/auth resolution, registration, type selection and shutdown rules
SHALL remain unchanged.

#### Scenario: HTTP execution without a database

- **GIVEN** a send-only authenticated server and an executor with an inaccessible ambient CICADA_STORE
- **WHEN** the executor runs worker with explicit --server, valid client token and selected sample types
- **THEN** it registers and executes those types over HTTP without opening the ambient store
- **AND** it creates no sample singleton or wildcard dead-letter watch and starts no HTTP listener
- **AND** committed actor state is readable from the server; the worker's EffectLog has no HTTP endpoint

#### Scenario: Bootstrap belongs to a host or caller

- **WHEN** the executor registers a workload needing pricing, payments or other sample singletons
- **THEN** registration alone does not create those actors or install watches
- **AND** a bootstrap host or API caller must explicitly supply them
- **AND** the original sample still creates its hosted singletons and dead-letter watch

#### Scenario: Existing command and error policy

- **WHEN** the executor is given an explicit store with --server, a wrong client token or invalid selected type
- **THEN** the existing App failure and exit-code rules apply
- **AND** API_TOKEN is not substituted for the worker's client token

#### Scenario: The original sample as a worker over HTTP

- **GIVEN** a server with a tokens file and the original sample as `worker --server` with a worker token, hosting
  `e2e.counter` and `cicada.dead-letters`, with an inaccessible ambient CICADA_STORE
- **WHEN** it starts
- **THEN** its start hook creates `cicada.dead-letters/_` and `e2e.counter/started-<worker id>`, sends the step, and
  watches `*` with the dead letters
- **AND** the counter has exactly one entry with `seq` 1, by any worker that hosts `e2e.counter`, and SIGTERM exits
  with code 0
- **AND** a restart with the same worker id sends the step as a duplicate

#### Scenario: No start counter on the store

- **WHEN** the original sample runs `serve` or a direct-store `worker`
- **THEN** its start hook creates no `e2e.counter/started-` actor

#### Scenario: The executor keeps the App command surface

- **WHEN** the executor runs help, version, an operator command, serve or a direct-store worker
- **THEN** the normal App command applies, with the executor's version name
- **AND** its serve and direct-store worker modes also omit bootstrap
- **AND** serve retains the same sample routes and API_TOKEN protection as the original sample
- **AND** cargo run without --bin still selects cicada-sample-service
