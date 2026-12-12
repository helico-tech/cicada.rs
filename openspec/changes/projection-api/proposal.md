# Proposal

## Why

The rows of `app-projections` are there for a screen, and a screen asks over HTTP and wants to know when to ask again.
The actor change feed is the wrong signal for that: its hint can arrive before the rows have the change, and Factory
built a stream of its own for this reason. The owner chose on 2026-12-12 that the browser listens to the projection.

## What Changes

- The rows of a projection over HTTP, filtered on its declared fields, in its order, paged:

  ```text
  GET /projections/code-findings?repo=monorepo&state=proposed&limit=50
  ```

  ```json
  {
    "items": [
      { "key": "f-1042", "source": "sigrid.repo/monorepo", "row": { "repo": "monorepo", "state": "proposed" } }
    ],
    "next": null
  }
  ```

- A stream of hints, sent after the rows were written, as Server-Sent Events. A page asks for its rows again:

  ```text
  GET /projections/code-findings/changes

  event: changed
  data: {"source":"sigrid.repo/monorepo"}
  ```

- The projections themselves, for an operator:

  ```text
  $ cicada get projections
  NAME           VERSION  ROWS  BEHIND  FAILING
  code-findings  1        312   0       0
  runs           2        1041  3       0

  $ cicada get rows code-findings --filter repo=monorepo --limit 20
  ```

- `ActorClient` reads the rows and the stream. The read-only router has the routes too.

## To decide

- Whether the JSON Schema of a row is served, so that a frontend can generate its types, as Factory does for its routes.
- A name in a query that is no declared filter: `400` with the names that are (my proposal).
- The scope of a token that may read projections: as the other reads, `operator` (my proposal).
- How a store on SQLite tells a second process of a change: not, as for the actor change feed.

## Out of scope

- Rows inside a hint, and a replay of hints: a page that connects again asks for its rows.
- Filters other than equality, and free text search.
- The terminal UI.

## Order

After `app-projections`. Before `flow-runs-projection`.

## Impact

Crates: cicada, cicada-axum, cicada-client, cicada-app.

Additive HTTP routes; the CLI reference and the OpenAPI document. The HTTP, app and operations guides through the
handoff.
