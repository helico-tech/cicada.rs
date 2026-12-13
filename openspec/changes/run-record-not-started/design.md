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

4. **A rolling upgrade.** A 0.37.0 node that replays a journal holding `forget` fails that turn, as its code returns
   before the saved step; a 0.37.1 node takes the turn again. The type's version stays: the step is only appended, and
   the handoff tells operators to expect such failed turns while nodes of both versions run.

## Tests

`TestActors` with `MemoryOutputStore` in `crates/cicada-agents/tests/run.rs`, one per scenario of the spec: the
permit and placement pools that refuse, a missing secret, a container the fake runtime refuses to create, a store that
fails the remove (a store wrapper the test owns, as `check_output_store` tests do) on an end and on a cancel, a cancel
while the run waits for its permit, a cancel between the door and the start, and a cancel after the start that keeps
the record.

## Breakage

None: `RunEnd::outputs` may now be set on a `notStarted` end, which its rustdoc says. No contract change: `RunEnd`'s
fields stay. Handoff: the agents guide's table of ends (the `notStarted` row's fields: `outputs` only when its record
could not be removed) and its line "Every run whose container started also has `outputs`"; the upgrade guide's note on
failed turns while 0.37.0 and 0.37.1 nodes run together (decision 4).

## Design review

Round 1 (`run-record-not-started.design.1`, not yet): B1 a cancel between the door and the start removes the record
too (`setup` saved and no `start`); B2 the `container` end that was not made is covered (Q1, decided in the loop); B3
`forget` is the last step of each path and of the cleanup, as steps replay by position; B4 a failed remove on a cancel
has its scenario. Notes taken: the rolling upgrade's failed turns named, the missing-secret scenario's `outputs`, the
guide's two places in the handoff.
