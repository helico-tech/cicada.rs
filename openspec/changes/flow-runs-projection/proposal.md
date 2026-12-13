# Proposal

## Why

A flow run that fails for good is in no list: it tells no watcher and leaves no dead letter, only its own state says
it. Factory's designs sent operators to the dead letters for it, where they found nothing (its issue 0124). Every host
of flows wants the same first list, and it should not need code. The owner agreed to a ready-made one on 2026-12-12.

## What Changes

- `cicada-actors` has a projection of the runs of the flow types a host names:

  ```rust
  App::new()
      .host(FlowActor::new(review))
      .host(FlowActor::new(run))
      .project(FlowRuns::new().flow::<ReviewFlow>().flow::<RunFlow>())
  ```

  ```text
  $ cicada get rows cicada.flow-runs --filter status=failed
  SOURCE                 KEY  ORD            ROW
  runs.run/b09x3tq8w5ne  run  1765449840000  {"type":"runs.run","status":"failed","failure":"the agent exited with 1",…}
  ```

- A row has the run's type, status, failure, start, end, the wait it is parked in, its parent and its labels.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes (`design.md`): the host asks for it, by flow type;
the end is a field `endedAt` of the run, split off into `flow-ended-at` after design review 1; labels are no filters,
as a projection's filters are constant.

## Out of scope

- The input, the output and the journal of a run: a host that shows them writes a projection of its own.
- The same list for containers or the job graph.

## Order

After `flow-ended-at`. Before `actor-tool-inbox-cleanup`.

## Impact

Crates: cicada-actors, cicada-examples.

Additive public API. The actors and design guides through the handoff.
