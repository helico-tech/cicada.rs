# Docs handoff for projection-api

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The rows of `app-projections` over HTTP, through the client and on the command line. All additive; nothing breaks.
It builds on the prose `app-projections` handed off (the core guide's section on projections), which is not written
yet: write that first, then this.

- Core: `ActorSystem::projection(name) -> Option<DeclaredProjection>` for a projection this node declares. A
  `DeclaredProjection` has `name()`, `version()`, `filters()`, `sources()`, `schema()` (the JSON Schema, draft
  2020-12, of this node's `Row`), `rows()` (a `RowsQuery<serde_json::Value>`: the typed read's filters, order and
  paging with each row as JSON) and `status()`. A filter the projection does not declare now fails with a text that
  names the declared ones (`code-findings declares no filter 'colour': its filters are repo, state`).
- HTTP, on `actor_api` and `actor_api_read`, `operator` scope:
  - `GET /projections`: `{items: [{name, version, servedVersion, filters, sources, state, behind, failing: {count,
    actors: [{source, error, nextTry}]}, lastScanAt}]}`, in the order declared. `version` is this node's,
    `servedVersion` the complete version reads serve (any node's) or `null`, `state` `building`, `complete` or
    `stopped`, up to 10 failing actors.
  - `GET /projections/{name}?filter=<field>=<value>&order=asc|desc&cursor=&limit=`: `{version, complete, items:
    [{source, key, ord, row}], next}`. `filter` repeats and is split at the first `=`; `limit` 1–1,000, default 100.
  - `GET /projections/{name}/schema`: `{version, schema}`, this node's.
  - `400` for a field that is no declared filter (the detail names those that are), a `filter` without `=`, a field
    given twice, an `order` other than `asc`/`desc`, a bad `limit` or a cursor that does not decode; `404` with the new
    problem type `urn:cicada:problem:no-such-projection` for a name this node does not declare; `409` with the new
    problem type `urn:cicada:problem:projection-version-changed` for a cursor of a version no longer read.
  - Wire types in `cicada::api`: `ProjectionListView`, `ProjectionView`, `ProjectionFailingView`, `FailingActorView`,
    `ProjectionRowsView`, `ProjectedRowView`, `ProjectionSchemaView`. `docs/openapi.json` is regenerated
    (`listProjections`, `listProjectionRows`, `getProjectionSchema`).
- Client: `ActorClient::projections()`, `rows(name, &RowsQuery)` and `projection_schema(name)`, with the new
  `cicada_client::RowsQuery` (`new`, `filter`, `descending`, `after`, `limit`). `rows` and `projection_schema` answer
  `None` for `no-such-projection`; a plain `404` (a server without the routes) is an error.
- Command line: `cicada get projections` and `cicada get rows NAME [--filter FIELD=VALUE]… [--desc] [--limit N]
  [--all]`. `docs/reference/cli.md` is regenerated. A name that breaks the rule of a projection's name
  (`[a-z][a-z0-9._-]*`, at most 128 characters) is a usage error, checked by the new
  `cicada::projection::check_name`. The ROW column escapes DEL and the C1 controls as the other cells do.
- Proof: `crates/cicada/tests/projections.rs` (the handle), `crates/cicada-axum/tests/projections.rs` (every HTTP
  scenario of the spec, both routers), `crates/cicada-client/tests/projections.rs`, `crates/cicada-app/tests/cli.rs`
  (`the_projections_and_their_rows_are_listed_filtered_and_paged`,
  `get_rows_all_fails_when_the_projection_changes_versions_between_pages`,
  `get_rows_says_on_stderr_that_a_version_is_still_being_built`).
- Rustdoc: the route table and a new **Projections** paragraph in the crate docs of `cicada-axum`.

## 1. The routes in the HTTP guide

**Where.** `docs/guide/http.md`, `HTTP API`: a row in the route table, and a new subsection `Read projections over
HTTP` after `Follow changes over HTTP`.
**Text.** Table row: `| Read projections | GET /projections, GET /projections/{name}, GET /projections/{name}/schema |`.
Subsection: a screen reads a projection's rows over HTTP; the node serves the projections it declares (`App::project`
or `ActorSystemBuilder::project`), others are `404 no-such-projection`.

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

Then: `filter` is `field=value`, split at the first `=`, repeated for more fields (all must match); only declared
filters (`400` names them); `order=desc` reverses; pass `next` back as `cursor` with the same filters and order.
`GET /projections/{name}/schema` gives `{version, schema}` to generate a frontend's row type from; compare its
`version` with a page's. `GET /projections` lists each with its status, for an operator too. From Rust,
`ActorClient::rows`:

```rust
let query = RowsQuery::new().filter("repo", "monorepo").limit(50);
if let Some(page) = actors.rows("code-findings", &query).await? {
    if let Some(next) = page.next {
        let more = actors.rows("code-findings", &query.after(next)).await?;
    }
}
```

(Compiled as the rustdoc of `cicada_client::RowsQuery` in `crates/cicada-client/src/projections.rs`.)
**Caveats.**
- **Whose view.** The filters, the schema, the status and the `404` are the serving node's declaration; the rows are
  the version reads serve, which another node may have built. During a rolling upgrade that adds a filter, a newer
  node takes `filter=owner=x` and answers an empty page of the older version, while an older node answers `400`.
- **The `409`.** A cursor of a version no longer read is `409 projection-version-changed`: read again from the first
  page. Two causes: a newer version completed between two pages; and, during a first build (no version complete yet),
  nodes with different `VERSION`s behind one address each serve their own, so paging through a load balancer can meet
  it again and again until one version completes.
- `complete: false`: the version's rows are still being built; rows may be missing.

## 2. The HTTP contract in the architecture

**Where.** `docs/architecture.md`, `HTTP contract`, a paragraph after the one on `GET /changes`.
**Text.** `GET /projections`, `GET /projections/{name}` and `GET /projections/{name}/schema` (ADR 0102) serve on both
routers the projections the serving node declares, `404 no-such-projection` for any other name. The filters, schema
and status are that node's; the rows are those of the version reads serve (the highest complete one, any node's, or
the node's own while none is complete), and a page says its `version`. A cursor carries its version; one of a version
no longer read is `409 projection-version-changed`. Also the `cicada-axum` row of the `Crates` table: add "the
projections a node declares (`GET /projections`)".

## 3. The commands in the app guide

**Where.** `docs/guide/app.md`, `Command line and terminal UI`: the `Inspect` row of the task table, and a short
example after it.
**Text.** Add `get projections`, `get rows NAME` to the table; a malformed name (`Balances`, `a/b`) is a usage error
before any request. Example:

```text
$ cicada get projections
NAME           VERSION  STATE     BEHIND  FAILING
code-findings  1        complete  0       0

$ cicada get rows code-findings --filter repo=monorepo --limit 20
SOURCE                KEY     ORD  ROW
sigrid.repo/monorepo  f-1042  3    {"repo":"monorepo","state":"proposed"}
```

`--filter FIELD=VALUE` repeats, `--desc` reverses, `--limit` and `--all` page as the other listings; `-o json` gives
the items. The output shape is from `the_projections_and_their_rows_are_listed_filtered_and_paged` in
`crates/cicada-app/tests/cli.rs`.
**Caveats.** A page of a version still being built prints `version N of NAME is still being built: rows may be
missing` on standard error, in every output format. With `--all`, a newer version completing between two pages fails
the command ("projection NAME changed versions while it was read; run the command again").

## 4. Projections in operations

**Where.** `docs/operations.md`, `On call`, a new subsection `Projections`.
**Text.** `cicada get projections` shows each projection the node declares: `STATE` `building` (its version is not
complete; reads serve an older one, or the rows built so far), `complete`, or `stopped` (a higher version is
complete, so this node writes nothing more: a newer node owns it); `BEHIND`, the actors the last scan found behind;
`FAILING`, the actors whose rows could not be made. `-o json` (or `GET /projections`) lists up to 10 failing actors
with their error and next try. Each node answers for itself: ask the node whose status you want.
**Caveats.** The `409` of a read during a first build with mixed versions behind one address (see 1).

## Blocking

None.

## Status

Ran at the build (before code review 1): `cargo test --workspace` with `CICADA_PG_URL` set (PostgreSQL), 5153 passed
and 0 failed; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --all --check`; `cargo check -p
cicada-app` alone and with `sqlite`, `postgres` and `tui` each alone; `cargo test -p cicada-examples --test docs` (11
passed) and `--test skill` (18 passed); `openspec validate projection-api --strict`. After the fixes of code review 1
and the rebase on main: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test
-p cicada-app` (278 passed) and with `--all-features` (310 passed); `cargo test -p cicada-axum -p cicada-client` (317
passed); `cargo test -p cicada-examples --test docs` (11 passed); `cargo test -p cicada --features testing --test
projections` (4 passed); none failed.
All prose above is proposed text; none of it is written. `docs/openapi.json` and `docs/reference/cli.md` are regenerated
in the
change.
