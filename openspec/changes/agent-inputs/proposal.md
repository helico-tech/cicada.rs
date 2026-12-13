# Proposal

## Why

A run's input can be too large for its spec, such as a document or the output of an earlier run. ADR 0097 keeps such
bytes out of actor state: the spec holds a reference, and the runner fetches it at start.

## What Changes

- An input in `RunSpec` may be a reference instead of a value.
- The node copies each referenced file from the output store into `/in` before the container starts, so one run's
  outputs can feed the next (ADR 0104); no door route and no `InputStore`.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes: a reference to an earlier run's outputs key and a
path; no owner (ADR 0097); the producer's marks come along; a cap `inputBytes` per author; checked at the run's check
step (`design.md`). Waits for `sandbox-egress-catalog`'s marks.

## Out of scope

- Repositories: they come in as mounts (`agent-run`).

## Order

After `sandbox-actor-tool`. Before `flow-ended-at`.

## Impact

Crates: cicada-agents, cicada-containers, cicada-e2e.

A new field in the run spec's contract; `AGENTS_VERSION` stays at the unreleased 0.37.0's 3, and rises only if 0.37.0
is released before this lands. ADR 0104.
