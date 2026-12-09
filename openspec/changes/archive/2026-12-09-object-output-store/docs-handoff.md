# Docs handoff for object-output-store

Version: 0.33.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-containers` gains the feature `objects` with `ObjectOutputStore`, an `OutputStore` on a host's
`Arc<dyn object_store::ObjectStore>` under a prefix, so the nodes that share an object store share container outputs
(Factory issue 0159). The crate re-exports `object_store` (0.14.2, default feature `fs`: `LocalFileSystem` and
`InMemory`; S3 and Azure come in `object-output-store-s3` and `-azure`). Public items: `ObjectOutputStore` (`new(store,
prefix)`, `Clone`, `Debug`) and `cicada_containers::object_store`. The layout and its guarantees are ADR 0095, which
comes with this change with its row. `examples/Cargo.toml` now turns on `objects` of `cicada-containers`, so a guide
doctest can use it. Nothing else changes; no doctest, link, guarantee row or skill route breaks.

Tests: `crates/cicada-containers/src/outputs/objects/tests.rs`, among them
`it_passes_the_check_twice_in_memory_under_a_prefix_beside_other_data`, `it_passes_the_check_on_the_local_file_system`,
`eight_appends_after_one_cursor_store_one_page`, `an_append_that_overlaps_a_remove_runs_again_and_conflicts`,
`names_and_paths_that_differ_by_case_stay_apart_on_the_local_file_system`, `errors_map_by_cause` and
`each_call_makes_the_requests_of_the_table`. The rustdoc of `ObjectOutputStore` holds the layout, costs and errors.

## 1. Share outputs between nodes

**Where.** `docs/guide/containers.md`, a new section under `Keep outputs`, after `Keep outputs in a folder`, such as
`Share outputs between nodes`.
**Text.** `ObjectOutputStore` (from 0.33.2, feature `objects` of `cicada-containers`) keeps the outputs on an object
store that every node reaches, so a run placed on another node keeps outputs the first can read. The host builds and
configures the object store with the re-exported `cicada_containers::object_store`, so Cicada holds no credential, and
gives a prefix: `ObjectOutputStore::new(Arc::new(store), "outputs")`; the store touches nothing until a call. Every
value on the same object store and prefix shares the outputs, and the guard of `append_logs` holds between nodes: two
writers after one cursor give one `Ok` and one `Conflict`. On `LocalFileSystem` (one machine, or a test) use
`LocalFileSystem::new_with_prefix(folder)?.with_fsync(true).with_automatic_cleanup(true)`: fsync puts each write on
disk before the call returns, cleanup removes the empty folders that `remove` leaves. Requests per call: `log_end` 4
(1 when nothing is stored), `append_logs` 6 (5 for the first), `read_logs` 3 and one per page it reads and 1 list per
block of 1000 pages crossed, `put_file` 2 (3 for a container's first write), `files` 2 and one per file (more for a
header over 4 KiB), `read_file` 2, `remove` 3 and the deletes (2 when nothing is stored); there is no cache, so a
running container followed by the `LogArchiver` costs about 4 requests per round of 2 s. A doctest, the rustdoc example
of `ObjectOutputStore` (`crates/cicada-containers/src/outputs/objects.rs`), which compiles in `cicada-examples` now that
it turns on `objects`:

```rust
use std::sync::Arc;

use cicada_containers::object_store::memory::InMemory;
use cicada_containers::{CopyFile, ObjectOutputStore, OutputStore, check_output_store};

let store = ObjectOutputStore::new(Arc::new(InMemory::new()), "outputs");
store.put_file("Job", &CopyFile::new("/out/report.txt", "done")).await?;
assert_eq!(store.read_file("Job", "/out/report.txt").await?.unwrap().contents, b"done");

check_output_store(&store).await; // the rules of the trait hold
```

**Caveats.**
- A backend without `PutMode::Create` (create only if absent), such as `HttpStore`, fails every append and every first
  write of a container with `Other`, its message naming create-only writes; the guard is never lost silently.
- The backend must give read-after-write and lists that show every completed write (`InMemory`, `LocalFileSystem`, S3,
  Azure, GCS do).
- No `expire`: unlike `FolderOutputStore::expire`, the outputs of a container whose actor was deleted stay until
  `remove`. A bucket lifecycle rule by age also deletes old pages of a long, live log, so do not set one shorter than
  the longest run.
- Errors: only an I/O error of a transient kind (timeout, lost connection, busy or full disk) is `Unavailable`; every
  other error is `Other`. HTTP errors of cloud backends are `Other` until the S3 and Azure changes. Cicada's archiver
  and container actor retry both. Messages name the container, never a key or a host path.
- On `LocalFileSystem` a power loss can bring back a deleted object, as deletes are not synced; the trait promises all
  or nothing after a crash of the process.
- The public API names `object_store` types: a new minor of object_store comes only in a minor release of Cicada.

## 2. The intro of Keep outputs

**Where.** `docs/guide/containers.md`, `Keep outputs`, the first paragraph.
**Text.** It names only `FolderOutputStore` for production. Add: or, from 0.33.2, `ObjectOutputStore` (feature
`objects`) on an object store that several nodes share, linking the new section.

## 3. Architecture

**Where.** `docs/architecture.md`, the `cicada-containers` row of the crate table.
**Text.** After the `FolderOutputStore` clause: "`ObjectOutputStore` behind `objects`, on a host's `object_store`
under a prefix, shared by nodes: create-only page objects keyed by the page before, a generation object for `remove`,
files with a header of path and mode (ADR 0095)".

## 4. The AGENTS.md map

**Where.** `AGENTS.md`, `Map`, the `crates/cicada-containers` row.
**Text.** After `outputs/folder.rs`: "`outputs/objects.rs`, the `ObjectOutputStore` behind `objects`".

## Blocking

None.

## Status

Ran: `cargo test -p cicada-containers --all-features` (all pass, the rustdoc example of `ObjectOutputStore`
included), `cargo test -p cicada-examples --doc` and `--test docs` (pass). Every text above is proposed; no protected
prose is written yet.
