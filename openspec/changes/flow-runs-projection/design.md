# Design

A ready-made projection (`app-projections`) of the runs of the flow types a host names, so a run that failed for good
is in a list without any code of the host's (Factory's issue 0124). Version: the batch's unreleased version; nothing
breaks, but every flow type's base version rises (decision 2).

## Decisions

1. **Only when asked** (to decide 1). `FlowRuns::of(types)` in `cicada-actors`, declared with `App::project` or
   `ActorSystemBuilder::project`, names its source types; nothing adds it on its own, as a host may host many flows and
   want a list of few. `NAME` is `flow-runs`, `VERSION` 1, one per node: a second `FlowRuns` is refused as a name
   declared twice. It reads each run's state as JSON, so it needs no input or output type.

2. **The end time is a field of the run** (to decide 2). `FlowState` gains `ended_at` (`endedAt`), the store time at
   the claim of the turn that ended the run (done, cancelled or failed), set once, as `removes_at` is (ADR 0101).
   `FLOW_VERSION` rises to 2, so each flow type's base version rises with it (ADR 0100): a newer node replaces the
   registrations, and older nodes stop claiming flow turns until they are upgraded, as with 0.35.0. A run that ended
   before has no `endedAt`. Not taken: the time of the last turn, which `SourceActor` leaves out as it changes without
   a new version (`app-projections` decision 1), and which later turns of an ended run would move.

3. **The row**, one per run (key `run`), ordered by its start (`ord` the creation time in milliseconds, so a
   descending read is newest first): `type`, `status` (`running`, `cancelling`, `done`, `cancelled`, `failed`),
   `failure` (the state's, at most 1,000 characters), `startedAt` (the creation time), `endedAt`, `waiting` (the id of
   the last entry of the active journal, the cleanup while cancelling, when it is an open wait or a sleep), `parent`
   and `labels`. Filters: `type` and `status`. A state that is not a flow run's JSON is that actor's error.

4. **No label filters** (to decide 3). `FILTERS` is a constant (`app-projections` decision 1), and a host's label names
   are its own: the row carries the labels, and a host that filters on one writes its own projection.

5. **`flow-keep`'s notes**, in `crates/cicada-actors/src/flow.rs`: the three rustdoc lines rewrapped at 120 columns;
   `FlowMsg`'s rustdoc names `Remove`; `Flow::keep`'s rustdoc says that a run whose saved route belongs to a flow
   (`reply.run` set) has no removal.

## Breakage

- `FLOW_VERSION` 2: every flow type's contract hash changes; the contracts in `docs/reference/contracts` and the
  contract snapshots are written again. A rolling upgrade behaves as decision 2 says.
- No E2E step: the sample service hosts no flow with `FlowRuns`. The worked example `examples/src/flow_runs.rs` hosts
  a flow, fails a run and reads it from the projection, run as a test of `cicada-examples`.
- Handoff: `FlowRuns` in the actors guide (declaring it, the row, the filters, `cicada get rows flow-runs --filter
  status=failed`), the base version's rise in the upgrade guide, and in the design guide's answer to "where do failed
  runs show".
