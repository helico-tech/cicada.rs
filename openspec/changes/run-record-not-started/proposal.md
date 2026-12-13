# Proposal

## Why

From the code review of `agent-inputs` (2026-12-13, note 1): a run writes its record `/cicada/run.json` under its
outputs key in its `check` step (ADR 0104). A run that ends after that step and before `start` (a door's secret is
missing, a pool does not grant, the run is cancelled) leaves the record in the store for good: no container exists to
remove it, and `RunEnd::not_started` gives no `outputs` key, so the host cannot find it either
(`crates/cicada-agents/src/run.rs`, the early returns after `check`).

## What Changes

- A run that ends `notStarted` after its record was written removes it, or names its outputs key in its end so the
  host's retention finds it.

## To decide

- Remove the record (one more store call on the way out, which can fail too) or give `outputs` in those ends.

## Order

After `transcript-failed-detail`. Before `sandbox-door-command`.

## Impact

Crates: cicada-agents.
