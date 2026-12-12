# Proposal

## Why

The door needs its config and the real key: the models and their prices, the betas, the budget, the upstream, and a
place the key comes from that is never the spec or the agent (ADR 0097). Split from `sandbox-door-container` after its
design review 2 (2026-12-12, in the change loop); one builder may take both (ADR 0083).

## What Changes

- The catalog's LLM section, checked by the door's own check of the `door.json` it gives, and carried to the run in the
  policy's answer.
- A `claudeCode` spec is refused without an LLM, or with a model the catalog does not list; one without a model runs
  the catalog's default model.
- `SecretStore`, with `FolderSecrets` for Docker's and Kubernetes' secret folders, given to `AgentRuns`.

## Out of scope

Starting the door (`sandbox-door-container`), pointing Claude Code at it (`sandbox-door-llm`), a spec's own budget and
reading `usage.json` (`sandbox-door-usage`), server tools (`sandbox-door-egress`), and checking that the egress network
exists.

## Order

After `sandbox-network`. Before `sandbox-door-container`.

## Impact

Crates: cicada-agents, cicada-sandbox.

New catalog fields, a new field of `Resolved`, new public types. The docs handoff carries the LLM section and the
secret store for the agents guide.
