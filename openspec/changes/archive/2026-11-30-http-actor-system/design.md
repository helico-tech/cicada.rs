# Design

`actor-system-trait` gives `App::on_start` and `App::task` an `Arc<dyn ActorApi>` and still refuses them in
`worker --server`. This change implements `ActorApi` over HTTP and lets the worker run them, with the worker token of
`server-token-scopes`, whose scope covers every route the calls use. The rule is
[ADR 0088](../../../docs/adr/0088-start-hooks-in-workers-over-http.md). The picks are mine, under the owner's standing
autonomy; the owner settled design review 1.

## Decisions

1. **`cicada_client::HttpActorApi`, a public struct: an `ActorClient`, a node id and hosted types.**
   `HttpActorApi::new(client, &worker)` takes `worker.config().worker_id` and `worker.hosted_types()`, so the two
   cannot disagree with the worker. Public, so a host that runs its own `Worker` over HTTP gets the same API. Not
   taken: `impl ActorApi for ActorClient` (a client has no worker id or hosted types); a private type in `cicada-app`
   (hosts with their own `Worker` would copy it); `new(client, id, types)` (a second source of truth).
2. **One route per call, today's routes:** `create_actor_with` is `PUT /actors/{address}` (`201` true, `200` false);
   `send_message` is `POST /actors/{address}/messages` (`202`, or `200` as `duplicate: true`); `watch` is
   `PUT /watches` (`201` true, `200` false), also for `WatchTarget::Every`: the watcher must exist and declare
   `Failed` and `Stopped`, and its notifications reach whichever node or worker hosts its type. `node_id` and
   `hosted_types` make no request; `store_node` keeps the default `None`. `cicada_client::SendReceipt` becomes a
   re-export of the core's, which has the same fields and derives. Not taken: new routes (the proposal's scope).
3. **Errors by the response's HTTP status, as `turns.rs` does, except `409` and `404`:** `400`, `409`, `413`, `422`
   are `Invalid` (a `409` here is an id conflict, the caller's, where `turns.rs` makes it `Fatal`); `404` with
   `no-such-type` or `no-such-instance` is that kind, any other `404` (a wrong base URL) `Fatal`; `408`, `429`, `502`,
   `503`, `504`, a transport failure and the client's timeout are `Unavailable`; `401`, `403`, `500`, a redirect and
   any other status are `Fatal`; a request the client cannot build is `Invalid`; an unreadable success body `Fatal`.
   Never by a problem body's status. Each detail names the call and keeps the problem's detail. Not taken: mapping
   `ClientError` (its `Api` carries the body's status).
4. **The classification is portable data (ADR 0047).** `fixtures/status.json` gains an `actorApi` member: success
   statuses of `createActor`, `sendMessage` and `setWatch`, its own `unexpected` lists (`409` in `invalid`), and
   `notFound`, problem type to kind with `fatal` as default; `about` says so. Format stays `1`: ADR 0047 allows
   additions that change no field's meaning. Not taken: leaving it out (ports would guess the `409`/`404` rules).
5. **No retry inside the trait.** A call is one request, except that `send_message` keeps the client's own retry with
   the same id (`ActorClient::send_attempts`, three attempts, on transport errors and `503`), which can only make a
   send arrive once. `Unavailable` goes to the caller; a send retried by the caller needs its own id in
   `SendOptions`. Not taken: retrying in the wrapper (hides an outage from a hook that must honour a stop);
   `send_attempts(1)` (loses a safe guard against double sends).
6. **`worker --server` runs hooks and tasks in the store worker's order:** wait for the server, `worker.start()`
   (contracts registered, then leasing), each `on_start` in order with the `HttpActorApi`, the tasks with it and
   their `Stopping`, then run until the stop. A create or watch of a hosted type needs its contract registered, so
   hooks come after the start; turns may run meanwhile, as on the store. Not taken: hooks before `start`
   (`NoSuchType` on a fresh server); `initialize`, hooks, then leasing (differs from the store side for no user).
7. **Each hook and the tasks race `stop.wait()` and `worker.stopped()`.** A stop during a hook drops it, stops the
   worker and exits `0`; a hook error stops the worker and exits `1`. A worker that stops by itself (a `Fatal` lease
   error) during a hook drops the hook and exits `1` with the worker's error; during the tasks it sets `Stopping`,
   gives them the grace period and exits `1`. At a stop, `Stopping` is set and `worker.stop()` and the grace period
   run together, as `stop_all` does; a task that ends early stops the worker and exits `1`. The `Tasks` code of
   `node.rs` is shared. Not taken: racing only the stop (a retrying hook keeps a process alive with no worker).
8. **No refusal left:** the usage error and the help sentence ("A binary with App::on_start or App::task cannot run
   over HTTP") go, and `docs/reference/cli.md` is regenerated. A hook that needs the store calls `store_node()`, gets
   `None` over HTTP and decides itself. Not taken: an `App` flag to skip hooks over HTTP (the hook can check).
9. **The sample shows it, E2E proves it.** When `store_node()` is `None` and it hosts `e2e.counter`, the original
   sample's start hook creates `e2e.counter/started-<worker id>` and sends it `CounterMsg::Step { seq: 1,
   hold_millis: 0 }` with the id `started-<worker id>`, so a restart with the same id is a duplicate. Only over HTTP:
   store nodes run with random ids and would add an actor per restart, and E2E needs a key no store node writes.
   Not taken: a stable key (every node writes it, so it cannot prove the worker's hook ran); a new binary in the
   image; a hook in `cicada-sample-executor` (it exists to have none).
10. **The refusal's requirement is REMOVED and ADDED under a new name**, not MODIFIED: `openspec validate --strict`
    refuses a MODIFIED block that drops a scenario, and the old name of the refusal scenario ("Startup hooks require
    an ActorSystem") would be wrong for a scenario that runs them.

## Tests

`crates/cicada-client/tests/actor_api.rs`, `cicada_axum::actor_api()` on a socket over a `TestActors` node, through
`&dyn ActorApi`: create `true` then `false`; send gives a receipt and the same id `duplicate: true`; an unregistered
type is `NoSuchType`; a send to an absent instance and a watch by one are `NoSuchInstance`; a bad payload and an id
conflict are `Invalid`; `watch(Every, …)` is `true` then `false`; `node_id`, `hosted_types` are the worker's and
`store_node` is `None`. A fake router answers `401`, `403`, `500`, a `307` and a foreign `404` (`Fatal`), `429` and
`503` (`Unavailable`), and a `400` whose body claims `503` (`Invalid`); a closed port is `Unavailable`. The classifier
against `fixtures/status.json`'s `actorApi`, statuses 100–599.

`crates/cicada-app/tests/worker_http.rs`: the refusal test becomes: an `on_start` that creates, sends and watches
runs after registration and before the first task; a task gets `Stopping` at SIGTERM and the command exits `0`; a
hook error exits `1` and stops the worker; a stop during a hook exits `0`; a task that ends early exits `1`; a hook
calling `store_node()` gets `None`; `a_worker_that_stops_by_itself_during_a_hook_exits_1` and
`a_worker_that_stops_by_itself_during_tasks_exits_1` (leases refused with `403` once the hook or task waits).
`command.rs` help test and `cli.md` regenerated (`CICADA_UPDATE_CLI=true`). `sample-service/tests`: a store node
creates no `started-` actor; over HTTP the hook creates the counter and a restart's send is a duplicate.

E2E, `SampleExecutorTest` (after `server-token-scopes`), a step after the check that expects exactly three types and no
watch: it starts `cicada-sample-service worker --server` from the image with the worker token,
`--types e2e.counter,cicada.dead-letters`, `--node-id boot-worker` and an unreachable `CICADA_STORE`. With the
operator token the harness finds `e2e.counter/started-boot-worker` with exactly one `seq` 1 entry, from any worker
(the executor also hosts `e2e.counter` and may lease it); SIGTERM exits `0`. `cicada.dead-letters/_` and the `*`
watch may already exist (`server-token-scopes`), so only the counter proves the hook ran.

## Tasks plan

The builder, not the docs session, sets ADR 0042's and 0064's status lines to "partly superseded by 0088" and extends
`fixtures/status.json` with its test.

## Docs this breaks

No doctest, link, guarantee row or skill route breaks. Prose for the docs session: `docs/guide/app.md` (A worker over
HTTP and its refusal sentence, Host hooks, Background tasks, the Sample service), `docs/guide/http.md`
(`HttpActorApi`, its errors), `docs/operations.md` line 55, `e2e/README.md`, `docs/architecture.md`, the CHANGELOG
(no upgrade step). The `cicada-app` crate doc and the rustdoc of `App::on_start`/`App::task` change with the code.
