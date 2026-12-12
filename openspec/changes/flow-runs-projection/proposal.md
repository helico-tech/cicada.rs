# Proposal

## Why

A flow run that fails for good is in no list: it tells no watcher and leaves no dead letter, only its own state says
it. Factory's designs sent operators to the dead letters for it, where they found nothing (its issue 0124). Every host
of flows wants the same first list, and it should not need code. The owner agreed to a ready-made one on 2026-12-12.

## What Changes

- `cicada-actors` has a projection of the runs of the flow types a host names:

  ```rust
  App::new().host(FlowActor::new(review)).project(FlowRuns::of([ReviewFlow::TYPE, RunFlow::TYPE]))
  ```

  ```text
  $ cicada get rows flow-runs --filter status=failed
  RUN                         STATUS  WHY                       STARTED           ENDED
  runs.run/b09x3tq8w5ne       failed  the agent exited with 1   2026-12-11 10:44  2026-12-11 10:48
  ```

- A row has the run's type, status, failure, start, end, the wait it is parked in, its parent and its labels.

## To decide

- Whether an `App` adds it on its own for every hosted flow, or only when the host asks (my proposal: when asked).
- The end of a run: from the time of its last turn, or a field of its own in the state (a contract change).
- Whether labels can be a filter here, as their names are the host's.

## Findings to take

From the code review of `flow-keep` (2026-12-12), in `crates/cicada-actors/src/flow.rs`: three rustdoc lines (near
291, 336 and 365) run to 138–149 columns and want rewrapping at 120; the rustdoc of the `FlowMsg` type names its
messages but not `Remove` (only the variant's own rustdoc does).
The rustdoc of `Flow::keep` (near line 128) ends "A run that ended before 0.35.0 has no removal: delete it."; it
must skip a run whose saved route belongs to a flow (`reply.run` set), as `docs-handoff.md` of `flow-keep` says.

## Out of scope

- The input, the output and the journal of a run: a host that shows them writes a projection of its own.
- The same list for containers or the job graph.

## Order

After `agent-inputs`. The last change of the line.

## Impact

Crates: cicada-actors, cicada-examples.

Additive public API. The actors guide through the handoff.
