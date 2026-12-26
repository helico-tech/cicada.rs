# M05 — What a node is and how it is set

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: node.md, GET /node and GET /nodes.

## Problem

A client cannot ask a node what it is: which routes it has, whether it runs as `dev`, what the caller's token may do.
Nobody can see over HTTP how long outcomes are kept, how full a node is, or whether `maxLostClaims` is the same on
every node, which `docs/operations.md` asks for.

## Change

- `GET /node`: the node that answers, without a read of the store. It lists the operations it serves and the scopes
  and the name of the caller's token.
- Every node writes its settings with its heartbeat, in a new nullable column of `nodes`. `GET /nodes` and `GET
  /nodes/{node}` show them.
- `cicada.node()` in TypeScript; the settings in `cicada get node`.
- Leave out `draining` and `drain`: draining is not built now.

Operations, as `openapi.json` of the design has them (`operationId`): `getServingNode`, `listNodes`, `getNode`.

## Done when

- [ ] `GET /node` answers while the store is away.
- [ ] Tests: the caller with each scope, without a check of tokens, and with a check of the host's own.
- [ ] The conformance suite writes and reads the settings on every store; a row of an older node has none.
- [ ] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [ ] `docs/guide/http.md` says it, with an example.

## Check

```sh
cargo check --workspace --all-targets
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core
cargo test -p cicada-axum -p cicada-client --all-features
cargo test -p cicada-app --all-features
cargo test -p cicada-actors --all-features
cargo test -p cicada-examples --test node_down
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Drain and allowed origins: held, see README.md of the design.
