# L02 — A projection result belongs to one life of its actor

Source: the open proposal `projection-life-identity` of the old task list (found by the review of 0.40.1). This task
needs a design first.

## Problem

ADR 0102 requires a projection result to come from the actor's current life. The projection store's design notes an
exception when the creation time repeats. On the in-memory store and on SQLite with the clock held still, a late
result for version zero of a deleted actor was accepted for its replacement, and the lag scan found nothing.

## Change

Separate the identity of a life from the creation time that is shown. Compare a private identifier that is set at
creation and at restart and stays the same across claims. Keep the allowance for an older snapshot within the same
life. If the stored form changes, append a migration and plan for writers of the older version.

## Done when

- [ ] Tests on every store: the same clock tick; a clock that steps back; a restart in place; a delayed write after
      the new life has already produced rows.
- [ ] No new public field.

## Check

```sh
cargo test -p cicada --all-features projection
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features
```

## Out of scope

Leases for projections, a change log, projection work inside turns.
