# 0104. Stored inputs are copied in by the node

Date: 2026-12-12

## Status

Accepted (`agent-inputs`, 0.37.0). Supersedes the input fetch through the door of
[ADR 0097](0097-an-agent-sandbox.md); the rule that large inputs stay out of actor state stays.

## Context

ADR 0097 planned that a spec holds a reference to a large input and that the runner fetches it through the door at
start, from a node-side `InputStore`. The node already writes `/in` before the container starts, and the host's output
store already holds every run's `/out`, the one source of large inputs so far.

## Decision

- A spec's stored input names a file of an earlier run's `/out` by that run's outputs key and a path. The container
  actor reads it from the output store before it makes anything and writes it to `/in/<name>` with the other inputs,
  with mode `0o644`. A file gone since the check, or of another size, ends the container `notStarted`.
- Runs still have no owner (ADR 0097's non-goal, the owner's decision of 2026-12-12): any author the host lets in may
  name any agent run's outputs; the host's policy may refuse more.
- A run records itself under its outputs key once its check resolves, inside its `check` step:
  `/cicada/run.json`, `{"format": 1, "marks": …}`, its marks with those its own stored inputs brought. `copy_out`
  stores only paths under `/out`, so an agent cannot write it. A stored input must name a key of the runs' prefix
  whose record is at most 64 KiB, read capped as `end.json` is, and parses with `format` 1 (`input.outputs`).
- A stored input brings one part, `input <name>`, to each of the `private` and `untrusted` marks its producer's record
  holds, not to `exit`, a way out the producer had and not a property of its data; the run then runs the trifecta
  rule again. So marks pass along a chain of runs, splitting a run in two does not get past the rule, and a run's
  parts are at most its own and one per stored input.
- The stored inputs of a run have a size limit, `inputBytes`, set per author by the catalog, and a count of 16. The
  run, not the policy, builds the copies, so a host policy cannot add files.
- An output store that cannot answer while the run checks its stored inputs or writes its record ends the run
  `notStarted` with the reason `outputsUnavailable`, without a retry, as `policyUnavailable` does for the policy.

## Consequences

- No door route and no `InputStore` trait; the runner does not change.
- The bytes pass through the node's memory once per start, up to `inputBytes`.
- Outputs of runs from before this decision cannot be referenced, as they have no record. A host that lists a run's
  files sees the record.
