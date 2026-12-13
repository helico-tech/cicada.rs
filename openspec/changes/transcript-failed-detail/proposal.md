# Proposal

## Why

From the code review of `agent-transcript-route` (2026-12-12), moved here from `agent-inputs` by its design review 2:
the transcript route's `failed` event carries the raw `TranscriptError` text, which can hold the actors' store's
error text, and `cicada-agents` logs it nowhere. `cicada-axum` logs store errors and sends a generic detail
(`crates/cicada-axum/src/problem.rs`).

## What Changes

- The `failed` event of a run's transcript stream sends a generic message; the route logs the real error.

## Order

After `actor-tool-inbox-cleanup`. Before `run-record-not-started`.

## Impact

Crates: cicada-agents.
