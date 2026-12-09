# Proposal

## Why

`ObjectOutputStore` (0.33.2) has no `expire`: the outputs of a container whose actor was deleted stay until `remove`,
unlike `FolderOutputStore::expire`. Factory sets a retention per container job type (`output_retention` of the
container settings, off by default) and needs `expire` before it sets one on the object store (2026-12-09). A bucket
lifecycle rule by age is no substitute: it also deletes old pages of a long, live log.

## What Changes

- `ObjectOutputStore` gets an `expire` with the meaning of `FolderOutputStore::expire`, safe against a container that
  is written while it expires.

## To decide

- What "older than" means on an object store (the times of the last page and files, or a time kept in the
  generation), and the cost of finding expired containers without reading every object.
- Whether `expire` belongs on the trait or only on the two stores.

## Grouped

Grouped with `object-output-store-cache` (ADR 0083): its `design.md` and `tasks.md` cover this change, one builder
builds both, and both are archived together. The owner took it on 2026-12-09 (F1 yes).

## Order

After `object-output-store-cache`. Before `object-store-e2e-rustfs`.

## Impact

Crates: cicada-containers.
