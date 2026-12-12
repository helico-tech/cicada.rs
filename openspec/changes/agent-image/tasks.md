# Tasks

Normal lane. Version: 0.36.0 (or the batch's unreleased version when it is built; add to its section). Follow
`design.md`; the spec is `specs/agent-image`. Needs `agent-run` on main.

- [x] 1. **The Dockerfile.** Decisions 1 and 2: `images/agent/Dockerfile` with the `sandbox` (from `scratch`),
  `command` and `claude-code` targets, its header with the build from the tag and a user's own image, and the root
  `.dockerignore`'s comment naming both builds. Verify: `docker build --target <t> -f images/agent/Dockerfile .` for
  each target on this machine, and `docker run --rm --entrypoint /usr/local/bin/cicada-sandbox
  <command image> --version`.
- [ ] 2. **`AgentRunDockerTest`.** Decision 3: the image builds where the suite builds its sample image, the class with
  its hooks removing agent containers by name, the four steps, the teardown filter. Verify: "The command image", "The
  Claude Code image", "A completed run", "An invalid result", "A cancelled run" with
  `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e -- --nocapture`, and no
  `cicada-rs-e2e-agent-` container after it.
- [ ] 3. **Changelog, handoff and finishing checks** (ADR 0083: no gate; the batch gate runs the whole E2E suite, with
  the new class `AgentRunDockerTest`). An `Added` entry for the agent image; `docs-handoff.md` as the design's Breakage
  says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test -p cicada-e2e`
  (without `CICADA_E2E`); `cargo test -p cicada-examples --test docs`; `openspec validate agent-image --strict`.
  Commit.
