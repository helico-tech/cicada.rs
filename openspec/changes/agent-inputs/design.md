# Design

A run's input can be too large for its spec (256 KiB), such as the output of an earlier run. ADR 0097 keeps such bytes
out of actor state: the spec holds a reference. The node already writes `/in` before the container starts, and the
host's output store already holds every run's `/out`, so the node copies a referenced file in at that moment; the
runner and the door are not involved (ADR 0104, which departs from ADR 0097's fetch through the door). Version: the
batch's unreleased version; nothing breaks in Rust; the run's contract changes.

## Decisions

1. **The reference.** `RunSpec::stored_inputs: BTreeMap<String, StoredInput>` (`storedInputs`, left out when empty),
   `StoredInput { outputs, path }`: `outputs` is an earlier run's `RunEnd.outputs`, `path` a file under its `/out`
   (1 to 8 names joined by `/`, as `result.json` or `data/a.csv`). The file lands at `/in/<name>`. The spec's own check
   refuses a bad name (`input.name`, `input.reserved` as for `inputs`), a name also in `inputs` (`input.name`) and a
   bad path (`input.path`). Not taken: one `inputs` map whose values are text or a reference, which breaks Rust code
   that builds the map; an opaque reference resolved by a host trait (`InputStore`, as the proposal said), more API for
   the one source there is. A document from elsewhere: the host puts it into the output store under a run's key first,
   or sends it as text.

2. **Only the author's own outputs.** A run writes `/cicada/author.json` (`{"id": …}`, its author's id) under its
   container's key in the output store, in a new step `owner` after `check` and before `start`. `copy_out` stores only
   paths under `/out`, so an agent cannot write it. The `check` step, after the spec's own check and before the policy,
   reads that file once per referenced key and lists the key's files once: a key without it, or with another id,
   refuses `input.owner`; a path not listed refuses `input.missing`. Runs of earlier versions have no such file, so
   their outputs cannot be referenced. The host's policy sees the references and may refuse more. A store that cannot
   answer ends the run `notStarted` with the new reason `inputUnavailable`, without a retry, as `policyUnavailable`
   does. Not taken: an unguessable key as the only guard, as operators and listings see container names.

3. **A cap.** `Limits::input_bytes` (`inputBytes`), the most bytes of stored inputs in all, in the catalog's `default`
   and `max` per author as `outputBytes` is (16 MiB for both when the config leaves it out); a spec over the author's
   maximum is refused `limits.input`, and stored inputs over the run's limit `input.size`, with the sizes the listing
   gave. `Resolved::stored_inputs` keeps each input's key, path and size, so a replay copies the same files.

4. **The copy.** `Inputs::stored: Vec<StoredCopy { outputs, path, to }>` in `cicada-containers`: in the create step the
   container actor reads each with its store's `read_file` and writes it with the other files. A file gone since the
   check (`output_retention`), and an actor without a store, end the container `notStarted` with the reason; a store
   error that can be retried counts and backs off as a runtime error does. `AgentContainer::inputs` maps
   `Resolved::stored_inputs` to `/in/<name>`.

5. **Versions and tests.** `RunSpec`, `Resolved` and `EndReason` are in the run's state: `AGENTS_VERSION` rises by one
   (to 2) and the snapshots are recorded again. E2E: a step of `AgentRunDockerTest` runs a command that writes
   `/out/result.json`, then a second run that names it as a stored input and copies it into its own result.

## Breakage

- Nothing breaks in Rust: `RunSpec`, `Limits`, `Resolved`, `Inputs` and `EndReason` are `non_exhaustive`.
- Handoff: stored inputs, the owner rule and `inputBytes` in the agents guide (spec, catalog and refusals);
  `Inputs::stored` in the containers guide; the upgrade note for `AGENTS_VERSION` 2.
