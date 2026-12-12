# Design

The rows of `app-projections` over HTTP, the client's reads, and `cicada get projections` and `get rows`. The stream of
hints is split off into `projection-changes`, and the removal of a projection into `projection-remove`, to keep this
change to one behaviour (review B5). ADR 0102 gains its HTTP part (review B4). Version: the batch's unreleased
version; nothing breaks.

## Decisions

1. **Only declared projections.** The routes serve the projections the serving node declares (404 otherwise, with
   the problem type `no-such-projection`, which `projection-remove` also answers): the node knows their filters,
   their sources and their row's schema. A read is type-erased in the core: `system.projection(name)` gives an
   `Option<DeclaredProjection>`, whose `rows()` is `app-projections`' query with rows as `serde_json::Value` and
   whose `status()` is its runner's.

   **Whose view** (round 2, B1). The filters, the schema, the status and the 404 are the serving node's declaration;
   the rows are the version that reads serve, which another node may have built. During a rolling upgrade that adds a
   filter, a newer node takes `filter=owner=x` while the served older version's rows have no `owner` (an empty page),
   and an older node answers `400` for it. A page says its `version` and `/schema` says its own, so a client sees when
   they differ.

2. **The routes**, on the full and the read-only router, with the scope of the other reads (`operator`):
   - `GET /projections`: `{items: [{name, version, servedVersion, filters, sources, state, behind, failing: {count,
     actors: [{source, error, nextTry}]}, lastScanAt}]}`, each declared projection with `app-projections`' status, up
     to 10 failing actors. `version` is this node's, `servedVersion` the complete version that reads serve or `null`
     when none is complete, and `state` a plain string (`building`, `complete`, `stopped`) (round 3, B1);
   - `GET /projections/{name}?filter=<field>=<value>&limit=&cursor=&order=desc`: `{version, complete, items:
     [{source, key, ord, row}], next}`. `filter` is split at the first `=` and repeats, as `label` does on
     `GET /actors`, so no field name is reserved (review note); a `filter` without `=` is `400` (round 3, B2). A field
     that is no declared filter is `400` naming the declared ones; a field given twice, an `order` other than `asc` or `desc`, a `limit` outside 1–1,000 and a
     cursor that does not decode are `400` too. A cursor whose version is no longer read (`RowsError::VersionChanged`,
     after every completion of a new version) is `409` with the problem type `projection-version-changed`, so a screen
     reads from page one (round 2, B2). It has a second cause: during a first build, nodes with different `VERSION`s
     each serve their own, so paging through a load balancer can meet it again and again (round 3, note 2; in the
     handoff). `limit` defaults to 100;
   - `GET /projections/{name}/schema`: `{version, schema}`, the JSON Schema of this node's row and the version it
     belongs to, so a frontend can generate its types, as Factory does for its routes; a page's `version` tells
     whether its rows are that version's.

   All three go into `docs/openapi.json`. The builder adds them to the route table in `crates/cicada-axum/src/lib.rs`
   and gives the problem types `no-such-projection` and `projection-version-changed` doc comments (round 3, note 5).

3. **The client and the command line.** `ActorClient::projections()`, `rows(name, &RowsQuery)` and
   `projection_schema(name)`; `rows` and `projection_schema` answer `None` for `no-such-projection`, as `get_actor`
   does for an absent actor, while a plain `not-found` (a server without the routes) is an error. `cicada get projections` prints `NAME VERSION STATE BEHIND FAILING`; `cicada get rows
   <name> [--filter NAME=VALUE]… [--desc]` with the listings' paging (`--limit`, `--all`) prints `SOURCE KEY ORD ROW`
   (the row as one line of JSON) and no cursor, as the other listings; `-o json` gives the items. A page that is not
   complete adds a line on stderr, "version N of NAME is still being built: rows may be missing", in both outputs
   (round 3, note 3). With `--all`, a `409` mid-way fails the command, saying the projection changed versions and to
   run it again. The proposal's
   `ROWS` column is dropped: a count of rows is a store read per request for a column of size, while the status
   answers what an operator checks.

4. **ADR 0102's HTTP part** is written (commit a54c5cef): the routes, the `filter` parameter, the `409`, and whose
   view each part is (decision 1). The builder checks it against what it builds (round 3, note 1).

## Breakage

- Nothing breaks: new routes, client methods, commands, and in the core `ActorSystem::projection` with
  `DeclaredProjection`. `docs/openapi.json` and `docs/reference/cli.md` are
  regenerated. The sample service declares no projection, so no E2E step: the routes are tested in `cicada-axum`, the
  commands in `cicada-app`; the batch gate's E2E class for the HTTP crates is `ClusterApiTest`.
- Handoff: the routes in the HTTP guide and its route table, the HTTP contract in `docs/architecture.md`, the commands
  in the app and operations guides, the `409`'s two causes.

## Design review

Round 1 (`projection-api.design.1`, not yet): B1 and B2 (hints during a rebuild, a stream without a runner) go with
the hints into `projection-changes`; B3 `app-projections` now bounds `Row` by `JsonSchema`, and `filter=` reserves no
names; B4 ADR 0102's HTTP part; B5 the split. Notes taken: the proposal brought up to date, the serving node's view,
the schema's version, the CLI's paging and columns, the `400` answers. The question of a rolling upgrade goes to
`projection-changes`. Round 2 (`projection-api.design.2`, not yet): B1 whose view each part is; B2 the stale cursor's
`409` and the scenarios. Notes taken: the proposal's Why, the body of the list, the client's `None`, the core's
handle; `app-projections` no longer reserves filter names. Round 3 (`projection-api.design.3`, not yet): B1
`servedVersion` and a plain `state`; B2 scenarios for the client's `None` and error, `--all` meeting the `409`, a
`filter` without `=`. Notes taken: ADR 0102 checked, not written; the `409`'s second cause; a line on stderr for a page
not complete; the router's rustdoc and problem types. Note 4 (projection names that a URL or a flag would misread)
goes to `app-projections`: a name matches the type-name rule `[a-z][a-z0-9._-]*`.
