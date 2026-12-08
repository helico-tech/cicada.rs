# Proposal

## Why

A host sets up its pools at start-up and again after a restart with new settings. `Scheduler::ensure` and
`DeadLetters::ensure` do this for their actors; the permit pool and the placement pool have no such call, so each host
writes it (create, else resize; create, else configure and re-arm). The owner approved the ask on 2026-12-08 (J7).

## What Changes

- `Permits::ensure`: create the pool, or resize it when it exists.
- `Placement::ensure`: create the pool, or configure it and re-arm it when it exists.

## To decide

- The arguments and return value, as `Scheduler::ensure` (`Result<bool, ActorApiError>`, true when created).
- What a resize down does to permits held over the new size (the pool's existing `Resize` rule).

## Out of scope

- `Topic::ensure_subscriber` (Factory no longer needs it).
- The member's probe timeout (`member-probe-timeout`).

## Order

After `client-wait-state`. Before `scheduler-slot`.

## Impact

Crates: cicada-actors.

Additive public API of `cicada-actors`; the actors guide through the handoff.
