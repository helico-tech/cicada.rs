# Proposal

## Why

A flow's journal says what each step returned, not when. A user who shows a run's progress (Factory's dashboard: when
the run got its permit, its place, its fetch) adds a step only to record a clock: Factory saves 7 such steps per run,
7 turns more. The turn that saves an entry has a time already (the store time at its claim, which sleeps count from).
The owner approved the ask on 2026-12-08 (J4).

## What Changes

- **BREAKING:** each `JournalEntry` carries the time of the turn that saved it. The state schema of every flow
  changes, so every flow's contract hash changes. A journal saved before still reads.
- `FlowState::at(id)`: the time of a step's entry.
- `FlowState::reply::<T>(request_id)`: the reply a closed wait selected for a request.
- `FlowState::open_wait()`: the wait the run is parked in, if any.
- A new ADR: the time on the journal and what it means.

## To decide

- Which time: the claim time of the turn (as a sleep uses), or the commit time.
- The shape of an entry saved before (no time): `Option`, or a default.
- The return types of the three readers.

## Out of scope

- A time on the cleanup's entries beyond what the same field gives.
- Retention of finished runs.

## Order

After `folder-output-store`. Before `app-host-command`.

## Impact

Crates: cicada-actors.

Breaking: the contract of every flow (the generated contract references and the test flow's contract change). An ADR
with its row; the actors guide and the upgrade guide through the handoff.
