# Proposal

## Why

An agent changes nothing outside its container: a change comes back as files, and the host decides what to do with
it (ADR 0097, part 10). For a run on a Git checkout, the useful files are a Git bundle of the new commits and a patch
of what was not committed. Split from `sandbox-runner` (2026-12-12); it follows `agent-run`, so the run that asks for
it exists.

## What Changes

- When the spec asks, the runner writes the changes in `/work` to `/out/changes/`: a bundle of the commits after the
  checked-out one, and a patch of the uncommitted changes, untracked files included.
- The run spec gets the field that asks for it.

## To decide

- Bounds: a bundle or patch over the output size limit.
- Binary files in the patch.

## Out of scope

- Applying the changes: the host's job.

## Order

After `agent-image`. Before `app-projections`.

## Impact

Crates: cicada-sandbox, cicada-agents.

The container contract of ADR 0097 (`/out/changes`). The docs handoff covers the spec field.
