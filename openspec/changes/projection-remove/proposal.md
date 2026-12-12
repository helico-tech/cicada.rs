# Proposal

## Why

A projection an app no longer declares keeps its rows in the store (ADR 0102, `projection-store`): no node runs it,
and nothing removes it. An operator needs a way to take it out. Split from `projection-api` on 2026-12-12, in the
change loop, to keep that change small.

## What Changes

- A store operation that removes every version of a projection: its rows, its source rows and its `projections` rows,
  in one transaction, in the order the other deletes keep.
- `DELETE /projections/{name}` on the full router, with the scope of the other operator writes, refused while the
  serving node declares the projection.
- `cicada delete projection <name>`, through it.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes (`design.md`, decision 2): the store keeps no record
of which nodes declare a projection; the route refuses only while the serving node declares it, and a node that still
declares it builds it again.

## Out of scope

- Listing projections that no node declares: an operator removes a name it knows (round 1, Q1).
- Refusing a removal while another node declares the projection: no store record of it.

## Findings to take

From the code review of `projection-store` (round 3, 2026-12-12), in `crates/cicada/src/tests/postgres/store.rs`: the
40,000-actor test polls `pg_stat_activity` inside the probe's open transaction, which freezes its list of backends, so
it passes only while the delete reuses the pool's idle connection: call `pg_stat_clear_snapshot()` before each poll or
poll `pg_locks`; and check `deleting.is_finished()` in the loop, so a delete that fails before it waits shows its own
error instead of a 30-second time-out.

## Order

After `projection-api`. Before `projection-changes` (moved ahead of it on 2026-12-12, in the change loop: its
scenario "An operator removes the projection" needs this change's removal).

## Impact

Crates: cicada, cicada-axum, cicada-client, cicada-app.

A new store operation on the private backend, checked by the conformance suite; a route in `docs/openapi.json`; a
command in `docs/reference/cli.md`. The operations guide through the handoff.
