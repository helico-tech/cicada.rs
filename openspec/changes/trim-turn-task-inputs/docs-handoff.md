# Docs handoff for trim-turn-task-inputs

Version: 0.40.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

None for users. The node and worker still run the same tasks and use the same lease, cancellation,
tracing and observer behavior.

By inspection of `TurnExecutor::execute` in `crates/cicada/src/runtime/executor.rs`, an ordinary turn
used to clone the full `Claim` three times, once each for work, the lease keeper and the overtime
warning. It now clones it once for work. Both background tasks take only the actor address and
message ID from the claim, plus the epoch for the keeper. That saves two copies of the actor's
JSON state and two of the message payload regardless of size. The separate message copy for
`TurnInfo` and the original claim used to finish the turn are unchanged.

## Blocking

None.

## Status

No prose changes needed. All 82 focused runtime tests passed, covering leases, shutdown, turn
structure, observers, remote workers and overruns. The full `cicada` suite with all features and
PostgreSQL passed (2240 tests). Formatting, Clippy with warnings denied and strict OpenSpec
validation passed.
