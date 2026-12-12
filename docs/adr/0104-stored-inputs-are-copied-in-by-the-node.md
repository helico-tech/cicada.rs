# 0104. Stored inputs are copied in by the node

Date: 2026-12-12

## Status

Proposed (`agent-inputs`). Supersedes the input fetch through the door of [ADR 0097](0097-an-agent-sandbox.md); the
rule that large inputs stay out of actor state stays.

## Context

ADR 0097 planned that a spec holds a reference to a large input and that the runner fetches it through the door at
start, from a node-side `InputStore`. The node already writes `/in` before the container starts, and the host's output
store already holds every run's `/out`, the one source of large inputs so far.

## Decision

- A spec's stored input names a file of an earlier run's `/out` by that run's outputs key and a path. The container
  actor reads it from the output store and writes it to `/in/<name>` before start, with the other inputs.
- A run records its author under its outputs key; a run may name only outputs of the same author.
- The stored inputs of a run have a size limit, `inputBytes`, set per author by the catalog.

## Consequences

- No door route and no `InputStore` trait; the runner does not change.
- The bytes pass through the node's memory once per start, up to `inputBytes`.
- Outputs of runs from before this decision cannot be referenced, as they record no author.
