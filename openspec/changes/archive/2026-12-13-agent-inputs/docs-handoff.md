# Docs handoff for agent-inputs

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A run's spec can name stored inputs: files of an earlier agent run's `/out`, by that run's outputs key and a path,
which the node copies into `/in/<name>` before the program starts (ADR 0104, now accepted). The bytes never enter
actor state; the run's check finds them, the run saves the copies with its check, and the container actor reads them
from the output store at its create. Every agent run now records itself under its outputs key as `/cicada/run.json`,
so a later run can name its outputs; a stored input brings the `private` and `untrusted` marks of the run that made
it to the trifecta rule.

Public items:

- `cicada-agents`: `RunSpec.stored_inputs: BTreeMap<String, StoredInput>` (JSON `storedInputs`, left out when empty);
  `StoredInput { outputs, path }` with `StoredInput::new`. `Limits.input_bytes` (`inputBytes`, 16 MiB when left out
  and from `Limits::new`) and `PartialLimits.input_bytes`. `ContainerRequest.stored: Vec<StoredCopy>` (left out when
  empty). `EndReason::OutputsUnavailable` (`outputsUnavailable`).
- `cicada-containers`: `Inputs::stored: Vec<StoredCopy>`; `StoredCopy { outputs, path, to, bytes }` with
  `StoredCopy::new`, serde camelCase.
- New refusal rules: in the spec's own check, after `input.reserved` of the inputs: `input.count`, then per stored
  input `input.name`, `input.reserved`, `input.outputs` and `input.path`; in the catalog's, `limits.input` after
  `limits.output`; in the run's own check, `input.outputs` and `input.missing` before the policy, and `input.size` and
  `trifecta` after the run's rules of what the policy resolved.

Proven by `stored_inputs_round_trip`, `a_stored_input_that_names_an_input_twice` and
`a_bad_stored_input_is_refused_by_its_rule` in `crates/cicada-agents/tests/spec.rs`;
`input_bytes_has_a_maximum_per_author_and_may_be_zero` in `tests/catalog.rs`; `one_run_feeds_the_next`,
`a_key_without_the_prefix_or_a_record_is_refused`, `a_record_it_cannot_read_is_refused`,
`a_file_that_is_not_there_is_refused`, `stored_inputs_over_input_bytes_are_refused`,
`a_store_that_cannot_answer_ends_the_run_not_started`, `a_saved_check_replays_without_a_record_and_with_its_copies`,
`a_stored_input_brings_its_producers_marks`, `marks_pass_along_a_chain_of_runs` and `no_way_out_passes_along` in
`tests/run.rs`; the `stored` tests of `crates/cicada-containers/tests/outputs.rs` and
`a_stored_files_target_follows_the_files_rules`; and the step `one_run_feeds_the_next` of `AgentRunDockerTest`. The
run's and the agent container's contract snapshots are recorded again at version 4 (`AGENTS_VERSION` stays 3). No
guarantee row changes; no doctest of the guides breaks.

## 1. Stored inputs, for the agents guide

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`: the bullet that says "`instructions` and `inputs`
map a file name to its text (text only for now)", and a new subsection after the catalog's rules (it could be named
`Stored inputs`).

**Text.** In the bullet: `inputs` hold text; a large or binary input comes by reference in `storedInputs`.

The substance:

- `storedInputs` maps a name in `/in` to `{"outputs": <key>, "path": <path>}`: `outputs` is an earlier run's
  `RunEnd.outputs`, `path` a file under its `/out`, 1 to 8 names joined by `/` (`result.json`, `data/a.csv`). The file
  lands at `/in/<name>`, mode 644, before the program starts. At most 16; a name follows the input rules and is not
  also one of `inputs`.

  ```json
  {"harness": {"kind": "command", "argv": ["sh", "-c", "cp /in/prev.json /out/result.json"]},
   "image": "node-agent", "prompt": "Go on",
   "storedInputs": {"prev.json": {"outputs": "agent-3f2a9c1e…", "path": "result.json"}}}
  ```

  (The E2E step `one_run_feeds_the_next` of `AgentRunDockerTest` runs this shape.)
- The run checks each before the policy: the key starts with the runs' prefix (the containers' settings') and holds
  the run's record `/cicada/run.json`, else `input.outputs`; the file is in the key's listing, else `input.missing`.
  After the policy the stored inputs' sizes, from the listing, add up to at most the run's `inputBytes`, else
  `input.size`.
- `inputBytes` is a limit like `outputBytes`: a default and a maximum in the catalog's `limits` and per group, and a
  spec may ask for its own (`limits.input` over the author's maximum). 16 MiB when the catalog leaves it out; 0 is
  allowed and refuses any stored input. The bytes pass through the node's memory at each create.
- **The record.** Each run writes `/cicada/run.json`, `{"format": 1, "marks": {...}}`, under its outputs key once its
  check resolves, in the check step. A host that lists a run's files sees it. The agent cannot write it: only `/out`
  is copied out. A run checked before 0.37.0 has none, so its outputs cannot be named.
- **Marks.** A stored input adds the part `input <name>` to the `private` and to the `untrusted` mark when the
  producer's record holds that mark, never to `exit` (a way out the producer had is not a property of its data); the
  run then applies the trifecta rule again. So a run with a private mount that writes a file, and a second run with an
  open profile that reads it, is refused `trifecta` naming `input <name>`; marks pass along a chain, as each record
  holds what the run's own stored inputs brought.
- **No owner.** Any author the policy lets in may name any run's outputs (ADR 0097's non-goal). An author can name
  only outputs whose key it was given (`RunEnd.outputs`, the prefix and a random id); a host that wants more refuses
  in its policy.

**Caveats.** A producer's files must still be in the store when the consumer starts: a file gone since the check
(an `output_retention` past) or of another size ends the run `notStarted` (`container`), naming the file. Outputs of
runs from before 0.37.0 cannot be named. Stored inputs come only from agent runs' outputs; an outside document comes
as text in `inputs`.

## 2. The rules' list and the end reasons, for the agents guide

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`, the paragraph "The rules, in the order they are
checked"; and `How a run ends`, the `notStarted` row of the table.

**Text.** In the spec's own check, after `input.reserved`: `input.count`, then per stored input `input.name`,
`input.reserved`, `input.outputs` and `input.path`. In the catalog's, `limits.input` after `limits.output`. The run's
own: `input.outputs` and `input.missing` before the policy; `input.size` and `trifecta` after its rules of the LLM
section, the profile and the tools. In the `notStarted` row: the output store could not answer while the run checked
its stored inputs or wrote its record (`outputsUnavailable`); the caller may retry, as for `policyUnavailable`.

## 3. Stored files, for the containers guide

**Where.** `docs/guide/containers.md`, `Runtime calls` > `Copy files in`, or `The container actor` > `Define a job`
where `inputs` is described.

**Text.** A job's `Inputs::stored` lists `StoredCopy::new(outputs, path, to, bytes)`: a file of the actor's output
store (`with_store`), such as another container's outputs, written at `to` with the other files, mode 0o644. The
actor reads each with `read_file` before it pulls, ensures or creates anything; a file gone, one of another size than
`bytes`, a read the store refuses (`Invalid`) and an actor without a store end the container `failed` as `notStarted`,
naming the file; another store error counts and backs off as a runtime error does.

## 4. Upgrade to 0.37.0

**Where.** `docs/how-to/upgrading.md`, the 0.37.0 section.

**Text.** Nothing to do for an existing catalog or spec. Every run now writes `/cicada/run.json` into the output store
at its check: a host that lists or counts a run's files sees one more, and a store that refuses the write ends the run
`notStarted` (`outputsUnavailable`). Host code that matches on `Refusal.rule` or `EndReason` meets the new rules and
`OutputsUnavailable`. A host's own policy that builds `Limits` with `Limits::new` gives 16 MiB of stored inputs; set
`input_bytes` to change it.

## Blocking

None.

## Status

Built on `main` at `1230f812` (Take the 404's wording into sandbox-app-tools-run). Checks run: `cargo fmt --all
--check`; `cargo clippy --workspace --all-targets -- -D warnings` and `cargo clippy -p cicada-agents -p
cicada-containers --all-targets --all-features -- -D warnings`; `cargo test --workspace` with PostgreSQL (5199 passed,
0 failed); `cargo test -p cicada-agents --all-features` (200 passed) and `-p cicada-containers --all-features` (478
passed); `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents -p cicada-containers --no-deps`;
`bash scripts/ci/feature-builds.sh`; `openspec validate agent-inputs --strict`; `CICADA_E2E=1
CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e` on Docker 29.4.0 (10 passed). All passed. All text
above is proposed; no protected prose was written.
