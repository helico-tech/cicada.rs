# Proposal

## Why

An agent changes nothing outside its container: a change comes back as files, and the host decides what to do with
it (ADR 0097, part 10). For a run on a Git checkout, the useful file is one patch of the work folder against the
checked-out commit. Split from `sandbox-runner` (2026-12-12); it follows `agent-run`, so the run that asks for
it exists.

## What Changes

- When the spec asks, the runner writes the changes in `/work` to `/out/changes/`: one patch against the checked-out
  commit, untracked files included, built in a fresh repository that runs nothing the agent's repository configures
  and uses none of its index.
- The run spec gets the field that asks for it.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes: a patch over a quarter of the run's output limit
is left out and marked `tooLarge`; binary files go into the patch as Git binary patches. After design review 2 the owner chose one
patch from a clean repository over a bundle of the commits (S1: A), recorded in ADR 0105. `design.md` holds the
rest.

## Out of scope

- Applying the changes: the host's job.

## Findings to take

From the code review of `sandbox-mcp` (2026-12-12), in `cicada-sandbox`: (1) `runner::run` registers
`std::env::current_exe()` as the `mcp` server, so a host that calls `run` from its own binary registers one without
`mcp`: say so in its rustdoc, and bring the module docs of `runner.rs` up to date (the MCP config, `submit_result`, the
removal of the partial file); (2) each problem a refused `submit_result` returns holds jsonschema's message with the
wrong value: cap each problem (for example 1 KiB), so a large value cannot make a tool result of megabytes; (3) a
request line nested deeper than serde_json's 128 levels answers `-32700` with `id: null`, so Claude Code's call waits
for its timeout: find the `id` another way or close the call; (4) `submit_schema` drops the root `$id`, and nested
`$id` and `$dynamicRef` are not rewritten: a caveat line in the guide's handoff.

## Order

After `sqlite-open-race`. Before `projection-store`.

## Impact

Crates: cicada-sandbox, cicada-agents.

The container contract of ADR 0097 (`/out/changes`, `end.json`'s `changes`) and ADR 0105. The docs handoff covers the spec field.
