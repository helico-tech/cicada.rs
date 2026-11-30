# Design

`serve` has no auth of its own. A worker over HTTP needs the lease routes and type registration, and after
`http-actor-system` also create, send and watch. This change lets `serve` check bearer tokens with two scopes, so a
worker's token reaches those routes and no other. The rule is [ADR 0087](../../../docs/adr/0087-scoped-bearer-tokens-for-serve.md).
The picks are mine, under the owner's standing autonomy; what a worker token can do is the owner's.

## Decisions

1. **A tokens file, opt-in:** `serve --tokens-file PATH`, else `CICADA_TOKENS_FILE` (blank is unset), on `ServeArgs`
   only; `worker` has no such flag. A file lists several tokens with comments on whose they are, and mounts as a
   secret or config map. Not taken: hashes in a variable (a second format, no comments); plain tokens (a leaked
   config leaks access); `serve --token` (ADR 0042: a client token never protects a server); an `App` method (hosts
   with their own source keep their own layer).
2. **Format:** one `<scope> sha256:<64 hex>` per line, hex in either case, `#` comments and blank lines skipped; the
   prefix tells a hash from a pasted plain token, even a hex one. Read once, in the settings step: missing,
   unreadable, malformed, unknown scope, repeated hash or no tokens is a usage error (exit code 2) before the store
   opens, naming the line number and never its text (a pasted plain token must not reach the log). Not taken: TOML
   (one table per token for two fields); reload on a signal (restart rotates; later if asked); names per token
   (comments carry them; nothing reads a name).
3. **SHA-256 of a 32-byte random token, compared in constant time.** The server hashes the presented token (`sha2`)
   and compares with every stored digest via `subtle`, with no early exit. A presented token under 32 characters is
   `401` unhashed. Hashes of strong random tokens are what make the file safe to keep; unsalted SHA-256 of a weak
   token can be cracked offline. Not taken: argon2, bcrypt or a salt (for low-entropy passwords; CPU per request).
4. **Two scopes.** `worker`: `GET /types`, `GET`/`PUT /types/{name}`, the four `POST /leases…`, `PUT
   /actors/{type}/{key}`, `POST /actors/{type}/{key}/messages`, `PUT /watches`. `operator`: every route. Open:
   `GET` and `HEAD` on `/health` and `App`'s `/ready`. Anything else, `GET /openapi.json` and future routes
   included, needs `operator`. **What a worker token can do** (ADR 0040: workers have trusted write authority):
   lease turns of any registered type, which reads their state and messages and commits new state and sends;
   register a contract; create and send to any type, ready-made actors included, and start containers if the server
   hosts the container actor. The scope keeps workers off the admin and read routes (delete, cancel, purge, listings, `/changes`), not off the
   data. Not taken: a `read` scope (no user yet; `actor_api_read` exists for hosts); per-type scopes (a later change);
   an open `openapi.json` (workers do not read it).
5. **Matching, fail closed:** a private middleware in `cicada-app` (`tokens.rs`), keyed by the method together with
   axum's `MatchedPath`; it strips a prefix a host nests the API under by matching the table's templates as suffixes,
   which a test proves unambiguous among the API's templates. A request with no matched route (the fallback, a 404)
   needs `operator`. Not taken: a scoped router in `cicada-axum` (public API for one user; App is the only server
   with tokens); a path regex (drifts from the router).
6. **Errors:** `401 urn:cicada:problem:unauthorized` with `WWW-Authenticate: Bearer realm="cicada"` for no token, two
   `Authorization` headers, a header that is not `Bearer <token>` (scheme case-insensitive, token trimmed), a token
   under 32 characters or an unknown token; `403 urn:cicada:problem:forbidden` for a known token without the route's
   scope, detail `needs the operator scope`. problem+json with the path as `instance`. Details and logs never hold
   the header or the token. The constants go into `cicada::api::problem_types`. Not taken: the first of two headers
   wins (a proxy could pick the other); 404 for a forbidden route (hides nothing OpenAPI does not show); one 401 for
   both (a worker could not tell a wrong token from a missing scope). The client treats 401 and 403 as fatal.
7. **Without a file, open as today.** Start logs `info` "API token check on: N worker, M operator tokens", or
   without a file `info` "API token check off", raised to `warn` when the listen address is not loopback. Not taken:
   refusing a non-loopback start without tokens (breaks hosts with their own layer).
8. **Order with `App::http`:** the check is a layer on `actor_api(...)` before the host's functions fold over it. A
   host's layers wrap outside and run first; routes the host merges are its own. `/ready` stays outside both. Not
   taken: wrapping the host's router too (closes a host's public routes, such as the sample's `GET /`).
9. **E2E in `SampleExecutorTest`:** its server drops `API_TOKEN` for a read-only bind-mounted tokens file with one
   worker and one operator hash (`SingleNode` gains a file mount). The executor uses the worker token and hosts
   `cicada.dead-letters`, a watcher type; the harness uses the operator token. Not taken: a new class (~10 s more).

## Tests

`tokens.rs`: a good file with comments and upper-case hex; each refusal with its line number and not its text, a
plain 64-hex token without `sha256:` included. Every worker route exists with its method in
`cicada_axum::openapi_document()`, and no other API template ends with a worker one.

`crates/cicada-app/tests/app.rs`, on a socket: a worker token gets past the check (not 401 or 403) on each worker
route and gets `403 forbidden` on `GET /actors`, `DELETE /actors/…`, `DELETE /types/{name}`,
`POST /messages/{id}/cancel`, `GET /openapi.json` and an unknown path; an operator token gets past on all of them; no
token, `Basic …`, two `Authorization` headers, a 31-character token and an unknown token are `401 unauthorized` with
`WWW-Authenticate`, and neither the body nor the captured log holds the token; `bearer` in lower case passes;
`GET /health` and `/ready` answer without a token. A host layer that refuses runs before the check; a route merged by
the host answers without a token; an API nested under `/api` keeps the scopes, and there a worker token on
`GET /api/actors/{type}/{key}/messages` (its path ends like the worker's `POST` route) is `403`. Without a file every
route answers as today.

`settings.rs`: the flag wins over the variable; a missing or bad file is exit code 2 naming the source; `worker
--tokens-file` is a usage error. `docs/reference/cli.md` is regenerated (`CICADA_UPDATE_CLI=true`).

E2E, `SampleExecutorTest`: the existing steps pass with the executor on the worker token (registration, leases); a new
step: the worker token creates (201), sends (202) and sets a watch with a `cicada.dead-letters` watcher (201), and
gets 403 on `DELETE /actors/…` and `GET /actors`; the operator token reads and deletes; no token is 401; `/ready`
is 200.

## Docs this breaks

No doctest, link, guarantee row or skill route breaks. The public Rust API gains two constants in
`cicada::api::problem_types` (Decision 6), nothing else. Prose for the docs session:

- `docs/guide/app.md`, **Authentication** ("App supplies none"): the tokens file, its format, `openssl rand -hex 32`
  and `printf %s "$TOKEN" | sha256sum`, the scope table with what a worker token can do, rotation, and one layer or
  the other.
- `docs/operations.md`, Deploying step 3 and "App defaults to loopback and provides no auth".
- `docs/guide/http.md`, Errors and limits: the 401/403 row names the two problem types; the remote-worker paragraph
  ("Protect the type-registration and all lease routes") points to the worker scope.
- `docs/architecture.md`: line 30 ("the host supplies authentication") and the remote-turn text at line 537.
- `skills/cicada/SKILL.md:85` ("The HTTP API has no authentication of its own"): `serve` can check tokens.
- This change itself edits the `--listen` help in `settings.rs` ("add a layer of your own first") to name the
  tokens file, and regenerates `docs/reference/cli.md`.
- `e2e/README.md`, the `SampleExecutorTest` paragraph (tokens file instead of `API_TOKEN`).
- The CHANGELOG entry; no upgrade note, as nothing changes without a file.
