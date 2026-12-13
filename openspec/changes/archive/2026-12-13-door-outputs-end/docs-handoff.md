# Docs handoff for door-outputs-end

Version: 0.38.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A run's end names its door's outputs. `RunEnd` gains `door_outputs: Option<String>` (`doorOutputs` on the wire), the
output store's key of the door's `/out`, `<prefix>door-<id>` beside the agent's `<prefix><id>`: the door's
`usage.json` and what the door's container actor keeps of it (its stored log). Before, `RunEnd::outputs` named only the
agent's key, so a host that deleted a run's outputs by its end, without the containers' `output_retention`, never found
the door's and kept them for good.

- Set on every end of a run that asked for its door, after it did: `completed`, `failed` (any reason, `noEnd` and
  `door` included), `timedOut`, `stopped`, `invalidOutput`, `budgetExceeded`, and `notStarted` with the reason
  `container`. It is computed from the run's saved `setup`, not saved in a step, so a replay names the same key.
- None for a run without a door (a `command` run, and a Claude Code run set up before 0.37.0), and a run that ended
  before it asked for its door: `refused`, `notStarted` with `policyUnavailable`, `outputsUnavailable`, `door` or
  `pool`.
- A run without an end (cancelled, or failed for good after it asked for its door) names neither key. The cleanup's
  `Remove` leaves both to `output_retention` when the containers' settings have one; without one, both stay. A run
  cancelled after it asked for its door and before it asked for its container removes its own key, which holds only
  its record, in its cleanup's `forget`; only the door's key is left.
- After a `noEnd` end, or when the door's own end did not come within 2 minutes of its stop, the door's container actor
  may still write under the key: a host that deletes it at once can meet the door still writing.
- Under 0.38.0's `AGENTS_VERSION` 4 raise (no second raise): the agent run type's contract changes, so hosts record
  their agent contract snapshots again once, as the 0.38.0 upgrade note already asks.

Public item added: `RunEnd::door_outputs`. Rustdoc changed: `RunEnd` (its list of fields, and the new field),
`AgentRun` (a sentence naming `RunEnd::door_outputs`), `AGENTS_VERSION` (the 4 entry names `RunEnd::door_outputs`).

Proven in `crates/cicada-agents/tests/run.rs` by `the_ends_llm_is_what_the_door_counted` (a run with a door: both
keys), `a_completed_command_run_answers_its_result_and_removes_its_container` (none),
`a_run_without_its_agents_end_stops_and_removes_its_door` (`noEnd` names the door's key),
`a_run_refused_by_its_pool_names_no_doors_outputs` (none) and
`a_run_whose_container_was_not_made_names_its_doors_outputs` (`notStarted`, `container`, names it), and the snapshot
`crates/cicada-agents/tests/contracts/test.agent-run.json` (`the_run_and_its_container_have_their_contracts`). On
Docker, `AgentRunDockerTest` (`e2e/tests/suite/agent_run_docker.rs`) reads the door's `usage.json` from the key the end
names. No guarantee row changes; no doctest of the guides breaks.

## 1. The table of ends and the line on `outputs`

**Where.** `docs/guide/agents.md`, `How a run ends`: the `notStarted` row's `Fields` cell, and the paragraph "Every run
whose container started also has `outputs` …".

**Text.** The `notStarted` row's fields gain: "`doorOutputs` for `container` of a run with a door (from 0.38.0)". After
the `outputs` sentence: "From 0.38.0 every end of a Claude Code run with a door, after the run asked for its door, also
has `doorOutputs`, the output store's key of the door's `/out` (`<prefix>door-<id>`, beside `outputs`): its
`usage.json` and its stored log. A run without a door, or one that ended before it asked for its door (`refused`,
`notStarted` with `policyUnavailable`, `outputsUnavailable`, `door` or `pool`), has none."

**Caveats.** Do not derive the door's key from `outputs`: its format is Cicada's own; read `doorOutputs`.

## 2. Deleting a run's outputs

**Where.** `docs/guide/agents.md`, `Running a run`, the bullet "A run stays until it is deleted: … Its `/out` stays in
the output store until the host deletes it by the `outputs` key of the `RunEnd`, or the containers' settings have an
`output_retention`."

**Text.** "… until the host deletes it by the `outputs` key of the `RunEnd`, and its door's by `doorOutputs`, or the
containers' settings have an `output_retention`. A run without an end (cancelled, or failed for good) names neither
key: only an `output_retention` deletes them, and a run cancelled between its door and its container leaves only the
door's."

**Caveats.** After a `noEnd` end, or a door whose end did not come within 2 minutes of its stop (the run logs a
warning), the door's container actor may still write under `doorOutputs`: a host that deletes it at once can meet the
door still writing. Delete later, or rely on `output_retention`.

## 3. The door's outputs bullet

**Where.** `docs/guide/agents.md`, `Running a run` (the paragraph on the door, near the end of the section), the
bullet "Its settings are the agents' with a stop grace of at
least 10 seconds. Its `/out` goes to the output store under its own container name (…), and goes away as the agent's
outputs do."

**Text.** Replace "and goes away as the agent's outputs do" with: "named in the run's end as `doorOutputs` (from
0.38.0); delete it with the agent's `outputs`, or let `output_retention` remove both."

## 4. The upgrade note

**Where.** `docs/how-to/upgrading.md`, `Upgrade to 0.38.0` (from `run-record-not-started`'s handoff).

**Text.** Add: "`RunEnd` has `doorOutputs`, the key of the door's outputs, under the same `AGENTS_VERSION` 4: record the
agent contract snapshots once for both. Runs that ended before 0.38.0 do not name their door's outputs; a host that
deletes by its ends finds a Claude Code run's door at `<prefix>door-<id>`, beside the agent's `<prefix><id>` in
`outputs`, or leaves them to `output_retention`."

## 5. Versions

**Where.** `docs/guide/agents.md`, `Versions` (the 0.38.0 sentence from `run-record-not-started`'s handoff, item 3).

**Text.** "`AGENTS_VERSION` is 4 since 0.38.0, which added the run's step `forget` and `RunEnd`'s `doorOutputs`; …"

## Blocking

None.

## Status

Checks run on the branch: `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo clippy -p cicada-agents --all-targets --all-features -- -D warnings` clean; `cargo test -p cicada-agents
--all-features` 241 passed, 0 failed; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps` clean;
`cargo test -p cicada-examples --test docs` 11 passed; `openspec validate door-outputs-end --strict` valid;
`CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e` 12 passed, 0 failed. Everything above is
proposed text; no prose is written. Items 4 and 5 add to the 0.38.0 prose that `run-record-not-started`'s handoff
asks for.
