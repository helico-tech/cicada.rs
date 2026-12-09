# Proposal

## Why

`object-store-e2e-rustfs` moved the S3 part of `ObjectStoreDockerTest` from MinIO to RustFS, as a fast-lane change
with no spec deltas. `openspec/specs/container-outputs/spec.md` still names MinIO in the requirement "The store passes
the conformance check on MinIO and Azurite" and in four scenarios (a wrong secret, `check_create_only`, racing nodes,
remove). Found by the builder of `object-store-e2e-rustfs` on 2026-12-09.

## What Changes

- Those requirements and scenarios name RustFS (an S3-compatible store) instead of MinIO; nothing else changes.

## Order

After `object-store-e2e-rustfs`. Before nothing.

## Impact

Crates: none.
