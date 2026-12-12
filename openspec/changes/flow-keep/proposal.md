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

## Decided

In `design.md`: one keep for every end; a run a flow requested never removes itself; runs that ended before are
deleted by the host; a container left behind is reported by the orphan watch; a removed run's key may start a new
run (ADR 0101).

## Findings to take

From the code review of `type-version-snapshots` (2026-12-12), as flow-keep rewrites flow snapshots with those
checks: the same-version sentence's "(delete the snapshot to record a new type)" reads oddly from the reference and
fixture checks; `check_references` ends with "If a change is meant and its version raised" also when only a doc
comment differs; a raise without a schema change lists only "contract hash changed", where a "version 1 -> 2" line
would be clearer.

## Out of scope

- Files in an output store: a container actor removed with its run before its output retention leaves them, so a
  host keeps runs at least that long (the handoff says so).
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
