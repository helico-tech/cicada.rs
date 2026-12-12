# Proposal

## Why

`app-projections` lets an app shape list rows from its actors and Cicada keep them (owner's picks P2, T2, H1 on
2026-12-12). It is too large for one change, so it is split in two (2026-12-12, in the change loop): this change adds
the tables and the store's operations on them, with the conformance tests of every backend; `app-projections` adds the
`Projection` trait, the runner and the read API on top.

## What Changes

- An appended migration adds three tables: a projection's versions, the source actors each version has handled, and
  its rows.
- The private store trait gains the operations the runner needs: replace one actor's rows, conditionally; find the
  actors a version is behind on; mark a version complete and remove older ones; list the versions; read rows with
  filters, an order and pages. An actor's delete removes its projection data.
- ADR 0102: what a projection promises and what it does not.

## Order

After `sandbox-changes`. Before `app-projections`.

## Impact

Crates: cicada.

A schema change (migration 14, additive) and the private store trait. No public API, guarantee, contract or turn
change. The handoff names the new tables for the operations guide.
