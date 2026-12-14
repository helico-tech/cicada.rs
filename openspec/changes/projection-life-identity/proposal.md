# Proposal

## Why

ADR 0102 requires a result from the actor's current life. The archived projection-store design notes
an exception when the creation time repeats. On memory and SQLite with the clock held still, a late
result for version zero of a deleted actor was accepted for its replacement and the lag scan found nothing.

## What Changes

Separate the identity of a life from the displayed creation time. Evaluate a private identifier set at
creation and restart, stable across claims. Keep the existing allowance for an older snapshot within the
same life. If storage changes, append a migration and plan for older writers. Test the same clock tick,
a clock step back, an in-place restart and a delayed write after a new life has already produced rows.

Out of scope are new public fields, projection leases, a change log and synchronous projection work in turns.

## Order

After `validation-after-type-replacement`.

## Impact

Crates: cicada
