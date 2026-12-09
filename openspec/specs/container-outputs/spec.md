# container-outputs Specification

## Purpose
A host keeps a container's log and output files outside the container, in an `OutputStore` it provides, so they
survive the container's removal and can be served to users; `cicada-containers` defines the store's rules and checks a
host's implementation against them.

## Requirements

### Requirement: A host provides a store for container outputs

`cicada-containers` SHALL define `OutputStore`, an async trait keyed by container name, through which a container's
log lines, its log cursor and its output files are stored, read back and removed, and SHALL provide an in-memory
implementation and a conformance check of the trait behind the feature `testing`.

#### Scenario: A host's own store

- **WHEN** a host runs `check_output_store` against its own implementation
- **THEN** the check passes for a store that keeps the rules, and panics naming the rule for one that does not

### Requirement: Log lines and their cursor are stored in one guarded write

`append_logs(container, after, page)` SHALL store the page's lines and its cursor together or not at all, and only
when the stored cursor equals `after`; otherwise it SHALL fail with `Conflict` and store nothing.

#### Scenario: A crash after a write

- **WHEN** an archiver appends a page, crashes before it records that, reads the stored cursor and appends from there
- **THEN** every line is stored once

#### Scenario: A stale writer

- **WHEN** `append_logs` is called with an `after` that is not the stored cursor
- **THEN** it fails with `Conflict` and the stored lines and cursor are unchanged

### Requirement: Stored lines are read back by line number

`read_logs(container, from, limit)` SHALL return up to `limit` stored lines from line number `from`, in stored order,
each with its number, and none past the end.

#### Scenario: Paging for an HTTP route

- **WHEN** a container has 25 stored lines and a host reads from 0, 10 and 20 with a limit of 10
- **THEN** it gets lines 0 to 9, 10 to 19 and 20 to 24, each once

### Requirement: A store refuses names and paths outside the rules

Every `OutputStore` method SHALL fail with `Invalid` for a container name outside the container actor's name rule or
over 200 characters, and for a file path that is relative, has a `..` part, is `/` or holds a control character (NUL
included) in a part, before it touches anything, and SHALL treat paths that
differ only in empty and `.` parts as one file.

#### Scenario: A path from a user

- **WHEN** a host's route asks `read_file` for the path `/out/../../etc/passwd`
- **THEN** it fails with `Invalid` and reads nothing

#### Scenario: A NUL in a path

- **WHEN** a host asks `read_file` for a path with a NUL in it
- **THEN** it fails with `Invalid`

### Requirement: Files are stored, listed, read and removed per container

`put_file` SHALL store a file under its container, replacing one at the same path; `files` SHALL list the stored files
with their sizes and modes in path order; `read_file` SHALL give a stored file or none; `remove` SHALL delete a
container's lines, cursor and files, and SHALL succeed when nothing is stored. `log_end` SHALL give the stored cursor
and the number of stored lines.

#### Scenario: A file replaced and removed

- **WHEN** a host puts `/out/a.txt` twice with other contents, lists the files, then removes the container
- **THEN** the list holds one `/out/a.txt` with the second contents, and afterwards `files` is empty and `log_end`
  gives no cursor and 0 lines

### Requirement: A log archiver keeps every container's log in the store

`LogArchiver::run` SHALL, at each interval until stopped, follow the log of every existing container that carries the
job's prefix label and append each page to the `OutputStore` with its cursor, so that every line is stored once and in
order, across restarts and with several archivers on one store, except lines written after its last read by a
container removed before the next round. An ended container SHALL be drained once and then skipped.

#### Scenario: A running container

- **WHEN** a container writes lines over several intervals while the archiver runs
- **THEN** the store holds every line once, in order, and its cursor is the last page's

#### Scenario: A restart

- **WHEN** an archiver stops after storing part of a log and a new one starts on the same store
- **THEN** the new one stores only the lines after the stored cursor

#### Scenario: Two archivers

- **WHEN** two archivers on one store follow the same container
- **THEN** every line is stored once

### Requirement: A slow log holds up only itself

A round SHALL not wait for its reads, and a container SHALL not be read twice at once.

#### Scenario: A slow log

- **WHEN** one container's log read hangs while other containers write lines
- **THEN** the others' lines arrive each round, and the hanging container is not read again until its read ends

#### Scenario: A container removed between rounds

- **WHEN** a container writes lines, ends and is removed between two rounds
- **THEN** the lines up to the archiver's last read are stored, and later lines are not

### Requirement: The archiver keeps going through errors

The archiver SHALL mark a container whose log is `Unsupported` as drained, drop a container that is gone, retry every
other error kind and a failed `list` in later rounds with a growing wait after 5 failures in a row, and SHALL not end
`run` for any error.

#### Scenario: A daemon that comes back

- **WHEN** `logs_since` fails with `DaemonUnavailable` for two rounds and then answers
- **THEN** the lines arrive in the store after the third round

#### Scenario: A log that can never be read

- **WHEN** `logs_since` fails with `Unsupported` for a container
- **THEN** the container is marked drained and not read again

#### Scenario: A failed list

- **WHEN** `list` fails with `DaemonUnavailable` for a round
- **THEN** the archiver goes on, and the next round lists again

### Requirement: Containers without their actor are reported

`OrphanWatch::run` SHALL, at each interval until stopped, list the containers with the job's prefix label, and SHALL
call `on_orphan` once for each container whose container actor was not found in two rounds in a row, without removing
it. A failed list or actor read SHALL be retried in the next round and SHALL not count as a round without the actor.

#### Scenario: A container left without its actor

- **WHEN** a labelled container runs and no actor exists for its name, over three rounds
- **THEN** `on_orphan` is called once with its name, after the second round, and the container still runs

#### Scenario: An actor that appears

- **WHEN** an orphan was reported and its actor is then created
- **THEN** it is dropped from the set and not reported again while its actor exists

#### Scenario: A removed orphan

- **WHEN** a reported orphan is removed from the runtime
- **THEN** it leaves the set, and a new container of that name starts unreported

#### Scenario: A failed list

- **WHEN** `list` fails with `DaemonUnavailable` in one round
- **THEN** the watch goes on, and that round does not count toward an orphan

### Requirement: A folder store keeps outputs in files

`FolderOutputStore::new(root)` SHALL implement `OutputStore` on files in `<root>/containers/<safe name>/`, where the
safe name is the container name's first 64 characters in lower case, `-`, and the first 16 hex digits of the SHA-256 of
the name. It SHALL pass `check_output_store`, and `folder(container)` SHALL give that folder. Reads of a folder that
does not exist SHALL give nothing stored, and the first write SHALL make it.

#### Scenario: The conformance check

- **WHEN** a host runs `check_output_store` against a `FolderOutputStore` on an empty folder
- **THEN** the check passes

#### Scenario: Names that differ only in case

- **WHEN** a host puts a file under the container `Job` and another under `job`, on a case-insensitive file system
- **THEN** each container reads back its own file

#### Scenario: A container's folder

- **WHEN** a host asks `folder("Job")` of a store on `/srv/outputs`
- **THEN** it gets `/srv/outputs/containers/job-ad617a0fdd57e3f4`

#### Scenario: A missing root

- **WHEN** a host reads from a store whose root does not exist, then appends a page
- **THEN** the reads give no cursor, no lines and no files, and the append makes the folders and stores the page

### Requirement: One process writes a folder store's root

`FolderOutputStore` SHALL guard its writes within one process, with locks that every store value on the root in that
process shares. It SHALL support one writing process per root: one node, or every writer of the root pinned to the
node that has it. A root on a mount shared by several nodes is not supported: there the `OutputStore` promise that the
append guard holds also on other nodes SHALL NOT apply.

#### Scenario: Two store values on one root

- **WHEN** two `FolderOutputStore::new(root)` values in one process append to one container with the same `after` at
  once
- **THEN** one append stores its page and the other fails with `Conflict`

### Requirement: Folders written before stay readable

The store SHALL read a container folder that holds `logs.ndjson`, one JSON record per append with `next` and `lines`;
`files.json`, each cleaned path with its `size`, `mode` and `sha256`; and `blobs/<sha256>` with the contents. A
`files.json` that is not JSON or names a malformed hash SHALL fail with `Other`, in a message without a host path.

#### Scenario: A folder from an earlier host

- **WHEN** a folder in that layout exists under the safe name of `factory-run-a-1`
- **THEN** `log_end`, `read_logs`, `files` and `read_file` give its cursor, lines and files

#### Scenario: A damaged index

- **WHEN** `files.json` names the hash `../x`
- **THEN** `read_file` fails with `Other` and reads nothing outside the folder

### Requirement: A cut-off write is never read

A log append SHALL write one synced line. The store SHALL read the log up to the first line that is not a whole record,
and the next append SHALL drop the rest. A file and `files.json` SHALL be written to a temp file, synced and renamed
into place, so a crash leaves the old contents or the new.

#### Scenario: A crash in an append

- **WHEN** the log ends in half a record after a crash
- **THEN** `log_end` gives the cursor and line count of the whole records, and the next append replaces the half record

### Requirement: Retention removes old container folders

With `with_retention_days(days)`, `expire()` SHALL remove each container folder whose last write, the newest change of
its `logs.ndjson` or `files.json` or else of the folder, is at least `days` days old, and SHALL give how many it
removed. It SHALL touch only real folders in `containers/` with a name the store makes, and without a retention SHALL
remove nothing.

#### Scenario: Old and fresh outputs

- **WHEN** a store with 30 days runs `expire` over one container last written 31 days ago and one 29 days ago
- **THEN** the first container's folder is gone, the second is kept, and `expire` gives 1

#### Scenario: Unknown entries

- **WHEN** `containers/` also holds a file, a link and a folder named `notes`, all older than the retention
- **THEN** `expire` leaves them

#### Scenario: No retention

- **WHEN** a store without `with_retention_days` runs `expire`
- **THEN** nothing is removed and it gives 0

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
give `Conflict`; one with this call's id SHALL count as stored. A `Conflict` SHALL store nothing. `read_logs` SHALL
find pages by listing, without reading pages outside the range; `log_end` and `append_logs` SHALL too, unless the end
the node remembers applies.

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

### Requirement: S3 and Azure Blob backends behind their own features

The features `objects-aws` and `objects-azure` of `cicada-containers` SHALL each turn on `objects` and object_store's
S3 or Azure Blob backend. They SHALL build `rustls` with the one crypto provider the workspace already uses, and no
other TLS library. The feature `objects` alone SHALL build no HTTP client.

#### Scenario: The S3 feature alone

- **WHEN** `cicada-containers` is built with `objects-aws` and no other feature
- **THEN** its tree holds object_store's S3 backend and `rustls`, and neither `native-tls` nor `openssl`

#### Scenario: The Azure feature alone

- **WHEN** `cicada-containers` is built with `objects-azure` and no other feature
- **THEN** its tree holds object_store's Azure backend and `rustls`, and neither `native-tls` nor `openssl`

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

### Requirement: An object store remembers each log's end on its node

An `ObjectOutputStore` and its clones SHALL remember in memory, for at most 1024 containers, the end of each log that
a call learned after reading the generation: its generation, cursor, line count and next page key. An `append_logs`
whose `after` is the remembered cursor of the generation it reads SHALL create that next page without listing.
`log_end` SHALL give a remembered end only when that next page is absent. Every other case SHALL list.

#### Scenario: An append after the remembered cursor

- **WHEN** a store appends a page after the cursor its own last append stored
- **THEN** it makes 3 requests and no list: it reads the generation, creates the page and reads the generation

#### Scenario: An idle log

- **WHEN** `log_end` runs on a store that remembers the end, and no page was added since
- **THEN** it gives that end with 2 requests and no list

#### Scenario: An idle archiver round

- **WHEN** the `LogArchiver` reads a running container without new lines through a store that remembers its end
- **THEN** the store gets 2 requests and no list

#### Scenario: Another node appended

- **WHEN** store B appends after store A's last append, and A then appends after the cursor it remembers
- **THEN** A fails with `Conflict` and stores nothing
- **AND** A's `log_end` then gives B's cursor and line count

#### Scenario: A container removed elsewhere

- **WHEN** store B removes a container whose end store A remembers, and A appends with `Some(after)`
- **THEN** A fails with `Conflict` and writes no object

#### Scenario: A generation changed during a remembered append

- **WHEN** the generation changes between the page's create and the second read of a remembered append
- **THEN** the append runs again by listing, and fails with `Conflict` for an `after` the fresh container lacks

#### Scenario: More containers than the bound

- **WHEN** a store has appended to 1025 containers
- **THEN** its next append to the one used longest ago lists, as a store without memory does

### Requirement: Retention removes old containers from an object store

With `with_retention_days(days)`, `ObjectOutputStore::expire()` SHALL remove, as `remove` does, each container under
`<prefix>/containers/` with a name the store makes whose newest object, by the time the object store lists, is at
least `days` days old and still is when listed again just before; it SHALL give how many it removed. It SHALL find
old containers without reading any object's contents, and without a retention SHALL make no request.

#### Scenario: Old and fresh outputs on an object store

- **WHEN** a store with 30 days runs `expire` over one container last written 31 days ago and one 29 days ago
- **THEN** the first container's objects are gone, the second's are kept, and `expire` gives 1

#### Scenario: A long, live log

- **WHEN** a container's first pages are 40 days old and its newest page is 1 day old, with a retention of 30 days
- **THEN** `expire` keeps all of it

#### Scenario: Objects that are not the store's containers

- **WHEN** objects under `<prefix>/containers/notes/`, under `<prefix>/probes/` and beside the prefix are all older
  than the retention
- **THEN** `expire` leaves them

#### Scenario: A write during the expire

- **WHEN** an old container is written after `expire` listed it and before it lists the container again
- **THEN** `expire` keeps the container

#### Scenario: No retention on an object store

- **WHEN** a store without `with_retention_days` runs `expire`
- **THEN** it gives 0 and makes no request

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
