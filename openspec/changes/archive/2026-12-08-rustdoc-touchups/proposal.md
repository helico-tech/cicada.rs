# Proposal

## Why

The 0.33.0 batch left three small rustdoc notes; the owner chose to fix them (C1, 2026-12-08). The docs pass of 0.33.0
found that the rustdoc of `ActorSystem::get_actor` (`crates/cicada/src/runtime/system.rs`) still says "Address, state,
version and parent of an instance", although the `ActorSnapshot` it returns now also holds `last_turn_at` (ADR 0094)
and more. The code review of `give-back-check` found two doc comments with an uneven line break, a line cut short in
the middle of a paragraph: the rustdoc of `Cleanup::give_back` (`crates/cicada-actors/src/flow/pools.rs`, at "The
cleanup ids it saves") and the doc comment of `Oversee` (`crates/cicada-actors/tests/flow_request.rs`, at "with a
deadline of `timeout` seconds").

## What Changes

- The rustdoc of `ActorSystem::get_actor` names what the snapshot holds, the time of the last turn included, or points
  to `ActorSnapshot` for its fields.
- The two doc comments rewrapped at 120 columns, with the same words.

## Out of scope

- Behaviour, errors, messages or public API: none change.

## Lane

Lane: fast

## Order

After `app-blank-token`. Before nothing.

## Impact

Crates: cicada, cicada-actors.

Rustdoc and a test's doc comment; no public change.
