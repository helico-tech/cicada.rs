# Docs handoff for object-store-e2e-rustfs

Version: 0.33.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

Tests only; no public item and no behaviour changes. The S3 part of the E2E class `ObjectStoreDockerTest`
(`e2e/tests/suite/object_store_docker.rs`) runs against RustFS 1.0.4 (`rustfs/rustfs:1.0.4`, pinned by digest) instead
of MinIO (`bitnamilegacy/minio`). The class makes up the access key and secret for each run and creates its bucket with
a `PUT` signed by object_store's `AmazonS3::signed_url`. Its steps are the same, renamed `rustfs_*` from `minio_*`.
`e2e/README.md` (not protected) and the rustdoc of `ObjectOutputStore` (it passes the check "on RustFS and Azurite")
are updated in this change.

The guide names MinIO as a store that passes the class; that sentence now names RustFS.

## 1. RustFS passes the E2E class

**Where.** `docs/guide/containers.md`, the bullet `**Another S3-compatible store**` under the object store section.
**Text.** Replace "MinIO and Azurite pass the E2E class `ObjectStoreDockerTest`" with "RustFS and Azurite pass the E2E
class `ObjectStoreDockerTest`".
**Caveats.** MinIO was tested in 0.33.2 only; nothing says it fails now, but the suite no longer runs it.

## 2. Emulator keys

**Where.** `docs/guide/containers.md`, the bullet `**Emulators.**`.
**Text.** "Never use their well-known keys (Azurite's default account, RustFS's or MinIO's default credentials) outside
tests." The class never uses default credentials.
**Caveats.** None.

## Blocking

None.

## Status

Checks run: `CICADA_E2E=1 CICADA_E2E_ONLY=ObjectStoreDockerTest cargo test -p cicada-e2e -- --nocapture` three times,
12 passed and 0 failed each, no `cicada-rs-e2e` container left; `cargo fmt --all --check`; `cargo clippy -p cicada-e2e
--all-targets -- -D warnings`; `cargo deny check advisories` (ok); `cargo test -p cicada-examples --test docs` (11
passed); `openspec validate object-store-e2e-rustfs --strict` (valid). All text above is proposed; no protected prose is
written.
