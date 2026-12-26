# M16 — Repair the state of an actor

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: actors.md, PUT /actors/{type}/{key}/state.

## Problem

When a state no longer decodes, every message to its actor fails. The ways out are to delete the actor, which loses
its mailbox, its children and its parent, or SQL.

## Change

- `PUT /actors/{type}/{key}/state` with the new state and `expectedVersion`, checked as a create is. While a turn runs
  it is `409 turn-running`; with another version `409 state-version-changed`.
- The write is one transaction under the lock of the actor's row, with the steps of the note: a lease that ran out is
  cleared, and its claim counts as lost.
- `cicada replace state`, from a file, and `cicada.replaceState`.
- An ADR: so far only a turn could write a state. The owner agreed to it on 2026-12-26. The guide warns that the
  schema does not know what a state means, a flow's journal above all.

Operations, as `openapi.json` of the design has them (`operationId`): `replaceActorState`.

## Done when

- [ ] Conformance on every store: each refusal, and a turn whose lease ran out cannot commit over the repair.
- [ ] A test of the whole recipe: pause, wait, replace, resume, bulk retry.
- [ ] A projection of the actor reads the new state.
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

A patch of a state, and changing labels, pin or parent.
