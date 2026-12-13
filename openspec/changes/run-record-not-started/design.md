# Design

A run writes its record `/cicada/run.json` under its outputs' key inside its `check` step (ADR 0104). Three ends
come after that step and before the run asks for its container, in `AgentRuns`' main code
(`crates/cicada-agents/src/run.rs`): the door's secret is missing (`door`), the permit pool does not grant and the
placement pool does not grant (`pool`); and a cancel can come while the run waits for a pool. No container exists, so
neither the host's delete by the end's `outputs` (a `notStarted` end has none) nor the containers'
`output_retention` (the container actor's, after its removal) ever finds the record. Version: the unreleased one;
nothing breaks.

## Decisions

1. **The run removes what it wrote** (to decide 1). Before each of the three ends, a step `forget` calls the output
   store's `remove(outputs)`, which deletes the key's files: only the record, as no container wrote there. Its
   result is saved, so a replay does not call the store again. Not taken: only naming `outputs` in those ends, which
   a host that relies on `output_retention` never acts on; writing the record later, just before the container,
   which goes against ADR 0104's "inside its `check` step" and needs a superseding ADR for the same effect.

2. **A failed remove is named, not retried.** When `remove` fails, the step logs the store's error at `warn` with the
   run's address and the end names the key in `outputs`, so a host that deletes by `outputs` still finds it; the run
   still ends `notStarted` with its own reason. Not taken: retrying the step, which keeps a run that will not start
   waiting on a store that is down; failing the run, which hides the reason it did not start.

3. **A cancel before the container.** `on_cancel` removes the record when the main journal holds a resolved `check`
   and neither a `start` nor a `door` request, in a cleanup step `forget`; a failure is logged, as a cancelled run has
   no end to name the key in. A run that asked for its container leaves its record with the container's outputs, as
   today. Not taken: a cleanup that fails on a failed remove, which turns a cancel into a failed run for a 100-byte
   file.

## Tests

`TestActors` with `MemoryOutputStore` in `crates/cicada-agents/tests/run.rs`, one per scenario of the spec: the
permit and placement pools that refuse, a missing secret, a store that fails the remove (a store wrapper the test
owns, as `check_output_store` tests do), a cancel while the run waits for its permit, and a cancel after the start
that keeps the record.

## Breakage

None: `RunEnd::outputs` may now be set on a `notStarted` end, which its rustdoc says. No contract change: `RunEnd`'s
fields stay. Handoff: the agents guide's line on `outputs` ("a `notStarted` end names it only when its record could
not be removed").
