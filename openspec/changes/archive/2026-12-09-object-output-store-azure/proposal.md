# Proposal

## Why

The third of the three changes for Factory's shared output store (see `object-output-store`). Factory may deploy on
Azure, with a managed identity or a secret reference that the host configures.

## What Changes

- A feature `objects-azure` of `cicada-containers` that turns on `object_store`'s Azure Blob backend.
- `check_output_store` against Azurite in Docker, in the same form as the MinIO test.

## To decide

- Whether Azurite's conditional writes match Azure Blob's closely enough to stand in for it, and what the docs say
  where they differ.

## Grouped

Grouped with `object-output-store-s3` (ADR 0083): its `design.md` and `tasks.md` cover this change, one builder
builds both, and both are archived together.

## Order

After `object-output-store-s3`. Before nothing.

## Impact

Crates: cicada-containers.
