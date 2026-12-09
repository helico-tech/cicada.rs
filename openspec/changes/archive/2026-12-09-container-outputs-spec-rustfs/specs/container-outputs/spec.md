## MODIFIED Requirements

### Requirement: Object store errors map by cause

A refused `PutMode::Create` (`NotImplemented` or `NotSupported`) SHALL fail with `Other`, naming create-only writes.
A `Generic` error whose source chain holds an `io::Error` of a transient kind, or, with `objects-aws` or
`objects-azure`, an `HttpError` of kind `Connect`, `Request`, `Timeout` or `Interrupted`, SHALL give `Unavailable`;
either suffices. Every other error, a 401 or 403 included, and any the store cannot tell, SHALL give `Other`.
Messages SHALL name the container, never a key or a host path.

#### Scenario: A store without create-only writes

- **WHEN** the object store refuses `PutMode::Create` with `NotImplemented`
- **THEN** `append_logs` fails with `Other`, naming create-only writes, and stores no page

#### Scenario: A transient error

- **WHEN** the object store fails with `Generic` over an `io::Error` of kind `TimedOut`
- **THEN** the call fails with `Unavailable`

#### Scenario: A permanent error

- **WHEN** the object store fails with `Generic` over an `io::Error` of kind `PermissionDenied`, as a file system
  without hard links does
- **THEN** the call fails with `Other`, not `Unavailable`

#### Scenario: No server at the endpoint

- **WHEN** an S3 or Azure store points at a local port where nothing listens, with no retries
- **THEN** `log_end` fails with `Unavailable`

#### Scenario: A decode error over a timeout

- **WHEN** the object store fails with `Generic` over an `HttpError` of kind `Decode` that holds an `io::Error` of
  kind `TimedOut`
- **THEN** the call fails with `Unavailable`

#### Scenario: A wrong secret

- **WHEN** an S3 store on RustFS, or an Azure store on Azurite, signs with a wrong secret and gets a 403
- **THEN** `log_end` fails with `Other`

### Requirement: A host can check that create-only writes are kept

`ObjectOutputStore::check_create_only` SHALL write one object under `<prefix>/probes/` with `PutMode::Create`, write
it again the same way, and delete it, also when the second write did not fail as it should, returning the first
error. It SHALL succeed only when the second write fails with `AlreadyExists`. A second write that succeeds, or a
refused `Create`, SHALL give `Other`, naming create-only writes. It SHALL touch no container's objects.

#### Scenario: A store that keeps create-only writes

- **WHEN** a host calls `check_create_only` on a store over `InMemory`, RustFS or Azurite
- **THEN** it succeeds and leaves no object under `<prefix>/probes/`

#### Scenario: A store that ignores the condition

- **WHEN** the object store answers `Ok` to both create-only writes of the same key
- **THEN** `check_create_only` fails with `Other`, naming create-only writes, and deletes the probe

#### Scenario: S3 with conditional writes disabled

- **WHEN** the host built the S3 store with `S3ConditionalPut::Disabled`
- **THEN** `check_create_only` and `append_logs` fail with `Other`, naming create-only writes

## REMOVED Requirements

### Requirement: The store passes the conformance check on MinIO and Azurite

**Reason**: The E2E suite runs RustFS instead of MinIO (`object-store-e2e-rustfs`).

**Migration**: The requirement below states the same on RustFS.

## ADDED Requirements

### Requirement: The store passes the conformance check on RustFS and Azurite

`ObjectOutputStore` SHALL pass `check_output_store` against RustFS and against Azurite, each started in Docker from an
image pinned by version, by the E2E suite. On each, eight stores with their own clients that append after one cursor
at once SHALL store one page, and `remove` SHALL leave a fresh container.

#### Scenario: Racing nodes on RustFS and Azurite

- **WHEN** eight stores, each with its own client, append after one cursor at once
- **THEN** one succeeds, seven fail with `Conflict`, and every line is stored once

#### Scenario: Remove on a cloud backend

- **WHEN** a host removes a container with pages and files on RustFS or Azurite
- **THEN** `log_end` gives no cursor and 0 lines, and `files` is empty
