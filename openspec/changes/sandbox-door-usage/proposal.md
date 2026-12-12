# Proposal

## Why

The door counts what a run spends and refuses past its budget, writing `/out/usage.json` (`sandbox-door-budget`); the
run must read it, end `budgetExceeded` when the door refused for the budget, and report the usage and cost in its end.
Split from `sandbox-door-llm` on 2026-12-12, in the change loop.

## What Changes

- A run's budget in its spec, bounded by the catalog's maximum.
- The run reads the door's `usage.json` after the door stopped: its usage and cost go into `RunEnd`, and a run whose
  door refused for the budget ends `budgetExceeded`, a new outcome.
- An E2E test: the run's end holds the usage its door counted.

## Decided

In `design.md`, in the change loop (2026-12-12): the budget inside the `claudeCode` harness, capped by the catalog's new
`max`; `budgetExceeded` replaces a `failed` or `invalidOutput` end, never a `completed` one; a missing `usage.json`
leaves the end as it is, without usage; the E2E checks the usage, not a spent budget.

## Out of scope

A spent budget in Docker (no upstream there; the door's own tests cover it); server tools (`sandbox-egress-catalog`).

## Order

After `sandbox-door-llm`. Before `sandbox-door-egress`.

## Impact

Crates: cicada-agents, cicada-e2e.

A new outcome of `RunEnd` and a new field of the run spec: the agent type's version rises. The docs handoff carries the
outcome for the agents guide.
