# Design

`ObjectOutputStore`, an `OutputStore` on a host's `Arc<dyn object_store::ObjectStore>` under a prefix, behind a new
feature `objects` of `cicada-containers`, so several nodes share container outputs. One crate. The owner approved the
ask (E1) and the feature (E2 A) and left the picks to the loop. It needs only `PutMode::Create` and
`PutMode::Overwrite`, so the layout written here also serves `object-output-store-s3` and `-azure` unchanged. The
layout is stable, so it gets ADR 0095. Version 0.33.2: additive, nothing breaks (a patch: the change loop raises the
minor only for a break).

## Facts from object_store 0.14.2 (the current version)

- `LocalFileSystem` refuses `PutMode::Update` and any `Attributes` with `NotImplemented` (`local.rs:399-411`) and
  reads give no attributes (`local.rs:492`). It writes `Create` as a staged file hard-linked into place, so it is
  atomic and gives `AlreadyExists` (`local.rs:434-436`, `996-1015`); `Overwrite` is a rename. A failed hard link, as
  on a file system without them, is `Generic` wrapping `UnableToRenameFile` (`local.rs:1017`, `127-139`). fsync is off
  by default (`local.rs:274`, `with_fsync` at `322`), and deletes are never synced (`local.rs:553-555`).
- `InMemory` does `Create` under one write lock (`memory.rs:138`, `202-216`); its delete of a missing key is `Ok`
  (`memory.rs:308`); `LocalFileSystem`'s is `NotFound` (`local.rs:780-783`).
- Not every backend does `Create`: `HttpStore` refuses every mode but `Overwrite` with `NotImplemented`
  (`http/mod.rs:108-113`), and so does S3 with `S3ConditionalPut::Disabled` (`aws/mod.rs:255-259`). S3's default,
  `ETagMatch` (`aws/precondition.rs:117-128`), sends `If-None-Match: *` and maps 304/412 to `AlreadyExists`
  (`aws/mod.rs:260-272`). Azure sends `If-None-Match: *` and maps 412, and Azurite's 409, to `AlreadyExists`
  (`azure/client.rs:760-772`, `2271-2273`); GCS uses a generation match of 0 (`gcp/client.rs:406`). Any HTTP 409 is
  `AlreadyExists` (`client/retry.rs:171`). A `Create` is not retried after a timeout, as it is not idempotent, but is
  after a 5xx (`client/retry.rs:405-440`).
- HTTP errors after the retries are `Generic` wrapping `RetryError` (`client/retry.rs:183-186`), which is not public:
  `client::retry` is `pub(crate)` (`client/mod.rs:33`), and the public `retry` module (`lib.rs:730-731`) does not
  export it. Outside object_store only `client::HttpError::kind()`, the transport kind, can be read (cloud features
  only); the status shows only in the error's text.
- `LocalFileSystem` errors other than `NotFound` and `AlreadyExists` are `Generic` over its own error, whose source is
  the `io::Error` (`local.rs:127-139`). A range that starts at or past the end fails with `StartTooLarge`
  (`util.rs:243-247`).
- `list` and `list_with_offset` promise no order (`lib.rs:1260`, `1272`); `LocalFileSystem` walks the folder unsorted
  (`local.rs:830`), and its `list_with_delimiter` names every folder, empty ones too (`local.rs:582-611`). It hides
  and refuses names ending in `#<digits>`, its staged files (`local.rs:211-213`, `378-389`), and maps keys to paths
  segment by segment, so case follows the file system (`local.rs:191-209`, `328-341`). `Path` percent-encodes `#`,
  `%` and more (`path/parts.rs:79-103`).
- A ranged get past the end is cut to the object (`util.rs:241-251`). `ObjectStoreExt` (`get`, `get_range`, `delete`)
  is implemented for `dyn ObjectStore` (`lib.rs:1529`). Errors: `lib.rs:2251-2368`.

## Layout

Under the host's prefix, every key is lowercase ASCII digits, hex, `.`, `-` and `_`, with no `#`, at most 81 bytes
per part. Numbers are 20 decimal digits. `C` is `<prefix>/containers/<safe name>`, the safe name of
`FolderOutputStore` (the name's first 64 characters in lower case, `-`, 16 hex digits of its SHA-256).

```text
C/gen                                      the generation: 32 hex digits (a random UUID); absent = nothing stored
C/<gen>/log/<block>.<first>/<seq>.<first>  a page, created only if absent: {"call":"<32 hex>","next":"…","lines":[…]}
C/<gen>/files/<sha256 of cleaned path>     a file: {"path":"<cleaned path>","mode":<u32>}\n then the contents
```

A page's `seq` counts pages from 0, and `first` is the number of lines before it; its block is `seq / 1000`, and the
block's `first` is that of the block's first page. Both parts are fixed by the page before, so two writers after the
same cursor compute the same key, and `Create` lets one win. `call` is a random id per `append_logs` call, kept for
its retries.

## Methods and request cost

Every method checks the name, and the path, first, and makes no request for invalid input. "Find the end" is: GET
`C/gen`, `list_with_delimiter` of `log/`, list the last non-empty block, GET its last page.

| Method | Steps | Requests |
| --- | --- | --- |
| `log_end` | find the end: `first + lines`, `next` | 4; 1 when nothing is stored |
| `append_logs` | the steps below | 6; first 5; on a collision +1 |
| `read_logs` | GET `C/gen`; list blocks; list the range's blocks (below); GET pages | 3 + pages + 1 per block crossed |
| `put_file` | GET or create `C/gen`; `Overwrite` the file | 2; first write 3 |
| `files` | GET `C/gen`; list `files/`; ranged GET of each header, 16 at once; sort | 2 + files |
| `read_file` | GET `C/gen`; GET the file; check its header path | 2 |
| `remove` | DELETE `C/gen`; list `C/`; GET `C/gen`; delete all but `C/gen` and its generation | 3 + deletes; none: 2 |

`append_logs(container, after, page)`, with a new call id:

1. GET `C/gen`. Absent: with `Some(after)`, fail with `Conflict` and write nothing; with `None`, `Create` `C/gen` with
   a new id (on `AlreadyExists`, GET it).
2. Find the end of that generation; if its cursor is not `after`, fail with `Conflict`.
3. `Create` the next page. On `AlreadyExists`, GET that page: our call id means an earlier try of this call landed (a
   5xx that object_store retried), so go on; another id is `Conflict`. Two racers still give one `Conflict`.
4. GET `C/gen` again. The same id: return the line count. Another id or none: a `remove` ran meanwhile, and the page
   went to a dead generation; run the call again from step 1.

A restart also follows when a GET finds nothing that should be there: `C/gen` after its `AlreadyExists` in step 1, the
page after its `AlreadyExists` in step 3, or an object a listing named. A call makes at most 3 tries, restarts of every
cause counted together: what would start a fourth, such as a third changed `C/gen`, fails it with `Unavailable`.

`files` reads each header with a ranged GET of the first 4 KiB; without a newline in it (a long path, or one whose JSON
escapes make it long) it reads the next ranges, doubling, until the newline. The ranges stop at the object's size from
the listing, as a range that starts at the end fails. Only an object with no header line at all is damaged (`Other`).
`read_logs` lists the block of `from`; when `limit` runs past a block's end it goes on into the next block, at 1 extra
list per block crossed. With `limit` 0 it makes no request. It checks that each page's `first` follows the page before;
a gap means a `remove` is deleting pages, and it returns the lines up to the gap, a state that once existed. A list
costs 1 request per 1000 keys, so the costs stay flat up to a million pages. Deletes go through `delete_stream`: 1000
per request on S3, 256 on Azure, one each on disk.

## Decisions

1. **Create-only pages with a key fixed by the page before.** Reason: `Create` is atomic on every backend that has it,
   and `LocalFileSystem` has no `Update`. Not taken: one log object updated with `PutMode::Update` (refused on disk,
   and rewrites the whole log); a manifest plus page objects (two writes, so not all or nothing).
2. **Blocks of 1000 pages, with line numbers in the keys.** `log_end` and `read_logs` find their pages by listing
   without reading other pages. Reason: the archiver writes a page per 2 s round, so a long log has thousands of pages.
   Not taken: one flat list (1 request per 1000 pages on every append); a hint object (an extra write per page, and no
   way to find a line number); relying on list order (not promised, and unsorted on disk).
3. **A generation object switches to a fresh container in one write.** `remove` deletes `C/gen` (the switch), then
   deletes the old objects. The next write creates `C/gen` with a new random id by `Create`; the loser of a race reads
   the winner's. Reason: deleting many objects is not atomic, and objects of a dead generation are never read again.
   Not taken: a counter of generations (the newest marker can never be deleted, so one object per container stays);
   deleting pages in order (a partial log is visible meanwhile). Random ids come from `uuid` v4.
4. **The cleanup lists first, then reads `C/gen`,** and deletes only objects outside the generation it names. A
   generation's objects exist only after its `C/gen` was created, so a listed one whose id is no longer there is dead;
   it never deletes objects of the live generation. It also removes what a crashed `remove` or a late writer left.
5. **The append reads `C/gen` again after its `Create`** (step 4). Without it, an append that overlaps a `remove`
   can list a partly deleted generation, find an earlier end, pass the guard on a stale `after` and return `Ok` with a
   wrong count. Why it is enough: generation ids never return, so the same id before and after means the generation
   was live for the whole call, and by decision 4 no cleanup deleted any of its objects meanwhile: the listing was
   whole and the guard held. Not taken: re-checking in the reads too (+1 request on each `log_end`, the archiver's most
   frequent call); a read overlapping a `remove` may give part of the old generation, never a mix of two.
6. **A call id in each page, so `Conflict` stores nothing**, as the trait and the `container-outputs` spec promise.
   Reason: a 5xx that object_store retries can make the call's own page answer `AlreadyExists`. The extra GET happens
   only on a collision. Not taken: calling it `Conflict` (breaks the promise); calling identical bytes `Ok` (two
   identical racers would both get `Ok`). A page left in a dead generation by step 4 is never read: nothing is stored.
7. **Files under the SHA-256 of their cleaned path, with a header line.** Reason: keys of fixed length and lower case,
   whatever the path's length, case or characters; the header keeps path and mode, as `LocalFileSystem` keeps no
   attributes. `Overwrite` is atomic everywhere, and the last `put_file` wins. Not taken: the path hex-encoded in the
   key (a path over 127 bytes passes the 255-byte file name limit on disk, and over ~450 bytes S3's 1024-byte key
   limit); the mode in the key (a replace with another mode is two objects); object attributes or tags (refused or
   dropped on disk).
8. **Errors.** `AlreadyExists` and restarts as in the steps. `NotFound` of `C/gen` is nothing stored, of a file
   `None`, of a delete `Ok`. `NotImplemented` or `NotSupported` is `Other`; from a `Create` (`HttpStore`, S3 without
   conditional writes) the message says "the object store does not support create-only writes (PutMode::Create)",
   from any other call it names that call. `Generic` is `Unavailable` only when its source chain holds an `io::Error`
   of one of these kinds: `TimedOut`, `Interrupted`, `WouldBlock`, `ResourceBusy`, `StorageFull`, `QuotaExceeded`,
   `ConnectionRefused`, `ConnectionReset`, `ConnectionAborted`, `NotConnected`, `BrokenPipe`, `NetworkDown`,
   `NetworkUnreachable`, `HostUnreachable`. Every other `Generic` (such as a file system without hard links, which
   fails with `PermissionDenied` or `Unsupported`), `JoinError`, the other variants and a damaged object are `Other`;
   when the store cannot tell, it says `Other`. The S3 and Azure changes decide how cloud errors map, from what
   object_store exposes (`client::HttpError::kind()`); until then an HTTP error is `Other`. Reason: the kind is for
   the message and for the host's own callers (`is_retryable`); the archiver (`archive/mod.rs:288-291`) and the
   container actor retry `Other` like `Unavailable`, so the mapping stops no retry loop. Messages name the container
   and the error's kind, never object_store's text, which holds keys and, on disk, host paths; the full error goes to
   `tracing::debug!`.
9. **API.** `ObjectOutputStore::new(store: Arc<dyn ObjectStore>, prefix: impl Into<object_store::path::Path>)`,
   `Clone` and `Debug`; it touches nothing until a call. `pub use object_store;` at the crate root. No cache, no probe
   of conditional writes (the S3 change decides that), and **no `expire`**: unlike `FolderOutputStore::expire`, the
   outputs of a container whose actor was deleted stay until someone calls `remove`; a later change may add it.

## Crash and race cases

- Crash before a page's `Create`: nothing stored; after it: the page is whole (atomic put). The same for `C/gen` and
  for a file (`Overwrite`). A crash in `remove` after the switch: the container is fresh; the next `remove`, which the
  container actor retries on error, cleans up. An empty block folder or a `#1` staged file on disk is skipped.
- Two appends after one cursor: same key, one `Ok`, one `Conflict`. A retried `Create` that landed: our call id, `Ok`.
- A GET after `AlreadyExists` that finds nothing (the page or `C/gen` deleted by a `remove` meanwhile): the call
  restarts, within its 3 tries. A `read_logs` during a `remove` returns lines up to the first gap.
- An append that overlaps a `remove`: if `C/gen` changed by step 4, its page lies in the dead generation and the call
  runs again against the fresh container, where a stale `after` gets `Conflict`; if not, it was wholly before the
  switch. A `put_file` that lands in a dead generation counts as before the `remove`; the next cleanup deletes it.
- The cleanup and step 4 need read-after-write on `C/gen` (also after a delete) and lists that show every completed
  write. S3, Azure and GCS document this; the S3 and Azure changes confirm it with their emulators.
- On `LocalFileSystem`, a power loss can bring back a deleted `C/gen`, as deletes are not synced. The trait promises
  all or nothing after a crash of the process, which holds; the guide tells hosts to use `with_fsync(true)` and
  `with_automatic_cleanup(true)`.

## Feature and dependencies

- Workspace: `object_store = "0.14.2"` with its default feature `fs`, so the re-export has `LocalFileSystem` and
  `InMemory`; the later changes add `objects-aws` (`object_store/aws`) and `objects-azure` (`object_store/azure`).
- `cicada-containers`: `objects = ["dep:futures", "dep:object_store", "dep:uuid"]`; the dev-dependency on itself turns
  on `objects` next to `testing`. Code in `src/outputs/objects.rs` and `objects/tests.rs`; `safe_name` moves to
  `outputs/mod.rs` for both stores.
- `scripts/ci/feature-builds.sh` checks `--features objects`; `dependency-trees.sh` checks that `object_store` is built
  only with `objects`, and with no TLS library.

## Testing

- `check_output_store` on `InMemory` (twice, under a prefix, beside other data) and on
  `LocalFileSystem::new_with_prefix(tempdir)`, with and without fsync and automatic cleanup.
- A counting `ObjectStore` wrapper asserts the request counts of the table, and none for invalid input.
- Races, on a multi-thread runtime: 8 appends after one cursor (one `Ok`, lines stored once); two first writers
  creating `C/gen`. A hook wrapper runs a `remove` between an append's `Create` and step 4: the append runs again,
  gets `Conflict` for a stale `after`, and the container reads as fresh.
- A wrapper whose page `Create` stores the page and then answers `AlreadyExists`, as a retried 5xx does: `Ok` with
  the right count; a racer's page under the same key: `Conflict`. `Some(after)` with no `C/gen`: `Conflict`, and no
  object is written.
- Leftovers: objects of a dead generation are ignored and deleted by the next `remove`; an empty block folder and a
  staged `#1` file on disk are skipped; a page that vanishes between list and get restarts the call. A file with a
  path of 5000 bytes, and one full of `"` and `\`, is listed by `files`.
- Case: containers `Job` and `job` and paths `/out/A` and `/out/a` apart on `LocalFileSystem`. The test first checks
  whether its temp folder is case-insensitive (writes `a`, looks for `A`) and prints which case it ran; on a
  case-sensitive disk it still runs but proves less. A layout test pins the keys of a small state.
- Restarts: a hook wrapper that changes `C/gen` at every step 4 fails with `Unavailable` at the third change; a
  page deleted between `AlreadyExists` and its GET restarts the call; a gap in the pages ends `read_logs` there.
- Errors: a wrapper refusing `Create` gives `Other`, naming create-only writes, and stores nothing; one refusing a GET
  with `NotImplemented` names the call; `Generic` over an `io::Error` of kind `TimedOut` is `Unavailable`, of kind
  `PermissionDenied` `Other`, and with no `io::Error` `Other`; no message holds the temp dir's path.

## Size

Five tasks plus the finishing checks, each method's tests in its own task: (1) feature, dependencies, gate scripts,
`objects` in the `cicada-containers` features of `examples/Cargo.toml`, the type, keys, generation and error mapping,
with the error and layout tests; (2) `log_end`, `append_logs`, `read_logs`, with the append race, retry, restart and
gap tests; (3) `put_file`, `files`, `read_file`, with the case, long-path and mode tests; (4) `remove` and its
cleanup, with the leftover and remove-race tests; (5) `check_output_store` on both backends, the request-count test
and `docs-handoff.md`. No split needed. If one is wanted: logs and `remove` on `InMemory` first, then files and
`LocalFileSystem`. The `examples/Cargo.toml` line touches `cicada-examples` as well.

## Docs

Nothing breaks: no doctest, link, guarantee row or skill route. The handoff asks for: a section in
`docs/guide/containers.md` under "Keep outputs" (share outputs between nodes: building the store, the prefix, the
`LocalFileSystem` options, the request costs, that the host's store holds the credentials, that a backend without
`PutMode::Create` fails with `Other`, and that there is no `expire`: outputs of a deleted container's actor stay until
`remove`, and a bucket lifecycle rule by age also deletes old pages of a long, live log), with a doctest on `InMemory`,
which compiles because the builder adds `objects` to the `cicada-containers` features in `examples/Cargo.toml`; the
intro of "Keep outputs", which names only `FolderOutputStore` for production; the `cicada-containers` row of
`docs/architecture.md`; the map in `AGENTS.md` (`outputs/objects.rs`). ADR 0095 and its row come with this change.

## Open questions

1. Cost for the archiver: an idle container costs 4 requests per 2 s round (2 lists), about one list per second per
   running container. A later change could cache the last page per container. The coordinator is asking Factory; the
   answer may add a later change, not this one.
2. Leftovers outside the contract stay until the container's next `remove`: late writes to a dead generation, staged
   `#n` files and empty folders on disk (the last two forever without automatic cleanup).
3. For the S3 change: a 409 on racing conditional writes counts as `Conflict` even if the other write then fails
   (safe, the writer reads the cursor again); and a store that ignores `If-None-Match` loses the guard silently.
