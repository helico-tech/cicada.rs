# Proposal

## Why

The door program (`sandbox-door`, `sandbox-door-budget`) must run beside the agent, on the run's network and on one
with a route out, holding the real key the agent never sees (ADR 0097, part 7). Split from `sandbox-door-llm` on
2026-12-12, in the change loop.

## What Changes

- The image target `door` and the `--listen` name are `sandbox-door-image`'s, split off after design review 4.
- The catalog's LLM section and `SecretStore` are `sandbox-door-catalog`'s, split off after design review 2.
- The run starts the door before the agent, on the run's network (alias `door`) and the catalog's egress network, with
  `door.json` and the key as secret files and a random run token. The run stops the door after the agent, waiting longer
  than the door's 5 seconds and its last write.
- A run spec that asks for Claude Code gets the door; a `command` run gets none.

## Decided

In `design.md`, in the change loop: the door's container has its own prefix; the run reads the secret before any
container. The catalog's LLM section and its refusals, and the catalog findings of `sandbox-door`'s reviews, are
`sandbox-door-catalog`'s.

## Order

After `sandbox-door-image`. Before `sandbox-door-llm`.

## Impact

Crates: cicada-agents, cicada-e2e.

A new container type. The docs handoff carries the door's type for the agents guide.
