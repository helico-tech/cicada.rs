# Proposal: sandbox-door-budget

## Why

The door of `sandbox-door` lets the agent reach the LLM, but a run must also stop spending at its budget, and the
host must know what it spent. Split from `sandbox-door` after its design review 8 (2026-12-12, in the change loop): its
design had grown to two behaviours, what passes and what it costs, and each review round found its gaps in the cost.

## What Changes

- The door counts each answer's usage and cost by the config's prices, an upper bound of the bill while no server
  tool is allowed, a cut answer at its `max_tokens`.
- It refuses the next request once the run's budget is spent, and takes at most 8 requests at once.
- It writes the requests, the refusals, the usage per model, the cost and `budgetExceeded` to `/out/usage.json`.

## Order

After `sandbox-door`. Before `sandbox-door-llm`.

## Impact

Crates: cicada-sandbox.

`DoorFile` gains `budget`; `DoorUsage` is new. The docs handoff carries the budget's rules for
the agents guide.
