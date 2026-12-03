# Docs handoff for serve-requires-auth

Version: 0.30.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`serve` no longer runs open by default (ADR 0090, amending ADR 0087). It starts only with auth from the host or an
explicit opt-out; otherwise it fails with exit code 2 before it opens the store:

- `App::tokens(lines)`: the host gives the token hashes from its own config, one `<scope> sha256:<64 hex digits>` per
  line (the format of the old tokens file), comments and blank lines skipped. The last call wins. A bad line, a hash
  given twice, or lines without a token fail `serve` with exit code 2, naming `App::tokens` and the line number, never
  its text. `HttpContext::token_check` is true with it.
- `App::host_auth()`: the host states that a layer of its own (`App::http`) authenticates the API. It changes no
  request; it only lets `serve` start, and the start log says `API token check off: the host authenticates`. With
  `App::tokens` too, both checks run (the host's layer first, then the token check).
- `serve --no-auth` / `CICADA_NO_AUTH=true`: no auth. `serve` then logs at every start, on loopback too, the warning
  `API token check off (--no-auth): anyone who reaches <listen>, a web page in a browser on this machine included, can
  use the API`. `CICADA_NO_AUTH` takes `true` or `false` (blank is unset); the flag wins over the variable. `worker`
  has no such flag.
- Errors (all exit code 2, before the store opens): no auth at all (the error names `App::tokens`, `App::host_auth`
  and `--no-auth`); `--no-auth` or `CICADA_NO_AUTH=true` with `App::tokens` or `App::host_auth()`; `CICADA_NO_AUTH`
  other than `true`/`false`; a non-blank `CICADA_TOKENS_FILE` (the error names `App::tokens`).
- `serve --tokens-file` is removed (an unknown flag). A host that keeps its tokens in a file reads it and passes the
  text to `App::tokens`.
- Sample service: `serve` needs `API_TOKEN` (now stated with `App::host_auth()`), the new `SAMPLE_TOKENS` (the lines
  of `App::tokens`) or `CICADA_NO_AUTH=true`; `API_TOKEN` with `SAMPLE_TOKENS` is refused (exit code 2). The image no
  longer starts open. The E2E compose nodes and `sqlite-1` set `CICADA_NO_AUTH=true`; `SampleExecutorTest`'s server
  takes its tokens from `SAMPLE_TOKENS` instead of a mounted file.
- The OpenAPI description of the `bearer` scheme now names `App::tokens` of `serve` (`docs/openapi.json` regenerated);
  `docs/reference/cli.md` regenerated (`serve --no-auth`, the new `--listen` and `serve` help).

Proved by: the tests of `crates/cicada-app/src/settings.rs` and `src/tokens.rs`; in `crates/cicada-app/tests/app.rs`
`serve_without_auth_fails_before_the_store_opens`, `the_opt_out_with_the_host_s_auth_fails_before_the_store_opens`,
`a_bad_line_or_a_left_over_tokens_file_is_a_usage_error_before_the_store_opens`,
`host_auth_alone_starts_and_the_host_s_layer_refuses`, `host_auth_with_tokens_runs_both_checks` and the token tests
(now on `App::tokens`); `crates/cicada-app/tests/token_logs.rs`; in `sample-service/tests/sample_service.rs`
`the_sample_without_an_auth_variable_refuses_to_serve`, `api_token_with_sample_tokens_is_refused` and
`with_sample_tokens_serve_checks_scoped_tokens`. The rustdoc of `App::tokens` holds a `no_run` example.

## 1. Quick start

**Where.** `README.md`, `Quick start`.
**Text.** The first command fails as written. Make it `cargo run -p cicada-sample-service -- serve --store actors.db
--no-auth`, and say in one sentence that `--no-auth` is for a first run on your own machine: `serve` requires auth
since 0.30.0, and without it any web page in a browser on the machine can use the API. Change the closing sentence
("Keep the API on loopback until you add authentication") to point at `App::tokens` in the app guide
(`docs/guide/app.md`, `Run it as a binary`, the authentication paragraph).
**Caveats.** The operator commands that follow need no token, as the node runs with `--no-auth`.

## 2. Authentication in the app guide

**Where.** `docs/guide/app.md`, `Run it as a binary`: the command table, the `**Authentication.**` paragraph and the
token section after it (from "`serve --tokens-file PATH`" to the `**With App::http**` bullet).
**Text.**
- Command table: `myapp serve --store actors.db` now needs auth; show `myapp serve --store actors.db --no-auth` for a
  local run, or note that the host gives `App::tokens`.
- Authentication: `serve` starts only with auth (from 0.30.0, ADR 0090): the host gives tokens with
  `App::tokens(lines)`, or calls `App::host_auth()` when a layer of its own in `App::http` authenticates; the operator
  can opt out with `--no-auth` / `CICADA_NO_AUTH=true`, which warns at every start. Without any, `serve` exits with
  code 2 and names all three.
- Replace "`serve --tokens-file PATH`, or a non-blank `CICADA_TOKENS_FILE`, turns on a bearer-token check. The file
  holds…" by: `App::tokens` takes the lines from the host's own config (a variable, a secret, a file the host reads),
  same format; the hash recipe stays (`printf %s "$TOKEN" | sha256sum`, `shasum -a 256` on macOS), but the line goes
  into the host's config instead of a file `tokens`. A sketch (from the rustdoc of `App::tokens`, `no_run`):
  `cicada_app::App::new().tokens(std::fs::read_to_string("/etc/myapp/cicada-tokens")?)`.
- `**The file.**` bullet becomes `**The lines.**`: parsed once at the start; a bad line, a hash given twice or no
  token fails `serve` with exit code 2 before the store opens, naming `App::tokens` and the line number, never quoting
  it; the last `App::tokens` call wins; unsalted SHA-256, so random tokens only. A left-over `CICADA_TOKENS_FILE`
  fails `serve` (exit code 2). The start log says how the API is protected: tokens with their counts, the host, or the
  `--no-auth` warning.
- "Use one of the two, not both" no longer holds as a rule: with `App::host_auth()` and `App::tokens` both checks run,
  the host's layer first, so a request must pass both. Keep the warning that one `Authorization` header must satisfy
  both, so a host layer that also reads `Authorization` and the token check rarely fit together.
- `**With App::http**`: add `App::host_auth()`: a host whose layer authenticates calls it so that `serve` starts; it
  changes no request, and covering the API and the merged routes stays the host's job.
**Caveats.** `worker` has no `--no-auth`; `serve --token` is still refused. `HttpContext::token_check` is true only
with `App::tokens`.

## 3. Sample service

**Where.** `docs/guide/app.md`, `Sample service`.
**Text.** The command becomes `cargo run -p cicada-sample-service -- serve --store actors.db --no-auth`. Replace "Set
`API_TOKEN` to require a bearer token on the API." by: `serve` needs `API_TOKEN` (one bearer token on the API),
`SAMPLE_TOKENS` (scoped tokens, the lines of `App::tokens`) or `CICADA_NO_AUTH=true`; `API_TOKEN` with
`SAMPLE_TOKENS` is refused. The image no longer starts open: set one of them in `docker run` or compose. "the same
catalog, routes, API-token protection" of the executor: also `SAMPLE_TOKENS`.
**Caveats.** An HTTP worker of the sample needs none of them (it serves nothing); `CICADA_TOKEN` stays the client
token.

## 4. Operations

**Where.** `docs/operations.md`, `Deploying`: step 3 and the paragraph after the commands ("The first command assumes
a tokens file…").
**Text.** Step 3: `serve` requires auth: the host gives `App::tokens` (scoped tokens) or calls `App::host_auth()` for
its own layer; `--no-auth` only on a trusted machine or network, never beyond loopback. The paragraph: the first
command assumes the host gives `App::tokens` or has its own layer; without either `serve` exits with code 2 (or runs
open with `--no-auth`, with a warning in the start log). The tokens-file wording goes; the OpenAPI sentence stays.
**Caveats.** A deployment that set `CICADA_TOKENS_FILE` now fails to start until the variable is removed and the
lines go to `App::tokens`.

## 5. HTTP guide

**Where.** `docs/guide/http.md`, `Errors and limits` (the 401/403 row) and `Run a worker over HTTP` (the sentence with
"`serve --tokens-file`").
**Text.** Name the token check of `App::tokens` (`serve`) instead of `serve --tokens-file`, linking the app guide's
authentication paragraph as now.

## 6. Architecture

**Where.** `docs/architecture.md`, the paragraph on the remote turn routes ending "the `worker` scope of `serve
--tokens-file` (ADR 0087)", and wherever ADR 0087 is described.
**Text.** "the `worker` scope of `serve`'s `App::tokens` (ADR 0087, ADR 0090)". Add ADR 0090 next to ADR 0087: `serve`
starts only with auth from the host (`App::tokens`, `App::host_auth`) or `--no-auth`; the tokens file is gone.

## 7. Upgrade guide

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.30.0` section above `Upgrade to 0.29.0`.
**Text.** **`serve` requires auth.** A binary that ran `serve` open now exits with code 2: give `App::tokens` in the
host, call `App::host_auth()` if a layer of the host authenticates, or pass `--no-auth` / set `CICADA_NO_AUTH=true`
where the API may be open (local runs, tests). **The tokens file is gone.** `--tokens-file` is an unknown flag and a
set `CICADA_TOKENS_FILE` fails `serve`: move the lines into the host's config and pass them to `App::tokens` (or read
the file in the host). **Sample image:** set `API_TOKEN`, `SAMPLE_TOKENS` or `CICADA_NO_AUTH=true`. No schema, wire
format or guarantee changes; nodes and clients can be upgraded in any order.
**Caveats.** `--no-auth` with `App::tokens` or `App::host_auth()` is refused, so a deployment cannot keep an opt-out
next to the host's auth.

## 8. E2E README

**Where.** `e2e/README.md`, the `SampleExecutorTest` bullet ("The server reads a read-only bind-mounted tokens
file, written to `<target>/e2e-tokens/executor-tokens`…") and the stack description.
**Text.** The server takes one worker and one operator hash from `SAMPLE_TOKENS`; no file is written or mounted. The
compose nodes and the SQLite node `sqlite-1` run with `CICADA_NO_AUTH=true` (compose: `CICADA_NO_AUTH` defaults to
`true`; to run the stack with `API_TOKEN`, set it and `CICADA_NO_AUTH=false`); `auth-1` keeps `API_TOKEN`.

## 9. Consumer skill

**Where.** `skills/cicada/SKILL.md`, the bullet "The HTTP API has no authentication of its own unless `serve
--tokens-file` is set…" (around line 85).
**Text.** "`serve` requires auth (ADR 0090): the host gives scoped `worker` and `operator` tokens with `App::tokens`
(ADR 0087), or calls `App::host_auth()` when its own layer authenticates; `--no-auth` runs it open, for a trusted
machine only." The skill's eval `http-auth` (`examples/tests/skill/evals.json`, test data) already expects this.
**Caveats.** The skill's `metadata.cicada-version` is 0.30.0 in this change.

## Blocking

None. No doctest, link, guarantee row or skill route fails on the current prose: the guide blocks that run `serve`
are shell blocks, and the skill tests check structure and routes, not this bullet.

## Status

On this branch `cargo test -p cicada-examples --test docs` (11 passed), `--test skill` (18 passed) and `--doc` (59
passed) pass, and so does the whole E2E suite (77 passed). All prose above is proposed text; none is written yet. The ADR (0090), `docs/reference/cli.md`, `docs/openapi.json`,
`CHANGELOG.md` and `examples/tests/skill/evals.json` are in the change itself.
