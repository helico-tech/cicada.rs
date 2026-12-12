# Proposal

## Why

The agent sandbox (ADR 0097) is a ready-made run: one spec in, one answer out. This change builds the run itself in
the new crate `cicada-agents`, on Cicada's container actor, with the agent container on no network. Command runs work
from this change on; agent runs that need the LLM wait for `sandbox-door-llm`.

## What Changes

- A new crate `cicada-agents`, depending on `cicada-containers`.
- `RunSpec`: plain JSON with the harness, the image (a catalog name), the prompt, the instructions, the inputs by
  value, the mounts and Git checkout, the limits and the output schema.
- `RunPolicy` and the ready-made `Catalog`: images, mounts and limits, and the trifecta marks (`private`,
  `untrusted`, `exit`) for the later parts. A refusal names its rule.
- The run, a flow under the host's type name: check the spec; take a permit and a place when the host gives pools;
  start the agent container as a container actor child; wait for its end; remove it; answer once with `RunEnd`
  (`completed`, `refused`, `notStarted`, `timedOut`, `invalidOutput`, `failed`, `stopped`), the session id, the
  output store's key and the usage. Cancelling removes the container. No retries.
- Tests on virtual time with `TestActors` and `FakeRuntime`.

## To decide

- The catalog's format: Rust values, TOML, or both.
- The flow's steps and their journal, so later changes add the network and the door without a new contract, or with
  `type-versions`.
- The labels and child keys the run gives its children (`actor-labels`, `actor-child-key`).

## Findings to take

From the design review of `sandbox-runner` (2026-12-12): the image is this change's. A Dockerfile stage that builds
a static Linux binary of `cicada-sandbox` from the tag (where the stage comes from, its build context and a
`.dockerignore`), an example agent image (Node, Claude Code pinned, `git`, a user that is not root, `/work` and `/out`
owned by it, the runner as the entrypoint so it is process 1), and their build in this change's E2E. No published
image: a user builds it from the tag. The run checks `/out/result.json` again on the node, as the agent can write it.

## Out of scope

- The network and the door: `sandbox-door-llm`.
- The follower and live transcripts: `agent-transcripts`.
- Inputs by reference: `agent-inputs`.

## Order

After `sandbox-mcp`. Before `sandbox-changes`.

## Impact

Crates: cicada-agents.

A new crate and its workspace entry; a new flow contract under the host's type name. The docs handoff carries a guide
for the crate.
