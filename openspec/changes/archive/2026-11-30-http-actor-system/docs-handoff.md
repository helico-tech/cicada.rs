# Docs handoff for http-actor-system

Version: 0.29.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `cicada_client::HttpActorApi` (public): `HttpActorApi::new(client: ActorClient, worker: &Worker)` takes the worker's
  `config().worker_id` and `hosted_types()`; it implements `cicada::ActorApi` (ADR 0088).
  - `create_actor_with` is `PUT /actors/{address}`: `201` → `true`, `200` → `false`.
  - `send_message` is `POST /actors/{address}/messages`: `202` → receipt, `200` → receipt with `duplicate: true`. It
    keeps `ActorClient`'s retry with the same id on transport errors and `503` (`send_attempts`, default 3).
  - `watch` is `PUT /watches`, also for `WatchTarget::Every`: `201` → `true`, `200` → `false`. The watcher must exist
    and declare `Failed` and `Stopped`; its notifications reach whichever node or worker hosts its type.
  - `node_id()` and `hosted_types()` are the worker's, without a request; `store_node()` is `None`.
  - No other retry; no new route. All three routes are in the `worker` scope of `serve --tokens-file` (ADR 0087).
- Errors, by the response's HTTP status, never by a problem body's: `400`, `409`, `413`, `422` and a request the client
  cannot build → `Invalid`; `404` with `urn:cicada:problem:no-such-type` → `NoSuchType`, with `no-such-instance` →
  `NoSuchInstance`, any other `404` (e.g. a wrong base URL) → `Fatal`; `408`, `429`, `502`, `503`, `504`, a transport
  failure, the `reqwest::Client`'s timeout → `Unavailable`; `401`, `403`, `500`, any other status and a success whose
  body does not decode → `Fatal`. A redirect is `Fatal` only with a client that does not follow redirects (as
  `cicada-app` builds a worker's); a following client resends a POST on `307`/`308`, and too many redirects come out
  as a transport error, `Unavailable`. Each detail names the call (e.g. "Creating account/acme:7: HTTP 422
  …") and keeps the problem's detail. Differs from the turn source (`turns.rs`) in `409` (`Invalid` here, `Fatal`
  there) and `404` (by problem type here).
- `fixtures/status.json` gains an `actorApi` member: `success` (the two statuses of `createActor`, `sendMessage`,
  `setWatch`), `malformedSuccess: fatal`, `unexpected` (`invalid` [400, 409, 413, 422], `unavailable` [408, 429, 502,
  503, 504], `default: fatal`) and `notFound` (problem type → kind, `default: fatal`); `about` describes it. Format
  stays `1` (ADR 0047: an addition that changes no field).
- `cicada_client::SendReceipt` is now `pub use cicada::runtime::SendReceipt` (same fields and derives); code that
  named it keeps compiling.
- `worker --server` runs hooks and tasks: wait for the server; `worker.start()` (contracts registered, leasing on);
  each `on_start` in order with the `HttpActorApi`; then the tasks with it and their `Stopping`; then run until the
  stop. Turns may run while hooks run, as on the store. Each hook and the tasks race the stop and the worker's own end:
  - a stop during a hook drops it, stops the worker, exit code 0;
  - a hook error stops the worker, exit code 1 with that error;
  - a worker that stops by itself (a `Fatal` lease error, such as a `403`) during a hook drops it, exit code 1 with
    "the worker stopped: …"; during the tasks it sets `Stopping`, gives them the grace period, exit code 1;
  - at a stop, `Stopping` is set and `worker.stop()` and the tasks' grace period run together; a task that ends early
    stops the worker, exit code 1 ("task <name> ended before the stop").
- The usage error ("a worker over HTTP cannot run App::on_start or App::task …", exit code 2) and the worker help's
  sentence "A binary with App::on_start or App::task cannot run over HTTP." are gone; `docs/reference/cli.md` is
  regenerated. The `cicada-app` crate doc and the rustdoc of `App::on_start`/`App::task` say how they run over HTTP.
- ADR 0042's and 0064's status lines (and their rows in `docs/adr/README.md`) say "partly superseded by 0088".
- The sample service: when `store_node()` is `None` (a worker over HTTP) and it hosts `e2e.counter`, its start hook
  creates `e2e.counter/started-<worker id>` and sends it `CounterMsg::Step { seq: 1, hold_millis: 0 }` with the
  message id `started-<worker id>`, so a restart with the same worker id sends a duplicate. Store nodes do not.
  `cicada-sample-service worker --server` now runs (it was refused for its hook).
- E2E `SampleExecutorTest` has a step `the_original_sample_runs_its_start_hook_as_a_worker_over_http`: it starts the
  image's `cicada-sample-service worker --server` (container `cicada-rs-e2e-boot-worker`) with the worker token,
  `--types e2e.counter,cicada.dead-letters`, `--node-id boot-worker` and an unreachable `CICADA_STORE`; the operator
  token finds `e2e.counter/started-boot-worker` with exactly one `seq` 1 entry; SIGTERM exits 0. The worker-list step
  now allows the `boot-worker` row next to `exec-worker`.

Proof: `crates/cicada-client/tests/actor_api.rs` (create, send, duplicate, watch over a `TestActors` node on a socket;
identity; `NoSuchType`, `NoSuchInstance`, `Invalid` for a bad payload and a `409`; a fake router: `401`, `403`, `500`,
`307`, a foreign `404` → `Fatal`, `429`, `503` → `Unavailable`, a `400` claiming `503` → `Invalid`; a closed port →
`Unavailable`; unreadable success bodies → `Fatal`; the fixture's success statuses against OpenAPI); the classifier test
in `crates/cicada-client/src/actor_api.rs` (statuses 100–599 against `actorApi`); `crates/cicada/tests/fixtures.rs`
(the member's shape); `crates/cicada-app/tests/worker_http.rs`
(`an_on_start_that_creates_sends_and_watches_runs_after_registration_and_before_the_first_task`,
`a_hook_error_stops_the_worker_and_exits_1`, `a_stop_during_a_hook_exits_0`, `a_task_that_ends_early_exits_1`,
`a_worker_that_stops_by_itself_during_a_hook_exits_1`, `a_worker_that_stops_by_itself_during_tasks_exits_1`); the
`command.rs` help test; `sample-service/tests/sample_service.rs`
(`the_sample_as_a_worker_over_http_runs_its_start_hook_and_a_restart_sends_a_duplicate`, where each run waits for
its own hook's log line "Sample node boot-worker: hosting …" and the end finds one step and an empty mailbox;
`on_the_store_the_start_hook_creates_no_start_counter`, which waits for the store worker's log line). The main hook test
of `worker_http.rs` runs against a server that requires the context's token and header, so the hook's create, send and
watch are proven to carry both.

## 1. A worker over HTTP in the app guide

**Where.** `docs/guide/app.md`, `A worker over HTTP` (the refusal sentence "`on_start` and `App::task` are refused
before any request (exit code 2); …"), **Host hooks** and **Background tasks**.
**Text.** Hooks and tasks run in `worker --server` too, after the worker registered its contracts and started leasing,
with a `cicada_client::HttpActorApi` (create, send, watch over the worker-scoped routes); `store_node()` is `None`
there, so a hook that needs the store checks it and decides. The stop and error rules above. Over HTTP the server
checks state and payload against the registered schema, also for types the worker does not host, and transport
failures are `Unavailable`; a hook that retries a send gives it an id.
**Caveats.** A hook runs while turns may already run. A worker token covers exactly these routes (ADR 0087).

## 2. The sample service

**Where.** `docs/guide/app.md`, `Sample service` (line ~300: "binary still refuses `worker --server` because it has an
`App::on_start` hook"), and `docs/operations.md` line ~55.
**Text.** `cicada-sample-service worker --server` now runs its start hook (singletons, the dead-letters watch, and over
HTTP the counter `e2e.counter/started-<worker id>` with one step); the executor stays the variant without bootstrap.
**Caveats.** The start counter exists only for E2E; store nodes create none.

## 3. The HTTP guide

**Where.** `docs/guide/http.md`, near `Run a worker over HTTP` (or a new subsection).
**Text.** `HttpActorApi`: what it is, `HttpActorApi::new(client, &worker)`, the three routes, no retry beyond the send's
same-id retry, the error table above, and that `fixtures/status.json` has it as `actorApi`. Example, from the rustdoc
of `HttpActorApi` in `crates/cicada-client/src/actor_api.rs`:

```rust,ignore
// No redirects: a redirect can send a POST again.
let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build()?;
let client = ActorClient::with_client("https://actors.internal", http);
let api: Arc<dyn ActorApi> = Arc::new(HttpActorApi::new(client, &worker));
assert!(api.store_node().is_none());
```

**Caveats.** A `409` is `Invalid` here and `Fatal` in the turn source. Use a client without redirects: with a
following client a redirect is not `Fatal`, and too many redirects are `Unavailable`.

## 4. Architecture and E2E README

**Where.** `docs/architecture.md` (the app layer: hooks and tasks in an HTTP worker), `e2e/README.md` (the
`SampleExecutorTest` paragraph: the new step and the third container `cicada-rs-e2e-boot-worker`, also removed by the
teardown; `target/e2e-logs/executor-<time>.log` now holds the boot worker's log too).
**Text.** As in What changed.
**Caveats.** None.

## 5. Changelog

The `Added` entry is in `CHANGELOG.md`; the BREAKING entry of `actor-system-trait` no longer says that a worker over
HTTP refuses hooks. No upgrade step: nothing that ran before changes.

## Blocking

None. No doctest, link, guarantee row or skill route breaks.

## Status

- Finishing checks: `cargo fmt --all --check` clean; `cargo clippy -p cicada -p cicada-client -p cicada-app
  -p cicada-sample-service -p cicada-e2e --all-targets --all-features -- -D warnings` clean; `cargo test
  -p cicada-client -p cicada-app -p cicada-sample-service --all-features` (with PostgreSQL) 361 passed, 0 failed;
  `cargo test -p cicada --test fixtures` 7 passed; E2E `SampleExecutorTest` 6 passed; `cargo test -p cicada-examples
  --test docs` 11 passed; `openspec validate http-actor-system --strict` valid.
- `cargo test -p cicada-examples --doc` still fails the two blocks of `actor-system-trait`'s handoff (Blocking there),
  nothing else.
- Everything above is proposed text; no protected file was edited (`docs/reference/cli.md` is generated; ADRs belong
  to the change).
