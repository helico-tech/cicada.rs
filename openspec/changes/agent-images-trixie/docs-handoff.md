# Docs handoff for agent-images-trixie

Version: 0.40.1, unreleased. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- The `command` target of `images/agent/Dockerfile` builds on `debian:trixie-slim` and `claude-code` on
  `node:24-trixie-slim` (both were bookworm), so their git is 2.47 (2.47.3 at build time), not 2.39. The runner checks a
  run's commit out with the image's own git, and the changes step clones the mirror with it too: a mirror made with
  `--ref-format=reftable`, which git reads from 2.45 on, now checks out. Claude Code stays at 2.1.346; the `sandbox` and
  `door` targets do not change. The bases stay tags, not digests: their packages are trixie's at build time, no fixed
  versions.
- Proved by the E2E step `a_run_checks_out_of_a_reftable_mirror_on_both_images` of `AgentRunDockerTest`
  (`e2e/tests/suite/agent_run_docker.rs`): a bare mirror made with `git clone --mirror --ref-format=reftable`, with two
  branches whose names differ only in case, checks out on both images with `"changes": true`, and each run's result,
  `git rev-parse HEAD` of `/work`, and its changes' base are the commit. That step needs the host's git 2.45 or later
  (listed in `e2e/README.md`, which is not docs-owned).
- No API, wire, contract, schema or guarantee change.

## 1. The own image's base and the git it needs

**Where.** `docs/guide/agents.md`, `Build an agent image`: the Dockerfile block after "Then copy the binary in, with the
user, folders and entry point of the `command` target".
**Text.** `FROM debian:bookworm-slim` becomes `FROM debian:trixie-slim`. Add a line after the block, or to the git
comment in it: "The runner checks the run's commit out with the image's own git, and builds the run's changes with it:
a mirror made with `--ref-format=reftable` needs git 2.45 or later (Debian trixie has 2.47; bookworm's 2.39 cannot read
it). The `command` and `claude-code` targets are on trixie from 0.40.1."
**Caveats.** The block is a Dockerfile, not a Rust doctest; nothing checks it.

## 2. Upgrade to 0.40.1

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.40.1` above `Upgrade to 0.40.0`.
**Text.** "Version 0.40.1 breaks no API, and the store schema, the HTTP API, the guarantees and the contracts do not
change. The `command` and `claude-code` targets of `images/agent/Dockerfile` build on Debian trixie, whose git (2.47)
reads a mirror made with `--ref-format=reftable`; on bookworm's git 2.39 such a run fails to check out. Rebuild the
`command` and `claude-code` images from v0.40.1, and an image of your own on a base with git 2.45 or later if your
mirrors use reftable (link to `../guide/agents.md#build-an-agent-image`). An image built `FROM` either
target gets trixie's packages. Nothing else changes."
**Caveats.** The bases are tags: a rebuild takes trixie's packages of that day; no fixed package version is promised.

## Blocking

None.

## Status

Ran `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test -p cicada-examples --test skill` (18 passed) and `--test docs` (11 passed),
`CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e` (14 passed, the new step included) and
`openspec validate agent-images-trixie --strict`; all pass. Both images were built and report git 2.47.3. Items 1 and 2
are proposed text; no prose is written yet.
