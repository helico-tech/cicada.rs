# Docs handoff for flow-runs-projection

Version: 0.37.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A ready-made list of flow runs (additive, nothing breaks): `cicada_actors::FlowRuns`, the projection
`cicada.flow-runs` (ADR 0102), with its row `FlowRunRow` and `FlowRunStatus`.

- Declared by the host, by flow type: `App::new().host(FlowActor::new(review)).project(FlowRuns::of::<ReviewFlow>()
  .flow::<RunFlow>())`, or `ActorSystemBuilder::project`. Each source is the flow's `Flow::TYPE`. The first flow is
  given to `FlowRuns::of`, so a list without a flow cannot be built; more are added with `.flow::<F>()`, and a flow
  added twice counts once. Nothing declares it on its own.
- One row per run, key `run`, `ord` the run's creation time in milliseconds, so a descending read is newest first.
- The row: `type`, `status` (`running`, `cancelling`, `done`, `cancelled`, `failed`), `failure` (the state's, at most
  1000 characters; also on a cancelling run whose main code failed), `startedAt` (the creation time), `endedAt`
  (`FlowState::ended_at`; null while running or cancelling and for a run that ended before 0.37.0), `waiting` (the id
  of `FlowState::open_wait()`: the open wait of the main journal while running, of the cleanup while cancelling; null
  in a sleep, also a sleep that ended while the next step retries), `parent` and `labels`. Times are RFC 3339 strings;
  absent values are written as `null`.
- Filters: `type` and `status`. No label filters: a projection's filters are constant, and label names are the
  host's; the row carries the labels, and a host that filters on one writes its own projection.
- One per node: a second `FlowRuns` is refused at start as a name declared twice (`Projection cicada.flow-runs:
  declared twice`).
- A state that is not a flow run's JSON is that actor's error: no row, listed in the projection's failing actors and
  tried again later.
- `VERSION` is Cicada's, 1: a host cannot raise it to rebuild the list; Cicada raises it when the row changes. The
  row's JSON Schema is pinned with the version in `crates/cicada-actors/tests/contracts/cicada.flow-runs.json`.
- A flow type added later fills in its runs while reads still say `complete: true`, as the version is the same.
- A flow type no longer added keeps its rows (the runner reads only the named types, and a declared projection cannot
  be removed): deploy once without `FlowRuns`, run `cicada delete projection cicada.flow-runs`, then declare it again.

Proved by `crates/cicada-actors/tests/flow_runs.rs` (one test per scenario of the spec: a failed run with its failure,
start and end; a run parked in the wait `approval`; a run in a sleep, running and while its next step retries; the
`type` filter with a hosted flow not added; newest first; a run that ended before `endedAt`; plus a child's parent and
labels, a state that is no flow run's, the refusal of a second list and a flow added twice), by
`the_row_of_the_flow_runs_matches_its_snapshot_at_its_version` and
`a_changed_row_needs_a_new_version_and_a_reworded_one_does_not` in `crates/cicada-actors/tests/wire_formats.rs`, by the
doctest on `FlowRuns`, and by example 23, `examples/src/flow_runs.rs` with `examples/tests/flow_runs.rs`.

The route of `examples/src/flow_runs.rs` is added to the flows row of `skills/cicada/SKILL.md` in this change (the
builder owns the skill's routes); the skill test passes.

## 1. The list of flow runs in the actors guide

**Where.** `docs/guide/actors.md`, a new section `### List the runs` under `## Flows`, after `### Read a run's
progress`.
**Text.** A run that fails for good tells no watcher and leaves no dead letter: only its state says it. `FlowRuns`
lists the runs of the flows the host names, so failed runs are one read away without code of the host's. Declare it
next to the flows:

```rust
App::new()
    .host(FlowActor::new(review))
    .host(FlowActor::new(run))
    .project(FlowRuns::of::<ReviewFlow>().flow::<RunFlow>())
```

(compiled form: the `no_run` block in `examples/src/flow_runs.rs`, with `BuildFlow`; or the doctest on `FlowRuns` with
`ActorSystem::builder(store).host(..).project(..)`). An operator reads the failed runs:

```text
$ cicada get rows cicada.flow-runs --filter status=failed
SOURCE                 KEY  ORD            ROW
runs.run/b09x3tq8w5ne  run  1765449840000  {"type":"runs.run","status":"failed","failure":"the agent exited with 1",…}
```

and the host with `system.rows::<FlowRuns>().filter("status", "failed").descending().page()` (example 23). A table of
the row's fields as in What changed, the filters `type` and `status`, and the order (creation time, newest first
descending).
**Caveats.** One `FlowRuns` per node; it always names at least one flow. No label filters. `VERSION` is Cicada's: a
type added later fills in while reads say `complete: true`; a type dropped keeps its rows until the projection is
removed (deploy without it, `cicada delete projection cicada.flow-runs`, declare again). `endedAt` is null for a run
that ended before 0.37.0. Rows lag the commit a little, like every projection. A run's row goes when the run is
deleted, a run that removes itself through `Flow::keep` included: a failed run of a flow with a keep is listed only
until its removal time (`removesAt`). The list holds no input, output or journal: a host that shows them writes its
own projection.

## 2. Where failed runs show, in the design guide

**Where.** `docs/guide/design.md`, `## Recover from failure` (after the paragraph on watches, the supervisor and dead
letters), or `### What each screen reads`.
**Text.** A flow run that fails for good ends with its `failure` in its state; it tells no watcher and leaves no dead
letter, so dead letters are the wrong place to look for it (unless a caller with a reply route records its
`FlowFailed`). List such runs with the ready-made projection `FlowRuns` (`cicada.flow-runs`, link
`actors.md#list-the-runs`), filtered by `status` `failed`; a host that needs more of the run, such as its input or
output, writes its own projection.
**Caveats.** As in 1; above all, a run's row goes when the run is deleted, a run that removes itself through
`Flow::keep` included, so a failed run of a flow with a keep is listed only until its removal time: a host that must
keep failed runs longer gives the flow no keep, or a longer one.

## 3. The flow row of the architecture

**Where.** `docs/architecture.md`, the `cicada-actors` row of the crates table, after the removal (ADR 0101) and before
`StoredMessage`.
**Text.** "…; `FlowRuns`, the ready-made projection `cicada.flow-runs` (ADR 0102) of the runs of the flow types a host
names: one row per run with its type, status, failure, start, end (ADR 0106), open wait, parent and labels, filtered
by type and status and ordered by creation; Cicada's `VERSION`, its row pinned in `tests/contracts`".
**Caveats.** None.

## 4. The AGENTS.md map

**Where.** `AGENTS.md`, the `crates/cicada-actors` row of `## Map`.
**Text.** After the `flow` part: "`flow_runs` (`FlowRuns`, the projection `cicada.flow-runs`, with `FlowRunRow` and
`FlowRunStatus`; its row's schema pinned in `tests/contracts/cicada.flow-runs.json`, checked in
`tests/wire_formats.rs`)".
**Caveats.** None.

## Blocking

None.

## Status

Proposed text for 1 to 4; no prose is written yet. Checks run on the branch: `cargo fmt --all --check`; `cargo clippy
--workspace --all-targets -- -D warnings` and `-p cicada-actors -p cicada-examples --all-features`, clean;
`cargo test -p cicada-actors --all-features`, 998 passed; `cargo test -p cicada-examples`, 281 passed, its doctests,
docs and skill tests included; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-actors --no-deps`;
`scripts/ci/feature-builds.sh`; `openspec validate flow-runs-projection --strict`. `cargo test --workspace` ran before
d3ca152b, 5279 passed and 0 failed (without PostgreSQL), and was not repeated; on d3ca152b and later, after the rebase
and the `FlowRuns::of` change, the crates' own tests ran (`cicada-actors` 998 passed, `cicada-examples` 281 passed).
No E2E class is affected.
