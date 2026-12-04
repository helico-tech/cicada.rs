# Proposal

## Why

The code reviews of `turn-log-observer` and `actor-helpers` (2026-12-04) left two small cleanups. The owner chose to do
them (C1). `register_unhosted` in `crates/cicada/src/testing/harness.rs` repeats how a node turns a registration into a
`StartProblem` (`crates/cicada/src/runtime/system.rs`, near `RegisterResult::Conflict`) and the contract check of
`register_contract`, so the three can drift apart. And line 2 of `crates/cicada-actors/tests/dead_letters.rs` is 143
columns, past the 120 of `rustfmt.toml` (rustfmt does not wrap comments).

## What Changes

- One private helper in `cicada` that registers a contract for start-up and returns its `StartProblem`, used by the
  node's start-up and by `TestActorsBuilder::register`. Same errors and texts as today.
- The module comment of `crates/cicada-actors/tests/dead_letters.rs` wrapped at 120 columns.

## Out of scope

- Behaviour, errors, messages or public API: none change.
- The other review notes (`TurnLog`'s cost with its target off, the `retry` wording, untested failure paths): dropped.

## Lane

Lane: fast

## Order

After `turn-log-observer`. Before nothing.

## Impact

Crates: cicada, cicada-actors.

An internal refactor and a comment; no public change.
