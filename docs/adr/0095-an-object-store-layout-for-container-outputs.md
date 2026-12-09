# 0095. An object store layout for container outputs

Date: 2026-12-09

## Status

Accepted for `object-output-store`. Adds a second production `OutputStore` next to `FolderOutputStore`; the trait,
its rules and every guarantee stay as they are. `object-output-store-s3` and `object-output-store-azure` use this
layout unchanged.

## Context

`FolderOutputStore` keeps a container's log lines, cursor and files on one node's disk, so a run placed on another node
has outputs the first cannot read (Factory issue 0159). A shared object store fixes that, but it has no transactions:
each write is one object, deleting many objects is not atomic, `list` promises no order, and backends differ. In
object_store 0.14, every backend does `PutMode::Overwrite` atomically. `InMemory`, `LocalFileSystem`, S3, Azure and GCS
also do `PutMode::Create` (create only if absent) atomically, but `HttpStore`, and S3 with conditional writes disabled,
refuse it with `NotImplemented`. `LocalFileSystem` refuses `PutMode::Update` and object attributes, and keeps the case
of a key only on a case-sensitive file system. The `OutputStore` contract still asks for one guarded write of lines and
cursor, all or nothing also after a crash, names and paths apart by case, and a fresh container after `remove`.

## Decision

- `ObjectOutputStore`, behind the feature `objects` of `cicada-containers`, implements `OutputStore` on a host's
  `Arc<dyn ObjectStore>` under a prefix. The host builds and configures the store, so Cicada holds no credential;
  `object_store` is re-exported so both use one version. It writes with `Create` and `Overwrite` only.
- Under `<prefix>/containers/<safe name>` (the safe name of `FolderOutputStore`): `gen`, holding the id of the current
  generation; `<gen>/log/<block>.<first>/<seq>.<first>`, one object per log page, created only if absent; and
  `<gen>/files/<sha256 of the cleaned path>`, one object per file, a JSON header line with path and mode, then the
  contents. Numbers are 20 digits; every key is lowercase ASCII without `#`. The layout is stable: later versions keep
  reading it.
- A page's key is fixed by the page before it (its number, and the lines before it), so writers after one cursor
  collide and `Create` lets one win; the others get `Conflict`. Pages sit in blocks of 1000, with line numbers in the
  keys, so `log_end` and `read_logs` find their pages by listing, without reading other pages.
- Each page holds a random id of the `append_logs` call that wrote it. On `AlreadyExists` the call reads the page:
  its own id means an earlier try landed (a 5xx that object_store retried), so it succeeds; another id is `Conflict`.
  So a `Conflict` stores nothing, as the trait promises, and two racers still give one `Conflict`.
- `append_logs` with `Some(after)` and no `gen` fails with `Conflict` and writes nothing. After its page's `Create`, it
  reads `gen` again; another id or none means a `remove` ran meanwhile and the page went to a dead generation, so the
  call runs again against the new one. This is enough because generation ids never return and the cleanup never
  deletes objects of the live generation: the same id before and after means the generation's listing was whole.
- `remove` deletes `gen`, which makes the container fresh in one write, then deletes the old generation's objects. The
  next write creates `gen` with a new random id by `Create`. Reads ignore every generation but the current one; the
  cleanup lists first, then reads `gen`, and deletes only what lies outside it, also what a crash or a late writer
  left. A generation's objects exist only after its `gen` was created, so a listed one whose id is gone is dead.
- The backend must give read-after-write on `gen`, also after its delete, and lists that show every completed write;
  a stale read of `gen` would let the cleanup delete a live generation. The S3 and Azure changes confirm this.
- Errors: `NotImplemented` or `NotSupported` is `Other`; from a `Create` its message names create-only writes, from
  another call that call. A `Generic` whose source chain holds an `io::Error` of a transient kind (a fixed list in the
  design: timeouts, interruptions, a busy or full disk, lost connections) is `Unavailable`; every other error, such as
  a file system without hard links, is `Other`, and so is any error the store cannot tell. object_store keeps its HTTP
  status type private, so the S3 and Azure changes decide how cloud errors map from what it exposes
  (`client::HttpError::kind()`). The kind serves the message and the host's own callers: Cicada's archiver and
  container actor retry `Other` too. Messages name the container, never a key or a host path.
- A call restarts when `gen` changed by its second read, or when a GET finds nothing that should be there (`gen` or a
  page after `AlreadyExists`, an object a listing named); after 3 tries it fails with `Unavailable`.
- Not chosen: one log object rewritten with `PutMode::Update` (refused on disk); a page list without blocks (1 more
  request per 1000 pages on every append); a counter of generations (its newest marker could never be deleted); the
  path in the key (length limits of disk and S3); the mode in object attributes (refused on disk); a `Conflict` when
  the call's own retried page is found (it would store and say `Conflict`).

## Consequences

- Several nodes share outputs on S3, Azure Blob or any backend with atomic `Create`; a backend that refuses it fails
  every append, and every first write of a container, with `Other`, so the guard is never lost there. One that
  ignores `If-None-Match` is the S3 change's concern.
- Each call costs a few requests: `log_end` 4, `append_logs` 6, `read_file` 2, `files` 2 plus one per file; an empty
  container costs 1. An idle container followed by the log archiver costs 4 requests per round.
- A read that overlaps a `remove` may give part of the old generation, never a mix of two; the append's second read
  of `gen` keeps the guard.
- A page or file written to a dead generation is never read. Such objects, and those of a crashed `remove`, stay until
  the container's next `remove`. There is no `expire`: unlike `FolderOutputStore::expire`, outputs of a container
  whose actor was deleted stay until `remove`; a later change may add it.
- The public API names `Arc<dyn ObjectStore>` and re-exports `object_store`, so a new minor version of object_store
  breaks hosts: Cicada moves to one only in a minor release of its own.
- On `LocalFileSystem`, deletes are not synced: a power loss can bring back a deleted `gen`. The trait's promise covers
  a crash of the process; hosts turn on `with_fsync(true)`.
