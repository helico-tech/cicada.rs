## ADDED Requirements

### Requirement: An object store keeps outputs under a prefix

Behind the feature `objects`, `ObjectOutputStore::new(store, prefix)` SHALL implement `OutputStore` on a host's
`Arc<dyn ObjectStore>` under the prefix, using only `PutMode::Create` and `PutMode::Overwrite`, and SHALL touch nothing
until a call. The crate SHALL re-export `object_store`. The store SHALL pass `check_output_store` on object_store's
`InMemory` and `LocalFileSystem`.

#### Scenario: The conformance check

- **WHEN** a host runs `check_output_store` against an `ObjectOutputStore` on `InMemory`, and on `LocalFileSystem` in
  an empty folder
- **THEN** the check passes on both

#### Scenario: Two stores on one object store

- **WHEN** two `ObjectOutputStore` values on one object store and prefix append to one container with the same
  `after` at once
- **THEN** one stores its page and the other fails with `Conflict`, and every line is stored once

### Requirement: A log page is one object created only if absent

`append_logs` SHALL store a page's lines, its cursor and the call's random id as one new object whose key follows from
the page before it, so writers after the same cursor write the same key. An object there with another call's id SHALL
give `Conflict`; one with this call's id SHALL count as stored. A `Conflict` SHALL store nothing. `log_end` and
`read_logs` SHALL find pages by listing, without reading pages outside the range.

#### Scenario: Racing writers on a shared store

- **WHEN** eight appends after one cursor run at once
- **THEN** one succeeds, seven fail with `Conflict`, and `log_end` gives that one's cursor and line count

#### Scenario: A retried write that landed

- **WHEN** the object store retries a page's `Create` after a 5xx, and the first try had stored the page
- **THEN** `append_logs` succeeds with the stored line count

#### Scenario: A cursor on a fresh container

- **WHEN** `append_logs` is called with `Some(after)` for a container with nothing stored
- **THEN** it fails with `Conflict` and writes no object

### Requirement: Remove switches to a fresh container in one write

The store SHALL keep a container's objects under a generation that one object names, and SHALL read only that
generation. `remove` SHALL delete that object first, then the objects of every other generation, so a crash or a
failed delete leaves a fresh container. A later write SHALL start a new generation. After its page is created,
`append_logs` SHALL read the generation again and run again when it changed, making at most 3 tries before
`Unavailable`.

#### Scenario: A crash during removal

- **WHEN** the generation object is deleted but the old pages and files are left
- **THEN** `log_end` gives no cursor and 0 lines, `files` is empty, and the next `remove` deletes the old objects

#### Scenario: An append during removal

- **WHEN** an append with a stale `after` reads the generation, a `remove` switches and partly deletes it, and the
  append then creates its page in the old generation
- **THEN** the append reads the generation again, runs again, and fails with `Conflict`
- **AND** the container reads as fresh

#### Scenario: A generation that keeps changing

- **WHEN** the generation changes after an append's page is created, in each of three tries
- **THEN** the third change fails the append with `Unavailable`

### Requirement: Object keys keep names and paths apart

The store SHALL use only lowercase ASCII keys without `#`: the container's safe name of `FolderOutputStore` and the
SHA-256 of a file's cleaned path. A file object SHALL hold its cleaned path and mode in a header line before the
contents, so no object attribute is needed, and `files` SHALL read a header of any length.

#### Scenario: Case on a case-insensitive file system

- **WHEN** a host puts `/out/A` and `/out/a` under the container `Job`, and `/out/a` under `job`, on
  `LocalFileSystem`
- **THEN** each read gives back its own contents

#### Scenario: A mode and a long path on the local file system

- **WHEN** a host puts a file with mode `0o600` and a path of 5000 bytes on `LocalFileSystem`
- **THEN** `files` and `read_file` give that path, mode `0o600` and the size of the contents

### Requirement: Object store errors map by cause

A refused `PutMode::Create` (`NotImplemented` or `NotSupported`) SHALL fail with `Other`, naming create-only writes.
A `Generic` error whose source chain holds an `io::Error` of a transient kind SHALL give `Unavailable`; every other
error, and any the store cannot tell, SHALL give `Other`.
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
