# 0106. A flow run records its end

Date: 2026-12-12

## Status

Accepted (2026-12-13, `flow-ended-at`, 0.37.0). Adds a state field to every flow's contract ([ADR 0031](0031-durable-flows.md)) and raises
Cicada's base version of flows to 2 ([ADR 0100](0100-a-version-per-type.md)), as [ADR 0101](0101-a-flow-run-removes-itself-after-a-time.md)
did. Every guarantee stays as it is.

## Context

A list of flow runs shows when each ended (`flow-runs-projection`, Factory's issue 0124). A projection's row is made
from the actor's state alone ([ADR 0102](0102-projections-rows-an-app-shapes.md)), and a flow run's state does not say
when it ended. The time of an actor's last turn ([ADR 0094](0094-an-actor-keeps-the-time-of-its-last-turn.md)) is no
answer: an ended run still takes turns (a `Continue`, a late reply, `Remove`), and it changes without a new version.

## Decision

- `FlowState` gains `endedAt`: the time of the turn that moved the run to `done`, `cancelled` or `failed`, the store
  time of its claim, set once. A later turn does not change it. Absent reads as none and is not written, so every run
  that ended before has none.
- The state check refuses `endedAt` on a run that has not ended.
- `FlowState` changes, so `FLOW_VERSION` becomes 2: every flow replaces its registration in a rolling upgrade, with no
  host action, and older nodes stop claiming flow turns. Cicada still reads every flow state saved since 0.17.

## Consequences

- A list or a screen shows a run's end with no code of the host's.
- Rust code that builds `FlowState` with all its fields breaks, and every flow's contract hash changes: hosts record
  their flow snapshots again, as for 0.35.0.
- A run that ended before the upgrade shows no end.
