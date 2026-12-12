# Design

The rows of `app-projections` over HTTP, the client's reads, and `cicada get projections` and `get rows`. The stream of
hints is split off into `projection-changes`, and the removal of a projection into `projection-remove`, to keep this
change to one behaviour (review B5). ADR 0102 gains its HTTP part (review B4). Version: the batch's unreleased
version; nothing breaks.

## Decisions

1. **Only declared projections.** The routes serve the projections the serving node declares (404 otherwise, with
   the problem type `no-such-projection`, which `projection-remove` also answers): the node
   knows their filters, their sources and their row's schema. A read is type-erased in the core:
   `system.projection(name)` gives the declared one's rows as JSON (`app-projections`' read, decoded as
   `serde_json::Value`) and its status. The status is the serving node's own runner's.

2. **The routes**, on the full and the read-only router, with the scope of the other reads (`operator`; to decide 3):
   - `GET /projections`: each declared projection with its `version`, `filters`, `sources` and the status of
     `app-projections` (`state`, `behind`, `failing` with up to 10 actors, `lastScanAt`), as this node sees it;
   - `GET /projections/{name}?filter=<field>=<value>&limit=&cursor=&order=desc`: `{version, complete, items:
     [{source, key, ord, row}], next}`. `filter` is split at the first `=` and repeats, as `label` does on
     `GET /actors`, so no field name is reserved (review note). A field that is no declared filter is `400` naming the
     declared ones (to decide 2); a field given twice, an `order` other than `asc` or `desc`, a `limit` outside
     1–1,000 and a cursor that does not decode or whose version is no longer read are `400` too. `limit` defaults to
     100;
   - `GET /projections/{name}/schema`: `{version, schema}`, the JSON Schema of this node's row and the version it
     belongs to (to decide 1), so a frontend can generate its types, as Factory does for its routes; a page's `version`
     tells whether its rows are that version's.

   All three go into `docs/openapi.json`.

3. **The client and the command line.** `ActorClient::projections()`, `rows(name, &RowsQuery)` and
   `projection_schema(name)`. `cicada get projections` prints `NAME VERSION STATE BEHIND FAILING`; `cicada get rows
   <name> [--filter NAME=VALUE]… [--desc]` with the listings' paging (`--limit`, `--all`) prints `SOURCE KEY ORD ROW`
   (the row as one line of JSON) and no cursor, as the other listings; `-o json` gives the items. The proposal's
   `ROWS` column is dropped: a count of rows is a store read per request for a column of size, while the status
   answers what an operator checks.

4. **ADR 0102's HTTP part**: the three routes and their shapes, the `filter` parameter, and that status and reads are
   the serving node's view, written into the ADR while it is proposed.

## Breakage

- Nothing breaks: new routes, client methods and commands. `docs/openapi.json` and `docs/reference/cli.md` are
  regenerated. The sample service declares no projection, so no E2E step: the routes are tested in `cicada-axum`, the
  commands in `cicada-app`; the batch gate's E2E class for the HTTP crates is `ClusterApiTest`.
- Handoff: the routes in the HTTP guide and its route table, the HTTP contract in `docs/architecture.md`, the commands
  in the app and operations guides.

## Design review

Round 1 (`projection-api.design.1`, not yet): B1 and B2 (hints during a rebuild, a stream without a runner) go with
the hints into `projection-changes`; B3 `app-projections` now bounds `Row` by `JsonSchema`, and `filter=` reserves no
names; B4 ADR 0102's HTTP part; B5 the split. Notes taken: the proposal brought up to date, the serving node's view,
the schema's version, the CLI's paging and columns, the `400` answers. The question of a rolling upgrade goes to
`projection-changes`.
