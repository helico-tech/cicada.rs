# 0101. A flow run removes itself after a time

Date: 2026-12-12

## Status

Accepted (2026-12-12, `flow-keep`, 0.35.0). Adds a message and a state field to every flow's contract ([ADR 0031](0031-durable-flows.md) and [ADR 0081](0081-a-flow-run-as-the-target-of-a-request.md)) and raises
Cicada's base version of flows to 1 ([ADR 0100](0100-a-version-per-type.md)). Every guarantee stays as it is.

## Context

An ended flow run stays in the store until somebody deletes it. Factory never deletes its runs (its issue 0157), so its
store and each of its lists grow with every run. Kubernetes removes a finished job a set time after its end
(`ttlSecondsAfterFinished`).

## Decision

- A flow may set `keep`, a duration, the same for every end; none by default, which keeps runs as today.
- The time starts when the run's caller has its outcome: in the turn that sends the outcome, or the turn that ends a
  run without a caller, the run sends itself a `FlowMsg::Remove` at that turn's time plus the keep and saves that
  instant as `removesAt`. The saved instant decides, also when the keep changes later.
- A run that a flow requested arms nothing: its caller may still send it `Cancel` from its cleanup, and a send to a
  removed run would reject the caller's commit. A child goes with its caller.
- `Remove` stops the run, with its children and their mailboxes, only when `removesAt` is set and due; otherwise it
  changes nothing. A lost `Remove` leaves the run until it is deleted.
- Runs that ended before get no removal; a host deletes them, except a run whose saved route belongs to a flow, as
  that flow's cleanup may still send it `Cancel`. `Continue` is unchanged.
- Once a run is gone, its key may start a new run; its step keys repeat the old ones.
- `FlowMsg` and `FlowState` change, so `FLOW_VERSION` becomes 1: every flow replaces its registration in a rolling
  upgrade, with no host action. Cicada promises that it reads every flow state saved since 0.17.

## Consequences

A store holds an ended run for at most its keep, unless a flow requested it or its removal was lost. A caller that may
ask twice with one key after the keep must remember what it asked, or never repeat a key. Removing a run removes its
children without their cleanup, and a container actor removed before its output retention leaves its outputs: a host
keeps runs at least that long, and the orphan watch reports a container left behind. Every node must run 0.34 or later
before this release, as older nodes do not check registered hashes in their claims.
