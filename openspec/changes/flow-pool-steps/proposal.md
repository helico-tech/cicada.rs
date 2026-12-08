# Proposal

## Why

A flow takes a permit or a place with one wait since 0.31.0 (ADR 0091), and gives it back in its cleanup. The steps
around it (ask, wait, check the answer, release; in the cleanup: cancel an open ask, wait, release a grant that crossed
the cancel) are the same in every flow. Cicada's own guide, the rustdoc of `permits.rs` and two tests copy them, and
Factory has them as its own helpers. The owner approved the ask on 2026-12-08 (J3).

## What Changes

- `Step::take_permit(id, &Permits, ...)` and `Step::take_place(id, &Placement, needs)`: ask and wait in one call.
- `Step::release(id)`: give back what a `take_*` step got.
- `Cleanup::give_back(id)`: cancel an open ask and wait, or release a grant, or nothing when it was refused.

## To decide

- What `take_*` returns on a refusal or a cancel, and its error.
- The arguments of `take_permit` (the permit request) and the step ids it uses inside.
- Whether `give_back` finds the pool from the main journal alone.

## Out of scope

- Changing the pools' protocol (ADR 0091 stays).

## Order

After `app-node-hooks`. Before `flow-child-helpers`.

## Impact

Crates: cicada-actors.

Additive public API of `cicada-actors`; the actors guide's recipe becomes these calls, through the handoff.
