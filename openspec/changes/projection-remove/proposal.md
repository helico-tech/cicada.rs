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

## To decide

- Whether the removal is refused while any node still declares the projection, and how a node would know that.

## Order

After `projection-api`. Before `sandbox-door`.

## Impact

Crates: cicada, cicada-axum, cicada-client, cicada-app.

A new store operation on the private backend, checked by the conformance suite; a route in `docs/openapi.json`; a
command in `docs/reference/cli.md`. The operations guide through the handoff.
