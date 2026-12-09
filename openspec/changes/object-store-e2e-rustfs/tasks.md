# Tasks

Fast lane, tests only. Version: the unreleased one `python3 scripts/status.py` names. Follow `proposal.md`.

- [ ] 1. **RustFS in the class.** In `e2e/tests/suite/object_store_docker.rs`, replace `bitnamilegacy/minio` with RustFS
  (`rustfs/rustfs:1.0.4`, which the design of `object-output-store-s3` saw pass; pinned by tag and digest), with an
  access key and secret the class makes up, on a port Docker picks, labelled as today. Create its bucket from the class:
  first try `AmazonS3::signed_url` for a `PUT` of the bucket root, as the design of `object-output-store-s3` noted
  (untested); if RustFS refuses it, sign the one request in the class, as it does for Azurite's container. RustFS is
  ready when a request on its bucket succeeds. Every S3 step of the class stays as it is, including `check_create_only`
  and the header over 4 KiB. Verify: `CICADA_E2E=1 CICADA_E2E_ONLY=ObjectStoreDockerTest cargo test -p cicada-e2e --
  --nocapture`, twice, with no container left after.
- [ ] 2. **README, changelog and handoff.** `e2e/README.md` names RustFS and why (MinIO archived, no images). A Changed
  line (tests only) under the unreleased version in `CHANGELOG.md` (see builder.md, Version). `docs-handoff.md`: the
  guide's sentence that names the emulators, if any, now names RustFS. Verify: `cargo test -p cicada-examples --test
  docs`.
- [ ] 3. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-e2e --all-targets
  -- -D warnings`; `cargo deny check advisories`; the class alone as in task 1; `openspec validate
  object-store-e2e-rustfs --strict`; commit. E2E: the class `ObjectStoreDockerTest`; the batch gate runs the suite.
