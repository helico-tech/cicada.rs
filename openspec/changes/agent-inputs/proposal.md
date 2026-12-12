# Proposal

## Why

A run's input can be too large for its spec, such as a document or the output of an earlier run. ADR 0097 keeps such
bytes out of actor state: the spec holds a reference, and the runner fetches it at start.

## What Changes

- An input in `RunSpec` may be a reference instead of a value.
- `InputStore`, the node-side trait, with a ready-made one on an `OutputStore`, so one run's outputs can feed the next.
- The runner fetches each reference through the door into `/in`; the door asks the node.

## To decide

- The reference's form, and a size cap per run.
- Whether the policy checks a reference at save time, at start, or both.

## Out of scope

- Repositories: they come in as mounts (`agent-run`).

## Order

After `container-follow-fixes`. Before `container-runsc`.

## Impact

Crates: cicada-agents, cicada-sandbox.

A new field in the run spec's contract. A new node route the door calls.
