# D04 — A worker's changed contract on a dev node

Source: the builder of D02, 2026-12-24. This task needs a design first.

## Problem

`myapp dev` (D02) replaces a contract that changed at the same version, so a Rust developer adds a field and starts again.
A worker over HTTP gets nothing of that. It compares the contracts itself before it registers the first one, in Rust
(`crates/cicada/src/runtime/worker.rs`, `start_conflicts`) and in TypeScript (`typescript/src/worker/worker.ts`,
`register`), and stops; `PUT /types` refuses the same change. A TypeScript developer, for whom the stock server (S01) and
its `dev` are the only way to start, edits the version of an actor after every change of its state.

## Change

A worker that connects to a `dev` node registers its changed contract, and the node replaces the old one with the warning
of D02. Against any other node nothing changes: the worker checks all its types first and refuses, with today's text.

The design decides:

- how a worker learns that the node replaces contracts: a field in an answer it reads already is better than one more
  call; an older server that does not send it means no;
- that `PUT /types` replaces only on a node whose builder has `replace_contracts()`;
- what another worker does that still runs with the old contract: its claims get nothing (S8), and its log should say why.

The wire gets an addition, so the ADR of D02 (0114) gets a part, `docs/openapi.json` and `typescript/src/wire.gen.ts` are
written again, and the fixtures for workers in `fixtures/` change if a rule for a worker does.

## Done when

- [ ] A test in Rust and one in TypeScript: a worker with a changed contract at the same version starts against a `dev`
      node, and its turn runs with the new contract.
- [ ] The same against `serve` is refused with today's text, before any type is replaced.
- [ ] A test: a worker against a server that does not send the field behaves as today.
- [ ] The guides say it: `docs/guide/app.md` drops D02's sentence on workers, and the TypeScript guide's section on
      developing names `dev`.

## Check

```sh
cargo test -p cicada -p cicada-axum -p cicada-client -p cicada-app --all-features
cargo test -p cicada-conformance --test app_worker
npm run check --prefix typescript && npm test --prefix typescript
cargo test -p cicada-examples --test docs
```

## Out of scope

Replacing contracts outside `dev`. Reloading code without a restart.
