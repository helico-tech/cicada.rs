# Proposal

## Why

Without a tokens file `serve` runs open, and on `127.0.0.1` that is not safe: a web page the developer opens can reach
it, by DNS rebinding or simply with a plain cross-site POST (`mode: "no-cors"`), and pause, purge, create or send
(Factory issue 0114, 2026-12-02). A Host and Origin check was designed and reviewed twice; the owner chose auth
instead (A1): auth must be present, it comes from the host, and running without it is an explicit opt-out.

## What Changes

- **BREAKING:** `serve` refuses to start without auth. Auth is tokens the host gives from its own config
  (`App::tokens(lines)`, lines `<scope> sha256:<hex>`), or the host's statement that a layer of its own authenticates
  (`App::host_auth()`). The operator can opt out with `--no-auth` / `CICADA_NO_AUTH=true`, which logs a warning on
  every start.
- **BREAKING:** `serve --tokens-file` is removed and a set `CICADA_TOKENS_FILE` fails `serve` (owner, F1): tokens
  come from the host.
- **BREAKING:** the sample service's `serve` needs `API_TOKEN` (`App::host_auth()`), `SAMPLE_TOKENS` (`App::tokens`)
  or `CICADA_NO_AUTH=true`; both variables together are refused.

## Out of scope

- A Host or Origin check (the earlier design, reviews 1 and 2 in `reviews/`).
- Auth on the routes a host merges (ADR 0087 stands: a host checks its own routes).
- Plain secrets in `App::tokens`, generated tokens, a login flow.

## Order

After `log-filter-caps-bollard`. Before nothing.

## Impact

Crates: cicada-app, cicada-sample-service, cicada-e2e, cicada-axum, cicada-client.

`serve`'s start: `--tokens-file` and its variable go, `--no-auth`, `CICADA_NO_AUTH`, `App::tokens` and
`App::host_auth` come; the CLI reference; every test, example and E2E node that runs `serve`; the OpenAPI text of the
bearer scheme (`cicada-axum`, `docs/openapi.json`) and a rustdoc of `cicada-client`; ADR 0090, which amends ADR 0087;
the quick start, guides, upgrade guide and `skills/cicada/SKILL.md` through the handoff. Version 0.30.0.
