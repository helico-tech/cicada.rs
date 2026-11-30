# Proposal

## Why

`docs/openapi.json` (OpenAPI 3.1, served at `GET /openapi.json`) is the source for generated clients in other
languages. Since 0.29.0 `serve --tokens-file` checks bearer tokens with the scopes `worker` and `operator` (ADR 0087),
but the document has no security scheme, no scope per operation, no 401 or 403 answers and no list of the problem
types a client classifies on (they are only in `fixtures/status.json`). `/ready` is not in it either. A client
generated from it cannot know it must send a token, or which token reaches which route (owner, 2026-11-30, after the
deep dive on HTTP worker conformance).

## What Changes

- A bearer security scheme, and per operation the scope it needs (`worker` or `operator`), or none for the open
  routes; taken from the same route table that `serve` checks, so the two cannot drift.
- 401 and 403 problem answers on the operations that need a token.
- The problem types the API returns, named in the document.
- `/health` as an open operation (`/ready` stays out: see the design).

To decide in the design: where the scope table lives so both `cicada-axum`'s document and `cicada-app`'s check use it;
whether a router without tokens serves the document with or without the security part; how the problem types are
listed (an enum on `Problem.type`, or a description per answer).

## Out of scope

- Generating or publishing clients for other languages.
- Other auth methods (OAuth, mTLS).
- Changing which routes a scope reaches.

## Order

After `release-draft-lookup` (archived). Before `worker-protocol-rules`.

## Impact

Crates: cicada, cicada-axum, cicada-app.

`docs/openapi.json` (regenerated with `CICADA_UPDATE_OPENAPI=true`); the OpenAPI drift test; the scope test in
`crates/cicada-app/src/tokens.rs`. A wire-description change only: no route or behaviour changes.
