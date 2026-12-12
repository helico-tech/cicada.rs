# Proposal

## Why

An ended flow run stays in the store until somebody deletes it. Factory never does (its issue 0157), so its store and
each of its lists grow with every run. Kubernetes removes a finished job a set time after its end. The owner chose
this on 2026-12-12.

## What Changes

- A flow can say how long an ended run stays. The default is as today: until it is deleted.

  ```rust
  impl Flow for RunFlow {
      fn keep(&self) -> Option<Duration> {
          Some(self.keep) // from the host's settings, such as 30 days
      }
  }
  ```

  ```text
  10:00        the run ends: done, cancelled or failed; its caller gets the outcome
  + 30 days    the run deletes itself, with its children and their mailboxes
  ```

- The time starts at the end of the run, once its outcome was sent. A run that still runs or cleans up is never removed.
- `FlowMsg` gains the message the run sends itself for this, so the contract of every flow changes: with
  `type-versions` a raised version, not a stop.

## To decide

- Runs that ended before the flow had a `keep`: removed after a `Continue` from the host (my proposal), or never.
- One time for every end, or a longer one for a failed run (my proposal: one).
- A child whose container is not removed yet. My proposal: the run's own code removes it before it ends, as the guide
  says now, and the orphan watch reports one that was left.
- What the ADR says about the key: once a run is gone, a create with its key starts a new run. A caller that may ask
  twice after such a time has to remember what it asked.

## Out of scope

- Files in an output store: they have a retention of their own.
- Keeping the rows of a removed run in a projection (H2 of `app-projections`): they go with the run.
- Plain actors; they can stop themselves with a timer.
- Keeping the newest N runs.

## Order

After `type-version-snapshots`. Before `container-follow`.

It lands only after 0.34.0 is released: it raises the flows' versions, and a running 0.33 node does not check
the registered hash in its claims (`type-versions`, design review Q1).

## Impact

Crates: cicada-actors, cicada-sample-service, cicada-examples.

The contract of every flow. The actors guide through the handoff.
