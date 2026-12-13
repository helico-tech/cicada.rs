# Docs handoff for run-record-not-started

Version: 0.38.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

An agent run that does not start no longer leaves its record, `/cicada/run.json`, in the output store for good.

- A run that ends `notStarted` with the reason `door` (a secret is missing) or `pool` (a permit or a place not
  granted), after its check wrote the record, removes its outputs key as the **last step of that path**, a new saved
  step `forget` (after `secret`; after the permit's take; after the permit's release, or after the place's take when
  the run has no permit pool). The end has no `outputs`.
- When the output store fails that remove, the node logs the store's error at `warn` with the run's address and the
  key, and the end names the key in `RunEnd::outputs`, for a host that deletes by it. The run keeps its own reason.
- The cleanup of a run whose main journal holds its `setup` and no request for its agent container (cancelled while it
  waits for a pool, cancelled between its door and its container, or whose main code failed for good before its
  container) runs `forget` as its last step, after the door's removal and the give-backs. A failed remove is logged
  and the cleanup still ends well: a cancelled run has no end to name the key in. A run that asked for its agent
  container leaves the record with the container's outputs, as before.
- The `notStarted` end of a run whose container was not made (`container`) now names `outputs`: the key holds the
  record, and may hold log lines the archiver kept. Nothing is removed there; the container actor's removal lets its
  `output_retention` delete the key. The end is decided inside the saved `read` step, so a 0.37.0 journal replays its
  saved end unchanged.
- The `notStarted` end of a store that could not answer the check (`outputsUnavailable`) now names `outputs` too, as a
  record write that answered an error may have landed.
- `AGENTS_VERSION` is 4 (was 3), so a host's agent run, container and door types' versions rise by one. **BREAKING**
  for hosts' agent contract snapshots: record them again with `CICADA_UPDATE_CONTRACTS=true`.
- A later run that names a not-started run's outputs as a stored input is now refused with `input.outputs` (no record)
  rather than `input.missing`.
- One leak stays, accepted and named in `AgentRun`'s rustdoc: a `check` step run again after a crash, whose earlier
  attempt wrote the record, and that now answers `refused` or `notStarted` (`policyUnavailable`), names no key.

No public item is added or removed; `RunEnd`'s fields stay. Rustdoc changed: `AGENTS_VERSION` (4 since 0.38.0, and
why), `AgentRun` (the paragraph **No record of a run that does not start**, the cancel paragraph, the
`outputsUnavailable` sentence), `RunEnd` (its list of fields, and `outputs`).

Proven in `crates/cicada-agents/tests/run.rs` by `a_refused_pool_answers_not_started_and_creates_nothing`,
`a_placement_pool_that_does_not_grant_gives_the_permit_back_and_removes_the_record`,
`a_missing_secret_ends_the_run_before_its_pools`, `a_store_that_cannot_remove_the_record_has_the_end_name_it`,
`a_bind_mount_whose_source_is_not_absolute_does_not_start`, `a_container_the_runtime_does_not_create_names_its_outputs`,
`a_store_that_cannot_answer_ends_the_run_not_started`, `a_run_cancelled_while_it_waits_for_its_permit_removes_its_record`,
`a_cancel_whose_store_cannot_remove_the_record_still_ends_cancelled`,
`a_run_failed_for_good_before_its_container_removes_its_record`, `a_cancel_before_the_agent_stops_and_removes_the_door`,
`a_cancelled_run_stops_its_container_and_gives_the_pools_back_after_its_end`,
`a_main_journal_of_0_37_waiting_for_its_permit_replays_to_forget`,
`a_cleanup_journal_of_0_37_parked_at_a_wait_replays_to_forget` and `the_run_and_its_container_have_their_contracts`;
and in `crates/cicada-agents/src/end.rs` by `the_containers_end_decides_first`. No guarantee row changes; no doctest of
the guides breaks.

## 1. The architecture row

**Where.** `docs/architecture.md`, the `cicada-agents` row of the crates table.

**Text.** The last sentence becomes: "The three types' version is the host's `Runs::VERSION` plus `AGENTS_VERSION`, 4
since 0.38.0." The cancel sentence ("a cancel stops the container and the door, waits for their ends and removes them
before the pools are given back") gains: "a run that ends `notStarted` before it asked for its container, or whose
cleanup runs before then, removes its record as its last step (`forget`), the end naming the key when the remove
fails."

## 2. The table of ends

**Where.** `docs/guide/agents.md`, `How a run ends`: the `notStarted` row's `Fields` cell, and the line "Every run whose
container started also has `outputs`".

**Text.** The `notStarted` row's fields: "`reason`, `message`; for `container` also `code` when there is one, `kind`
and `logTail`; `outputs` for `container` and `outputsUnavailable`, and for `door` or `pool` when the record could not
be removed (from 0.38.0)". After "Every run whose container started also has `outputs` …", a sentence: "A `notStarted`
end has `outputs` only when its key still holds something to delete: the run's record, and for `container` maybe log
lines; delete by it as for a started run."

**Caveats.** `outputs` on an end is no longer a sign that a container started: read the outcome.

## 3. Versions

**Where.** `docs/guide/agents.md`, `Versions`.

**Text.** "`AGENTS_VERSION` is 4 since 0.38.0, which added the run's step `forget` (a node of 0.37 cannot replay a
journal that holds it); 3 since 0.37.0, which added …" (the rest of the sentence as it is), and the upgrade link to
`Upgrade to 0.38.0`.

## 4. The record and the cancel

**Where.** `docs/guide/agents.md`, `Stored inputs`, the bullet **The record.**; and `Pools and cancel`.

**Text.** The bullet gains: "A run that ends `notStarted` before it asked for its container (`door`, `pool`), and the
cleanup of a run cancelled or failed for good before then, removes the record, so such a run's outputs cannot be named
(`input.outputs`). A run whose container was not made keeps it, and its end names the key." In `Pools and cancel`,
after "A run that gets no permit or place answers `notStarted` with the reason `pool`": "Before it answers, it removes
its record, as the last step of its run; when the store fails the remove, the end names the key in `outputs` and the node logs the error." In the
cancel paragraph, after the door sentence: "A run cancelled before it asked for its agent container then removes its
record, after the pools are given back; a failed remove is only logged. A run that asked for it leaves the record with
the container's outputs."

## 5. Upgrade to 0.38.0

**Where.** `docs/how-to/upgrading.md`, a new section `Upgrade to 0.38.0` above `Upgrade to 0.37.0`.

**Text.** As the 0.37.0 section's paragraph: "**The agent types' contracts change once, in a rolling upgrade.**
`AGENTS_VERSION` goes from 3 to 4, so the run, container and door types' versions rise and the nodes of 0.38.0 take
them over once one has registered; the older nodes stop claiming them. Record the contract snapshots of your agent
types again with `CICADA_UPDATE_CONTRACTS=true`. A run in flight goes on under the new code. A rollback below 0.38.0
while runs are under way cannot take the raised types back, as for any version raise; a node of 0.37 would refuse a
journal holding `forget`." Then: "**A `notStarted` end may have `outputs`.** Code that took `outputs` as a sign of a
started container reads the outcome instead. A host that deletes by `outputs` deletes these keys too." And: "**A
not-started run's outputs** named as a stored input are refused with `input.outputs` (no record), no longer
`input.missing`."

## Blocking

None.

## Status

`cargo test -p cicada-agents --all-features` (239 passed), `cargo test -p cicada-examples` (284 passed, the doctests,
docs and skill tests included), `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`, `bash scripts/ci/feature-builds.sh`,
`openspec validate run-record-not-started --strict` and the E2E class `AgentRunDockerTest` (12 passed) all pass; the
contract snapshots in `crates/cicada-agents/tests/contracts` are recorded at `AGENTS_VERSION` 4. All prose above is proposed text; nothing protected was edited, and no owner fix is
needed.
