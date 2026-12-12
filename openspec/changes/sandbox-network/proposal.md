# Proposal

## Why

ADR 0097 gives each agent run a network of its own, where the door will be the agent's only route out. Today the agent
container has no network at all (`Networking::None`, `crates/cicada-agents/src/container.rs`). Split from
`sandbox-door-llm` on 2026-12-12, in the change loop, as the first of four small changes.

## What Changes

- The run makes a Docker network of its own, `internal` and `isolated`, named and labelled after the run, and attaches
  the agent container to it with no route out; nothing else is on it yet, so the agent reaches no host, as today.
- The run removes the network after the container, at its end and on cancel; a sweep removes one left behind.
- **BREAKING** for a host: agent runs need Docker 28 or later (isolated networks), where the container runtime alone
  needs 25.

## To decide

- How the run removes one network: `cicada-containers` removes networks only by `sweep(label)` today.
- Where the run checks the Docker version: at the node's start, or when a run starts.

## Order

After `sandbox-door-budget`. Before `sandbox-door-container`.

## Impact

Crates: cicada-agents, cicada-containers, cicada-e2e.

The E2E class `AgentRunDockerTest` runs on a run's network. The docs handoff carries the Docker 28 requirement.
