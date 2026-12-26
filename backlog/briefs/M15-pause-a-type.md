# M15 — Pause every actor of a type, also those created later

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: actors.md, Types.

## Problem

In an incident an operator pauses actor by actor, and new actors of the type go on. Nothing in the core can hold a
type.

## Change

- `actor_types.paused`, read by the claim on every path, that of workers over HTTP too. Mind the brackets on SQLite,
  as the note says.
- `POST /types/{name}/pause` and `/resume`, and `paused` of a type. A replaced contract keeps the pause.
- The commands `pause type <name>` and `resume type <name>`, beside `pause <type>/<key>` and `resume <type>/<key>`,
  which keep working. The TypeScript methods.
- An ADR: guarantee S8 speaks of an actor that is not paused, and now also of its type. `docs/architecture.md` and
  `docs/guarantees.md` follow. The owner agreed to it on 2026-12-26.

Operations, as `openapi.json` of the design has them (`operationId`): `pauseType`, `resumeType`, `listTypes`,
`getType`, `registerType`.

## Done when

- [ ] Conformance: a claimer of two types, with the first by name paused, gets only turns of the second, on every
      store.
- [ ] Tests: an actor created during the pause waits; a turn that was running ends; the resume wakes the nodes at
      once.
- [ ] A test over HTTP: a worker gets no turn of a paused type.
- [ ] The upgrade guide says that the pause holds only once every node is new.
- [ ] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [ ] `docs/operations.md` says it, with an example.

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

A pause by prefix that also holds new actors.
