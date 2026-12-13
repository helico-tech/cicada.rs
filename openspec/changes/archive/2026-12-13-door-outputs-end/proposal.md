# Proposal

## Why

From `run-record-not-started`'s design review 2 (2026-12-13, note 5): a run's door is a container job whose outputs
sit under `{prefix}door-<id>` (`crates/cicada-agents/src/run.rs`, `door_outputs`): its `usage.json` and what the
container actor keeps of it. `RunEnd::outputs` names only the agent container's key, so a host that deletes a run's
outputs by `outputs`, without the containers' `output_retention`, never finds the door's and keeps them for good.

## What Changes

- **BREAKING** through the agent contract snapshot, under `run-record-not-started`'s `AGENTS_VERSION` 4: `RunEnd` gains
  `doorOutputs`, the key of the door's outputs, so a host finds them by the run's end.

## Decided

- Name the door's key in the end, `doorOutputs` (design, decision 1).

## Order

After `run-record-not-started`. Before `sandbox-real-run`.

## Impact

Crates: cicada-agents, cicada-e2e.
