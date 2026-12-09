# Docs handoff for object-output-store-s3

With its grouped sibling `object-output-store-azure` (ADR 0083): one handoff covers both.

Version: 0.33.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-containers` gains two features and one method; nothing breaks.

- `objects-aws` and `objects-azure` turn on `object_store`'s S3 and Azure Blob backends (each also turns on
  `objects`), on the rustls with aws-lc-rs that the workspace already builds: no native-tls, no OpenSSL. The S3 builder
  is `cicada_containers::object_store::aws::AmazonS3Builder`, the Azure one
  `cicada_containers::object_store::azure::MicrosoftAzureBuilder`.
- `ObjectOutputStore::check_create_only(&self) -> Result<(), OutputError>` (ADR 0096, under `objects`, every backend):
  creates `<prefix>/probes/<32 hex digits>` with `PutMode::Create`, creates it again, and deletes it, 3 requests. It
  succeeds only when the second create fails with `AlreadyExists`; a second create that succeeds, or a refused `Create`,
  is `Other` naming create-only writes. It deletes the probe whatever the second create gave and returns the first
  error. The store never runs it on its own.
- Error mapping with either feature: a failure whose cause holds an `object_store::client::HttpError` of kind `Connect`,
  `Request`, `Timeout` or `Interrupted` is `Unavailable`. A 401, a 403, `Decode`, `Unknown` and any HTTP status left
  after object_store's own retries (5xx and 429 included) stay `Other`.
- `examples/Cargo.toml` turns on `objects-aws` and `objects-azure`, so the guide's doctests below compile.
- The E2E suite has an eleventh class, `ObjectStoreDockerTest` (MinIO and Azurite); `e2e/README.md` has its entry
  (written with this change; that file is not protected).

Tests: in `crates/cicada-containers/src/outputs/objects/tests.rs`, `an_http_error_maps_by_its_kind`,
`no_server_behind_an_s3_store_is_unavailable`, `no_server_behind_an_azure_store_is_unavailable`,
`s3_without_conditional_writes_fails_with_other_before_any_request` and the `check_create_only_*` tests; in
`e2e/tests/suite/object_store_docker.rs`, the class `ObjectStoreDockerTest`. The rustdoc of `ObjectOutputStore` and
of `check_create_only` hold the reference text.

## 1. An S3 or Azure store, and the check at start

**Where.** `docs/guide/containers.md`, the section of `ObjectOutputStore` (`Share outputs between nodes`), after its
`LocalFileSystem` paragraph, as a sub-heading such as `On S3 or Azure Blob`.
**Text.** From 0.33.2 the features `objects-aws` and `objects-azure` of `cicada-containers` turn on object_store's S3
and Azure Blob backends. The host builds the object store from its own configuration (environment, instance role,
managed identity), so Cicada holds no credential, then gives it to `ObjectOutputStore::new`. Call `check_create_only`
once at start and stop on an error: it finds a store that would overwrite on a create-only write and so lose lines
without an error. Two `no_run` blocks (they need a bucket and credentials); both compile with the features
`examples/Cargo.toml` turns on (checked in a scratch file of `cicada-examples` before this handoff):

```rust,no_run
use std::sync::Arc;

use cicada_containers::ObjectOutputStore;
use cicada_containers::object_store::aws::AmazonS3Builder;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
// AWS_REGION, AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY or the instance's role; keep `aws_conditional_put` at `etag`.
let s3 = AmazonS3Builder::from_env().with_bucket_name("factory-outputs").build()?;
let store = ObjectOutputStore::new(Arc::new(s3), "outputs");
store.check_create_only().await?; // once at start: stop when the bucket loses create-only writes
# Ok(())
# }
```

```rust,no_run
use std::sync::Arc;

use cicada_containers::ObjectOutputStore;
use cicada_containers::object_store::azure::MicrosoftAzureBuilder;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
// AZURE_STORAGE_ACCOUNT_NAME, and a key, a secret or the managed identity (AZURE_CLIENT_ID for a user-assigned one).
let azure = MicrosoftAzureBuilder::from_env().with_container_name("factory-outputs").build()?;
let store = ObjectOutputStore::new(Arc::new(azure), "outputs");
store.check_create_only().await?;
# Ok(())
# }
```

**Caveats.**
- S3: keep `aws_conditional_put` (`AWS_CONDITIONAL_PUT`) at its default `etag`. With `S3ConditionalPut::Disabled`,
  every append and every first write of a container, and `check_create_only`, fail with `Other` naming create-only
  writes; nothing is lost, but nothing is stored either.
- Another S3-compatible store must answer `If-None-Match: *` on a PUT atomically (one of racing writers wins, the
  others get 412 or 409), give read-after-write and list-after-write, and support `DeleteObjects`. `check_create_only`
  proves only the first, and only that the condition is honoured once, not under a race; the rest rests on the store's
  documents. MinIO and Azurite pass the E2E class; AWS S3 and Azure Blob document all three. S3 Express One Zone
  directory buckets and Azure accounts with a hierarchical namespace are not tested.
- `check_create_only` writes under `<prefix>/probes/`, which needs the put and delete rights that `append_logs` and
  `remove` need anyway. A crash between its create and delete, or a first create that timed out after it landed,
  leaves one small object there; nothing reads it, `remove` does not touch it, and a host may delete it or let a
  lifecycle rule do so.
- No credential off the cloud: S3 then tries the instance metadata endpoint and Azure a managed identity; off AWS or
  Azure both fail only after about 3 minutes of object_store's retries, and the call is `Unavailable`. Set the
  credential, or lower the store's retries with `with_retry(RetryConfig { .. })`.
- Errors: a failed connection, a failed request, a timeout or an interrupted request is `Unavailable`; a 401 or 403
  (wrong key or missing right) and an HTTP status left after object_store's own retries (it retries 5xx and 429 up to
  10 times within 3 minutes by default) are `Other`. Cicada's archiver retries both.
- TLS needs the CA certificates in the host's image (for example `ca-certificates` on Debian), as reqwest verifies with
  the platform's store.
- On a versioned bucket, removed outputs stay as old versions until a lifecycle rule ends them.
- Never use emulator keys (Azurite's well-known account, MinIO's defaults) outside tests.

## 2. Managed identity on Azure

**Where.** `docs/guide/containers.md`, the same sub-heading, after the Azure example.
**Text.** With no key, token, client secret or SAS, `MicrosoftAzureBuilder` falls back to the managed identity of the VM
or container; set `AZURE_CLIENT_ID` (or `with_client_id`) for a user-assigned identity. On AKS with workload identity,
`AZURE_FEDERATED_TOKEN_FILE`, `AZURE_CLIENT_ID` and `AZURE_TENANT_ID` are read by `from_env`;
`azure_credential_type` (`AZURE_CREDENTIAL_TYPE`) can force `managed_identity` or `workload_identity`. The identity needs
a data role on the container, such as Storage Blob Data Contributor.
**Caveats.** Managed identity was not tested here (no Azure account in the suite); it is object_store's own path.

## 3. Architecture and the agent map

**Where.** `docs/architecture.md`, the `cicada-containers` row of the crate table; `AGENTS.md`, the `crates/cicada-containers`
row of the map, and the E2E line of Build and test.
**Text.** Architecture: after the `ObjectOutputStore` clause, "on S3 behind `objects-aws` and on Azure Blob behind
`objects-azure`; `check_create_only`, which a host calls at start, writes one probe under `<prefix>/probes/` (ADR
0096)". AGENTS.md map: name `ObjectOutputStore` (`outputs/objects.rs`) behind `objects`, `objects-aws` and
`objects-azure`, if the row lists the outputs. Build and test: the E2E line says "~3 min"; the new class adds about
20 s, and the first run pulls about 0.9 GB of images, MCR's Azurite among them.

## 4. The E2E entry (done here)

**Where.** `e2e/README.md`, written with this change (not a protected file): the class's entry after
`ContainerDockerTest`, the class list of Run the suite, and the hand removal of its containers.
**Text.** Nothing to write; listed so the docs session knows it changed.

## Blocking

None. No doctest, link, guarantee row or skill route breaks.

## Status

Checks run, all passing: `cargo fmt --all --check`; clippy of `cicada-containers` and `cicada-e2e` with all features;
`cargo test -p cicada-containers --all-features`; `cargo check -p cicada-containers` with no feature and with each of
`testing`, `docker`, `objects`, `objects-aws` and `objects-azure` alone; `cargo test -p cicada-examples --doc`,
`--test docs` and `--test skill`; `bash scripts/ci/dependency-trees.sh`; `cargo deny check advisories`; the script
tests; `openspec validate object-output-store-s3 --strict`; and `ObjectStoreDockerTest` alone (12 passed). The two Rust blocks above are proposed text; they were
compiled in a scratch file of `cicada-examples` with the features this change turns on, then the file was removed. No
prose in protected files is written yet.
