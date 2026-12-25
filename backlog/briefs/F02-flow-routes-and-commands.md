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

- [x] Tests against a served node: start, read with a wait that returns at the end, signal, cancel and retry, each
      over HTTP alone.
- [x] A test: a start with an input that does not fit the contract is refused with 422 and a reason.
- [x] A test: a second start of the same key does not start a second run.
- [x] Tests of the five commands against that node.
- [x] The OpenAPI document holds the routes and its drift test passes. `docs/reference/cli.md` is regenerated.
- [x] `docs/guide/http.md` documents the routes, and `docs/guide/actors.md` shows `run … --wait`.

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

## Design

**What a user writes.** One line in the app; every flow type that is registered then has the routes, also one that only
a worker in another language runs.

```rust
cicada_app::App::new()
    .host(|| FlowActor::new(Onboarding))
    .tokens(lines)
    .routes(cicada_actors::flow_routes) // feature `http` of cicada-actors
```

`App::routes(f)`, with `f: FnOnce(ActorSystem) -> Router`, is new. `App::http_with` would leave the routes open on a node
with tokens, as the token check runs inside it (ADR 0087). `App::routes` merges before that check. A host may put its own
routes there too: they need `operator`. A host without `App` merges `flow_routes(system)` into its own router.

```sh
myapp run flows.onboarding/user-42 --input '{"email":"a@example.com"}' --wait=5m
myapp get run flows.onboarding/user-42 [--wait]
myapp signal run flows.onboarding/user-42 approval --value '{"ok":true}'
myapp cancel run flows.onboarding/user-42
myapp retry run flows.onboarding/user-42 [--wait]
```

One argument `TYPE/KEY`, not two as in the brief: every other command takes an actor so, and prints it so.
`--input` and `--value` are `null` by default; `--wait` is 30s without a value, as in `send`. With `--wait` a done run
prints its output; a failed or cancelled run and a timeout exit with 1. A node without the routes gives a hint that names
`App::routes`.

**On the wire.** Errors are problem documents. The path is encoded as in `/actors/{type}/{key}`.

| Route | Body | Answer |
| --- | --- | --- |
| `PUT /flows/{type}/{key}` | `{"input": …}` | 201 started, 200 it existed: `{"run", "created"}` |
| `GET /flows/{type}/{key}?wait=30s&retries=1` | | 200 the run |
| `POST /flows/{type}/{key}/signals` | `{"name", "value", "id"?}` | 202 `{"id", "deliverAt"}`, 200 for a repeated id |
| `POST /flows/{type}/{key}/cancel` | | 202 `{"id", "deliverAt"}`, also when the run has ended |
| `POST /flows/{type}/{key}/retry` | | 202 `{"id", "deliverAt", "retries"}` |

```json
{"run": "flows.onboarding/user-42", "status": "done", "output": {"account": "a1"}, "failure": null, "waiting": null,
 "startedAt": "…", "endedAt": "…", "retries": 0}
```

- **The run** has no journal and no input: those are in `GET /actors/…`. `output` is there only when the status is
  `done`. A failed run that cannot be retried has `notRetryable` with the reason.
- **Start.** The input is checked as the state of a create is: the whole first state against the registered contract, and
  by the decoder on a node that hosts the type. Misfit: 422 `invalid-state`, nothing created. On an existing run it keeps
  the old input, and sends `Continue` only if the run never began, so a repeat cannot reset a step's attempts, as
  `FlowRun::start` can.
- **Wait.** At most 60s, else 400. The answer comes at the end of the run, or when the time passes or the node stops, with
  the run as it is then: the caller looks at `status` and asks again. The CLI does that for longer waits. `retries=1` makes
  an end count only once the run was retried that often. Without it, a read right after a retry gives the old failure.
- **Refusals.** 404 `no-such-type`, also for a type that is no flow (its contract has no `Continue`, or no `input` and
  `journal` in its state); 404 `no-such-instance`; 409 `urn:cicada:problem:flow-run-conflict` for a signal to an ended run
  and for a retry that the flow would refuse, with its reason. That type is in the flow document, not in the core's list.
- Nothing stored changes: the routes create the actor and send the messages that `FlowHandle` sends.

**Tokens.** All five take `worker`. A worker token may already create any actor and send it any message, and it leases turns
with their state, so starting, signalling, cancelling and retrying give it nothing new. The read shows less than a lease
does. `GET /actors/…` stays `operator`. The table is `FLOW_ROUTES` in `scopes.rs`, strings without a dependency; the check
and the document both use it.

**`FlowHandle`** uses the read. `ActorCalls` gets a provided method `flow_run(&address)`, `None` by default; `ActorClient`
asks `GET /flows/…` and gives `None` when the server has no such route, and then the handle reads the actor as today. So
`status`, `result` and `retry` work with a `worker` token on a node with the routes. `ActorClient` also gets `start_run`,
`run`, `signal_run`, `cancel_run` and `retry_run` by address and JSON, which the commands call.

**Where things go.** The bodies in `cicada::api::flows`, as `api::leases` is, because the client and `cicada-app` need them
and may not depend on `cicada-actors`; `FlowRunStatus` moves there and stays exported from `cicada-actors`. The document is
`docs/openapi-flows.json`, written with `CICADA_UPDATE_OPENAPI=true` and checked in `cicada-actors`, since `cicada-axum`
cannot see the routes and its own document must equal what `/openapi.json` serves. Request parsing, problems and the schema
check of `cicada-axum` become a hidden module that `cicada-actors` uses, as `runtime::wait` is. ADR 0122.

**What breaks.** A host command named `run` or `signal` is refused at the start, as those are built-in names now.

**Not taken.**

- The routes in `cicada-axum`, on every node without a line: the HTTP layer would know the state of a flow.
- The check as `HttpContext::check_tokens(router)`: who forgets it has open routes and no sign of it.
- `GET /actors/{type}/{key}` for `worker`: it opens every actor's whole state, and nodes without tokens gain nothing.
- `operator` for the read alone: a worker that starts a run could not learn how it ended, which F01 found.
- A timeout of the wait as an error status: proxies and clients would try it again as a failure.
- The commands by `GET /actors` and `send`: they would copy the state of a flow into `cicada-app`.
- Labels and a pin at the start, a list route (`get rows cicada.flow-runs` is there), and a wait on change hints instead of
  polling: later, when asked for.
