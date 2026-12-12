# Proposal

## Why

A screen shows a projection's rows and must know when to read them again. The actor change feed is the wrong signal:
its hint can arrive before the rows have the change, the reason Factory built a stream of its own. The owner chose on
2026-12-12 that the browser listens to the projection. Split from `projection-api` after its design review 1, to keep
that change to one behaviour.

## What Changes

- A stream of hints per projection, sent by the serving node after its runner changed the rows that reads serve, as
  Server-Sent Events. A page reads its rows again:

  ```text
  GET /projections/code-findings/changes

  event: changed
  data: {"source":"sigrid.repo/monorepo"}
  ```

- The same stream in the core and in `ActorClient`.

## Out of scope

- Rows inside a hint, and a replay of hints: a page that connects again reads its rows.
- Hints from a SQLite store opened by a second process, as for the actor change feed.
- Hints between nodes: each node's runner sees every change itself.

## Order

After `projection-api`. Before `projection-remove`.

## Impact

Crates: cicada, cicada-axum, cicada-client.

An additive route in `docs/openapi.json`; ADR 0102 names the stream already. The HTTP guide through the handoff.
