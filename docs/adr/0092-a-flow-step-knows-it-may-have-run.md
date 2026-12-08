# 0092. A flow step knows it may have run

Date: 2026-12-08

## Status

Accepted for `flow-step-attempt`. Adds to [ADR 0031](0031-durable-flows.md), [ADR
0044](0044-flow-requests-waits-and-cancellation.md) and [ADR 0080](0080-flow-runs-end-with-an-output-or-a-failure.md);
no guarantee changes: a step still runs at least once (G4).

## Context

A step closure runs again when its turn did not commit. A step that finds or creates something in another system, such
as a note on a merge request found by a marker, must then be careful: the other system may hold the first create while
its list does not show it yet. A handler has `attempt > 1` for this, but a `Step` shows no turn. And the claim count
alone misses a case: when the armed `Continue` ends without a commit and is not claimed again (a refusal after the
closure ran, a turn past its maximum duration, the claim limit, an admin cancel), a public `Continue`, a `Start`, an
operator retry or a redrive re-arms the run. The fresh `Continue` has `attempt` 1 and replays to the same point.
Factory relies on the answer for a guarantee (no second note), so it must never be "no" when the point may have run.

## Decision

- `Step::may_have_run()` is true when the armed `Continue` running the execution was claimed before (`attempt > 1`),
  or the run's state holds `rerun`. It is the same for the whole execution and speaks of its one new step. It works
  the same in a cleanup. Flow code reads it before `step.run`, moves it into the closure, and never branches on it.
- `FlowState::rerun: bool` is the mark, written only when true; a state saved without it reads false. A re-arm turn
  that replaces an armed `Continue` sets it, whether the replaced one ran or not; a re-arm with nothing armed (a new
  or parked run) keeps it as it is. A turn that runs flow code, saves nothing and arms again (a sleep or a deadline not
  due) sets it to its own `may_have_run()`. A turn that saves an entry, closes a wait, parks, cancels, fails the main
  code for good or ends the run clears it.
- The promise: within one life of a run, `may_have_run()` is never false when an earlier execution reached the same
  new step and did not commit. It may be true when nothing ran. It cannot see a new life of a run (deleted and created
  again, as a supervisor restart does: an empty journal, the same keys), nor a run created with saved progress unless
  that state sets `rerun`.
- The mark is in the state, not in a message header: a header is a wire convention that no contract hash checks, so an
  old host in a mixed fleet would drop it without a sign. A field changes the contract, which the hash enforces.

## Consequences

- The state schema of every flow type changes, and so does its contract hash. Cicada refuses a host or worker whose
  contract differs from the registered one, but it checks the hash when a node starts and on each lease request of a
  worker, not on each claim: a node started on the old contract keeps claiming until it stops. So the promise holds
  once every old node and worker of the flow type has stopped before the new contract is registered: the
  maintenance-window procedure of "Changing a contract" in `docs/operations.md`, or a new type name that old code never
  runs. `flow-journal-time`, in the same 0.32.0 release, changes these contracts too.
- Rust code that builds a `FlowState` by all its fields adds `rerun: false`.
- A host that pokes running runs with `Continue` (at every boot, say) marks each run's next new step: a slower path
  for that step, never a wrong one.
- Exactly once outside the system is still the step's work: the flag only tells it when to look harder.
