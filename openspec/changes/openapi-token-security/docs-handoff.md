# Docs handoff for openapi-token-security

Version: 0.29.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- The OpenAPI document (`cicada_axum::openapi_document()`, served by both routers at `GET /openapi.json`, copied to
  `docs/openapi.json`) now describes the token check of `serve --tokens-file` (ADR 0087):
  - `components.securitySchemes.bearer`: HTTP, scheme `bearer`, with a description: needed when the server checks
    tokens; an `operator` token reaches every route, a `worker` token the routes whose security names `worker`; a host
    that mounts the routers itself applies its own check.
  - Every operation has `security`: `[{"bearer": ["worker"]}]` for the ten worker routes, `[{"bearer": ["operator"]}]`
    for every other route, `[]` for `GET /health`. The read router's document gives each operation the same scope.
  - Every operation that needs a token has a `401` answer ("No known bearer token."), and every one that needs
    `operator` also a `403` ("The token's scope does not reach this route."), both `application/problem+json` with the
    `Problem` schema. Worker routes never answer 403: every known token reaches them.
  - `components.schemas.Problem.properties.type` has `examples`: every problem type URI of this version
    (`cicada::api::problem_types::ALL`), and no `enum`. A client classifies an error by `type`, and treats an unknown
    one, which a later version may add, by its HTTP status.
- New public items: `cicada_axum::{Scope, OPEN_ROUTES, WORKER_ROUTES, route_scope}`, the one route table that `serve`'s
  check and the document both read; `cicada::api::problem_types::ALL`.
- Unchanged: every route and its behaviour; `/openapi.json` itself still needs an `operator` token under `serve` with
  tokens and is not an operation of the document; `App`'s `/ready` is not in the document (a probe outside the
  routers).
- Proved by `crates/cicada-axum/tests/openapi.rs`:
  `the_documents_name_each_route_s_scope_and_refusals_from_the_route_table` and
  `the_problem_type_lists_every_problem_type_as_examples_without_an_enum`; `cicada::api::tests::every_problem_type_is_listed_once`.

## 1. Generating a client sends the token

**Where.** `docs/guide/http.md`, the section on the OpenAPI document or generating a client.
**Text.** The document names each route's token scope: the scheme `bearer` and, per operation, `worker`, `operator`
or none (`GET /health`). A client generated from it sends `Authorization: Bearer <token>` where the operation's
security asks for it; against a server without a token check the header is ignored. The `401` and `403` answers are
problems of type `urn:cicada:problem:unauthorized` and `urn:cicada:problem:forbidden`. `Problem.type` lists the known
types as examples; classify an unknown one by its HTTP status. A host that mounts the routers in its own server
applies its own check, so the scopes there describe `serve`, not the host. The route table is public as
`cicada_axum::WORKER_ROUTES`, `OPEN_ROUTES` and `route_scope` for a host that wants the same split.
**Caveats.** The scopes are role names on a bearer scheme, not OAuth scopes; a generator that only understands OAuth
scopes may ignore them. `/openapi.json` itself needs an `operator` token under `serve` with tokens.

## 2. The token section of operations

**Where.** `docs/operations.md`, the section on `--tokens-file` and scopes.
**Text.** One sentence: the OpenAPI document (`GET /openapi.json`, `docs/openapi.json`) names the scope of every
route from the same table the check uses, so a client or a proxy rule can be derived from it.
**Caveats.** None.

## Blocking

None.

## Status

Proposed text only; no protected prose is written. Checks run are in the builder's report.
