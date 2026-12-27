# M17 — Pause, resume and delete many actors in one call

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: actors.md, the bulk routes.

## Problem

To hold one tenant or to clean up a test, an operator pages the actors and acts on each. A type cannot be removed
while it has actors, and nothing empties it.

## Change

- `POST /actors/bulk-pause`, `/bulk-resume` and `/bulk-delete`, by addresses or by prefix and labels, at most 1000 per
  call.
- Pause and resume are one transaction per call. Delete is one per actor with its descendants.
- An empty prefix is a 400: a script that lost a value must not delete everything.
- The commands `pause actors`, `resume actors` and `delete actors`, beside those of M15, and the TypeScript methods.
  `delete actors` asks before it acts, unless told not to.

Operations, as `openapi.json` of the design has them (`operationId`): `bulkPauseActors`, `bulkResumeActors`,
`bulkDeleteActors`.

## Done when

- [x] Conformance on every store, a parent and its child in one page among them.
- [x] A test: emptying a type by repeated calls, then removing the type.
- [x] A test: every form of an empty or missing selection is refused.
- [x] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [x] `docs/operations.md` says it, with an example.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core
cargo test -p cicada-axum -p cicada-client --all-features
cargo test -p cicada-app --all-features
CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui
CICADA_UPDATE_CLI=true cargo test -p cicada-server
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Bulk purge: `bulk-cancel` with a prefix does it.
