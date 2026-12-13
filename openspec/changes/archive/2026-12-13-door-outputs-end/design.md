# Design

A run's door is a container job, `{prefix}door-<id>`, whose outputs hold its `/out/usage.json` and what the container
actor keeps of it (its stored log). `RunEnd::outputs` names only the agent container's key, so a host that deletes a
run's outputs by its end, without the containers' `output_retention`, never finds the door's
(`crates/cicada-agents/src/run.rs`, `door_outputs`). Version: the unreleased one; `run-record-not-started` before it
makes it 0.38.0 with `AGENTS_VERSION` 4.

## Decisions

1. **The end names the door's key** (to decide 1). `RunEnd` gains `door_outputs: Option<String>` (`doorOutputs` on
   the wire), set in the main code from the saved `setup` when the run asked for its door: on every end after the
   `door` request (completed, failed, `noEnd`, timed out, stopped, invalid output, and `notStarted` with the reason
   `container`). It is not a step's result, so a replay computes the same value from the saved `setup`. Not taken:
   removing the door's outputs after the run read its usage, which deletes what a host may want of the door and can
   race the door's own container actor, which may still write its files when the door's end did not come within 2
   minutes (round 1, note 1); only a line in the guide that `output_retention` covers them, which leaves a host that
   deletes by its ends with files it cannot find; a line in the guide on deriving the door's key from `outputs`, which
   makes the key's format, Cicada's own, part of what hosts build on (note 3). The rustdoc says that after a `noEnd`
   end, or a door whose end did not come, a host that deletes by `doorOutputs` at once can meet the door still
   writing.

2. **The version.** A new `RunEnd` field changes the run's contract, under `run-record-not-started`'s raise to
   `AGENTS_VERSION` 4: both land in 0.38.0, as this change is ready before that one lands, so `status.py` holds the
   release until this one lands too (round 1, B1; Q1, decided in the loop: the release waits). Hosts record their
   agent contract snapshots again once, as the 0.38.0 upgrade note asks.

3. **A run without an end**, cancelled or failed for good after it asked for its door, does not name its door's key,
   as it names no `outputs`: the cleanup's `Remove` leaves both to `output_retention`, as today (note 4). Named in
   the rustdoc.

## Tests

`TestActors` in `crates/cicada-agents/tests/run.rs`, one per scenario: a run with a door that completes, a `command`
run, a run whose end did not come in time, a run the permit pool refused, a run with a door whose container was not made
(`notStarted`, `container`, which names `doorOutputs`); the contract snapshot of the test run type
recorded again. E2E `AgentRunDockerTest` reads the door's `usage.json` from the key the end names instead of one it
builds itself.

## Breakage

**BREAKING** only through the contract snapshot, under 0.38.0's `AGENTS_VERSION` raise (decision 2); `RunEnd` gains an
optional field that older readers skip. Handoff: the agents guide's table of ends and its line on `outputs`, which
names `doorOutputs` beside it, the line on deleting a run's outputs by its end, and its door bullet "goes away as the
agent's outputs do"; the upgrade guide's 0.38.0 note that runs ended before it do not name their door's outputs, which
sit at `<prefix>door-<id>` beside the agent's `<prefix><id>` (note 2).

## Design review

Round 1 (`door-outputs-end.design.1`, not yet): B1 one version branch: ready before `run-record-not-started` lands, so
both are in 0.38.0 with `AGENTS_VERSION` 4 (Q1, decided in the loop: the release waits). Notes taken: the race is the
door's own container actor, the derived key weighed, a run failed for good after its door, the `container` end's test,
two more handoff places, the proposal's BREAKING line. No second round: the design only lost a branch.
