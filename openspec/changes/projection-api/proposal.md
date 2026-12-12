# Proposal

## Why

The rows of `app-projections` are there for a screen, and a screen asks over HTTP and wants to know when to ask again.
The actor change feed is the wrong signal for that: its hint can arrive before the rows have the change, and Factory
built a stream of its own for this reason. The owner chose on 2026-12-12 that the browser listens to the projection.

## What Changes

- The rows of a projection over HTTP, filtered on its declared fields, in its order, paged:

  ```text
  GET /projections/code-findings?filter=repo=monorepo&filter=state=proposed&limit=50
  ```

  ```json
  {
    "version": 1,
    "complete": true,
    "items": [
      { "source": "sigrid.repo/monorepo", "key": "f-1042", "ord": 3, "row": { "repo": "monorepo", "state": "proposed" } }
    ],
    "next": null
  }
  ```

- The row's JSON Schema at `GET /projections/{name}/schema`, and the projections with their status at
  `GET /projections`, for an operator too:

  ```text
  $ cicada get projections
  NAME           VERSION  STATE     BEHIND  FAILING
  code-findings  1        current   0       0
  runs           2        building  3       0

  $ cicada get rows code-findings --filter repo=monorepo --limit 20
  ```

- `ActorClient` reads the rows. The read-only router has the routes too.
- The stream of hints is `projection-changes`; the removal of a projection is `projection-remove`.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes (`design.md`): the row's JSON Schema is served
(decision 2); a filter field that is not declared is `400` naming those that are; reads take the `operator` scope as
the other reads. The removal of a projection the app no longer
declares is split off into `projection-remove`, and after design review 1 the stream of hints into
`projection-changes`.

## Out of scope

- The stream of hints: `projection-changes`.
- Filters other than equality, and free text search.
- The terminal UI.

## Order

After `app-projections`. Before `projection-changes`.

## Impact

Crates: cicada, cicada-axum, cicada-client, cicada-app.

Additive HTTP routes; the CLI reference and the OpenAPI document. The HTTP, app and operations guides through the
handoff.
