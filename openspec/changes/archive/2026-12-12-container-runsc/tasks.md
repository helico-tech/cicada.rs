# Tasks

Normal lane. Version: 0.36.1 (the batch's unreleased version; add to its section). Follow `design.md`; the specs are
`specs/container-runtime` and `specs/agent-spec`.

- [x] 1. **`cicada-containers`.** Decisions 1 and 2: `ContainerSpec::runtime`, the public `check_runtime_name` called
  by the spec's check, `HostConfig.Runtime` on Docker with an unknown name as `InvalidSpec`, the fake's check and
  record; the field's rustdoc with decision 3's `--overlay2=none`. Verify: "A malformed name" on the fake and in
  `docker/map.rs`'s pure tests; `cargo test -p cicada-containers --all-features`.
- [x] 2. **`cicada-agents`.** Decisions 3, 4 and 5: `ImageConfig::runtime` checked when the catalog is built,
  `ResolvedImage::runtime` set on the agent container's spec, the `noEndFile` message's hint when a runtime is set,
  `AGENTS_VERSION` raised by one, the snapshots recorded again, the rustdoc line on the read-only root reworded.
  Verify: "An image under runsc", "A malformed runtime in the catalog", "A spec that names a runtime";
  `cargo test -p cicada-agents --all-features`.
- [x] 3. **E2E, changelog, handoff and finishing checks.** Decision 6's step in `ContainerDockerTest`, run with
  `CICADA_E2E=1 CICADA_E2E_ONLY=ContainerDockerTest cargo test -p cicada-e2e -- --nocapture` (the batch gate runs the
  whole suite). An `Added` entry; `docs-handoff.md` as the design's Breakage says. `cargo fmt --all --check`;
  `cargo clippy --workspace --all-targets -- -D warnings`; `bash scripts/ci/dependency-trees.sh`;
  `cargo test -p cicada-examples --test docs` and `--test skill`; `openspec validate container-runsc --strict`. Commit.
