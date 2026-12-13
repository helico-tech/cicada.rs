# Proposal

## Why

The agent image's `command` and `claude-code` targets are built on Debian bookworm (`debian:bookworm-slim`,
`node:24-bookworm-slim` in `images/agent/Dockerfile`), whose git is 2.39. The runner checks a run's commit out of the
mounted mirror with the image's git (`check_out` in `crates/cicada-sandbox/src/runner.rs`). Factory's mirrors use
`--ref-format=reftable` (refs that differ only in case, from GitLab merge requests), which git reads from 2.45 on, so
no run of Factory's can check out (Factory, 2026-12-13).

## What Changes

- Both targets move to Debian trixie (`debian:trixie-slim`, `node:24-trixie-slim`), whose git is 2.47; the agents
  guide names the git version a host's own image needs for the checkout.

## To decide

- The owner's yes (F3), and whether it rides in 0.39.0.
- Whether the images pin their bases by digest, as the door's Alpine base is.

## Order

After `door-without-llm-tools` (moved to the end until the owner answers F3; back to the front on a yes).

## Impact

Crates: none (the images; E2E `AgentRunDockerTest` builds and runs them).
