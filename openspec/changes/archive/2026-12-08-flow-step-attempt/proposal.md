# Proposal

## Why

A flow step's closure runs its effect once per point of a run, unless the turn that ran it does not commit: then a
later turn runs it again (at least once). A step that finds or creates something in another system, such as a note on
a GitLab merge request found by a marker, must treat a run after such a turn as "unsure": the other system may already
hold the first create while its list does not show it yet. The turn knows whether its message was claimed before
(`turn.message()` has `attempt`, `failures` and `lost_claims`); a `Step` does not show it. Factory needs this for a
guarantee (no second note); the owner approved the ask on 2026-12-08 (J9). It is Factory's must-have, so it comes first.

## What Changes

- A method on `Step` (Factory proposed `Step::attempt()`) that tells the code of a step whether the delivery running
  it may have run this point before without a commit.
- The rustdoc of `Step::run` names it for find-or-create effects.
- **BREAKING:** a mark in `FlowState` (set when a re-arm replaces an armed message) changes every flow's contract hash,
  so old and new hosts or workers of a flow type cannot run together (ADR 0092, design review 1).

## To decide

- What it returns: the claim number of the message, or a plain "may have run before" yes/no.
- Which cases count: a lost claim, a retried failure, an operator retry of a failed message, a parked wait resumed.
- Whether the cleanup's steps see the same.

## Out of scope

- Making outside effects exactly once: the step still runs at least once.
- The armed poll helper (`poll-helper`; Factory no longer needs it, J10).

## Order

After `flow-pinned-child`. Before `folder-output-store`.

## Impact

Crates: cicada-actors, cicada-sample-service.

Breaking: the contract of every flow (the test flow's contract, the sample service's flow snapshots and
`contract-texts.json` change; no ready-made actor's contract reference holds a journal). ADR 0092 with its row; the
actors guide and the upgrade guide through the handoff.
