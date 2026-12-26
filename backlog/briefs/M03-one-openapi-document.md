# M03 — A node serves one OpenAPI document of all its routes

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: node.md, The merged document.

## Problem

`GET /openapi.json` describes the actor API only. `flow_routes` makes its document and drops it. So a client generated
from a live node lacks flows, and each further crate with routes would add a file of its own. And `cicada-axum` holds
the scopes of the flow routes, which it should not know.

## Change

- `ApiRoutes` in `cicada-axum`: a router with its document. `App::routes` takes `Into<ApiRoutes>`; a plain `Router`
  still works, needs `operator` and is in no document. `flow_routes` returns `ApiRoutes`.
- `cicada-axum` merges the documents as JSON, without schemas that nothing uses. One schema name with two meanings
  fails the start, with the name.
- Each route states its scope beside its description, and the token check reads it from there. `WORKER_ROUTES`,
  `FLOW_ROUTES` and `route_scope` go. A route without a scope needs `operator`.
- `docs/openapi.json` is the merged document, written and checked by a test in `crates/cicada`; `AGENTS.md`, Build and
  test, names its command. `docs/openapi-flows.json` and `wire-flows.gen.ts` go, with every mention of them in
  `AGENTS.md`, the scripts and the docs.
- `GET /openapi.json` is described in the document and keeps `operator` here; M04 opens it.
- An ADR, and an amendment in the status of 0122 and 0087.

Operations, as `openapi.json` of the design has them (`operationId`): `getOpenapiDocument`.

## Done when

- [ ] The token tests of today pass with their expectations as they were: no route changes its scope here.
- [ ] A test: a node with `flow_routes` serves a document with the flow routes, one without them does not.
- [ ] A test: two crates with one schema name and different contents fail the start.
- [ ] The TypeScript package builds from the one document, and its public type names are as before.

## Check

```sh
cargo test -p cicada-axum -p cicada-client --all-features
cargo test -p cicada-actors --all-features
cargo test -p cicada-app --all-features
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
python3 -m unittest discover -s scripts -p 'test_*.py'
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

New scopes: M04.
