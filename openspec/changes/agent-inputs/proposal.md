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

## Findings to take

From the build of `sandbox-changes` (2026-12-12): it raised `AGENTS_VERSION` from 1 to 2 for 0.36.3; if this change
lands in the same unreleased version, it does not raise it again.

From the code review of `agent-transcript-route` (2026-12-12): its `failed` event carries the raw `TranscriptError`
text, which can hold the actors' store's error text, and `cicada-agents` logs it nowhere; `cicada-axum` logs store
errors and sends a generic detail (`crates/cicada-axum/src/problem.rs`). Send a generic message and log the real one.

## Order

After `agent-transcript-route`. Before `flow-ended-at`.

## Impact

Crates: cicada-agents, cicada-containers.

A new field in the run spec's contract; `AGENTS_VERSION` rises. ADR 0104.
