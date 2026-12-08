# Docs handoff for folder-output-store

Version: 0.32.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-containers` gets `FolderOutputStore`, an `OutputStore` on files under a folder, exported from the crate root
without a feature. It is the store for production that users wrote themselves until now; it passes
`check_output_store`.

- `FolderOutputStore::new(root)` touches no disk and cannot fail; the root is made absolute. Reads of a missing root or
  container give nothing stored; the first write makes the folders. `Clone` and `Debug`; clones and other values on the
  same root in one process share outputs and locks.
- `folder(container) -> Result<PathBuf, OutputError>`: `<root>/containers/<safe name>`, whether it exists or not;
  `Invalid` for a bad name. The safe name is the container name's first 64 characters in lower case, `-`, and the first
  16 hex digits of the SHA-256 of the whole name: `Job` → `job-ad617a0fdd57e3f4`, `job` → `job-5e8c9902207afaeb`. So
  `Job` and `job` stay apart on a case-insensitive file system.
- Layout, stable (later versions keep reading it), and the same as Factory's store, so its existing folders read back:

  ```text
  <root>/containers/<safe name>/
    logs.ndjson      one line per append: {"next":"<cursor>","lines":[<LogLine>, ...]}
    files.json       {"<cleaned path>":{"size":<u64>,"mode":<u32>,"sha256":"<64 hex>"}, ...}
    blobs/<sha256>   the contents of the files, once per distinct contents
    tmp/             temp files before their rename
  ```

  Every write is whole and on disk when the call returns: an append is one synced line, and a log that ends in a
  cut-off line (a crash) is read up to it; the next append drops it. Files and `files.json` go through `tmp/` and a
  rename. A replaced file's old blob stays until the container's folder goes. The folder is the store's: `remove` and
  `expire` delete it whole.
- **One process writes a root.** Locks are process-wide, not between processes. Supported: one node, or every writer
  of the root (the container actors of the job types that use it, and the `LogArchiver`) pinned to the node that has
  it. A root on a mount shared by several nodes is not supported: there the `OutputStore` promise that the append guard
  holds also on other nodes does not apply. Other processes may read a root.
- `with_retention_days(NonZeroU32)` and `expire() -> Result<u64, OutputError>`: removes each container folder whose
  last write (newest change of `logs.ndjson` or `files.json`, else of the folder) is at least that many days old, and
  gives the count. Without a retention, or without `<root>/containers`, it gives 0. It touches only real folders (no
  links) with a name the store makes; other entries stay. It tries every folder, then fails with the first error.
- Errors: I/O is `Unavailable`; a damaged `files.json` (not JSON, or a hash that is not 64 lower-case hex digits) and
  a missing blob are `Other`. Messages name the container, never a host path.
- Limit: each call reads the container's whole log file; fine up to tens of MB per log.

Proved by the tests of `crates/cicada-containers/src/outputs/folder/tests.rs` (`check_output_store` twice beside
another container, a folder written in the layout read back, the safe-name vectors and a 200-character name, case kept
apart, a cut-off append, two store values whose parallel appends give one `Conflict`, an equal and a replaced
`put_file`, a damaged index, a missing root, `expire` with file times set back and its unknown entries) and the doctest
of `FolderOutputStore` in `crates/cicada-containers/src/outputs/folder.rs`.

## 1. Use FolderOutputStore in production

**Where.** `docs/guide/containers.md`, `Keep outputs`, near the start, where it now says to write your own store.
**Text.** From 0.32.0, use `FolderOutputStore` instead of writing a store: files under a folder, one folder per
container. Give the stable layout (the block above), `folder(container)` to find a container's folder, and the safe
name rule with the `Job` example. A Rust block can follow the doctest of `FolderOutputStore` in
`crates/cicada-containers/src/outputs/folder.rs`:

```rust
let store = FolderOutputStore::new("/var/lib/my-app/outputs");
store.put_file("Job", &CopyFile::new("/out/report.txt", "done")).await?;
assert!(store.folder("Job")?.ends_with("containers/job-ad617a0fdd57e3f4"));
```

**Caveats.** One writing process per root: one node, or every writer pinned to the node that has it; no root shared by
several nodes (it breaks the append guard across nodes). Each call reads the container's whole log: fine up to tens of
MB per log. Writing your own store stays possible: keep the existing subsections (`One write for lines and cursor`,
`Names and paths`, `Test a store`) for that.

## 2. Retention of folders whose actor is gone

**Where.** `docs/guide/containers.md`, `Retention` under `The container actor`, after the `output_retention` text.
**Text.** The actor's `output_retention` removes the outputs of containers it still knows. For outputs whose actor was
deleted or is gone, give the store `with_retention_days(days)` and call `expire()` from an `App::task` in the process
that writes the root, such as hourly. A sketch (not compiled; it logs an error and keeps going, as a task that returns
ends the node):

```rust
let store = FolderOutputStore::new(root).with_retention_days(NonZeroU32::new(30).unwrap());
app.task("expire-outputs", move |_, stopping| async move {
    loop {
        tokio::select! {
            () = stopping.wait() => return Ok(()),
            () = tokio::time::sleep(Duration::from_secs(3600)) => {
                if let Err(error) = store.expire().await { tracing::warn!(%error, "expire outputs"); }
            }
        }
    }
})
```

**Caveats.** A running container whose log and files stay quiet for `days` loses its stored outputs: choose `days`
longer than the longest quiet run. `expire` leaves anything in `containers/` it did not make (files, links, other
folders) and anything beside `containers/`.

## 3. The comment in "Outputs at the end"

**Where.** `docs/guide/containers.md`, `Outputs at the end`, the line
`let store: Arc<dyn OutputStore> = Arc::new(MemoryOutputStore::new()); // your own store in production`.
**Text.** Change the comment to `// FolderOutputStore in production`.

## 4. Architecture and the AGENTS.md map

**Where.** `docs/architecture.md`, the `cicada-containers` row; `AGENTS.md`, the `crates/cicada-containers` row of the
map.
**Text.** After "`OutputStore`, a store the host provides … with its input rules and," add "`FolderOutputStore`, files
under a folder in a stable layout, written by one process per root, with `expire` for folders whose actor is gone,"
before "behind `testing`, `MemoryOutputStore` and `check_output_store`". In AGENTS.md: "`outputs`, the host's
`OutputStore` with `FolderOutputStore` (`outputs/folder.rs`), and `MemoryOutputStore` and `check_output_store` behind
`testing`".

## Blocking

None. The change is additive: no doctest, link, guarantee row or skill route breaks.

## Status

Run in the branch: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
`cargo clippy -p cicada-containers --all-targets --all-features -- -D warnings`; `cargo check -p cicada-containers`;
`cargo test -p cicada-containers --all-features` (387 passed); `cargo test --workspace` with PostgreSQL (4177 passed,
0 failed), which includes `cicada-examples --test docs`, `--test skill` and the doctests; `openspec validate
folder-output-store --strict`. All prose above is proposed text; nothing in protected files was written.
