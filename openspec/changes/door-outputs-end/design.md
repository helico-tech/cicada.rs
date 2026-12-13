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
   removing the door's outputs after the run read its usage, which deletes the door's log a host may want and can
   race the archiver's writes after the door's removal; only a line in the guide that `output_retention` covers them,
   which leaves a host that deletes by its ends with files it cannot find.

2. **The version.** A new `RunEnd` field changes the run's contract. When `run-record-not-started` (`AGENTS_VERSION` 4)
   and this change land in one release, its raise covers both; if a release comes between them, this change raises
   `AGENTS_VERSION` to 5. Hosts record their agent contract snapshots again either way, which the 0.38.0 upgrade note
   already asks.

3. **A cancelled run** has no end, so its door's key is not named, as its `outputs` is not: the cleanup's `Remove`
   leaves both to `output_retention`, as today. Named in the rustdoc.

## Tests

`TestActors` in `crates/cicada-agents/tests/run.rs`, one per scenario: a run with a door that completes, a `command`
run, a run whose end did not come in time, a run the permit pool refused; the contract snapshot of the test run type
recorded again. E2E `AgentRunDockerTest` reads the door's `usage.json` from the key the end names instead of one it
builds itself.

## Breakage

**BREAKING** only through the contract snapshot, under 0.38.0's `AGENTS_VERSION` raise (decision 2); `RunEnd` gains an
optional field that older readers skip. Handoff: the agents guide's table of ends and its line on `outputs`, which
names `doorOutputs` beside it, and the line on deleting a run's outputs by its end.
