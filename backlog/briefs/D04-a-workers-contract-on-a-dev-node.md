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

- [x] A test in Rust and one in TypeScript: a worker with a changed contract at the same version starts against a `dev`
      node, and its turn runs with the new contract.
- [x] The same against `serve` is refused with today's text, before any type is replaced.
- [x] A test: a worker against a server that does not send the field behaves as today.
- [x] The guides say it: `docs/guide/app.md` drops D02's sentence on workers, and the TypeScript guide's section on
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

## Design

**What a user does.** Nothing new. The node runs in one terminal and the worker, restarted at every save, in another:

```console
$ myapp dev
$ node --watch worker.ts        # or: cargo run -- worker --server http://127.0.0.1:8080
```

The developer adds a field to `t.object({ count: t.int() })` at the same `version` and saves. The worker starts, and the
node logs the warning of D02: `Type tally: the contract changed at version 1 and replaces the registered one (…)`. A
lower version replaces too, as after a switch of branches. Against `serve` the worker is refused as today.

**The wire.** The answer of `GET /types`, which both workers read before they register, gets one field:

```json
{ "items": [ … ], "replacesContracts": true }
```

It is written only when true. So an older server, `serve` and the referee look the same to a worker: absent means no.
An older worker ignores the field and refuses by itself, as today.

**The node.** `ActorSystem::register_contract`, and with it `PUT /types/{name}`, uses `Store::register_over` when the
builder has `replace_contracts()`, and logs the same warning as a start; the answer is `200` with the new type. Any
client's `PUT` does so there, not only a worker's. `ActorSystem::replaces_contracts()` tells the HTTP layer what to
write. `App` still sets the option for `dev` alone.

One exception: a type that *this node itself hosts* keeps the version rule. Its own handler would get no more turns, and
its old decoder would still check creates and sends. The `409` then has its own reason: ``This node hosts type tally with
another contract: start the node again with the code of the worker, or give one of the two types a new name``. The worker
learns this only at the `PUT`, so types before it may be replaced already; on a `dev` node that costs nothing.

**The workers.** When the field is true they skip their own comparison and register. Everything after it stays: a `409`,
or an answer with another hash, stops the start. When it is not true the comparison runs over all types first, with
today's text. The node may restart as `serve` between the two calls: then the `PUT` refuses.

`TurnSource::list_types` returns the field beside the types, in both languages:

```rust
async fn list_types(&self) -> Result<SourceTypes, SourceError>;
pub struct SourceTypes { pub types: Vec<TypeDef>, pub replaces_contracts: bool }
```

```ts
types(signal?: AbortSignal): Promise<{ types: RegisteredType[]; replacesContracts: boolean }>;
```

**Another worker with the old contract.** Its next lease request answers `contractMismatch`, and it stops, as after a
raise of the version (W6, W9): its running turns end first. Only the text changes, in both languages, when a contract is
registered: ``The source has tally registered as sha256:…, this worker has sha256:…: the contract was replaced after this
worker started. Start it again with the current code``. Two workers with different code that restart by themselves
replace each other in turn; each time the node logs it.

**The record.** ADR 0114 gets a part for workers and loses its sentence on `PUT /types`; `docs/architecture.md`,
`docs/openapi.json`, `wire.gen.ts`, the guides (app, core, http, typescript) and the changelog follow. `fixtures/` stays:
no rule for a worker changes, since reading the field is no duty.

**What breaks.** Who implements `TurnSource` in Rust or TypeScript returns the new shape; without a `dev` node behind it,
`replaces_contracts: false`. Who builds `cicada::api::TypeListView` adds the field.

**The tests.** Rust: `crates/cicada-app/tests/dev.rs`, a worker over HTTP with a changed state type against `dev`, and
against `serve` with two types, where nothing is replaced; runtime tests for `register_contract`, the hosted type and the
old worker's error. TypeScript: `npm test` drives the real `HttpTurnSource` over a fake `fetch` with the field, without
it (the older server) and through a turn. `test/live.test.ts` gets the same case for a real node, which I run against
`dev` and `serve` of the sample service; no gate runs that file.

**Not taken.**

- The field in `GET /health`: one more call, and a worker's token need not reach it.
- `PUT /types/{name}?replace=true`, asked by the worker: every worker would have to know that it develops.
- Always sending `PUT` and leaving the check to the node: `serve` would replace some types before it refuses one.
- A new method `replaces_contracts()` on `TurnSource` with the default `false`: a source that wraps another would lose
  the answer without an error, and over HTTP it needs a second request.
- Replacing a type that the node hosts too: it would half work, see above.
- Keeping the old worker alive until its code is current: it can run nothing, and an end is easier to see than silence.
