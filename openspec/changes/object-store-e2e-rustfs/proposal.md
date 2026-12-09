# Proposal

## Why

The E2E class `ObjectStoreDockerTest` (0.33.2) tests the S3 backend against `bitnamilegacy/minio`. MinIO's repository
is archived (read-only) since 2026-04-25 and publishes no images, and the Bitnami legacy images get no updates and may
be removed; a missing image would fail the batch gate and stop releases. Factory has no MinIO dependency and agrees to
move the class to RustFS (2026-12-09), which the design of `object-output-store-s3` named as the fallback and which
answers a second `If-None-Match: *` write with 412, as S3 does.

## What Changes

- The S3 part of `ObjectStoreDockerTest` runs against RustFS, pinned by tag and digest, with keys the class makes up
  and its bucket created by the class. The steps stay as they are.
- `e2e/README.md` names RustFS.

## Lane

Lane: fast

## Out of scope

- The Azurite part of the class, and the code of `ObjectOutputStore`.

## Order

After `object-output-store-cache`. Before `object-output-store-expire`.

## Impact

Crates: cicada-e2e.

Tests only.
