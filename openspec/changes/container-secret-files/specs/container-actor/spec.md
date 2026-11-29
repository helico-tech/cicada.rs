## ADDED Requirements

### Requirement: Secret files are given at start

`Inputs` SHALL have `secret_files`, built at each create with the other inputs and never stored. When it is not empty,
the create step SHALL set `secret_files` on the job's spec and start the container with `start_with_files`; otherwise
it SHALL call `start`. A `Created` container met by a later poll SHALL be started the same way, with its inputs
built again. An `InvalidSpec` or `Unsupported` from `start_with_files` SHALL end the container as refused.

#### Scenario: Secret files at start

- **WHEN** a job gives the secret file `/run/secrets/key`, and the actor is started
- **THEN** the runtime gets `inspect`, `create` with `secret_files` set, and `start_with_files` with that file, and the
  stored state holds no part of it

#### Scenario: A secret file the runtime refuses

- **WHEN** a job gives a secret file outside every tmpfs of its spec
- **THEN** the container ends as refused, with the runtime's reason

#### Scenario: A runtime without start_with_files

- **WHEN** a job gives a secret file, and the runtime keeps the default `start_with_files`
- **THEN** the container ends as refused at once, without retries
