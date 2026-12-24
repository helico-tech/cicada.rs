# F02 — Flow runs over HTTP and on the command line

Source: developer-experience review and the TypeScript plan (ADR 0108). This task needs a design first. It comes
after F01, F04 and F07.

## Problem

Nothing in the HTTP API or the command line knows flows. The list of runs is the generic `get rows cicada.flow-runs`
(`crates/cicada-app/src/cli.rs:247`, `GET /projections/{name}`). To start a run over HTTP a caller must build the
first `FlowState` itself and send `Continue`, and to read a result it must know the fields of the state. A client
in another language would have to copy those internals.

## Change

Routes that start a run, read it (with an optional wait for its end), signal it, cancel it and retry it, by the
flow's type name and the run's key. They need no Rust type on the node: the registered contract is enough. They
answer with the same problem documents as the other routes.

And commands on top of them. As an operator types them (the design fixes the names):

```sh
myapp run flows.onboarding user-42 --input '{"email":"a@example.com"}' --wait
myapp get run flows.onboarding user-42
myapp signal run flows.onboarding user-42 approval --value '{"ok":true}'
myapp cancel run flows.onboarding user-42
myapp retry run flows.onboarding user-42
```

Limits the design must keep:

- `cicada-axum` and `cicada-app` get no dependency on `cicada-actors`. The routes can live in `cicada-actors` behind
  a feature and be merged by the host with `App::http_with`; the commands in `cicada-app` only call the routes.
- The routes need a scope. Say which of `operator` and `worker` each one takes
  (`crates/cicada-axum/src/scopes.rs`), and why.
- The routes are described in an OpenAPI document that is committed and checked for drift, in `docs/openapi.json`
  or in a file next to it. The TypeScript wire types are generated from it (T08).
- The input of a start is checked against the flow's registered contract.

Found by F01: `GET /actors/{type}/{key}` is an `operator` route (`crates/cicada-axum/src/scopes.rs`), so with a `worker`
token `FlowHandle::status` and `result` get a 403 while `start` and `cancel` work. The design decides which token may
read the state of a flow's run, and the handle uses what this task adds if that is better than reading the actor.

## Done when

- [ ] Tests against a served node: start, read with a wait that returns at the end, signal, cancel and retry, each
      over HTTP alone.
- [ ] A test: a start with an input that does not fit the contract is refused with 422 and a reason.
- [ ] A test: a second start of the same key does not start a second run.
- [ ] Tests of the five commands against that node.
- [ ] The OpenAPI document holds the routes and its drift test passes. `docs/reference/cli.md` is regenerated.
- [ ] `docs/guide/http.md` documents the routes, and `docs/guide/actors.md` shows `run … --wait`.

## Check

```sh
cargo test -p cicada-actors --all-features
cargo test -p cicada-app --all-features
cargo test -p cicada-axum --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

Flow runs in the terminal UI.
