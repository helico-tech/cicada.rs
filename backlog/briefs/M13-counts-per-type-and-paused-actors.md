# M13 — Counts per type, paused actors, and projections nobody declares

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: actors.md, GET /stats, GET /actors and GET /projections.

## Problem

`GET /stats` has one number for all types. A paused actor that somebody forgot can be found only by reading the state
of every actor. And a stored projection that no node declares cannot be found, though its name is needed to delete it.

## Change

- `GET /stats` counts per type and adds `paused`, `running`, `due` and `openFailed`.
- The filter `paused` of `GET /actors` and `/actors/states`, with the partial index `actors_paused`.
- `undeclared` in `GET /projections`.
- The commands, the terminal UI and the TypeScript methods show them.

Operations, as `openapi.json` of the design has them (`operationId`): `getStats`, `listActors`, `listActorStates`,
`listProjections`.

## Done when

- [ ] Conformance cases for the counts on every store, with a type that is no longer registered but has failures.
- [ ] The query plan of `paused=true` uses the index on both stores.
- [ ] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [ ] `docs/guide/http.md` says it, with an example.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core
cargo test -p cicada-axum -p cicada-client --all-features
cargo test -p cicada-app --all-features
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Counts in a stream.
