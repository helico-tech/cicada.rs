# Design

`ObjectOutputStore` on S3 and Azure Blob: two features, a check of create-only writes, the mapping of cloud errors,
and the conformance check against MinIO and Azurite. This design covers two sibling changes grouped by ADR 0083:
`object-output-store-s3` (this folder) and `object-output-store-azure`. One builder builds both, in this folder; the
Azure folder keeps only its proposal and gets no design, delta or tasks of its own, and both are archived together.
The base is `object-output-store` (its design, ADR 0095 and its delta), unchanged: same layout, same requests, same
names. Additive, nothing breaks. The new check writes outside the container keys, so it gets ADR 0096.

## Facts (object_store 0.14.2 and the services; checked 2026-12-09)

- Features: `aws` and `azure` turn on `reqwest/rustls` and `aws-lc-rs` (object_store `Cargo.toml`); reqwest 0.13.5's
  `rustls` uses the aws-lc-rs provider and `rustls-platform-verifier`. The workspace already builds reqwest 0.13.5 with
  `rustls` (`Cargo.toml:59`), and `Cargo.lock` has one `rustls` 0.23.46 on `aws-lc-rs`: no second provider, no
  native-tls. New crates: `quick-xml`, `hyper`, `rand`, `base64` 0.23, `crc-fast` and `md-5` (aws), `httparse` (azure).
- S3: `PutMode::Create` with `S3ConditionalPut::ETagMatch` (the default) sends `If-None-Match: *` and maps 304 and 412
  to `AlreadyExists` (`aws/mod.rs:260-272`); with `Disabled` it is `NotImplemented` (`aws/mod.rs:255-259`), so `Other`
  by the base mapping. The config key is `aws_conditional_put` (`aws/builder.rs:496`).
- AWS documents 412 for `If-None-Match: *` on an existing key, the first of racing writes wins, and a 409 when a
  delete completes before the conditional write (`PutObject` may be retried)
  ([conditional writes](https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-writes.html)). Any 409 is
  `AlreadyExists` (`client/retry.rs:171`); the base then GETs the page or `gen`, finds nothing and restarts. So the
  base's open question 3 is safe: such a 409 never becomes a `Conflict` without a stored page.
- Azure: `Create` sends `If-None-Match: *`; 412 is mapped to `AlreadyExists` for `Create` (`azure/client.rs:760-772`)
  and 409 is `AlreadyExists` anyway. The REST docs name 412 for a failed `If-None-Match` on a write ([conditional
  headers][h]).
- Seen here with signed requests: MinIO (`bitnamilegacy/minio:2025.7.23-debian-12-r5`, MinIO 2025-07-23) and RustFS
  1.0.4 answer 412 `PreconditionFailed`; Azurite 3.35.0 and 3.38.0 answer 409 `BlobAlreadyExists`. In 16 parallel
  creates of one key, each gave one 2xx and 15 failures, three times. A create after a delete succeeds on all.
- Consistency: S3 gives strong read-after-write for PUT and DELETE, and lists show completed writes and hide deletes
  ([consistency model](https://docs.aws.amazon.com/AmazonS3/latest/userguide/Welcome.html#ConsistencyModel)). Azure
  "guarantees that after the service performs an insert or update operation, subsequent read or list operations return
  the latest update" ([concurrency](https://learn.microsoft.com/en-us/azure/storage/blobs/concurrency-manage)). MinIO
  states strict read-after-write and list-after-write in standalone and distributed modes, distributed on XFS, ZFS or
  BTRFS, not ext4 or NFS ([MinIO blog][m]).
  Azurite documents none, but is one process; its README warns it is no scalable service. Emulators cannot prove the
  services' consistency: that rests on these documents.
- Errors: `RetryError` and `RequestError` are out of reach (`client/mod.rs:33`), so an HTTP status after the retries
  shows only in the text. Public: `client::HttpError` and `kind()` (`client/http/connection.rs:51-76`), reachable
  through `source()`: `Generic` → `RetryError` → `RequestError::Http` → `HttpError` (`client/retry.rs:69-73`, `129`).
- MinIO's repository has been archived (read-only) since 2026-04-25 and publishes no images: `minio/minio` and
  `quay.io/minio/minio` tags no longer resolve here. Bitnami's frozen legacy build does, and creates a bucket from
  `MINIO_DEFAULT_BUCKETS`.
- object_store's emulator mode reads Azurite's URL only from `AZURITE_BLOB_STORAGE_URL`; account mode with
  `with_endpoint("http://127.0.0.1:<port>/<account>")` signs Azurite's path style the same way
  (`azure/credential.rs:578`). Azurite takes its accounts and keys from `AZURITE_ACCOUNTS` (`name:base64 key`), which
  also turns off the default `devstoreaccount1`. Account mode differs in `list_with_offset` (`azure/mod.rs:136`):
  Azurite ignores `startFrom`, which the base's table does not use; if the built store does, the class uses emulator
  mode on port 10000.
- Managed identity: with no key, token, secret or SAS, `MicrosoftAzureBuilder` falls back to the managed identity
  (`azure/builder.rs:1046-1100`); `azure_client_id` picks a user-assigned one, and `azure_credential_type` can force
  `managed_identity` or `workload_identity`.
- No credential off the cloud: S3 falls back to instance metadata (`aws/builder.rs:1245`) and Azure to the managed
  identity (`azure/builder.rs:1092`). Off AWS or Azure both fail with a connect or timeout `HttpError`, so
  `Unavailable`, after about 3 minutes of object_store's retries.

## Decisions

1. **Features `objects-aws = ["objects", "object_store/aws"]` and `objects-azure = ["objects", "object_store/azure"]`.**
   Reason: object_store's own features, with the TLS stack the workspace already builds. Not taken: one `objects-cloud`
   (builds both clients for one cloud); the `*-base` features with `ring` (a second crypto provider in the workspace).
2. **A check the host calls: `ObjectOutputStore::check_create_only(&self) -> Result<(), OutputError>`.** It creates
   `<prefix>/probes/<32 hex>` (a random uuid) with `Create`, creates it again, and deletes it: 3 requests. A second `Ok`
   is `Other`, "the object store overwrote an object on a create-only write (PutMode::Create)"; `NotImplemented` is
   `Other` with the base's message; other errors map as in the base. After a first create that succeeded, the check
   deletes the probe whatever the second gave, and returns the first error: that of the second create, else that of the
   delete (such a store also fails `remove`). It is under `objects`, for every backend. The guide tells hosts to call it
   once at start and stop on error. Reason: an S3-compatible store that ignores `If-None-Match` answers `Ok` to every
   write, and nothing in the normal calls can see it; a disabled `Create` already fails loudly. Not taken: docs only (no
   way to find out); a check run by the store before its first write (hidden writes on every node start, and it changes
   the base's request table); refusing at `new` (a `dyn ObjectStore` does not say its configuration). It cannot prove
   atomic races or consistency: the docs say so. A crash between create and delete, or a first create that timed out but
   landed, leaves one tiny object under `probes/`, never read; ADR 0096.
3. **Cloud errors.** A `Generic` whose source chain holds an `HttpError` of kind `Connect`, `Request`, `Timeout` or
   `Interrupted` is `Unavailable`, next to the base's transient `io::Error` rule. Either rule suffices: an `HttpError`
   of kind `Decode` or `Unknown` that holds a transient `io::Error` is `Unavailable`. Otherwise `Decode`, `Unknown`, an
   HTTP status after object_store's retries (5xx, 429 and 503 included: their status is private), a 403
   (`PermissionDenied`) and a 401 (`Unauthenticated`) stay `Other`. A missing credential off the cloud gives
   `Unavailable` (Facts). The spec modifies the base's requirement "Object store errors map by cause". Code behind
   `cfg(any(feature = "objects-aws", feature = "objects-azure"))`. Reason: only the kind is public, and object_store
   already retried statuses 10 times within 3 minutes by default (`client/retry.rs:256-257`); the archiver retries
   `Other` too. A `Create` that timed out may have landed: the call is `Unavailable`, the next call gets `Conflict`,
   and the archiver reads the cursor again, so no line repeats. Not taken: parsing the status from the error's text.
4. **Tests against the emulators: a new E2E class `ObjectStoreDockerTest`, eleventh, that starts its emulators.**
   Reason: E2E already needs Docker and registry access and runs once per batch gate (ADR 0083); a service in
   `docker-compose.yml` with a URL variable would either run in every full gate (MinIO and Azurite up for each run)
   or never. Not taken: compose services with skipped tests. The full gate needs nothing new; the class runs alone with
   `CICADA_E2E_ONLY=ObjectStoreDockerTest`.
5. **Images, pinned by tag and index digest:** `bitnamilegacy/minio:2025.7.23-debian-12-r5` at
   `sha256:6dabb4a2088c9a79908de3bc05f4586c23ad2182c8908e7e3acbf61c1467fb20`, and
   `mcr.microsoft.com/azure-storage/azurite:3.38.0` at
   `sha256:c26024d62bf4a5b88a40968afd217234c00e1fc9a4790dc6105d1ca7979f6eec`; the class runs `<image>:<tag>@<digest>`.
   MinIO because Factory asked for it, and it creates its bucket by variable. Fallback: `rustfs/rustfs:1.0.4` (also
   passes, Apache-2.0 and maintained); its bucket might be made with `AmazonS3::signed_url(PUT, "")` and one plain
   request, with no hand-written signing (untested). Not taken: LocalStack (does not check signatures).
6. **Credentials.** The host builds the store, so Cicada holds none. The class makes up its own keys for MinIO
   (`MINIO_ROOT_USER`, `MINIO_ROOT_PASSWORD`) and for Azurite (an account and a base64 key in `AZURITE_ACCOUNTS`), so
   no well-known key is in the repository. They live only in `e2e/`; the guide's examples read the environment or a
   managed identity and never show test keys.

## The E2E class

- Containers `cicada-rs-e2e-obj-minio` and `cicada-rs-e2e-obj-azurite`, labelled with `CONTAINER_LABEL`, so the
  class's hooks and the suite's teardown remove them; ports chosen by Docker (`-p 127.0.0.1::9000`), read with
  `docker port`. MinIO is ready when a request on its bucket succeeds through the store (not on
  `/minio/health/live` alone, which says nothing of the bucket); Azurite when its container create succeeds.
- Azurite runs `azurite-blob --blobHost 0.0.0.0 --skipApiVersionCheck` with `AZURITE_ACCOUNTS`; the harness creates
  its blob container with one Shared Key signed request (object_store cannot create one), so `hmac`, `sha2`,
  `base64` and `chrono` are dependencies of `cicada-e2e`. The stores: `AmazonS3Builder` with endpoint, bucket, keys
  and `with_allow_http(true)`; `MicrosoftAzureBuilder` in account mode as in Facts.
- Steps, on each backend: `check_output_store`, twice under two prefixes; 8 appends after one cursor from 8 stores, each
  with its own client (one `Ok`, 7 `Conflict`, lines once); `check_create_only` passes and leaves nothing under
  `probes/`; `remove` and then a fresh container; a wrong secret gives `Other` (a 403).
- Unit tests (no Docker, in `cicada-containers`): `HttpError` of each kind inside `Generic`, and a `Decode` one holding
  an `io::Error` of kind `TimedOut` (`Unavailable`); S3 and Azure builders on a closed local port with `max_retries` 0
  give `Unavailable`; `S3ConditionalPut::Disabled` fails before any request, so it is here: `append_logs` and
  `check_create_only` give `Other` naming create-only writes; `check_create_only` on `InMemory` passes; on a wrapper
  whose `Create` overwrites, and on one whose second create fails, it gives that `Other` or error and the probe is
  deleted; on a wrapper failing the delete it gives the delete's error.

## Dependencies and checks

- Workspace: `object_store` stays `0.14.2`. `cicada-containers` gains the two features; `examples/Cargo.toml` turns
  them on for the guide's doctests; `cicada-e2e` takes `objects-aws`, `objects-azure` and `testing`. The workspace tree
  then holds both clients, so the existing one-provider check of `dependency-trees.sh` covers them.
- `feature-builds.sh`: `cargo check -p cicada-containers --features objects-aws`, and `--features objects-azure`.
- `dependency-trees.sh`: `objects-aws` builds `object_store` and `rustls` and no `native-tls` or `openssl`, and so does
  `objects-azure`; `objects` alone builds no `reqwest` (the base's no-TLS line).
- `cargo deny check advisories` reads the lock with the new crates (above). An advisory is fixed by an update or named
  in `deny.toml` with its reason, never skipped silently; none is known on 2026-12-09.
- `Crates:` of the S3 proposal is `cicada-containers, cicada-e2e, cicada-examples`, and the change runs its E2E class.
  The E2E suite now also pulls from MCR; the first run pulls about 0.9 GB of images; the class adds about 20 s.

## Docs (handoff; nothing breaks)

No doctest, link, guarantee row or skill route breaks. The handoff asks for: in the base's new section of
`docs/guide/containers.md`, building an S3 store (`AmazonS3Builder::from_env().with_bucket_name(..)`) and an Azure
store (`MicrosoftAzureBuilder::from_env().with_container_name(..)`) and handing each to `ObjectOutputStore::new`, as
`no_run` doctests; the warning to keep `aws_conditional_put` at `etag` and to call `check_create_only` at start;
what another S3-compatible store must give (`If-None-Match: *` answered atomically, read-after-write and
list-after-write, `DeleteObjects`), and that the check proves only the first in part; managed identity on Azure
(no key, `AZURE_CLIENT_ID` for a user-assigned one, workload identity on AKS); that with no credential off the
cloud, S3 tries instance metadata and Azure a managed identity, and a call fails with `Unavailable` only after about
3 minutes of retries (set the credential, or lower the store's `RetryConfig`); CA certificates in the host's image for
TLS; on versioned buckets removed outputs stay as old versions until a lifecycle rule ends them; never the emulator
keys outside tests. Also: the features in the `cicada-containers` row of `docs/architecture.md` and the `AGENTS.md`
map, the class in `e2e/README.md` (images, ports, label, `CICADA_E2E_ONLY`), and the run time in `AGENTS.md`.

## Size

Five tasks plus the finishing checks: (1) features, dependencies, both scripts, `examples/Cargo.toml`, the cloud
error mapping and its unit tests, `Disabled` included; (2) `check_create_only` with its tests and ADR 0096; (3) the
E2E class with MinIO; (4) Azurite in the class, with `AZURITE_ACCOUNTS` and its container create; (5) CHANGELOG and
`docs-handoff.md`. Finishing: the crate checks of the base's task 6
with both features alone, and `CICADA_E2E=1 CICADA_E2E_ONLY=ObjectStoreDockerTest cargo test -p cicada-e2e`.

## Open questions

1. `bitnamilegacy` gets no updates and might be removed; then the class moves to RustFS (decision 5). Which S3 store
   Factory will run goes to Factory; it does not block this design.
2. S3 Express One Zone directory buckets and Azure accounts with a hierarchical namespace are not tested; the docs
   name them as untested.

[h]: https://learn.microsoft.com/rest/api/storageservices/specifying-conditional-headers-for-blob-service-operations
[m]: https://www.min.io/blog/strict-consistency-hard-requirement-for-primary-storage
