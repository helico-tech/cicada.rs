## ADDED Requirements

### Requirement: Secret files reach a tmpfs at start

`ContainerSpec` SHALL have `secret_files`, false by default. `ContainerRuntime` SHALL have
`start_with_files(name, files)`, which starts the container `name` and gives it `files` before its command runs. Its
default implementation SHALL call `start` when `files` is empty and SHALL fail with `Unsupported` otherwise. For a
container made with `secret_files`, `start` SHALL act as `start_with_files` with no files.

#### Scenario: Files on a tmpfs

- **WHEN** a container is made with `secret_files` and a tmpfs at `/run/secrets`, and is started with the file
  `/run/secrets/key` of mode `0o400`
- **THEN** its command finds that file with those contents and that mode, owned by the container's user

#### Scenario: A runtime written before start_with_files

- **WHEN** a host's own runtime implements every required method, and `start_with_files` is called on it with one file
- **THEN** it compiles, and the call fails with `Unsupported`; with no files it starts the container

#### Scenario: Started without files

- **WHEN** a container made with `secret_files` is started with `start`
- **THEN** its command runs, with no secret files

### Requirement: A started container gets no secret files

`start_with_files` SHALL return `Ok` for a running, exited or failed container, give it no files and check none of
them, so a container runs at most once.

#### Scenario: Files for a running container

- **WHEN** `start_with_files` is called with a file outside every tmpfs for a container that already runs
- **THEN** it returns `Ok` and writes nothing

### Requirement: Secret files are checked before start

`start_with_files` SHALL fail with `InvalidSpec`, before the container starts, when the container was made without
`secret_files` and `files` is not empty, or when a file breaks a rule: the shared path rule; no control character
and no trailing space in its path; its folder is the target of a tmpfs of the container with no volume or bind mount
at or below that target; a mode of at most `0o777`; at most 16 files, each at most 64 KiB, with distinct paths.

#### Scenario: A file outside a tmpfs

- **WHEN** a container made with `secret_files` is started with the file `/etc/key`
- **THEN** it fails with `InvalidSpec` and the container stays `Created`

#### Scenario: Files without the flag

- **WHEN** a container made without `secret_files` is started with one file
- **THEN** it fails with `InvalidSpec` and the container stays `Created`

### Requirement: Secret file contents stay hidden

No `Debug` output, error message, log line or recorded call of a runtime SHALL contain the contents of a secret file.

#### Scenario: The fake's call log

- **WHEN** the fake is started with a file whose contents are `s3cret`
- **THEN** its recorded call names the path and length, and no output of it contains `s3cret`
