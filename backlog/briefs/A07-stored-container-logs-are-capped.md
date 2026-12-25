# A07 — A container that prints a lot cannot block its own end

Source: audit 2026-12-24, finding 4. Confirmed by reading; the sizes are estimates.

## Problem

With an output store, the container actor copies the whole log of an ended container before it reports the end
(`crates/cicada-containers/src/actor/mod.rs:1366-1434`, `collect` and `drain`). Nothing caps it.

- It reads 20 pages of 500 lines per turn (`actor/mod.rs:44-54`). A million lines is about 100 turns of Docker reads;
  ten million is a thousand.
- `(_, Phase::Collecting) => collect` comes before every goal (`actor/mod.rs:870-896`), so `Stop` and `Remove` are
  ignored until the log is drained.
- `FolderOutputStore::append` calls `read_log` (`src/outputs/folder.rs:240-268`), which reads and parses the whole
  stored log on every append. A few million lines hold gigabytes in memory for each append.

One verbose or hostile container delays its own result for hours and can take the node's memory.

## Change

1. A cap on the stored log of one container, in lines and in bytes, as fields of `ContainerSettings` with defaults
   (for example 100,000 lines and 64 MiB). When the cap is reached the actor stops collecting, marks the stored log
   as cut, and goes on to report the end. `ContainerEnd` or the log's record says that the log was cut.
   Decided in review: the same cap also bounds what the actor reads from the container's end on, as a store may drop
   lines (the `delta` events of an agent run). What was read before the end does not count.
2. The `LogArchiver` (`src/archive`) stops at the same cap.
3. `Remove` and `Stop` are handled in `Collecting`: collection stops and the goal is followed.
   Decided in review: only `Remove` ends a collection. A `Stop` during it collects on, as one sent just before the
   container ended does; the sender cannot tell which it was, and the cap bounds what is left.
4. `FolderOutputStore::append` does not read the stored log again to append. Keep what it needs (the line count, the
   last sequence) in a small file next to the log, or learn it once per open. The object store
   (`outputs/objects.rs`) gets the same check: if it has the fault, fix it there too.

## Done when

- [x] A test with `FakeRuntime`: a container prints ten times the cap and ends; the end is reported after a bounded
      number of turns, the stored log holds the cap, and the end says the log was cut.
- [x] A test: `Remove` sent while the actor collects is followed at its next turn.
- [x] A test of the folder store: appending to a log that already holds many lines reads no more than a bounded
      part of it. `check_output_store` passes for every store.
- [x] `docs/guide/containers.md` names the cap, its defaults and how a reader sees that a log was cut.

## Check

```sh
cargo test -p cicada-containers --all-features
```

## Out of scope

The live log lines kept in the actor's state (`log_lines`, `log_bytes`): they are capped already.
