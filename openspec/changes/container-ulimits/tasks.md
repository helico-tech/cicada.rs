# Tasks

Normal lane. Version: 0.29.2, set as builder.md (Version) says. Follow `design.md`; the specs are
`specs/container-runtime/spec.md` and `specs/container-docker/spec.md`. Factory's ask (issue 0091).

- [ ] 1. **The field and its check.** `Ulimit` and `ContainerSpec::ulimits` with their docs (decisions 1, 3 and 7),
  `check_ulimits` (decision 2), `Debug`. Verify: `cargo test -p cicada-containers --all-features spec`.
- [ ] 2. **Docker and the fake.** The `HostConfig.ulimits` mapping in `docker/map.rs` (decision 4), the check in
  `DockerRuntime::create` and in the fake runtime (decision 5), and the docs of the fake and of
  `ContainerRuntime::create`. Verify: `cargo test -p cicada-containers --all-features`.
- [ ] 3. **E2E.** The step in `e2e/tests/suite/container_docker.rs` of the design's Tests, and its name in the file's
  scenario list. Verify: `CICADA_E2E=1 CICADA_E2E_ONLY=ContainerDockerTest cargo test -p cicada-e2e -- --nocapture`.
- [ ] 4. **Changelog and handoff.** An Added line under `## 0.29.2 — unreleased`; `docs-handoff.md` from the design's
  Docs section. No edit to `README.md`, `AGENTS.md`, `e2e/README.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-containers
  -p cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test -p cicada-containers --all-features`; the
  `ContainerDockerTest` E2E class; `openspec validate container-ulimits --strict`; commit.
