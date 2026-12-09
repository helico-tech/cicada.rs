# Proposal

## Why

Factory asked on 2026-12-09 for an `OutputStore` that several nodes share (Factory issue 0159). `FolderOutputStore`
keeps a container's log lines, cursor and output files on one node's disk, so a run placed on node B has outputs that
node A cannot read. The owner took the ask (E1 yes) as a feature of `cicada-containers` (E2 A), and left the design
picks to the loop. This change is the first of three: the store itself on Apache Arrow's `object_store` crate, tested
with its in-memory and local file system backends. S3 and Azure Blob follow in `object-output-store-s3` and
`object-output-store-azure`.

## What Changes

- A feature `objects` of `cicada-containers` with `ObjectOutputStore`, an `OutputStore` on an `Arc<dyn ObjectStore>`
  under a prefix that the host gives. The host builds and configures the object store, so the store holds no
  credential. `object_store` is re-exported, so the host builds its store with the same version.
- An object layout that keeps the whole contract of `OutputStore` across nodes with conditional writes only: lines and
  cursor in one write guarded by the stored cursor, all or nothing also after a crash, names and paths that differ by
  case kept apart, the input checks first, and `remove` leaving the container fresh.
- It passes `check_output_store` with `object_store`'s `InMemory` and `LocalFileSystem`.
- An ADR for the layout and its guarantees.

## To decide

- The layout: how a page of lines and its cursor become one object created only if absent, how `log_end` and
  `read_logs` find their pages without reading every object, and how `remove` stays all or nothing (deleting many
  objects is not atomic).
- How a file's permission bits are kept, since not every backend stores object attributes.
- How names and paths that differ only by case stay apart on a case-insensitive local file system.
- Which `PutMode`s it needs: `LocalFileSystem` has no `PutMode::Update`, so a layout of create-only objects works on
  every backend.
- The cost of a read: how many requests each method makes, and whether it lists.

## Out of scope

- The S3 and Azure backends and their emulator tests (the next two changes).
- A cache, or cleanup of objects that a crash left unreferenced, beyond what the contract needs.

## Order

After `rustdoc-touchups`. Before `object-output-store-s3`.

## Impact

Crates: cicada-containers, cicada-examples.

`cicada-examples` only gains the `objects` feature of `cicada-containers` in its `Cargo.toml`, for the guide's
doctest.
