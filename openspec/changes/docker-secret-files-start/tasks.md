# Tasks

Normal lane, `Release: now`. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add
to its section's `Fixed`). Follow `design.md`; the spec is `specs/container-docker`. The diagnosis, with logs and a
reproduction program, is in the change loop's scratchpad (`/private/tmp/claude-501/s/382925752517/scratchpad/flake/`).

- [x] 1. **The start.** Decisions 1 and 2: in `start_found` (`crates/cicada-containers/src/docker/mod.rs`), return
  after `write_all` and `shutdown()` without reading the attach to its end; the comment says why. Verify: `cargo test -p
  cicada-containers --all-features`.
- [x] 2. **The E2E step.** The step of the Tests section in `ContainerDockerTest`. Verify: run it on this Mac's Docker
  before the fix (it should fail; say how often) and after it (it passes); `AgentRunDockerTest` in full, with
  `CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture` or the classes' filter.
- [x] 3. **Changelog, handoff and finishing checks.** A `Fixed` entry naming the versions with the hang (0.28.1 to
  0.36.3) and who is hit; `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy -p
  cicada-containers -p cicada-e2e --all-targets --all-features -- -D warnings`; `bash scripts/ci/feature-builds.sh`;
  `openspec validate docker-secret-files-start --strict`; the E2E classes `ContainerDockerTest` and
  `AgentRunDockerTest`. Commit.
