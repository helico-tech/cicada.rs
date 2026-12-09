Verdict: not yet

Blocking
1. `specs/container-outputs/spec.md`, "Cloud transport errors map by their kind", is ADDED, but the base requirement "Object store errors map by cause" says every other error SHALL give `Other`; archived, the spec holds both. Make it a MODIFIED copy of the base requirement, and say which rule wins when a `Decode` or `Unknown` `HttpError` holds a transient `io::Error` (decision 3: either suffices; the spec: `Other`).
2. Same requirement: "a missing credential SHALL give `Other`" is false. With no key, S3 falls back to IMDS (`aws/builder.rs:1245`) and Azure to managed identity (`azure/builder.rs:1092`); off-cloud these fail as `Generic` → `RetryError` → `HttpError(Connect|Timeout)`, so decision 3 gives `Unavailable`, after 3 minutes of retries. Write "a 401 or 403".
3. Design, Dependencies: the builder edits `examples/Cargo.toml`, yet the new `Crates:` line drops `cicada-examples`, so `status.py` may run a parallel build there. Keep it.

Notes
- `check_create_only`: say whether a second `Ok` or a failed second create still deletes the probe (I would, then return the first error). A timed-out first create that landed also leaves one; ADR 0096 names only a crash.
- Images: pin by digest too; MinIO's repo is archived (2026-04-25). RustFS's bucket might be made with `AmazonS3::signed_url(PUT, "")` (untried), so no hand signing. Ready on a bucket request, not only `/minio/health/live`.
- Azurite reads `AZURITE_ACCOUNTS`: make up its key as for MinIO; no well-known key in the repo.
- `S3ConditionalPut::Disabled` fails before any request: a unit test, not E2E. Split task 3 (MinIO, then Azurite): 5 tasks.
- Fine: the `HttpError` path builds on public API; one rustls on aws-lc-rs; the full gate needs no new service (E2E now also pulls from MCR).

Questions
- Which S3 store will Factory run? If only AWS, take RustFS now?

Not checked: builds, `cargo deny`, Docker, bitnami docs, real S3 or Azure.
