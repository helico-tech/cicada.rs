# Proposal: flow-ended-at

## Why

A list of flow runs (`flow-runs-projection`) shows when each run ended, and a projection's row is made from the
actor's state alone (`app-projections` decision 1). A flow run's state does not say when it ended; the time of its
last turn moves with every later turn of an ended run. Split from `flow-runs-projection` after its design review 1,
as it is a behaviour of its own and breaks every flow type.

## What Changes

- **BREAKING** `FlowState` gains `ended_at` (`endedAt` on the wire): the store time of the turn that ended the run
  (done, cancelled or failed), set once. Rust code that builds `FlowState` with all its fields needs it.
- `FLOW_VERSION` becomes 2, so every flow type's base version rises (ADR 0100): a rolling upgrade replaces each flow's
  registration, and older nodes stop claiming flow turns until they are upgraded, as in 0.35.0. Hosts record their
  flow contract snapshots again.
- `flow-keep`'s rustdoc notes, in the same file.

## Order

After `sandbox-actor-tool`. Before `flow-runs-projection`.

## Impact

Crates: cicada-actors, cicada-agents, cicada-sample-service, cicada-examples.

A wire format and every flow's contract hash; ADR 0106. The upgrade and actors guides through the handoff.
