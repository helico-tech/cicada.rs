# Tasks

Normal lane. Version: the one the change loop gives you (builder.md, Version). Follow `design.md`; the specs are
`specs/container-runtime/spec.md` and `specs/container-docker/spec.md`. Run the crate's tests with every feature:
`cargo test -p cicada-containers --all-features`.

- [x] 1. **The type, the trait call and the fake.** `NetworkInfo` (`#[non_exhaustive]`, public `name`, `internal`,
  `isolated`, `labels`; `NetworkInfo::new(name)`) and `ContainerRuntime::inspect_network(name)` with its default
  (`Unsupported`) and a doc that names `None` for a missing network and the errors (decisions 1–4). `FakeRuntime`
  answers from its stored specs, logs the call, and gets `Method::InspectNetwork` (decision 5). Verify: unit tests for
  each scenario of `specs/container-runtime/spec.md`, including a hand-written runtime that keeps the default;
  `cargo test -p cicada-containers --all-features`.
- [ ] 2. **The Docker backend.** In `docker/map.rs`, a pure function from an inspected network, the asked name and the
  agreed API version to `Option<NetworkInfo>`: a network whose name differs is `None`, flags from `network_flags`,
  `isolated` false below 1.48 (decision 4). `inspect_network` in `docker/mod.rs` maps a 404 to `None`.
  `ensure_network` keeps its behaviour, including on an old daemon. Verify: map unit tests for the id-prefix case,
  API 1.47 and 1.48, labels, and a network without options; `cargo test -p cicada-containers --all-features`.
- [ ] 3. **E2E.** In `e2e/tests/suite/container_docker.rs`, the cases of the design's E2E section: a missing name is
  `None` and still missing afterwards; an internal, isolated network with a label reports both flags and the label; a
  plain network reports both flags false. Label everything for the suite's sweep. Verify:
  `CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture`.
- [ ] 4. **Changelog and docs handoff.** An Added line under the unreleased heading of `CHANGELOG.md`:
  `inspect_network` and `NetworkInfo`, `isolated` false on Docker older than 28, and that a host's own runtime gets the
  default. `docs-handoff.md` carries the text from the design's "Docs this breaks"; nothing blocks. No edit to
  `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks.** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets`,
  `cargo test --workspace`, `openspec validate container-network-inspect --strict`, commit, then
  `python3 scripts/gate.py run --e2e` (the change touches `e2e/`).
