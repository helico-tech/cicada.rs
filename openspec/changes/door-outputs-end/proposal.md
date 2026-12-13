# Proposal

## Why

From `run-record-not-started`'s design review 2 (2026-12-13, note 5): a run's door is a container job whose outputs
sit under `{prefix}door-<id>` (`crates/cicada-agents/src/run.rs`, `door_outputs`): its `usage.json` and what the
container actor keeps of it. `RunEnd::outputs` names only the agent container's key, so a host that deletes a run's
outputs by `outputs`, without the containers' `output_retention`, never finds the door's and keeps them for good.

## What Changes

- A run's end lets the host find its door's outputs, or the run removes them once it has read the door's usage.

## Decided

- Name the door's key in the end, `doorOutputs` (design, decision 1).

## Order

After `run-record-not-started`. Before `sandbox-real-run`.

## Impact

Crates: cicada-agents, cicada-e2e.
