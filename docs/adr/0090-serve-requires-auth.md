# 0090. serve requires auth from the host

Date: 2026-12-02

## Status

Proposed for `serve-requires-auth`. Amends [ADR 0087](0087-scoped-bearer-tokens-for-serve.md): `serve` is no longer
open by default, and its tokens come from the host instead of a tokens file. The token format, the scopes, the
hashing and the check of ADR 0087 stay. No guarantee or wire format changes.

## Context

ADR 0087 left `serve` open without a tokens file and called that safe on loopback. It is not: a web page the developer
opens can reach `127.0.0.1` by DNS rebinding, or without it by a plain cross-site POST (`mode: "no-cors"`), which the
browser sends without asking the server, and several routes take no body. A Host and Origin check would close those
two ways by reading headers; a token closes every way in, because a page cannot attach a token it does not know
(Factory issue 0114; owner, 2026-12-02). Hosts keep their settings in their own config, so `serve` takes its tokens
from the host, not from a file of its own.

## Decision

- `serve` starts only with auth: tokens from `App::tokens(lines)`, or `App::host_auth()`, the host's statement that a
  layer of its own (`App::http`) authenticates the API. The operator can opt out with `--no-auth` or
  `CICADA_NO_AUTH=true`. Without any it fails with exit code 2 before the store opens, and the error names
  `App::tokens`, `App::host_auth` and `--no-auth`.
- `App::tokens` takes lines in the format of ADR 0087 (`<scope> sha256:<hex>`, comments and blank lines skipped) and
  checks them as ADR 0087 checks the file: an error names `App::tokens` and the line number, never its text.
- `--tokens-file` is removed; a set `CICADA_TOKENS_FILE` fails `serve` with exit code 2 and an error that names
  `App::tokens`, so that no deployment loses its token check without a word. A host that wants a file reads it and
  passes its text.
- `App::host_auth()` with tokens is allowed: both checks run. The opt-out, by `--no-auth` or `CICADA_NO_AUTH=true`,
  with tokens or with `App::host_auth()` is a usage error. With `--no-auth`, `serve` logs a warning at every start that anyone who reaches the address, a web page
  in a browser on the same machine included, can use the API.

## Consequences

- Every local run, test, example and E2E node that ran `serve` open, or with a tokens file, changes: the host gives
  tokens, says it authenticates, or the operator passes `--no-auth`.
- Routes a host merges stay outside the token check (ADR 0087); such a host keeps its own check there.
