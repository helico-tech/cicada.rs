# Proposal

## Why

Three things around child flows are written by hand in each user: starting a child flow from an actor with itself as
the reply route (three lines in four Factory actors), cancelling a child flow asked with `request_flow` from a cleanup
and waiting for its end, and reading which run an outcome belongs to. The owner approved the ask on 2026-12-08 (J5).

## What Changes

- `FlowRun::start_child_in(turn, input)`: start a flow as a child of the turn's actor, with the actor as the reply route.
- `Cleanup::cancel_flow::<O>(request, timeout)`: cancel a child flow asked with `request_flow` and wait for its end.
- `FlowOutcome::run()`: the address of the run an outcome comes from.

## To decide

- Whether `FlowOutcome` carries the run today, or needs it added (a contract change of the outcome).
- What `cancel_flow` returns when the timeout passes.

## Out of scope

- Child flows that outlive their parent.

## Order

After `flow-pool-steps`. Before `client-wait-state`.

## Impact

Crates: cicada-actors.

Additive public API of `cicada-actors`; the actors guide through the handoff.
