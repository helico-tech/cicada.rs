# Proposal

## Why

A placement member asks the host's probe what its node can take. A probe that hangs keeps the member from answering,
and nothing says so. Factory wraps its probe in a timeout and logs. The owner approved the ask on 2026-12-08 (J7), as a
change of its own.

## What Changes

- `MemberSettings::with_probe_timeout(duration)`: the member stops waiting for a probe after `duration`.
- The member logs once when probes start to time out, and once when one answers again.

## To decide

- What the member reports to the pool while its probe times out (nothing, or its last answer).
- The default: no timeout, or a fixed one.

## Out of scope

- Retrying a probe inside one turn.

## Order

After `scheduler-slot`. Before `app-tests-wait-for-node`.

## Impact

Crates: cicada-actors.

Additive public API of `cicada-actors`; the actors guide through the handoff.
