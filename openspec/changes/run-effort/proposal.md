# Proposal

## Why

A `claudeCode` spec names a model, turns, a budget and server tools, but not Claude Code's effort. Factory's triage
tasks run Claude Code with `--effort high` (its gap 3, asked on 2026-12-13); without it, a run takes Claude Code's
default (`medium` on Claude Opus 5.5, as the recording of `sandbox-door` saw in `output_config`).

## What Changes

- `HarnessSpec::ClaudeCode` gains `effort`, optional, one of the levels the pinned Claude Code takes; the runner passes
  it as `--effort`. Without it, Claude Code's default, as today.

## To decide

- The levels: Claude Code's own list (`low`, `medium`, `high`, `xhigh`, `max`, to be checked against the pinned
  version's `--help`), or a level the API refuses for the run's model left to the API's answer.
- Whether the policy limits it (a maximum level per catalog), or the budget alone bounds what a higher level costs.
- The version: a new spec field changes the run's contract snapshot (`AGENTS_VERSION`).
- The door forwards a request's top-level `output_config` unchecked (`FIELDS` in `door/rules.rs`), though a key in it
  could change what a run costs or does; check it as `door-system-output-config` checks a `system` message's
  (`door-system-output-config`'s design review, note 4).

## Order

After `sandbox-door-command`.

## Impact

Crates: cicada-agents, cicada-sandbox.
