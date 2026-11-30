# Docs handoff for server-token-scopes

Version: 0.29.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `serve --tokens-file PATH`, else a non-blank `CICADA_TOKENS_FILE`, turns on a bearer-token check of the API
  (ADR 0087). `worker` has no such flag (an unknown argument, exit code 2). The file is read once at the start; a
  restart applies a change.
- Format: one `<scope> sha256:<64 hex digits>` per line, hex in either case, scope `worker` or `operator`; blank lines
  and lines starting with `#` are skipped. A missing or unreadable file, a malformed line (a pasted plain token, even
  a hex one, lacks the `sha256:` prefix), an unknown scope, a repeated hash or a file without tokens fail `serve` with
  exit code 2 before the store opens. The error starts with `--tokens-file:` or `CICADA_TOKENS_FILE:`, names the
  file and the line number, and never quotes the line.
- The server hashes the presented token with SHA-256 and compares it with every stored hash in constant time. A token
  under 32 characters is refused (`401`) without hashing, also when its hash is listed.
- Scopes, matched by method and the route template axum matched (also under a prefix a host nests the API under):

  | Scope | Routes |
  | --- | --- |
  | none | `GET` and `HEAD /health`, `App`'s `GET` and `HEAD /ready` |
  | `worker` | `GET /types`, `GET /types/{name}`, `PUT /types/{name}`, `POST /leases`, `POST /leases/renew`, `POST /leases/release`, `POST /leases/complete`, `PUT /actors/{type}/{key}`, `POST /actors/{type}/{key}/messages`, `PUT /watches` |
  | `operator` | every route, `GET /openapi.json` and any route added later included; also a request that matches no route |

- What a worker token can do (ADR 0040: workers have trusted write authority): lease turns of any registered type
  (reads their state and messages, commits new state and sends), register a contract, create and send to any type,
  the ready-made actors included, so on a server that hosts the container actor it starts containers. The scope keeps
  workers off the admin and read routes (delete, cancel, purge, the listings, `/changes`), not off the data.
- Errors: no `Authorization` header, two of them, a scheme other than `Bearer` (case-insensitive; the token is
  trimmed), a token under 32 characters or an unknown token is `401` problem+json, type
  `urn:cicada:problem:unauthorized` (`cicada::api::problem_types::UNAUTHORIZED`), with
  `WWW-Authenticate: Bearer realm="cicada"`. A worker token on another route is `403`, type
  `urn:cicada:problem:forbidden` (`problem_types::FORBIDDEN`), detail `needs the operator scope`. Both have the
  request path as `instance`. Neither details nor log lines hold the header or the token.
- Start log: `info` "API token check on: N worker, M operator tokens"; without a file `info` "API token check off",
  a `warn` "API token check off, listening on <address>: …" when the listen address is not loopback. Refusals are
  logged at `debug` with method, path and reason.
- Order with `App::http`: the check wraps the API router before the host's functions fold over it. A host's layers
  wrap outside and run first; routes the host merges are not checked; `/ready` stays outside both.
- Without a file nothing changes.
- The command line: `serve --help` has `--tokens-file`; the `--listen` help says "so set --tokens-file or add a layer
  of your own first"; the `serve` summary says "with --tokens-file it checks tokens"; `serve --token` is still
  refused, and its error now names both ways to protect `serve`, "serve checks the tokens of --tokens-file, or a host
  protects the API with a layer in App::http" (a MODIFIED delta of the app spec's scenario "An operator flag on
  `serve`"). `docs/reference/cli.md` is regenerated in this change.

Proof: unit tests in `crates/cicada-app/src/tokens.rs` (good file, each refusal by line number, a plain hex token,
the worker routes exist in `cicada_axum::openapi_document()` and no other template ends with one, a host prefix
joined with a shorter template never has a worker route's method, `HEAD /health` is open) and
`crates/cicada-app/src/settings.rs` (flag over variable, source names, `worker --tokens-file` refused); socket tests
in `crates/cicada-app/tests/app.rs` (`a_worker_token_reaches_the_worker_routes_and_an_operator_token_every_route`,
`a_request_without_a_known_token_is_unauthorized_and_the_answer_holds_no_token`,
`a_short_token_whose_hash_is_listed_is_unauthorized`,
`a_host_layer_runs_before_the_check_and_a_host_route_needs_no_token`,
`under_a_prefix_the_scopes_hold_by_method_and_template`, `without_a_tokens_file_every_route_answers_as_before`,
`a_missing_or_bad_tokens_file_is_a_usage_error_before_the_store_opens`) and
`crates/cicada-app/tests/token_logs.rs` (start logs, no token in any log line); E2E `SampleExecutorTest`
(`a_worker_token_creates_sends_and_watches_and_no_more`).

## 1. Authentication in the app guide

**Where.** `docs/guide/app.md`, **Authentication** ("App supplies none").
**Text.** `serve --tokens-file` (or `CICADA_TOKENS_FILE`) with the format above; making a token and its line:

```sh
TOKEN=$(openssl rand -hex 32)                       # give this to the worker (CICADA_TOKEN)
printf 'worker sha256:%s\n' "$(printf %s "$TOKEN" | sha256sum | cut -d' ' -f1)" >> tokens
```

(macOS: `shasum -a 256`.) The scope table and what a worker token can do (above). Rotation: list both hashes, restart
the servers, move the clients, remove the old hash, restart again. Use the tokens file or a layer of your own in
`App::http`, not both: a request carries one `Authorization` header, which both would have to accept.
**Caveats.** Only 32+ character random tokens: the file holds unsalted SHA-256 hashes, which are safe for random
tokens only. Mount the file read-only (a secret or config map). No reload without a restart, no expiry.

## 2. Operations

**Where.** `docs/operations.md`, Deploying step 3, and "App defaults to loopback and provides no auth".
**Text.** `serve` checks tokens with `--tokens-file`; without it a host layer is needed beyond loopback. The start log
says whether the check is on.
**Caveats.** As above.

## 3. HTTP guide

**Where.** `docs/guide/http.md`, `Errors and limits` (the 401/403 row) and the remote-worker paragraph ("Protect the
type-registration and all lease routes with authentication").
**Text.** The row names `urn:cicada:problem:unauthorized` (401) and `urn:cicada:problem:forbidden` (403). The
remote-worker paragraph: a `worker` token of `serve --tokens-file` covers exactly the routes a worker needs.
**Caveats.** A host's own layer may answer 401/403 without these problem types.

## 4. Architecture

**Where.** `docs/architecture.md`, line 30 ("the host supplies authentication") and the remote-turn text (~line 537).
**Text.** `serve` can check scoped bearer tokens itself (ADR 0087); otherwise the host supplies authentication.
**Caveats.** None.

## 5. The consumer skill

**Where.** `skills/cicada/SKILL.md`, the line "The HTTP API has no authentication of its own; the host adds it."
**Text.** "The HTTP API has no authentication of its own unless `serve --tokens-file` is set (scoped `worker` and
`operator` tokens, ADR 0087); otherwise the host adds it."
**Caveats.** None.

## 6. E2E README

**Where.** `e2e/README.md`, the `SampleExecutorTest` paragraph.
**Text.** The server no longer uses `API_TOKEN`: it reads a read-only bind-mounted tokens file (written to
`<target>/e2e-tokens/executor-tokens`) with one worker and one operator hash. The executor uses the worker token and
also hosts `cicada.dead-letters` (so registration lists three types); the harness uses the operator token. A new
step checks that the worker token creates (201), sends (202), creates `cicada.dead-letters/_` and sets the `*` watch,
gets 403 on `DELETE /actors/…` and `GET /actors`, that no token is 401, that `/ready` is 200, and that the operator
token reads and deletes.
**Caveats.** None.

## 7. Changelog

The `Added` entry is in `CHANGELOG.md`. No upgrade note: nothing changes without a file.

## Blocking

None. No doctest, link, guarantee row or skill route breaks.

## Status

- Finishing checks: `cargo fmt --all --check` clean; `cargo clippy -p cicada -p cicada-app -p cicada-e2e --all-targets
  --all-features -- -D warnings` clean; `cargo test -p cicada --all-features` with PostgreSQL 1933 passed, 0 failed;
  `cargo test -p cicada-app --all-features` 225 passed, 0 failed; E2E `SampleExecutorTest` 5 passed;
  `cargo test -p cicada-examples --test docs` 11 passed; `cargo deny check advisories` ok (with `sha2` and `subtle`);
  `openspec validate server-token-scopes --strict` valid.
- Everything above is proposed text; no protected file was edited (`docs/reference/cli.md` is generated and
  committed with the change).
