# Proposal

## Why

Every host wants a log line per turn. Factory wrote a generic `TurnObserver` for it (`crates/factory/src/turns.rs`,
nothing Factory-specific), and its tests register the contract of a type they do not host four times by hand. The
joint investigation (2026-12-04) proposed both for Cicada; the owner chose them (H3, H4).

## What Changes

- `cicada::observer::TurnLog`: logs every turn under the target `cicada::turns`: `debug` at the start and for each
  send, `info` when done, retried or cancelled, `warn` when failed or ended without a commit; each handler runs in the
  span `turn{actor msg}`. No payload is logged.
- `TestActorsBuilder::register::<A>()`: registers the contract of `A` without hosting it.

## Out of scope

- Turning `TurnLog` on by default in `App` (a host adds it with `observe`).
- A start-flow test helper: `FlowRun::start` of `actor-helpers` works on a test node.

## Order

After `actor-helpers`. Before nothing.

## Impact

Crates: cicada.

Additive public API of `cicada`; the core guide's observer section through the handoff.
