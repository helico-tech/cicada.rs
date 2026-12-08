# Proposal

## Why

Factory's dashboard (its issue 0116) shows when each actor last ran a turn. Today its Actors page reads every outcome
of each actor to find the newest one. The owner chose to take this after v0.31.0 (F3 A, 2026-12-07); it blocks nothing.

## What Changes

Chosen in the design (ADR 0094): the time of an actor's last turn, kept on the actor row by an appended migration 10.

- **BREAKING:** `ActorRecord`, `ActorSnapshot` and `ActorView` gain `last_turn_at: Option<Timestamp>` (`lastTurnAt`
  on the wire, after `pinnedTo`), so struct literals and exhaustive patterns of them add the field: 0.33.0.
- Not chosen: `GET /outcomes` for one address, newest first, with a limit, served by an index.

## To decide

- Which of the two; the first needs the time kept per actor (a schema change: an appended migration), the second an
  order and an index.
- What counts as a turn: a finished outcome only, or also a retried attempt.
- Both store backends, the conformance suite and the OpenAPI document.

## Out of scope

- Other dashboard data.

## Order

After `app-command-aliases`. Before `give-back-check`.

## Impact

Crates: cicada, cicada-axum, cicada-client, cicada-app.
