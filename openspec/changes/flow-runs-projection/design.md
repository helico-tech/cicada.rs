# Design

A ready-made projection (`app-projections`) of the runs of the flow types a host names, so a run that failed for good
is in a list without any code of the host's (Factory's issue 0124). The run's end comes from `flow-ended-at`.
Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **Only when asked, by type** (to decide 1). `FlowRuns::new().flow::<ReviewFlow>().flow::<RunFlow>()` in
   `cicada-actors`, declared with `App::project` or `ActorSystemBuilder::project`, takes each source's name from
   `F::TYPE`, so a type that is no flow cannot be named (review note 2). Nothing adds it on its own, as a host may host
   many flows and want a list of few. `NAME` is `flow-runs`, `VERSION` 1, one per node: a second is refused as a name
   declared twice. It reads each run's state as JSON, so it needs no input or output type.

2. **The row**, one per run (key `run`), ordered by its start (`ord` the creation time in milliseconds, so a
   descending read is newest first): `type`, `status` (`running`, `cancelling`, `done`, `cancelled`, `failed`),
   `failure` (the state's, at most 1,000 characters), `startedAt` (the creation time), `endedAt` (`flow-ended-at`;
   null for a run that ended before it), both RFC 3339 strings as Cicada writes times (review note 5); `waiting`, the
   id of the wait `FlowState::open_wait()` gives, or null, so a sleep that ended while the next step retries is no
   wait (review B3); `parent` and `labels`. Filters: `type` and `status`. A state that is not a flow run's JSON is
   that actor's error.

3. **No label filters** (to decide 3). `FILTERS` is a constant (`app-projections` decision 1), and a host's label names
   are its own: the row carries the labels, and a host that filters on one writes its own projection.

4. **A fixed version** (review note 1). `VERSION` is Cicada's: a host cannot raise it to rebuild the list. A type the
   host no longer names keeps its rows, as the runner reads only the named types and a declared projection cannot be
   removed: the rustdoc says to deploy once without `FlowRuns`, run `cicada delete projection flow-runs`
   (`projection-remove`), and declare it again. Cicada raises `VERSION` when the row changes.

## Breakage

- Nothing breaks: new public API in `cicada-actors`.
- No E2E step: the sample service hosts no flow with `FlowRuns`. The worked example `examples/src/flow_runs.rs` hosts
  a flow, fails a run and reads it from the projection, run as a test of `cicada-examples`.
- Handoff: `FlowRuns` in the actors guide (declaring it, the row, the filters, `cicada get rows flow-runs --filter
  status=failed`, a type dropped from the list), the design guide's answer to "where do failed runs show", the route
  of `examples/src/flow_runs.rs` in `skills/cicada/SKILL.md` (the skill test checks it), and the flow row of
  `docs/architecture.md` (review note 4).

## Design review

Round 1 (`flow-runs-projection.design.1`, not yet): B1 and B2 the run's end split off into `flow-ended-at` (BREAKING,
ADR 0106, its snapshots and crates), with `flow-keep`'s rustdoc notes; B3 `waiting` from `open_wait()`. Notes taken: a
fixed version and a dropped type, a typed builder, the times' format, the handoff's skill route and architecture row.
