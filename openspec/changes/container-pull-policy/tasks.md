# Tasks

Normal lane, two siblings grouped (ADR 0083): the pull policy and sysctls. Version: 0.28.0 (the unreleased batch).
Follow `design.md`; the specs are `specs/container-runtime/spec.md` and `specs/container-docker/spec.md`.

- [ ] 1. **The spec fields and the fake.** `PullPolicy` (`IfMissing` default, `Never`, `Always`; `#[non_exhaustive]`)
  and `ContainerSpec::pull`; `ContainerSpec::sysctls`; both in `Debug` and `new`. A shared check of sysctl names and
  values (decision 3, the namespaced set) that both runtimes run first in `create`. The fake records both and runs the
  check. Verify: unit tests for the default, each allowed prefix and name, refused names (`vm.swappiness`, empty,
  whitespace, `=`), a value with a space accepted and one with a control character refused; `cargo test -p
  cicada-containers --all-features`.
- [ ] 2. **Docker: the pull policy.** `create` that makes a container: `IfMissing` as today; `Never` fails with
  `ImageNotFound` for a missing image without a pull; `Always` pulls first and fails with the pull's error. `create` of
  an existing container pulls nothing. Pure parts in `docker/map.rs`. Verify: map unit tests; `cargo test -p
  cicada-containers --all-features`.
- [ ] 3. **Docker: sysctls.** Passed as `HostConfig.Sysctls`. Verify: a map unit test of the create body.
- [ ] 4. **E2E of both.** In `e2e/tests/suite/container_docker.rs`, the pull and sysctl cases of the design's E2E
  section. Label everything for the suite's sweep. Verify: `CICADA_E2E=1 CICADA_E2E_ONLY=ContainerDockerTest cargo test
  -p cicada-e2e -- --nocapture`.
- [ ] 5. **The isolation probe fix** (decision 5): the isolated network's inspect has no gateway and the probe has no
  default route; the plain internal control stays; the comment says why. Verify: the same E2E class.
- [ ] 6. **Changelog and docs handoff.** Two Added lines under `## 0.28.0 — unreleased`; `docs-handoff.md` from the
  design's "Docs this breaks"; no edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p
  cicada-examples --test docs`.
- [ ] 7. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-containers
  -p cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test -p cicada-containers --all-features`;
  `openspec validate container-pull-policy --strict`; commit.
