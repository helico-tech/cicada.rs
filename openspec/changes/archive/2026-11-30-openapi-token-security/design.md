# Design

## Context

`docs/openapi.json` is `cicada_axum::openapi_document()`, the document of the full router; both routers serve their
own at `GET /openapi.json`. Operations describe errors only as a `default` problem answer. `serve --tokens-file`
(ADR 0087) wraps the full router in `cicada-app`'s check (`crates/cicada-app/src/tokens.rs`): `OPEN_ROUTES`
(`GET`/`HEAD /health`) need no token, `WORKER_ROUTES` (10 routes) a `worker` or `operator` token, the rest `operator`.
The problem type URIs are constants in `cicada::api::problem_types` (27 of them), listed nowhere as a whole.

## Decisions

1. **One table, in `cicada-axum`.** Move the two route lists into `cicada-axum` as public data: `pub enum Scope {
   Worker, Operator }`, `pub const OPEN_ROUTES` and `pub const WORKER_ROUTES` (`(Method, &str)` pairs), with a
   `pub fn route_scope(method, template) -> Option<Scope>` that is `None` for an open route, `Worker` for a worker route
   and `Operator` otherwise. `cicada-app`'s check keeps its suffix match under a host prefix and its tests, but reads
   the lists from `cicada-axum`. Reason: the document and the check use the same lists, so they cannot drift; the
   routes are defined in `cicada-axum`. Not taken: the table stays in `cicada-app` and `cicada-app` writes the document
   (the committed document and its drift test move crates, and hosts of the bare routers lose the scope table).
2. **The document always declares the scheme.** After `finish_api`, one pass over the document (`secure`) adds the
   security scheme `bearer` (HTTP, scheme `bearer`) with a description: needed when the server checks tokens (`serve
   --tokens-file`, ADR 0087); an `operator` token reaches every route, a `worker` token the routes that name `worker`;
   a host that mounts the routers itself applies its own check. Each operation gets
   `security: [{"bearer": ["worker"]}]` or `[{"bearer": ["operator"]}]` by `route_scope`; an open operation gets
   `security: []`. OpenAPI 3.1 allows role names as scopes of a non-OAuth scheme. Both routers' documents get it, as
   both are built by the same function. Reason: one document for every client; a token a client sends when the server
   does not check is harmless. Not taken: a second document with security (two files to keep), or none for the bare
   routers (they would need another build path).
3. **401 on every operation that needs a token, 403 only where it needs `operator`**, both `application/problem+json`
   with the `Problem` schema, described "No known bearer token" and "The token's scope does not reach this route".
   Every known token passes a `worker` route, so those never answer 403 (`tokens.rs`). Open operations get neither.
4. **The problem types are listed.** `cicada::api::problem_types` defines its constants and `pub const ALL` from one
   private `macro_rules!` list (name, URI, doc comment), so a constant cannot be missing from `ALL`; a unit test checks
   `ALL` has no duplicate. The same `secure` pass sets `examples` to `ALL` and a description on
   `components.schemas.Problem.properties.type`: a client classifies an error by `type`, and treats an unknown one by
   its HTTP status. Reason: machine-readable, and no `enum`, so a new type in a later version does not break a
   generated client. Not taken: an `enum` (breaks older clients), a list only in prose, a test that reads the module's
   source text (brittle).
5. **`/ready` stays out.** It is mounted by `App` at a path of its choice, outside the routers and outside any host
   layer; it is a probe, not an API call. `serve`'s probe is documented in `docs/operations.md`. The proposal listed it;
   leaving it out keeps the document about the routers. `/health` is already in the document and becomes open.
6. **`/openapi.json` keeps its access.** It is not an operation of the document. Under `serve` with tokens it needs an
   `operator` token, as today; changing which routes a scope reaches is out of scope.

## Version and compatibility

Additive: new public items in `cicada` (`problem_types::ALL`) and `cicada-axum` (`Scope`, the lists, `route_scope`);
`cicada-app`'s private lists go. The wire format and every route's behaviour are unchanged; `docs/openapi.json`
gains `components.securitySchemes`, `security` per operation, 401 and 403 answers and the `examples` of `Problem.type`.
No ADR: no guarantee or wire format changes; ADR 0087 already decides the scopes.

## Tests

- `crates/cicada-axum/tests/openapi.rs`: every operation of both documents has `security`; in the full document the
  `worker` operations are exactly `WORKER_ROUTES` and the open ones exactly `GET /health` (`HEAD` is not a documented
  operation); in the read router's document each operation's scope is the full document's; every operation that needs
  a token has 401, and 403 exactly when it needs `operator`; `Problem.type.examples` equals `problem_types::ALL`. The
  drift test rewrites `docs/openapi.json`.
- `crates/cicada-app/src/tokens.rs`: its tests keep passing on the moved lists; the check's E2E test is unchanged.
- `cicada`: `ALL` holds each constant once.

## Docs

Handoff only, nothing blocks: `docs/guide/http.md` (generating a client from the document, sending the token) and the
token section of `docs/operations.md` may mention that the document names each route's scope.
