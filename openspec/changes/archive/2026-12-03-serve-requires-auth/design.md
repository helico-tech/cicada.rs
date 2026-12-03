# Design

`serve` without tokens is open, and a browser page can reach it on `127.0.0.1` (rebinding, or a plain cross-site
POST). The owner chose auth (A1, 2026-12-02): auth must be present and comes from the host (tokens from its own config,
or its own layer), the tokens file goes (F1), and opting out is explicit. [ADR 0090](../../../docs/adr/0090-serve-requires-auth.md).
The earlier Host and Origin design and its two reviews are in `reviews/`.

## Decisions

1. **Auth or `--no-auth`, else exit code 2**, checked in the settings step before the store opens. The error: `serve
   needs auth: the host gives tokens with App::tokens, or calls App::host_auth when its own layer authenticates;
   pass --no-auth (or CICADA_NO_AUTH=true) to run without`. Not taken: refuse beyond loopback only (loopback is what a
   browser reaches); a generated token printed at start (the CLI and workers would need a way to find it).
2. **`App::tokens(lines: impl Into<String>) -> Self`**: the host's tokens from its own config, in the line format of
   ADR 0087, parsed by the existing parser (`tokens.rs`) in `serve`'s settings step; an error is a usage error (exit
   code 2) naming `App::tokens` and the line number, never its text. Lines with no token (only comments or blanks)
   are a usage error. The last call wins, as `App::node_config` does (review 2). Not taken: plain secrets
   (`App::token(scope, secret)`: plain secrets in the server's config; a host computes `sha256` once, the docs show
   how); parsing at the call (the builder returns `Self`, errors belong to the command); merging several calls (more
   rules than the Why needs).
3. **`App::host_auth(self) -> Self`** (owner: kept): the host says a layer of its own authenticates the API. With it,
   `serve` starts without tokens; with tokens both checks run. Its rustdoc says it changes no request, only lets
   `serve` start, and that merged routes are the host's to check. Not taken: making such hosts pass `--no-auth`
   (wrong word for a protected node, a flag at every deploy); detecting a layer (not visible in a `Router`).
4. **The tokens file goes** (owner, F1): `--tokens-file` and `Tokens::load` are removed, and `--tokens-file` is an
   unknown flag. A non-blank `CICADA_TOKENS_FILE` fails `serve` with exit code 2 and an error that names `App::tokens`
   (review 2: ignoring it would drop the scope checks of a host with `App::host_auth` without a word; the sample's
   `refuse_old_variables` is the precedent). The `--listen` help names `App::tokens` and `--no-auth` instead. A host
   that wants a file reads it and passes the text.
5. **`--no-auth`** on `ServeArgs` only, a switch; `CICADA_NO_AUTH` takes `true` or `false` (blank is unset, anything
   else is a usage error naming it); the flag wins. The opt-out, by the flag or by `CICADA_NO_AUTH=true`, with
   `App::tokens` or with `App::host_auth()` is a usage error whose error starts with the flag or the variable and
   names `App::tokens` or `App::host_auth`. `worker` has no such flag.
6. **Start log** (`tokens::log_start`): tokens: as today; `host_auth` without tokens: info `API token check off: the
   host authenticates`; `--no-auth`: warning `API token check off (--no-auth): anyone who reaches <listen>, a web page
   in a browser on this machine included, can use the API`, on loopback too.
7. **`HttpContext::token_check`** is true when `serve` checks tokens of `App::tokens`. Its rustdoc stops naming the
   tokens file and the open default.
8. **Callers:** `cicada-app` tests that run `serve` pass `--no-auth`, except the token tests, which give `App::tokens`;
   `sample-service` keeps its `API_TOKEN` layer and calls `App::host_auth()` when `API_TOKEN` is set, and reads scoped
   tokens from a variable of its own config (`SAMPLE_TOKENS`, the lines of ADR 0087) into `App::tokens`. With neither,
   the sample's `serve` refuses to start like any host (review 2: the sample never opts out by itself); operators and
   the E2E nodes set `CICADA_NO_AUTH=true`, and the sample's tests pass `--no-auth`. `API_TOKEN` together with
   `SAMPLE_TOKENS` is a usage error of the sample (exit code 2), as two bearer checks on one header cannot both pass.
   The E2E `SampleExecutorTest` moves from the mounted tokens file to `SAMPLE_TOKENS`, and nodes without auth set
   `CICADA_NO_AUTH=true`; the Dockerfile's comments say so.
9. **Other crates' texts:** `cicada-axum`'s `BEARER` description (the OpenAPI security scheme) and `cicada-client`'s
   rustdoc of `HttpActorApi` stop naming `serve --tokens-file` and name `App::tokens`; `docs/openapi.json`
   regenerates.

## Tests

`settings.rs` and `tokens.rs`: no auth and no `--no-auth` is exit code 2 naming all three; `CICADA_NO_AUTH=true`
starts; `CICADA_NO_AUTH=yes`, the flag or `CICADA_NO_AUTH=true` with `App::tokens` and with `App::host_auth()` are
usage errors; the flag wins over the variable; `--tokens-file` is an unknown flag; a non-blank `CICADA_TOKENS_FILE` is
a usage error naming `App::tokens`; a bad line and lines without a token are errors that name `App::tokens` and not
the text (the file's parser tests move to it). `tests/app.rs`: `serve` without auth fails with exit code 2 before the
store opens (no database file); `App::tokens` alone starts, a request without the token gets `401`, with it passes;
`HttpContext::token_check` is true then; `App::host_auth()` alone starts and a host layer's refusal applies.
`tests/token_logs.rs`: the `--no-auth` warning and the host-auth line. `sample-service`: no auth refuses `serve`,
`API_TOKEN` with `SAMPLE_TOKENS` is exit code 2, `SAMPLE_TOKENS` checks scopes. E2E: the whole suite.

## Docs this breaks

No doctest compiles against it: the guide blocks that run `serve` are `no_run`. The handoff asks the docs session for
the quick start in `README.md` and the app guide (`serve --no-auth` for a first run, `App::tokens` from a host's config
with how to compute `sha256:<hex>`, `App::host_auth`), `docs/operations.md` (security: auth always, `--no-auth` only on
a trusted machine; the tokens file section goes), the HTTP guide's auth section, `docs/architecture.md` (ADR 0090 next
to ADR 0087), `docs/how-to/upgrading.md` (0.30.0: the tokens file is gone; give `App::tokens`, `App::host_auth()`
or `--no-auth`), and `skills/cicada/SKILL.md` (its line on `serve --tokens-file`). `docs/reference/cli.md` and
`docs/openapi.json` regenerate; `e2e/README.md` names `SAMPLE_TOKENS`; `examples/tests/skill/evals.json` (test data)
is updated with the code.

## Review

Design review 2 (`serve-requires-auth.design.2`, verdict not yet), and the change loop's decisions on it:

1. The sample opted out by itself: dropped. Without `API_TOKEN` or `SAMPLE_TOKENS` its `serve` refuses to start;
   `API_TOKEN` with `SAMPLE_TOKENS` is a usage error (decision 8).
2. A left-over `CICADA_TOKENS_FILE` was ignored: it now fails `serve` with exit code 2 naming `App::tokens`
   (decision 4).
3. Error paths: `CICADA_NO_AUTH=true` with the host's auth is a usage error like the flag (decision 5); lines without
   a token are a usage error and the last `App::tokens` call wins, so there is no merging and no counting of lines
   across calls (decision 2).
4. Spec deltas: requirements whose titles became false are renamed; the parts outside the delta that named the tokens
   file (the operator flag on `serve`, the host's view of `serve`, the request without a known token) are modified;
   `sample-execution` gets a delta.
5. `cicada-axum` and `cicada-client` join the change for their texts (decision 9); `SKILL.md` goes to the handoff.
