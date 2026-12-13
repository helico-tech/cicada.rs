# Design

A run writes its record `/cicada/run.json` under its outputs' key inside its `check` step (ADR 0104). Three ends
come after that step and before the run asks for its container, in `AgentRuns`' main code
(`crates/cicada-agents/src/run.rs`): the door's secret is missing (`door`), the permit pool does not grant and the
placement pool does not grant (`pool`); and a cancel can come while the run waits for a pool. No container exists, so
neither the host's delete by the end's `outputs` (a `notStarted` end has none) nor the containers'
`output_retention` (the container actor's, after its removal) ever finds the record. Version: the unreleased one;
nothing breaks.

## Decisions

1. **The run removes what it wrote** (to decide 1). A step `forget` calls the output store's `remove(outputs)`, which
   deletes the key's files: only the record, as no container wrote there; `remove` answers `Ok` on an empty key. Its
   result is saved, so a replay does not call the store again. It runs on each path that ends `notStarted` after the
   check, as the path's **last** step, because a flow replays its steps by position and a step put before an existing
   one would break a run that 0.37.0 left in flight (round 1, B3): after the `secret` step when the secret is missing;
   after `take_permit` when the permit pool does not grant; after `release(PERMIT)` when the placement pool does not
   grant; and after the give-backs when `read` decides `notStarted` with the reason `container`, a container that was
   not made, whose end names no `outputs` either (B2; Q1, decided in the loop: the same leak). Not taken: only naming
   `outputs` in those ends, which a host that relies on `output_retention` never acts on; writing the record later,
   just before the container, which goes against ADR 0104's "inside its `check` step" and needs a superseding ADR.

2. **A failed remove is named, not retried.** When `remove` fails, the step logs the store's error at `warn` with the
   run's address and the end names the key in `outputs`, so a host that deletes by `outputs` still finds it; the run
   still ends `notStarted` with its own reason. Not taken: retrying the step, which keeps a run that will not start
   waiting on a store that is down; failing the run, which hides the reason it did not start.

3. **A cancel before the agent container.** `on_cancel` runs `forget` as its last step, after the give-backs, when
   the main journal holds the `setup` result and no `start` request: a run cancelled while it waits for a pool, and one
   cancelled between its `door` request and its `start` request, whose door the cleanup already stops and removes
   (B1). A failure is logged and the cleanup still ends well, as a cancelled run has no end to name the key in (B4). A
   run that asked for its agent container leaves its record with the container's outputs, as today. Not taken: a
   cleanup that fails on a failed remove, which turns a cancel into a failed run for a small file.

4. **A rolling upgrade: `AGENTS_VERSION` 4** (round 2, B1; Q1, decided in the loop). A flow replays its steps by
   position, and a node without `forget` that replays a journal holding it returns before the saved step, which
   `settle` refuses for good (ADR 0080): the run would stay `running` or `cancelling` until a public `Continue`. The
   agent types' version rises from 3 to 4, so by ADR 0100 the nodes of the new version take the run, container and
   door types over and the older ones stop claiming them. Hosts record their agent contract snapshots again
   (`CICADA_UPDATE_CONTRACTS=true`), which makes the change **BREAKING** as `AGENTS_VERSION` 3 was in 0.37.0, and the
   unreleased version a minor one. Not taken: keeping the version and naming the stuck runs, which leaves a caller
   without an end.

5. **What else changes or stays** (round 2, notes 2 to 4). The cleanup also runs after the main code failed for good,
   so `forget` removes the record of a run that failed before its container too. A later run that names a not-started
   run's outputs as a stored input is now refused with `input.outputs` (no record) rather than `input.missing`. Two
   leaks stay, accepted: a record write that landed but answered an error (`outputsUnavailable`), and a `check` step
   run again after a crash that now answers refused; both are rare and named in the rustdoc.

## Tests

The contract snapshot `crates/cicada-agents/tests/contracts/test.agent-run.json` and its siblings recorded again at
`AGENTS_VERSION` 4. `TestActors` with `MemoryOutputStore` in `crates/cicada-agents/tests/run.rs`, one per scenario of
the spec: the permit and placement pools that refuse, a missing secret, a container the fake runtime refuses to create,
a store that fails the remove (a store wrapper the test owns, as `check_output_store` tests do) on an end and on a
cancel, a cancel while the run waits for its permit, a cancel between the door and the start, and a cancel after the
start that keeps the record.

## Breakage

**BREAKING** for hosts' agent contract snapshots: `AGENTS_VERSION` 4 (decision 4); record them again. `RunEnd::outputs`
may now be set on a `notStarted` end, which its rustdoc says; `RunEnd`'s fields stay. Handoff: the agents guide's table
of ends (the `notStarted` row's fields: `outputs` only when its record could not be removed) and its line "Every run
whose container started also has `outputs`"; the agents guide's `Versions` section (`AGENTS_VERSION` 4 and why); the
upgrade guide's note on recording the snapshots again and on `input.outputs` for a not-started run's outputs (decisions
4 and 5).

## Design review

Round 1 (`run-record-not-started.design.1`, not yet): B1 a cancel between the door and the start removes the record
too (`setup` saved and no `start`); B2 the `container` end that was not made is covered (Q1, decided in the loop); B3
`forget` is the last step of each path and of the cleanup, as steps replay by position; B4 a failed remove on a cancel
has its scenario. Notes taken: the rolling upgrade's failed turns named, the missing-secret scenario's `outputs`, the
guide's two places in the handoff.

Round 2 (`run-record-not-started.design.2`, not yet): B1 the rolling upgrade: `AGENTS_VERSION` 4, BREAKING (Q1,
decided in the loop). Notes taken: the spec's "last step of that path and of its cleanup", a run failed for good before
its container, `input.outputs` for a not-started run's outputs, the two accepted leaks; note 5, a door's outputs never
named by `RunEnd::outputs`, went to its own proposal, `door-outputs-end`.
