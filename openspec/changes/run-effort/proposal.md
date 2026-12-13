# Proposal

## Why

A `claudeCode` spec names a model, turns, a budget and server tools, but not Claude Code's effort. Factory's triage
tasks run Claude Code with `--effort high` (its gap 3, asked on 2026-12-13; the owner's yes, F1, the same day); without
it, a run takes Claude Code's default (`medium` on Claude Opus 5.5, as the recording of `sandbox-door` saw in
`output_config`).

## What Changes

- `HarnessSpec::ClaudeCode` gains `effort`, optional, one of the levels the pinned Claude Code takes; the runner passes
  it as `--effort`. Without it, Claude Code's default, as today.
- The door checks a request's top-level `output_config` as it checks a `system` message's, refusing another key than
  `effort`, which it forwarded before.

## Decided

- The levels, the door's check of the top-level `output_config` and the version: design, decisions 1 to 3.

## Order

After `sandbox-door-command`.

## Impact

Crates: cicada-agents, cicada-sandbox. **BREAKING**: the agent contract snapshots (under `sandbox-door-command`'s
`AGENTS_VERSION` 5), the Rust API (a field on both `HarnessSpec::ClaudeCode` variants), and the door's refusal of
another top-level `output_config` key.
