# 0125. One OpenAPI document per node

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M03). Amends [ADR 0087](0087-scoped-bearer-tokens-for-serve.md), whose table of scopes goes,
and [ADR 0122](0122-routes-for-flow-runs.md), whose own document goes. The answer of `GET /openapi.json` changes; no
route, scope, guarantee, stored format or schema does. Amended by
[ADR 0126](0126-a-read-scope-and-names-on-tokens.md) (2026-12-26): a route may name two scopes, and `GET /openapi.json`
takes a `read` or a `worker` token.

## Context

`GET /openapi.json` described the routes of `cicada-axum` only. `flow_routes` of `cicada-actors` made a document, used it
for a file in this repository and dropped it, as `App::routes` took a plain axum router, which keeps no description. So a
client generated from a live node had no flows, and each further crate with routes would add a file. `cicada-axum` also
held the token scopes of the flow routes, which it should not know.

## Decision

- **The document travels with the router.** `ApiRoutes` of `cicada-axum` is a router and its OpenAPI document, as JSON.
  `flow_routes` returns one, and `App::routes` takes what turns into one. A plain `Router` still works: it is in no
  document.
- **The node merges the documents as JSON**, once, before it starts: the paths, and the components by name.
  `actor_api_documenting` does it for a host without `App`.
- **Schemas that nothing refers to are dropped first.** `aide` writes one for each type of a path and a query, such as
  `PageQuery`, and refers to none of them. Two crates would soon give one such name to different ones.
- **One schema name has one content.** The same content twice is one schema. In `Problem` the examples of `type`, the
  problem types that a part answers with, are joined, and its description is the node's, so a host's route may answer with
  `cicada::api::Problem`. Any other difference fails the start with the name, and so does one
  route that two parts describe.
- **Each route states its scope next to its description**, as the `security` of its operation. The token check reads it
  from the document, so the two cannot differ. A route without a scope or without a description needs `operator`.
- **Each part has its own table in the check.** A template is matched by its end, because a host may nest the API under a
  prefix. One table for all parts would let a host's `/tenants/health` pass as the open `/health`. When several templates
  of a part fit, the strictest scope counts.
- **`docs/openapi.json` is the merged document of every crate.** A test in `crates/cicada` writes and checks it, as only
  that crate can depend on all of them. So a clash between two of our crates fails there, not at the start of a user.
- `GET /openapi.json` describes itself. It keeps the scope `operator`.

## Consequences

- One file, and one file of generated TypeScript types. A crate that gets routes adds a line to the test.
- **Flow routes that a host merges or nests into a plain `Router` inside `App::routes` now need `operator`** and are in no
  document: that router drops the description. They get a call of `App::routes` of their own, and `ApiRoutes::nest` puts
  them under a prefix with their description.
- A host can describe its own routes, and give them the scope `worker` or none.
- `WORKER_ROUTES`, `OPEN_ROUTES`, `FLOW_ROUTES`, `route_scope` and `flow_openapi_document` are gone. `RouteScopes` answers
  what they did, for the routes of any `ApiRoutes`.
- A route that a host merges in `App::http` is not in the document, as `App` sees a finished router there. When a host
  nests the API under a prefix, the paths in the document lack it, as before.

## Not chosen

- `ApiRouter::merge` of `aide`: a pinned alpha would be in the public API of three crates and of `App`.
- Renaming a schema that clashes: a generated type would change its name with the parts that a host adds.
- A document for the router that `actor_api` returns: a host puts layers on it, and an `ApiRoutes` has none.
- `ApiRoutes::merge`: two calls of `App::routes` do it, and a plain router merged into a described one would lend its
  routes the scopes of paths with the same end.
- More tables of scopes in `cicada-axum`: it would know the paths of flows, containers and agents.
