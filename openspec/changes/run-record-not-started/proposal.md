# Proposal

## Why

From the code review of `agent-inputs` (2026-12-13, note 1): a run writes its record `/cicada/run.json` under its
outputs key in its `check` step (ADR 0104). A run that ends after that step and before `start` (a door's secret is
missing, a pool does not grant, the run is cancelled) leaves the record in the store for good: no container exists to
remove it, and `RunEnd::not_started` gives no `outputs` key, so the host cannot find it either
(`crates/cicada-agents/src/run.rs`, the early returns after `check`).

## What Changes

- **BREAKING** for hosts' agent contract snapshots: `AGENTS_VERSION` rises to 4, as a step is added (design,
  decision 4).

- A run that ends `notStarted` after its record was written removes it, or names its outputs key in its end so the
  host's retention finds it.

## Decided

- Remove the record before the container, give `outputs` when the remove fails and on a container that was not made
  (design, decisions 1, 1a and 2).

## Out of scope

- A door's outputs, never named by `RunEnd::outputs`: `door-outputs-end`.
- Two leaks accepted (design, decision 5): a record write that landed but answered an error, and a `check` step run
  again after a crash that answers refused.

## Order

After `transcript-failed-detail`. Before `door-outputs-end`.

## Impact

Crates: cicada-agents.
