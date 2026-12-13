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
- A new E2E scenario checks a run out of a reftable mirror, as Factory makes it, on both images.

Not in scope: the door's image, whose Alpine base stays pinned by digest; raising Claude Code.

The owner said yes (F3, 2026-12-13). It is released as 0.40.1, as soon as it lands: Factory cannot check out a run
without it.

## Lane

Release: now

## Order

After `door-without-llm-tools`.

## Impact

Crates: cicada-e2e (the images, and E2E `AgentRunDockerTest`, which builds and runs them).
