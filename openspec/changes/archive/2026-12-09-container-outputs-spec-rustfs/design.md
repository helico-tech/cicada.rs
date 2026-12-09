# Design

## Context

`object-store-e2e-rustfs` (fast lane, no spec deltas) moved the S3 part of `ObjectStoreDockerTest` from MinIO to
RustFS 1.0.4, pinned by tag and digest. The spec `container-outputs` still names MinIO in three requirements. The
rustdoc of `ObjectOutputStore`, `e2e/README.md` and the docs handoff already name RustFS.

## Decisions

1. **Rename only.** In "Object store errors map by cause" (scenario "A wrong secret"), "A host can check that
   create-only writes are kept" (scenario "A store that keeps create-only writes") and the conformance requirement,
   MinIO becomes RustFS. No obligation, scenario or test changes: the class already proves each one on RustFS.
   Not taken: naming no S3 store ("an S3-compatible store"), because the spec names the store each test proves.
2. **The conformance requirement is replaced**: `REMOVED` for the MinIO one and `ADDED` for "The store passes the
   conformance check on RustFS and Azurite", with the same text. Not taken: `RENAMED` with `MODIFIED`, because
   OpenSpec refuses a renamed scenario in a modified requirement ("Racing nodes on MinIO and Azurite").

## Risks

None: no code, wire format or guarantee changes. Archiving applies the deltas.

## Docs handoff

Nothing of its own: the handoff of `object-store-e2e-rustfs` (items 1 and 2) covers the two lines of
`docs/guide/containers.md` that name MinIO, and the 0.33.3 docs pass takes it.
