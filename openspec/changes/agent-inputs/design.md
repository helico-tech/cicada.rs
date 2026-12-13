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
   refuses more than 16 stored inputs (`input.count`), a bad name (`input.name`, `input.reserved` as for `inputs`), a
   name also in `inputs` (`input.name`), an `outputs` outside `check_container_name` (`input.outputs`) and a bad path
   (`input.path`). Not taken: one `inputs` map whose values are text or a reference, which breaks Rust code that builds
   the map; an opaque reference resolved by a host trait (`InputStore`, as the proposal said), more API for the one
   source there is.

2. **No owner, but a record of the run** (review B3). ADR 0097 keeps runs without an owner (the owner's decision of
   2026-12-12): any author the host lets in may use any run's outputs, and the host's policy may refuse more. A run
   writes `/cicada/run.json` under its container's key once its check resolves, inside the `check` step (review B1: no
   new step, so running runs replay unchanged); it is `{"format": 1, "marks": …}`, the run's `Marks` as
   `sandbox-egress-catalog` defines them (`Resolved.marks`, with those its own stored inputs brought). A store error
   there ends the run `notStarted` with the new reason `outputsUnavailable`, without a retry, named for the store as
   `policyUnavailable` is (round 2, note). `copy_out` stores only paths under `/out`, so an agent cannot write it. A
   host that lists a run's files sees it.

3. **The check, in order** (review B4, B5). (1) The spec's own check. (2) For each referenced key, once: it starts
   with the runs' prefix, and its listing shows `/cicada/run.json` of at most 64 KiB, read capped as `end.json` is,
   that parses with `format` 1 (else `input.outputs`: not the outputs of an agent run of this version or later, or a
   record it cannot read; round 2, B2), and the listing has the file (`input.missing`). (3) The policy, which gives
   `inputBytes`, and the run's checks of what it resolved (`llm.*`, `egress.invalid`, `tool.invalid`), as today. (4)
   The stored inputs' sizes from the listings add up to at most `inputBytes` (`input.size`). (5) A stored input brings
   one part, `input <name>`, to each of the `private` and `untrusted` marks the producer's record holds; not to `exit`,
   which is a way out the producer had, not a property of its data. The run then runs `Marks::check` again, the
   trifecta rule (`trifecta`), on all of them. A producer's record already holds what its own stored inputs brought,
   so marks pass along a chain of runs, and a run's parts are at most its own and one per stored input, 16 (round 2,
   B1: naming the producer's parts would multiply them along a chain). The run, not the policy, builds the copies into
   its `ContainerRequest` (key, path, size, `/in/<name>`), so a host policy cannot add files; they are saved with the
   `check` step's outcome, from which `start` takes them. A store that cannot answer ends the run `notStarted`
   (`outputsUnavailable`).

4. **A cap.** `Limits::input_bytes` (`inputBytes`), the most bytes of stored inputs in all, in the catalog's `default`
   and `max` per author as `outputBytes` is, and in `PartialLimits` (16 MiB for both when the config leaves it out;
   `Limits::new` sets 16 MiB, a public field changes it); 0 is allowed and refuses any stored input (`input.size`). A
   spec over the author's maximum is refused `limits.input`.

5. **The copy.** `Inputs::stored: Vec<StoredCopy { outputs, path, to, bytes }>` in `cicada-containers`: in the create
   step the container actor reads each with its store's `read_file` before it creates anything, so a missing file pulls
   and makes nothing; a file gone since the check (`output_retention`) or of another size, and an actor without a store,
   end the container `notStarted` with the reason (each with a scenario; round 2, B4); a store error that can be retried
   counts and backs off as a runtime error does. It writes them with mode 0o644, whatever mode the producing agent gave
   them.

6. **Versions and tests.** `RunSpec`, `Limits`, the container's request and `EndReason` are in the run's state: the
   snapshots are recorded again; `AGENTS_VERSION` already rose to 3 in the unreleased 0.37.0 and rises again only if
   0.37.0 is released before this lands. E2E: a step of `AgentRunDockerTest` runs a command that writes
   `/out/result.json`, then a second run that names it as a stored input and copies it into its own result.

## Breakage

- Nothing breaks in Rust: `RunSpec`, `Limits`, `Inputs` and `EndReason` are `non_exhaustive`.
- Handoff: stored inputs, `inputBytes`, the marks they bring, the new refusals, the reason `outputsUnavailable` and
  the record `/cicada/run.json` a host sees when it lists a run's files, in the agents guide;
  `Inputs::stored` in the containers guide; the upgrade note for `AGENTS_VERSION` if it rises.

## Design review

Round 1 (`agent-inputs.design.1`, not yet): B1 the record is written in the `check` step, no new step; B2 a stored
input brings its producer's marks (Q1, the reviewer's pick, taken in the loop), so this waits for
`sandbox-door-egress`; B3 the owner rule is dropped, as ADR 0097 keeps runs without an owner by the owner's decision;
B4 the check's order, the run builds the copies; B5 the key's form and the runs' prefix. Notes taken: at most 16, mode
0o644, read before create with the size compared, "rises by one", the missing scenarios. Q2: the record is not a
format hosts write; an outside document comes as text, or later.

Round 2 (`agent-inputs.design.2`, after `sandbox-egress-catalog` landed, 2026-12-13; not yet): the marks by their
landed names, `Marks` and the rule `trifecta`; a stored input brings `private` and `untrusted`, not `exit`; the run
checks the marks again after adding them; `AGENTS_VERSION` stays at 0.37.0's 3. Its findings, taken: B1 one part per
stored input and mark; B2 the record capped at 64 KiB with `format` 1, else `input.outputs`; B3 the proposal matches,
the transcript finding moved to `transcript-failed-detail`; B4 the container's two error scenarios. Notes taken:
`cicada-e2e` in `Crates:`, `PartialLimits` and 0, the order of the run's rules and where the copies are saved, the
reason `outputsUnavailable`, the record in a host's listing, the scenarios for `exit` and a chain.
