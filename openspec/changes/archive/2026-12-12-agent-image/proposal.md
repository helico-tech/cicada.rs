# Proposal

## Why

`agent-run` runs the agent container on the fake runtime. A user needs an image with `cicada-sandbox` in it, and the
line needs one real run in Docker. From the design review of `sandbox-runner` (2026-12-12): the image is the first
change's that runs the binary in Docker. Split from `agent-run` on 2026-12-12.

## What Changes

- A documented Dockerfile stage that builds a static Linux binary of `cicada-sandbox` from the tag: where the stage
  comes from and its build context, the root `.dockerignore`.
- An example agent image: Node, Claude Code pinned, `git`, a user that is not root, `/work` and `/out` owned by it,
  the runner as the entrypoint so it is process 1.
- Their build in E2E, and one command run through `agent-run` on Docker: a result, an invalid result, a stop.
- No published image: a user builds it from the tag.

## Order

After `agent-run`. Before `sandbox-changes`.

## Impact

Crates: cicada-agents, cicada-e2e.

E2E class: a new one for the agent run. The docs handoff adds building the image to the crate's guide.
