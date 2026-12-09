# Tasks

Siblings grouped by ADR 0083: these tasks build `object-output-store-s3` and `object-output-store-azure`; both are
archived together. Version: the unreleased one `python3 scripts/status.py` names (0.33.2 if 0.33.1 is out). Follow
`design.md`, ADR 0095 and ADR 0096. Start after `object-output-store` has landed on `main`.

- [x] 1. **Features and cloud errors** (design: Decisions 1 and 3, Dependencies and checks). The features `objects-aws`
  and `objects-azure` of `cicada-containers`, `examples/Cargo.toml` turning both on, `scripts/ci/feature-builds.sh` and
  `dependency-trees.sh` as the design lists them, and the cloud error mapping through the public `HttpError` (either
  rule is enough; a 401 or 403 is `Other`). Unit tests: each `HttpError` kind inside `Generic`, a `Decode` one holding a
  `TimedOut` `io::Error`, S3 and Azure builders on a closed local port with `max_retries` 0, and
  `S3ConditionalPut::Disabled` giving `Other` naming create-only writes before any request. Verify: `cargo test -p
  cicada-containers --features objects-aws,objects-azure,testing --lib outputs`; `cargo check -p cicada-containers
  --features objects-aws` and `--features objects-azure`; `bash scripts/ci/dependency-trees.sh`.
- [x] 2. **`check_create_only`** (Decision 2, ADR 0096). Under `objects`: create the probe under `<prefix>/probes/`
  twice, delete it whatever the second create gave, then return the first error. Rustdoc says to call it once at start.
  While there, the rustdoc of `ObjectOutputStore` names a file replaced between its header reads among the causes of a
  restart. Tests on `InMemory` (passes, nothing left under `probes/`), on a wrapper whose `Create` overwrites, on one
  whose second create fails, and on one failing the delete. Verify: as task 1.
- [x] 3. **The E2E class with MinIO** (design: The E2E class). `ObjectStoreDockerTest` in `e2e/`, with
  `bitnamilegacy/minio` pinned by tag and digest, on a port Docker picks, labelled for the suite's teardown, ready when
  a request on its bucket succeeds. Steps: `check_output_store` twice under two prefixes; 8 stores appending after one
  cursor (one `Ok`, 7 `Conflict`, lines once); `check_create_only`, leaving nothing under `probes/`; `remove`, then a
  fresh container; a wrong secret gives `Other`; a file whose header is over 4 KiB is listed by `files`, so the backend
  honours `If-Match` on a ranged GET (code review of `object-output-store`). Verify: `CICADA_E2E=1
  CICADA_E2E_ONLY=ObjectStoreDockerTest cargo test -p cicada-e2e -- --nocapture`.
- [x] 4. **Azurite in the class.** `mcr.microsoft.com/azure-storage/azurite` pinned by tag and digest, with an account
  and key the class makes up through `AZURITE_ACCOUNTS` (no well-known key in the repository), its blob container
  created with one Shared Key signed request, and the steps of task 3. `e2e/README.md` gets the class's entry. Verify:
  as task 3.
- [x] 5. **Changelog and handoff.** An Added entry under the unreleased version in `CHANGELOG.md` (see builder.md,
  Version), naming ADR 0096, both features and the tests. `docs-handoff.md` for the docs session as the design's Docs
  section lists it (S3 and Azure examples as `no_run` doctests, the conditional-write warning and the call to
  `check_create_only`, the off-cloud credential fallback and its delay, what another S3-compatible store must give,
  managed identity on Azure, the architecture row and the `AGENTS.md` map). Verify: `cargo test -p cicada-examples
  --test docs`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-containers -p
  cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test -p cicada-containers --all-features`; `cargo
  check -p cicada-containers` with each of `testing`, `docker`, `objects`, `objects-aws` and `objects-azure` alone and
  with none; `cargo test -p cicada-examples --doc` and `--test docs`; `cargo deny check advisories`; `python3 -m
  unittest discover -s scripts -p 'test_*.py'`; `openspec validate object-output-store-s3 --strict`; the E2E class alone
  as in task 3; commit. E2E: the new class `ObjectStoreDockerTest`; the batch gate runs the suite.
