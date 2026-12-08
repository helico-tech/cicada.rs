# Proposal

## Why

The container actor keeps a job's output files in an `OutputStore` (ADR 0057). Cicada ships only `MemoryOutputStore`,
for tests, and its guide says to write your own store for production. Every user writes the same store: files in a
folder per container. Factory has one that passes `check_output_store`. The owner approved moving it to Cicada on
2026-12-08 (J1): written fresh in Cicada, reading Factory's code only for its layout on disk and its tests (J1b A), so
that Factory's existing local files stay readable.

## What Changes

- `cicada_containers::FolderOutputStore`: an `OutputStore` on a folder, with a method that gives a container's folder.
- One retention setting in days for the whole store (Factory's retention per job type has one user).
- It passes `check_output_store`.

## To decide

- The layout on disk, as Factory's: folder names, how names are made safe, where the store keeps its own records.
- How retention runs: on each write, by a call the host makes, or not at all inside the store.
- Behind which feature, if any (no new dependency is expected).

## Out of scope

- Object stores (S3 and the like).
- Retention per job type.

## Order

After `flow-step-attempt`. Before `flow-journal-time`.

## Impact

Crates: cicada-containers.

Additive public API of `cicada-containers`; the containers guide through the handoff.
