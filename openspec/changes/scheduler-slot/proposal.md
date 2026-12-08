# Proposal

## Why

The scheduler puts the slot a message was sent for in a header (`cicada-slot`). A receiver that needs the slot copies
the header name and parses the time itself. The owner approved the ask on 2026-12-08 (J8).

## What Changes

- Export the header name as `SLOT_HEADER`.
- `Scheduler::slot(&Message) -> Option<Timestamp>`: the slot of a message the scheduler sent.

## To decide

- Its place: an associated function on `Scheduler`, or a free function in `scheduler`.

## Out of scope

- Other scheduler headers.

## Order

After `pool-ensure`. Before `member-probe-timeout`.

## Impact

Crates: cicada-actors.

Additive public API of `cicada-actors`; the actors guide through the handoff.
