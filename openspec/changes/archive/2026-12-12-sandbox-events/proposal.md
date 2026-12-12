# Proposal

## Why

The agent sandbox (ADR 0097) runs an agent program and shows what it does as typed events. Every agent program writes
its own format: Claude Code its `stream-json`, a command only its output. One event model, and one trait for the
program, let a host switch the program and keep its transcript, its store and its viewers. This change builds them
inside the new crate `cicada-sandbox`, tested without Docker.

## What Changes

- A new crate `cicada-sandbox` with no Cicada runtime in it.
- `AgentEvent`: a `seq` per run from 1 without gaps, a time, the ids of its item and parent, a kind (`started`,
  `message`, `thought`, `toolCall`, `toolResult`, `progress`, `usage`, `delta`, `ended`) and the kind's own fields (the program's own lines stay in its session file in `/out`).
- The `Harness` trait: it runs its program to the end in a prepared folder and emits events as they happen.
- Two harnesses: `ClaudeCode`, which reads Claude Code's `stream-json` (with token deltas as `delta`), and `Command`,
  which runs a program as given and emits its output lines as `progress`.
- Tests on recorded `stream-json` from a pinned Claude Code version.

## Decided

In `design.md`: the event's JSON with the kind as a tag; usage as totals so far with a cost only when the program
gives one; a `Command` reports its exit code in `ended`; the prompt goes on stdin; a reader keeps an unknown kind.

## Out of scope

- Writing settings, instructions and MCP config, and the `/in` and `/out` layout: `sandbox-runner`.
- ACP and Codex harnesses.

## Order

After `container-follow`. Before `sandbox-runner`.

## Impact

Crates: cicada-sandbox.

A new crate and its workspace entry. Nothing that exists changes. The docs handoff names the crate for the map.
