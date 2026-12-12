# Design

The rows of `app-projections` over HTTP, with a stream of hints sent after the rows changed, the client's reads and
`cicada get projections` and `get rows`. The removal of a projection an app no longer declares, which
`projection-store` left to this change, is split off into `projection-remove` to keep this one small. Version: the
batch's unreleased version; nothing breaks.

## Decisions

1. **Only declared projections.** The routes serve the projections the serving node declares (404 otherwise): the node
   knows their filters, their sources and their row's schema. A read is type-erased in the core:
   `system.projection(name)` gives the declared one's rows as JSON (`app-projections`' read, decoded as
   `serde_json::Value`), its status and its hints.

2. **Hints after the change, from the node's own runner.** Every node with a store runs every projection it declares
   and so sees every change: a hint needs no store table and no `NOTIFY`. `system.projection(name).changes()` gives
   `ProjectionChange::Changed { source }` after the runner's `replace_rows` answered `Replaced`, or after a source
   actor's change hint found the actor gone (its rows went in the delete's transaction), and `Resync` first, after a
   completion (its own or found by a scan), after the scan that follows a `Resync` of the actor feed, and when a slow
   reader lags. `Stale` sends nothing: the newer state's write sends it. A runner that stops ends its streams; a
   browser connects again, possibly to a newer node. A hint carries no row: the page reads again. Not taken: a
   `NOTIFY` per write (a store change, and every node writes the same rows anyway); the actor feed alone (its hint can
   come before the rows, the reason Factory built its own stream).

3. **The routes**, on the full and the read-only router, with the scope of the other reads (`operator`; to decide 3):
   - `GET /projections`: each declared projection with its `version`, `filters`, `sources` and the status of
     `app-projections` (`state`, `behind`, `failing` with up to 10 actors, `lastScanAt`);
   - `GET /projections/{name}?<filter>=<value>&limit=&cursor=&order=desc`: `{version, complete, items: [{source,
     key, ord, row}], next}`; a query name that is no declared filter and none of `limit`, `cursor` and `order` is
     `400` naming the declared ones (to decide 2), a repeated filter `400`; `limit` 1–1,000, default 100;
   - `GET /projections/{name}/schema`: the JSON Schema of the row (to decide 1), so a frontend can generate its types,
     as Factory does for its routes; `app-projections` bounds `Row` by `JsonSchema` for it;
   - `GET /projections/{name}/changes`: Server-Sent Events as `GET /changes` writes them (`change-feed-http`):
     `resync` with `{}` first, `changed` with `{"source": "<address>"}`, no `id`, no replay, the same keep-alive.

   `app-projections`' build also refuses the filter names `limit`, `cursor` and `order`, so a query is never
   ambiguous. All four go into `docs/openapi.json`.

4. **SQLite in a second process** (to decide 4): no hint, as for the actor change feed; the hints are the serving
   node's own.

5. **The client and the command line.** `ActorClient::projections()`, `rows(name, &RowsQuery)`, `projection_schema`
   and `projection_changes(name)` (a stream as `changes`). `cicada get projections` prints `NAME VERSION STATE BEHIND
   FAILING`; `cicada get rows <name> [--filter k=v]… [--limit n] [--cursor c] [--desc]` prints the page, with
   `--output json` as the other commands. The proposal's `ROWS` column is dropped: a count of rows is a store read
   per request for a column of size, while the status answers what an operator checks.

## Breakage

- Nothing breaks: new routes, client methods and commands. `docs/openapi.json` and `docs/reference/cli.md` are
  regenerated. The sample service declares no projection, so no E2E step: the routes are tested in `cicada-axum`, the
  commands in `cicada-app`; the batch gate's E2E class for the HTTP crates is `ClusterApiTest`.
- Handoff: the routes and the stream in the HTTP guide, the commands in the app and operations guides, how a page uses
  the hints (read again on `changed` and `resync`).
