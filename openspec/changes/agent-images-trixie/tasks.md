# Tasks

Normal lane, not breaking, `Release: now`. Version: 0.40.1, a new section `## 0.40.1 — unreleased` (the builder's
brief has every version place). Follow `design.md`; the spec is in `specs/`. No Docker E2E run of anything but
`AgentRunDockerTest` while you build, and only one at a time.

- [x] 1. **The images** (`images/agent/Dockerfile`). Decisions 1 and 2: `command` on `debian:trixie-slim`,
  `claude-code` on `node:24-trixie-slim`, tags alone; nothing else in the stages changes. Verify: `docker build
  --target command` and `--target claude-code -f images/agent/Dockerfile .` from the repository root, and `git
  --version` in each image says 2.45 or later.
- [x] 2. **The reftable scenario** (`cicada-e2e`). Decision 3 in `e2e/tests/suite/agent_run_docker.rs`: the bare
  reftable mirror with two branches whose names differ only in case, made by the host's git with a panic that names
  git 2.45 when `--ref-format=reftable` fails; one command run on each image with `"changes": true` and the result
  under a schema; registered in the class. The host-git need in `e2e/README.md`, next to the other prerequisites of
  `AgentRunDockerTest`. Verify: the scenario of `specs/agent-image`.
- [x] 3. **Changelog, handoff and finishing checks.** The CHANGELOG line and `docs-handoff.md` as the Breakage section
  says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test -p
  cicada-examples --test skill`; `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e --
  --nocapture` (E2E class `AgentRunDockerTest`); `openspec validate agent-images-trixie --strict`. Commit.
