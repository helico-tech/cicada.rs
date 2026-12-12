# Tasks

Normal lane. Version: the one the loop names (the batch after 0.34.0). Follow `design.md`; the specs are
`specs/container-runtime` and `specs/container-docker`.

- [ ] 1. **The method and its types.** Decisions 1, 2 and 5: `FollowedLine` (`line`, `next`; `#[non_exhaustive]`,
  `new`), `pub type LogFollow`, and `ContainerRuntime::follow_logs` with a default failing with `Unsupported`; rustdoc
  as `logs_since` has (what it is for, the end, `inspect` after it, not in a turn, the limits it shares).
  `futures-core` becomes a plain dependency of the crate. Verify: a runtime without the method fails with
  `Unsupported` (as the older-runtime test in `fake.rs`).
- [ ] 2. **The fake.** Decision 6: the follow of `FakeRuntime`, `Method::FollowLogs` for `fail_next`, and
  `fail_follows(name, kind)`. Verify: tests on the fake for every scenario of "A log can be followed", the cursor kept
  and given to `logs_since` included, and one for `fail_follows`. Run `cargo test -p cicada-containers --features
  testing`.
- [ ] 3. **Docker.** Decisions 3 and 6: `DockerRuntime::follow_logs` with follow and timestamps from the cursor's
  second, the cursor's skip, and a client without a request timeout. Verify: in the E2E class `ContainerDockerTest`,
  the scenarios of `specs/container-docker` (a pause of a few seconds, driver `none`), a removed container's stream
  ending, and the `next` of a followed line giving the same lines with `logs_since`. Run that class with
  `CICADA_E2E=1 CICADA_E2E_ONLY=ContainerDockerTest cargo test -p cicada-e2e -- --nocapture`.
- [ ] 4. **Changelog and handoff.** `CHANGELOG.md` under the loop's version, Added. `docs-handoff.md` (template in
  `.claude/skills/change-loop/builder.md`) from the design's Breakage section. No edit to `README.md`, `AGENTS.md` or
  the guides. Verify: `cargo test -p cicada-examples --doc` and `--test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo check -p cicada-containers` alone and with each of its features; `cargo test -p cicada-containers
  --all-features`; `cargo test --workspace`; `openspec validate container-follow --strict`. E2E class affected:
  `ContainerDockerTest`; the batch gate runs the suite. Commit.
