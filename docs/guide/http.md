# HTTP: serve and call actors

Use `cicada::axum` (feature `axum`) to mount the API in your service and `cicada::client` (feature `client`) to call it.
For a binary that already includes both, use [App](app.md).

## Run it in an axum service

The host owns authentication, signals and shutdown. The routers are ordinary axum routers:

<!-- doctest
# use cicada::{ActorSystem, Store};
# use cicada::store::SqliteOptions;
# async fn example() -> anyhow::Result<()> {
# let store = Store::sqlite("actors.db", SqliteOptions::default()).await?;
# let system = ActorSystem::builder(store.clone()).build();
@@7
# let _ = app;
# Ok(()) }
-->
```rust,no_run
use axum::Router;
use cicada::axum::{actor_api, actor_health};

system.start().await?;
let app = Router::new()
    .merge(actor_api(system.clone()))
    .merge(actor_health(system.clone(), "/ready"));
```

This minimal composition has no authentication. Wrap the API in the host’s authentication layer **before** merging the
public readiness route. `/ready` checks node/store readiness; use a separate process check for liveness.
For complete middleware and lifecycle wiring, see [sample-service/src/main.rs](../../sample-service/src/main.rs).

| Router | Use |
| --- | --- |
| `actor_api(system)` | Full API, including writes and trusted lease operations |
| `actor_api_read(system)` | Read routes only; still requires the host’s access policy |
| `actor_health(system, path)` | Readiness outside the protected API |
| `actor_api_with(system, ApiConfig { .. })` | Set the body limit (default 1 MiB), and the version of your program that [`GET /node`](#ask-a-node-what-it-is) shows as `appVersion` |
| `actor_api_documenting(system, config, &others)` | As `actor_api_with`, with [the documents of other routes](#add-your-own-routes-to-the-document) in `GET /openapi.json` |

On SIGTERM/Ctrl-C, stop the node **inside** axum’s shutdown future while HTTP can still answer. Close the store after
the node stops, so SSE responses end before axum waits for open responses. Alternatively bound the HTTP drain as App
does. Closing the store only after axum returns can hang shutdown on a change stream.

## The client

The client accepts the same refs and messages as a local node. This uses the reports actor from
[sync.rs](../../examples/src/sync.rs):

<!-- doctest
@@3
# async fn example() -> Result<(), Box<dyn std::error::Error>> {
@@4
# Ok(()) }
-->
```rust,no_run
use cicada::client::ActorClient;
use cicada_examples::sync::{Reports, ReportsMsg, ReportsState};

let client = ActorClient::new("http://127.0.0.1:8080");
let reports = Reports { tenant: "acme".into() };
client.create(&reports, &ReportsState::default()).await?;
client.send(&reports, ReportsMsg::SyncFinished { imported: 5 }).await?;
```

Use `ActorClient::with_client` with a configured `reqwest::Client` for authentication headers.
Expected alternatives are values: missing actors are `None`, duplicate sends set `receipt.duplicate`.
Other HTTP problems return `ClientError::Api`.

`ActorClient::changes(prefix)` opens a stream of best-effort change hints
([ADR 0077](../adr/0077-a-client-for-the-change-stream.md)) for a literal address prefix, or an empty prefix for every
actor, through the same configured client with its authentication headers and TLS settings:

<!-- doctest
@@3
# async fn follow(client: &ActorClient) -> Result<(), Box<dyn std::error::Error>> {
@@8
# Ok(())
# }
-->
```rust,no_run
use cicada::client::{ActorClient, Change};
use futures::StreamExt;

let mut changes = client.changes("counter/").await?;
while let Some(change) = changes.next().await {
    match change? {
        Change::Changed(address) => { let _ = address; /* reread this address and update the view */ }
        Change::Resync => { /* relist the prefix, across all pages */ }
        _ => {}
    }
}
```

The call returns `ClientError::Api` for a non-200 status, and `ClientError::Body` when the headers take more than 10
seconds or a `200` has another media type. The stream ends cleanly when the store closes, and yields a last
`ChangeStreamError` on a failed read, invalid data, text that is not UTF-8, a line or event over 64 KiB, 45 seconds
without body bytes, or its 24-hour lifetime. Reconnecting is yours: a new call is a fresh subscription that starts with
a resync, so reread the prefix. The [coverage and reconciliation rules](#follow-changes-over-http) are those of a
browser client.

To choose placement at creation, use the same options as the core:

```rust,no_run
use cicada::CreateOptions;
use cicada::store::NodeId;
use cicada::client::ActorClient;
use cicada_examples::sync::{Reports, ReportsState};

async fn create_on_host(client: &ActorClient, reports: &Reports) -> anyhow::Result<()> {
    let options = CreateOptions::new().pinned_to(NodeId::new("host-a")?);
    client.create_with(reports, &ReportsState::default(), options).await?;
    Ok(())
}
```

`create_actor_with` is the raw-address form. An existing actor keeps its pin; the create response has only `address`
and `created`, so read the actor to see its actual placement. [Core placement](core.md#pin-an-actor-to-an-executor)
explains stable ids, waiting work and moving an actor. The same options carry [labels](core.md#label-an-actor), such as
`CreateOptions::new().label("repo", "monorepo")`, and an existing actor keeps its labels too.

To start a flow run and await its result, use [its handle](actors.md#start-a-run-and-await-its-result) with the client.
To wait for any other actor, see below.

### Wait over HTTP

`send_and_wait`, `wait_outcome` and `wait_state` wait for how a message ended or for a state, as they do
[on a node](core.md#wait-for-an-outcome-or-a-state). This uses the [reports actor](../../examples/src/sync.rs):

<!-- doctest
# use cicada::client::ActorClient;
# async fn example(client: &ActorClient) -> anyhow::Result<()> {
@@15
# let _ = (outcome, runs);
# Ok(()) }
-->
```rust,no_run
use std::time::Duration;

use cicada::api::MessageState;
use cicada_examples::sync::{Reports, ReportsMsg, ReportsState};

let reports = Reports { tenant: "acme".into() };
let patience = Duration::from_secs(30);
let outcome = client.send_and_wait(&reports, ReportsMsg::SyncFinished { imported: 5 }, patience).await?;
anyhow::ensure!(outcome.status == MessageState::Done, "it ended {:?}: {:?}", outcome.status, outcome.error);

let sent = client.send(&reports, ReportsMsg::SyncFinished { imported: 7 }).await?;
let outcome = client.wait_outcome(&sent.id, patience).await?; // None: there is no record

let seen = |s: ReportsState| (s.runs.len() >= 2).then_some(s.runs);
let runs = client.wait_state(&reports, patience, seen).await?;
```

An outcome is an `OutcomeView`, with a `status` and, for a failed message, its `error`. What a timeout, a missing record
and a missing actor mean is in the [core guide](core.md#wait-for-an-outcome-or-a-state). Over HTTP there is more to
know:

- **Errors.** The three return `cicada::ActorApiError`, not `ClientError`.
- **The send of `send_and_wait`** is not repeated until the time runs out. After a transport error or a `503` it is
  [tried three times](#retries-of-a-send) by default, and after a `408`, `429`, `502` or `504` not again. Then you get
  `Unavailable`, often long before your timeout. The message may have been accepted, and calling `send_and_wait` again
  sends a second one. The text names the message's id: `wait_outcome` with it says how the message ended, or `None` when
  the node has no record of it. `None` does not prove that the send was lost: after a timeout the request may still be
  on its way, and the message can arrive later. To be able to repeat a send, use `send_with` with an id of your own, and
  the same id each time.
- **The reads** of all three are asked again until the time runs out after a transport error, such as a refused
  connection or a body that breaks off, and after `408`, `429`, `502`, `503` or `504`. Any other error ends the wait:
  another status, `500` included, and a state that does not decode as the closure's type are `Fatal`, and an invalid
  ref, id or base URL is `Invalid`.
- **A wrong host or port** looks like a node that restarts. `wait_outcome` and `wait_state` end only at the timeout, and
  the text of `TimedOut` holds the last error. `send_and_wait` ends with `Unavailable` after its send attempts, unless
  the timeout comes first.
- **Tokens.** The reads need the [scope `read`](app.md#authentication) and a send needs `worker`, so give the program a
  token with both, `read,worker`. With `worker` alone `wait_outcome` and `wait_state` are `Fatal` with the server's
  `403`, and so is `send_and_wait`, after it sent the message. A token with `read` cannot be
  [limited to types](app.md#limit-a-worker-token-to-types); such a program starts flow runs and waits for those.
- **Load.** Each read is a `GET /messages/{id}`, or for `wait_state` a `GET /actors/{path}`, at most one a second after
  the first few.

### Retries of a send

Sends retry I/O failures and 503 responses with the **same id** (3 attempts by default). This is distinct from
[handler retry](core.md#retry). Lease operations have their own rules below.

## Build a UI or a script

A screen for operators, or a script that watches a node, needs the calls below, in this order. The program
[dashboard.ts](../../typescript/examples/dashboard/dashboard.ts) makes most of them in one short file of TypeScript; its
[README](../../typescript/examples/dashboard/README.md) says how to run it.

**1. Take a `read` token.** It reaches every `GET` in the node's [OpenAPI document](#http-api) and changes nothing
([make one](app.md#authentication), [on the stock server](server.md#set-the-tokens)). A route that the host added
[without a description](#add-your-own-routes-to-the-document) needs `operator`, also for a `GET`. The token opens every
state, message and log, with the secrets in them, so it is for operators and not for guests. Keep it on your server and
let your pages ask that: a node sends no CORS headers, and everyone who opens a page can read a token in it. For buttons
that send a message or start, signal, cancel or retry one flow run, use the scopes `read,worker`; the others need
`operator`.

**2. Ask `GET /node` once, at the start.** Show a part only when `operations` has the `operationId` of its call, and a
list of runs or containers only when `projections` has `cicada.flow-runs` or `cicada.container-jobs`. `caller.scopes`
says what your token may do ([the fields](#ask-a-node-what-it-is)).

**3. Read the lists and the counts.**

| To show | Call |
| --- | --- |
| Flow runs, and how many per status | [`GET /flows`, `GET /flows/stats`](#list-and-count-runs) |
| Runs that will not go on by themselves | [`GET /flows?stuck=true`](actors.md#find-a-stuck-run-and-move-it-on) |
| Container jobs | [`GET /containers`](containers.md#see-container-jobs-over-http) |
| Actors, waiting messages and failures, counted per type | [`GET /stats`](#count-what-is-stored) |
| What waits for a free node | [`GET /messages?overdue=true`](#list-pending-messages) |
| Nodes and workers, and how full each is | [`GET /nodes`](../operations.md#node-table), [`GET /workers`](../operations.md#worker-list) |

A list that pages has `next`. Go on until `next` is `null`, not until a page is short or empty. `complete: false` on a
list of runs or containers says that the node still builds it, so some are missing.

**4. Follow what has hints, and poll the rest.** A hint says what to read again, and not what changed:

| To keep up to date | Follow | Read again anyway |
| --- | --- | --- |
| Flow runs | `GET /projections/cicada.flow-runs/changes` | Every 10 seconds for `stuck`, `failures` and `lastError`: a turn that fails changes no run, so it sends no hint |
| Container jobs | `GET /projections/cicada.container-jobs/changes` | Every minute |
| Actors | [`GET /changes?prefix=…`](#follow-changes-over-http) | Every minute |
| Open failures | There are no hints | Every 2 to 5 seconds, [as below](#poll-the-open-failures) |
| Counts, nodes and workers | There are no hints | Every 10 seconds |

Open the stream first and read after it. Each connection starts with a `resync`, which asks for a full read. No hint is
replayed, and [in rare cases one is missing](#follow-a-projection), so do not leave out the reads of the last column. A
browser's `EventSource` cannot send a token; read a stream with `fetch`, or with one of the clients.

**5. Show the log of a container** with
[`GET /containers/{type}/{key}/log/stream`](containers.md#read-the-log-of-a-job). It gives the lines so far and each new
one until the job ends, so it needs no polling. When no line comes, look at its first event, `source`: with `none` the
container was not made yet, or runs on a machine out of this node's reach.

**6. Show what an agent does** with [`GET /agent-runs/{type}/{key}/transcript`](agents.md#the-transcript-as-a-stream):
its events so far, and each new one until the run ends. Connect again with the last `id` as `Last-Event-ID`.

**7. Escape what you show.** Keys, errors, labels, lines of a log and events of an agent are text that others wrote. Put
them into a page as text and never as HTML. On a terminal, replace the control characters and the marks that turn the
direction of text, as `print` of the example does: a container can print a sequence that clears the screen or changes
what is shown.

### Poll the open failures

A failure is open until somebody [retries](../operations.md#retry-after-an-incident) or
[dismisses](../operations.md#dismiss-a-failure) it. A screen reads the newest page each time, and shows it in place of
the last one. This is cheap however much is stored:

```sh
curl 'http://localhost:8080/outcomes?status=failed&handled=false&order=desc&limit=20' -H "authorization: Bearer $TOKEN"
```

`openFailed` of `GET /stats` says how many there are in all.

A script that reports each failure once needs more care. **Do not list the oldest first and go on from the last
cursor.** A failure gets its `finishedAt` a moment before it is stored. One that is stored slowly can appear behind the
place that you have read already, and you would never see it. Read with an overlap:

1. List `status=failed&handled=false` without `since`, up to a `next` of `null`. Keep the largest `finishedAt` that you
   have seen, and the ids of the failures.
2. Every few seconds, list the same with `since` 60 seconds before that time, again up to a `next` of `null`.
3. Skip the ids that you have. Forget those that are older than the overlap.

The overlap is 60 seconds because on PostgreSQL a transaction may take nearly that long by default: the store gives its
work 30 seconds, and its commit 30 more. Both are the [`socket_timeout`](../reference/stores.md), so a host that sets a
longer one needs an overlap of twice that. With a `socket_timeout` of zero there is no limit, and no overlap is sure to be
long enough.

With `handled=false` you do not see a failure that somebody retried or dismissed between two polls. Leave it out when
you must report each one.

These are messages that failed. A flow run that failed and a container that exited with an error handled their messages
well, so they are not here: list them with `GET /flows?status=failed` and `GET /containers?status=failed`. For those of
today, add `endedSince` for the runs and `createdSince` for the containers. Do not swap the two: `GET /containers`
ignores `endedSince` and gives the jobs of every day.

## HTTP API

The [OpenAPI document](../openapi.json) contains the exact request and response schemas.
`GET /openapi.json` serves the live copy: the routes that this node has, those of [flow runs](#flow-runs-over-http),
of [container jobs](containers.md#see-container-jobs-over-http) and of [agent runs](agents.md#a-run-over-http) only when
the host added them. Generate a client from either. Payload/state schemas for each actor type come from
`GET /types/{name}`.

The document names each route's token scopes: the scheme `bearer` and, per operation, the lowest that suffice. Every
`GET` names `read`, a write `worker` or `operator`, and `GET /health` none. Where two are named, such as `read` and
`worker` for `GET /types`, one of them is enough, and `operator` always is. A client generated from it sends
`Authorization: Bearer <token>` where the operation's security asks for it; a server without a token check ignores the
header. The `401` and `403` answers are problems of type `urn:cicada:problem:unauthorized` and
`urn:cicada:problem:forbidden`. `Problem.type` lists the known types as examples, not as an enum: classify an unknown
one, which a later version may add, by its HTTP status. A host that mounts the routers in its own server applies its own
check, so the scopes there describe `serve`, not the host; `scopes()` of an
[`ApiRoutes`](#add-your-own-routes-to-the-document) gives the same split to a host that checks tokens itself. The scopes
are role names on a bearer scheme, not OAuth scopes, so a generator that only understands OAuth scopes may ignore them.
`/openapi.json` itself takes a `read` or a `worker` token under `serve` with tokens. Use `{type}/{key}` from the
canonical address, preserving its percent-encoded key.

| Task | Routes |
| --- | --- |
| Create, inspect, delete | `PUT`, `GET`, `DELETE /actors/{type}/{key}` |
| [Pause, resume or delete many](../operations.md#pause-resume-or-delete-many-actors) | `POST /actors/bulk-pause`, `bulk-resume`, `bulk-delete` |
| [Repair a state](../operations.md#repair-the-state-of-an-actor) | `PUT /actors/{type}/{key}/state` |
| List addresses or state, by prefix, [labels](#list-actors-with-their-state) or [pause](#list-the-paused-actors) | `GET /actors`, `GET /actors/states` |
| List direct children | `GET /actors/{type}/{key}/children` |
| Send | `POST /actors/{type}/{key}/messages` |
| Inspect/control mailbox | `GET /actors/{type}/{key}/mailbox`; `POST …/mailbox/pause`, `resume`, `purge` |
| Inspect/cancel running turn | `GET /actors/{type}/{key}/turn`; `POST …/turn/cancel` |
| List [messages](#list-pending-messages), [outcomes](#list-outcomes) or turns | `GET /messages`, `GET /outcomes`, `GET /turns` |
| Inspect message/cause chain | `GET /messages/{id}`, `GET /messages/{id}/caused` |
| Control a message | `POST /messages/{id}/cancel`, `retry`, `deliver-now` |
| Cancel, [retry](../operations.md#retry-after-an-incident) or [dismiss](../operations.md#dismiss-a-failure) many messages | `POST /messages/bulk-cancel`, `bulk-retry`, `bulk-dismiss` |
| [Ask a node what it is](#ask-a-node-what-it-is) | `GET /node` |
| Inspect nodes | `GET /nodes`, `GET /nodes/{node}` |
| [Count per type](#count-what-is-stored) | `GET /stats` |
| [Inspect workers](#say-what-the-worker-is) | `GET /workers`, `GET /workers/{worker}` |
| Inspect/register/remove types | `GET /types`; `GET`, `PUT`, `DELETE /types/{name}` |
| [Pause a type](../operations.md#pause-a-type) | `POST /types/{name}/pause`, `POST /types/{name}/resume` |
| Manage watches | `GET`, `PUT`, `DELETE /watches` |
| Follow state changes | `GET /changes` (SSE) |
| [Read projections](#read-projections-over-http) | `GET /projections`, `GET /projections/{name}`, `GET /projections/{name}/schema` |
| [Follow a projection](#follow-a-projection) | `GET /projections/{name}/changes` (SSE) |
| [Remove a projection](#remove-a-projection) (full router only) | `DELETE /projections/{name}` |
| [Flow runs](#flow-runs-over-http), when the host merges their routes | `PUT`, `GET /flows/{type}/{key}`; `POST …/signals`, `cancel`, `retry`; `GET /flows`, `/flows/stats`, `/flows/types`; `POST /flows/bulk-cancel`, `bulk-retry` |
| [Container jobs](containers.md#see-container-jobs-over-http), when the host merges their routes | `GET /containers`, `GET /containers/{type}/{key}`, `GET …/log`, `GET …/log/stream` (SSE), `GET …/files`, `GET …/files/content` |
| [An agent run](agents.md#a-run-over-http), when the host merges its routes | `GET /agent-runs/{type}/{key}/transcript` (SSE), `GET …/files`, `GET …/files/content`; `POST …/stop` |
| Execute remote turns | `POST /leases`, `/leases/renew`, `/leases/release`, `/leases/complete` |
| Readiness | `GET /health` |

A create body is `{"state":{}}` (state is required). Add `"pinnedTo":"host-a"` to pin a new actor;
absent or null means unpinned. Add `"labels":{"repo":"monorepo"}` to give it [labels](core.md#label-an-actor); absent,
null or `{}` mean none. `GET /actors/{type}/{key}` and `GET /actors/states` always write `labels` after `pinnedTo`, `{}`
for none. A send body is `{"type":"Run","payload":{}}`. Sends can also carry `id`, `delay` **or** `deliverAt`,
`correlationId`, `headers`, `retry` and `retention`. Creating an existing actor leaves it untouched (200); a new create
is 201. New sends return 202; duplicates return 200. A send to an actor that does not exist is `404
no-such-instance`, unless its type has a [first state](core.md#create-an-actor): then the send creates the actor.

This send is delivered after five minutes, and has four runs at most, with 1, 2 and 4 seconds between them:

```sh
curl -X POST http://localhost:8080/actors/job/a/messages -H 'content-type: application/json' -d '{
  "type": "Run", "payload": {}, "delay": "5m",
  "retry": { "maxAttempts": 4, "backoff": { "kind": "exponential", "initial": "1s", "max": "1m" } }
}'
```

Without `retry` the send follows the [policy of the actor's type](core.md#retry), which is one run unless the type says
otherwise. A message then has `"retry": null` wherever you read it, as `retry` is what the sender gave. `failures`,
`lastError` and `deliverAt` show how often it failed and when it runs again.

Write a duration, such as `delay`, `initial` or the `age` of a retention, in one of three forms:

| Form | Example |
| --- | --- |
| A whole number and one unit: `ms`, `s`, `m`, `h` or `d` | `"500ms"`, `"30s"`, `"7d"` |
| ISO-8601 | `"PT30S"`, `"PT1H30M"` |
| A whole number of milliseconds | `30000` |

Anything else, such as `-1`, `1.5` or `"1 week"`, is a `400` that names these forms. The node answers in ISO-8601. A
duration inside a payload or a state is kept as you sent it and follows the schema of its type: where that says
`string`, a number is a `422`.

### Count what is stored

`GET /stats` counts what is stored, in total and per type:

```sh
curl 'http://localhost:8080/stats?prefix=order' -H "authorization: Bearer $TOKEN"
```

```json
{
  "actors": 120, "paused": 1, "running": 4, "pending": 37, "due": 9,
  "oldestDue": "2026-01-07T09:09:12Z", "failed": 6, "openFailed": 2,
  "types": [
    {
      "type": "order", "actors": 120, "paused": 1, "running": 4, "pending": 37, "due": 9,
      "oldestDue": "2026-01-07T09:09:12Z", "failed": 3, "openFailed": 0
    },
    {
      "type": "order.v1", "actors": 0, "paused": 0, "running": 0, "pending": 0, "due": 0,
      "oldestDue": null, "failed": 3, "openFailed": 2
    }
  ]
}
```

| Field | What it counts |
| --- | --- |
| `actors`, `paused` | The actors, and those that are paused |
| `running` | The turns that run now |
| `pending` | The messages that wait, with the one being handled and the delayed ones |
| `due`, `oldestDue` | Those whose delivery time has come, also of paused actors, and the earliest such time. When both grow, work waits: [see which](#list-pending-messages) |
| `failed` | The failures that `GET /outcomes?status=failed` lists now. One leaves when its message's keep policy, by default the store's retention, ends |
| `openFailed` | Those that nobody [retried](../operations.md#retry-after-an-incident) or [dismissed](../operations.md#dismiss-a-failure): `GET /outcomes?status=failed&handled=false` |

`types` has every type with an actor, a waiting message or a failure under the prefix. A type that is no longer
registered is there too, as `order.v1` above, so its failures are not forgotten. Without `prefix` it counts everything.

The node reads every row under the prefix for it, so ask every ten seconds or less often. In Rust this is
`ActorClient::stats`, in TypeScript `cicada.stats`. Upgrade the servers before a client: an older server does not send
these counts, and both clients then fail instead of showing zeros.

### Ask a node what it is

`GET /node` tells a client which node answers, what it offers and what the client's own token may do. Ask it once when a
client starts. It reads no store, so it answers during a store outage too. A `read` or a `worker` token reaches it.

```sh
curl http://localhost:8080/node -H "authorization: Bearer $TOKEN"
```

```json
{
  "id": "web-1",
  "state": "STARTED",
  "cicadaVersion": "0.42.0",
  "appVersion": "shop 1.4",
  "label": null,
  "dev": false,
  "operations": ["bulkCancelMessages", "bulkDismissMessages", "bulkRetryMessages"],
  "projections": ["cicada.flow-runs"],
  "maxRequestBodyBytes": 1048576,
  "settings": {
    "store": "postgres",
    "concurrency": 16,
    "leaseTtl": "PT30S",
    "heartbeatInterval": "PT10S",
    "defaultMaxTurn": "PT15M",
    "maxLostClaims": 5,
    "outcomeRetention": "PT168H",
    "shutdownGracePeriod": "PT30S"
  },
  "caller": { "auth": "tokens", "scopes": ["read", "worker"], "name": "shop-backend" }
}
```

This `operations` is cut short. The real list holds the `operationId` of every operation in the node's
`/openapi.json`, also those that your token does not reach. Look in it before you show an optional part: `startFlowRun`
is there only when the host added the routes of [flow runs](#flow-runs-over-http), and `listContainers` only when it
added those of [container jobs](containers.md#see-container-jobs-over-http).

`appVersion` is the text of `App::version`, or `ApiConfig::app_version` in a server of your own, and null without one.
`dev` is true on the node of [`dev`](app.md#start-a-node-while-you-develop).

`caller.auth` says who let you in:

| `auth` | Meaning | `scopes` |
| --- | --- | --- |
| `tokens` | The node checked your [token](app.md#authentication) | Those of the token; `name` is its name, or null |
| `open` | The node runs without auth | `operator`: everyone may do everything |
| `host` | The program around the node has a login of its own | Empty, as the node does not know you |

A host with a login of its own can say more. Put a `CallerView` in the extensions of the request, in a layer around the
API:

```rust,no_run
use cicada::api::{CallerView, TokenScope};
use cicada::app::App;

let caller = CallerView { scopes: vec![TokenScope::Read], name: Some("jan".into()), ..CallerView::default() };
let app = App::new().host_auth().http(move |api, _| api.layer(axum::Extension(caller)));
# let _ = app;
```

This names one fixed caller; a real login puts in the caller of each request.

Behind a load balancer the next request may reach another node. To compare the nodes, read `GET /nodes`: every node
writes its `settings` there. The settings are absent for a node of an older version. In Rust call
`ActorClient::serving_node`, in TypeScript `cicada.node()`, and on the command line `cicada get node ID`.

### Flow runs over HTTP

A caller in any language starts a [flow](actors.md#flows) run, waits for its result, signals it, cancels it and retries
it, by the flow's type name and a key of its own. It needs to know nothing of how a flow keeps its state. A host adds
the routes with one line, and [the list of runs](#list-and-count-runs) with another. They come with the feature `actors` together with `app` or `axum`:

<!-- doctest
# struct Onboarding;
# impl cicada::actors::Flow for Onboarding {
#     const TYPE: &'static str = "flows.onboarding";
#     type Input = String;
#     type Output = String;
#     async fn run(&self, _step: &mut cicada::actors::Step, user: String) -> Result<String, cicada::HandlerError> {
#         Ok(user)
#     }
# }
@@10
-->
```rust,no_run
use cicada::actors::{FlowActor, FlowRuns};
use cicada::app::App;

fn main() -> std::process::ExitCode {
    App::new()
        .host(FlowActor::new(Onboarding))
        .project(FlowRuns) // keeps the list of runs
        .routes(cicada::actors::flow_routes)
        .run()
}
```

They serve every flow type that is registered, also one that only a worker hosts. Without `App`, merge
`cicada::actors::flow_routes(system)` into your router, behind your own authentication: the routes start work.

```sh
curl -X PUT http://localhost:8080/flows/flows.onboarding/user-42 -H 'content-type: application/json' \
  -d '{"input": {"email": "a@example.com"}}'
curl 'http://localhost:8080/flows/flows.onboarding/user-42?wait=30s'
```

```json
{"run": "flows.onboarding/user-42", "type": "flows.onboarding", "key": "user-42", "status": "done",
 "output": {"account": "a1"}, "failure": null, "waiting": null, "startedAt": "2026-01-05T09:00:00Z",
 "endedAt": "2026-01-05T09:00:02Z", "retries": 0, "labels": {}, "parent": null, "paused": false, "nextTurnAt": null,
 "turnRunning": false, "failures": 0, "lastError": null, "stuck": null}
```

| Route | Body | Answer |
| --- | --- | --- |
| `PUT /flows/{type}/{key}` | `{"input": …, "labels": {"tenant": "acme"}}`; without an `input` it is `null` | `201` started, `200` it existed: `run`, `created` |
| `GET /flows/{type}/{key}` | | `200` the run |
| `POST /flows/{type}/{key}/signals` | `{"name": "approval", "value": …}`, and an `id` of your own if you like | `202`; `200` for an `id` it had |
| `POST /flows/{type}/{key}/cancel` | | `202`; a run that has ended keeps its end |
| `POST /flows/{type}/{key}/retry` | | `202` with the new number of `retries` |

To find runs, [list and count them](#list-and-count-runs). To act on many at once, there are
[two bulk calls](#cancel-or-retry-many-runs).

- **A second start does not use its input.** `PUT` on a run that exists leaves it as it is, with the input of the first
  start, and answers `200` with `"created": false`. So a `PUT` without an answer is safe to repeat. To start again with
  another input, use another key.
- **The input is checked.** One that does not fit the flow's registered contract is a `422` of the type
  `invalid-state`, and nothing is created. `GET /types/{name}` has the schema, as `input` of the state.
- **The run.** `status` is `running`, `cancelling`, `done`, `cancelled` or `failed`. `output` is there only when the
  run is `done`. `waiting` is the id of the wait it is in, or the name of the signal it waits for. A failed run that
  cannot be retried has `notRetryable` with the reason.
- **What comes next.** `nextTurnAt` is when the next turn is due, and `turnRunning` says that one runs now. `failures`
  and `lastError` tell how often the step it is at failed; it is tried again. `paused` says that its mailbox is paused.
- **A stuck run.** `stuck` is there on a run that will not go on by itself: `reason`, `error`, `since` and the id of the
  `message` that ended. `POST …/retry` moves it on ([find a stuck run](actors.md#find-a-stuck-run-and-move-it-on)).
- **Labels** are given at the start and stay: at most 16, to [find the run by](#list-and-count-runs). A run that exists
  keeps its own.
- **Wait for the end.** `GET` with `?wait=30s` answers when the run has ended. When that time is over, or the node
  stops, it answers `200` with the run as it is: look at `status` and ask again. A wait is at most `60s`; a longer one is
  a `400`. Give your HTTP client a longer timeout than the wait.
- **Wait after a retry.** Give the `retries` of the answer: `?wait=30s&retries=1`. Without it a wait can return the
  failure from before the retry, as the run has not taken the retry yet.
- **Refusals.** A type that is not registered, or is no flow, is a `404` of the type `no-such-type`; a run that does not
  exist is a `404` of the type `no-such-instance`. A signal to a run that has ended is a `409` of the type
  `flow-run-conflict`, with the reason in `detail`. So is a retry of a run that is neither failed nor stuck, or that
  [cannot be retried](actors.md#retry-a-failed-run).
- **Tokens.** With `App::tokens` these routes take a [`worker` token](app.md#authentication), and the read a `read`
  token too. **Either token reads the input, the steps and their results** of a run whose key it knows. A `worker` token
  that is [limited to types](app.md#limit-a-worker-token-to-types) reaches the runs of the flows on its line, and reads
  the results of steps only of a flow that it hosts.
- **The body** of a request is at most 1 MiB, also when `--max-body` is higher.

`GET` with `include=steps` adds what the run did, in order:

```sh
curl 'http://localhost:8080/flows/order/o1?include=steps'
```

```json
{"id": "ship", "phase": "main", "kind": "request", "status": "open", "at": "2026-01-05T09:00:01Z", "until": null,
 "error": null, "to": "ship/o1", "message": "9b1c…", "waitsFor": []}
```

| Field of a step | Value |
| --- | --- |
| `id` | The id your code gives it; for a signal its name |
| `phase` | `main`, or `cleanup` after a cancel or a failure |
| `kind` | `step` (a call), `sleep`, `send`, `request`, `wait` (for the answers of requests) or `signal` |
| `status` | `done`, `failed`, `open` or `timedOut` |
| `at` | About when it ended; for one that is open, when it began |
| `until` | When a sleep ends, or the deadline of a wait |
| `to`, `message` | Where a message or a request went, and its id |
| `waitsFor` | The ids of the requests that a wait is for |

`include=results` gives the steps with the `result` of each, and `include=input` the input of the run; repeat `include`
for more than one. The step that runs now is not among them: it is listed once it ended.

The routes are in the node's [OpenAPI document](#http-api) when the host added them. In Rust, `ActorClient` has
`start_run`, `get_run`, `wait_run`, `signal_run`, `cancel_run` and `retry_run`, by address and JSON; `start_run_with`
takes labels, and `get_run_with` the parts to include. Code that has the
flow's type uses [its handle](actors.md#start-a-run-and-await-its-result). In TypeScript,
[`cicada.flow`](typescript.md#run-a-flow-from-a-client) starts, signals and awaits a run. On the command line there are
[`run` and `get run`](app.md#flow-runs-on-the-command-line).

### List and count runs

`GET /flows` lists the runs of every flow, the ones that started last first. The host adds the list beside the routes,
with `.project(cicada::actors::FlowRuns)` ([list the runs](actors.md#list-the-runs)); `cicada-server` has both. These are
the failed runs of one flow, and the counts of all:

```sh
curl 'http://localhost:8080/flows?type=flows.onboarding&status=failed&limit=20'
curl 'http://localhost:8080/flows/stats'
```

```json
{"items": [{"run": "flows.onboarding/user-42", "type": "flows.onboarding", "key": "user-42", "status": "failed",
            "failure": "no mail server", "waiting": null, "startedAt": "2026-01-05T09:00:00Z",
            "endedAt": "2026-01-05T09:00:02Z", "retries": 0, "labels": {}, "parent": null, "paused": false,
            "nextTurnAt": null, "turnRunning": false, "failures": 0, "lastError": null, "stuck": null}],
 "next": null, "complete": true}
{"total": {"running": 3, "cancelling": 0, "done": 120, "cancelled": 1, "failed": 1},
 "types": [{"type": "flows.onboarding", "counts": {"running": 3, "cancelling": 0, "done": 120, "cancelled": 1, "failed": 1}}],
 "complete": true}
```

| Parameter | Only runs | `/flows/stats` too |
| --- | --- | --- |
| `type` | of this flow; repeat it for more, a run of any of them | yes |
| `prefix` | whose address starts with it, such as `flows.onboarding/user-4` | yes |
| `label` | with this label, `name=value`; repeat it for more, all of which must match | yes |
| `startedSince`, `startedUntil` | that started at or after the first, and before the second | yes |
| `status` | of this status; repeat it for more, a run of any of them | |
| `parent` | that a turn of this actor created as children, `type/key` | |
| `endedSince`, `endedUntil` | that ended at or after the first, and before the second, whenever they started | |
| `stuck=true` | that [will not go on by themselves](actors.md#find-a-stuck-run-and-move-it-on); not with `endedSince` or `endedUntil` | |

`order=asc` gives the oldest first. `limit` is 1 to 1000, 100 by default.

- **The next page.** Pass `next` back as `cursor`, with the same filters and order, until it is `null`. With
  `endedSince`, `endedUntil` or `stuck` a page can be short, or empty, while there is a next one.
- **`complete: false`** says that the node still builds the list, after its first start or an upgrade, so runs are
  missing and counts are too low. A list that is complete can be a moment behind the runs.
- **A run in the list has no `output`,** no input and no steps. Read the run itself for them.
- **When to read again.** `GET /projections/cicada.flow-runs/changes` [sends a hint](#follow-a-projection) for each run
  that changed. A turn that fails changes no run, so read again from time to time to see `stuck` and `failures`.
- **Start times** count in whole milliseconds.
- **Refusals.** A node without the list answers `404 no-such-projection`, with the line to add. A cursor from before an
  upgrade is `409 projection-version-changed`: read again from the first page. `409 projection-version-removed` comes
  from a node of an older release whose list a newer one replaced: ask a newer node, or upgrade this one.
- **Tokens.** Both take a `read` token.

`GET /flows/types` gives every registered flow with the JSON Schema of its `input`: what a form to start a run needs. It
works without the list, and takes a `read` or a `worker` token.

In Rust, `ActorClient::list_runs` takes the same filters:

<!-- doctest
# async fn example(actors: cicada::client::ActorClient) -> cicada::client::ClientResult<()> {
@@7
# Ok(()) }
-->
```rust,no_run
use cicada::api::flows::FlowRunStatus;
use cicada::client::FlowRunsQuery;

let failed = FlowRunsQuery::new().flow_type("flows.onboarding").status(FlowRunStatus::Failed);
for run in actors.list_runs(&failed).await?.items {
    println!("{}: {}", run.key, run.failure.unwrap_or_default());
}
```

In TypeScript there is [`cicada.flows`](typescript.md#list-and-count-the-runs), and on the command line
[`get runs`](app.md#flow-runs-on-the-command-line).

### Cancel or retry many runs

`POST /flows/bulk-retry` runs failed runs again, and `POST /flows/bulk-cancel` asks runs to stop. Both need an
`operator` token. This retries the runs of one flow that failed between nine o'clock and half past eleven:

```sh
curl -X POST http://localhost:8080/flows/bulk-retry -H 'Content-Type: application/json' \
  -d '{"prefix": "flows.onboarding/", "endedSince": "2026-01-07T09:00:00Z", "endedUntil": "2026-01-07T11:30:00Z"}'
```

```json
{"affected": 200, "more": false, "complete": true}
```

A body has `runs`, or a filter:

| Field | Which runs |
| --- | --- |
| `runs` | These addresses, `type/key`, at most 1000; not with any other field |
| `prefix` | Whose address starts with it; `""` is every run |
| `labels` | With all of these labels, such as `{"tenant": "acme"}` |
| `endedSince`, `endedUntil` | That failed at or after the first, and before the second; `bulk-retry` only |
| `stuck` | `true`: the [stuck](actors.md#find-a-stuck-run-and-move-it-on) ones, which `bulk-retry` moves on. It goes with `prefix` or `labels` |

- **`GET /flows` with the same filter shows them first**: add `status=failed` for a retry, `status=running` for a
  cancel, or `stuck=true`.
- **Call again while `more` is true.** One call acts on at most 1000 runs. After 5 seconds it stops at the next run
  that it could ask, so that you get an answer. Runs that it skips do not stop it, so a call that finds few can take
  longer. `more` is false when no other run could be acted on.
- **Give `endedUntil` when you repeat a retry**, such as the time at which you looked. A run that fails again is a
  failed run again. `endedUntil` leaves it out, so the calls reach the older runs and end. Without it they may never end
  while the cause is not mended. Stuck runs, and `runs`, take no such time: mend the cause first.
- **A cancel that failed** left the run as it was, such as when the code no longer reads its saved input. A filter then
  skips the run and goes on to the younger ones, so the calls end. Mend the code, then
  [retry the failed messages](../operations.md#retry-after-an-incident), or name the run in `runs`, which always asks it
  again. A filter does so too once the run has taken another turn.
- **`complete: false`** says that the node still builds the list, so the filter missed runs. Call again once
  `GET /flows` says `complete: true`. With `runs` it is always true.
- **What does not fit is skipped**, and is not in `affected`: a retry skips a run that cannot be retried, a cancel one
  that has ended or is being cancelled, and `runs` may name runs that are gone.
- **A repeat is safe.** A run that was asked already gets no second message. It gets one when the first message was
  cancelled or purged, or when a retry failed before `endedUntil`.
- **Refusals.** `{}`, `stuck` alone, both forms together and an unknown field are a `400`. A filter on a node without
  the list is a `404 no-such-projection`; `runs` needs no list.

In Rust, `ActorClient::bulk_retry_runs` and `bulk_cancel_runs` take the same body:

<!-- doctest
# async fn example(actors: cicada::client::ActorClient, incident: cicada::time::Timestamp, looked_at: cicada::time::Timestamp) -> cicada::client::ClientResult<()> {
@@5
# Ok(()) }
-->
```rust,no_run
use cicada::api::flows::BulkRetryFlowRunsRequest;

let mut failed = BulkRetryFlowRunsRequest::prefix("flows.onboarding/");
(failed.ended_since, failed.ended_until) = (Some(incident), Some(looked_at));
while actors.bulk_retry_runs(&failed).await?.more {}
```

In TypeScript there are [`cicada.flows.retry` and `.cancel`](typescript.md#retry-or-cancel-many-runs), and on the
command line [`retry runs` and `cancel runs`](../operations.md#retry-or-cancel-many-flow-runs).

### Add your own routes to the document

`App::routes` takes a plain axum `Router`: its routes work, are in no document, and need an `operator` token, also for a
`GET`. To describe them, return an `ApiRoutes`, of the feature `axum`: the router with an OpenAPI document of its paths
and schemas.

```rust,no_run
use axum::Router;
use axum::routing::get;
use cicada::app::App;
use cicada::axum::ApiRoutes;
use serde_json::json;

fn main() -> std::process::ExitCode {
    App::new()
        .routes(|_system| {
            let router = Router::new().route("/reports/latest", get(|| async { "\"all good\"" }));
            let document = json!({
                "paths": {"/reports/latest": {"get": {
                    "operationId": "getLatestReport",
                    "security": [{"bearer": ["read"]}],
                    "responses": {"200": {"description": "The report.", "content": {"application/json": {
                        "schema": {"$ref": "#/components/schemas/Report"},
                    }}}},
                }}},
                "components": {"schemas": {"Report": {"type": "string"}}},
            });
            ApiRoutes::new(router, document)
        })
        .run()
}
```

- **`security` is the token that the route needs**, and the token check reads it there: `[{"bearer": ["read"]}]` for one
  that only reads, `[{"bearer": ["worker"]}]`, `[{"bearer": ["operator"]}]`, or `[]` for a route that everyone may call
  without a token. `[{"bearer": ["read"]}, {"bearer": ["worker"]}]` takes either. Without `security` it is `operator`.
  A `worker` token that is [limited to types](app.md#limit-a-worker-token-to-types) reaches none of your own routes
  that need a token.
- **Describe every route of that router.** The check finds a route by its method and the end of its path, so a route that
  you left out and that ends as a described one, such as `/tenants/reports/latest`, would get the scope of that one.
- **Give each `ApiRoutes` a call of its own**: `.routes(|_| my_router()).routes(cicada::actors::flow_routes)`. Merged or
  nested into a plain `Router` it loses its description: the routes still work, but need an `operator` token and are in
  no document.
- **For a prefix use `nest` of `ApiRoutes`**: `.routes(|system| flow_routes(system).nest("/v1"))` serves
  `/v1/flows/{type}/{key}` with its scope and its description. The command line and the clients look for the flow routes
  next to those of the API, so they do not find them there.
- **A schema name has one meaning in a node.** Two documents that give one name to different schemas fail the start, and
  the error has the name. Give your schemas names of your own, as `ActorView` and others are taken. For errors use
  `cicada::api::Problem` with its name `Problem`: its schema fits, and your problem types are added to the node's.

Without `App`, `actor_api_documenting(system, config, &others)` gives the API with the merged document. It does not merge
the routes themselves:

```rust,no_run
use axum::Router;
use cicada::ActorSystem;
use cicada::axum::{ApiConfig, DocumentClash, actor_api_documenting};

fn api(system: ActorSystem) -> Result<Router, DocumentClash> {
    let flows = [cicada::actors::flow_routes(system.clone())];
    let api = actor_api_documenting(system, ApiConfig::default(), &flows)?;
    Ok(flows.into_iter().fold(Router::from(api), |app, routes| app.merge(routes))) // .layer(your_auth_layer)
}
```

### List outcomes

`GET /outcomes` lists the messages that ended, the oldest first. Add `order=desc` for the newest first. These are the
last ten that ended for the actor `counter/a`, one page:

```sh
curl 'http://localhost:8080/outcomes?address=counter/a&order=desc&limit=10'
```

- **`address`** is one actor.
- **`prefix`** is every actor whose address starts with it: `counter/` is one type, and `counter/a` also matches
  `counter/ab`. With `address` and `prefix` together the answer is a `400`.
- **`status`** is `done`, `failed`, `cancelled` or `purged`.
- **`since`** and **`until`** are instants. `until` itself is not included.
- **`handled=false`** leaves out what was retried or dismissed; `handled=true` gives only that. The failures that still
  need work are `status=failed&handled=false`.
- **`correlationId`** is the id of one request, compared exactly. It finds everything that ran for it.
- **`messageType`** is the type of the message.
- **`errorContains`** is a text in the error. Upper and lower case count, and no character is special.
- **`node`** is the id of the node or worker that ran the message. A failure of the
  [claim limit](core.md#claim-limit) names none.

```sh
curl 'http://localhost:8080/outcomes?status=failed&handled=false&errorContains=connection%20refused&order=desc'
```

**Read until `next` is null, and not until a page is empty.** The store has no index for `messageType`, `errorContains`
and `node`, nor for `handled` without `status=failed&handled=false`. With these a page looks at no more than 10,000
messages. So it can hold fewer items than `limit`, or none, while there are more. Add `status`, `address`,
`correlationId` or a time to get there in fewer pages.

Each outcome tells what happened to it: `node` and `startedAt`, the turn that ended it, so it took `finishedAt` minus
`startedAt`. A message that no turn ended has neither: a cancelled or purged one, and one that failed at the
[claim limit](core.md#claim-limit), as the node that found the limit did not run it. `retriedBy` is the id of the latest
copy that a retry sent, and `dismissedAt` the time at which somebody
[dismissed](../operations.md#dismiss-a-failure) the failure. `GET /messages/{id}` shows the same.

**What you list you can retry or dismiss.** `POST /messages/bulk-retry` and `POST /messages/bulk-dismiss` take `address`,
`prefix`, `messageType`, `errorContains`, `since` and `until` in their body, with the same meaning, and act on the open
failures that match, at most 1000 per call. In place of filters they take `ids`. In Rust:

```rust,no_run
use cicada::api::BulkFailuresRequest;
use cicada::client::ActorClient;

# async fn example(actors: ActorClient) -> Result<(), Box<dyn std::error::Error>> {
let gone = BulkFailuresRequest {
    message_type: Some("SendMail".into()),
    error_contains: Some("no such mailbox".into()),
    ..BulkFailuresRequest::prefix("customer/")
};
println!("{} dismissed", actors.bulk_dismiss(&gone).await?.affected);
println!("{} sent again", actors.bulk_retry(&BulkFailuresRequest::prefix("customer/")).await?.affected);
# Ok(())
# }
```

`next` in the answer is the `cursor` of the page after it. Send the same `order` and filters with it: a cursor is only a
place in the list, so without `order=desc` the next page goes back to newer outcomes.

In Rust, `outcomes` of `ActorClient` and of `ActorSystem` takes an `OutcomesQuery`:

<!-- doctest
# async fn example(client: cicada::client::ActorClient) -> Result<(), Box<dyn std::error::Error>> {
@@10
# let _ = ten_before;
@@1
# Ok(()) }
-->
```rust,no_run
use cicada::{ActorAddress, OutcomesQuery};

let counter = ActorAddress::parse("counter/a")?;
let last_ten = OutcomesQuery::new().address(&counter).newest_first().limit(10);
let page = client.outcomes(&last_ten).await?;
for outcome in &page.items {
    println!("{} {:?}", outcome.id, outcome.status);
}
if let Some(next) = page.next {
    let ten_before = client.outcomes(&last_ten.after(next)).await?;
}
```

The other filters are methods of the same query:

<!-- doctest
# async fn example(client: cicada::client::ActorClient) -> Result<(), Box<dyn std::error::Error>> {
@@12
# Ok(()) }
-->
```rust,no_run
use cicada::OutcomesQuery;
use cicada::store::OutcomeStatus;

let mut open = OutcomesQuery::new().status(OutcomeStatus::Failed).handled(false).error_contains("connection refused");
loop {
    let page = client.outcomes(&open).await?;
    for failure in &page.items {
        println!("{} on {:?}", failure.id, failure.node);
    }
    let Some(next) = page.next else { break };
    open = open.after(next);
}
```

### List pending messages

`GET /messages` lists the messages that wait or run, actor by actor. It takes `prefix`, `messageType` and
`correlationId` as the outcomes do. `messageType` has no index here either, and nor has `correlationId` together with
`overdue`, so read until `next` is null.

**`overdue=true` shows what waits for capacity**: the next message of each actor, when it is due while no turn runs and
the actor is not paused. The one that waits longest comes first. The messages behind it are left out, as they wait for
it anyway. When this list does not get empty, there are too few nodes, none that hosts the type, or [the type is
paused](../operations.md#pause-a-type).

```sh
curl 'http://localhost:8080/messages?overdue=true&limit=10'
```

A cursor belongs to one of the two orders. With and without `overdue` you need another one; the wrong one is a `400`.

In Rust, `list_pending` of `ActorClient` and `ActorSystem` takes a prefix or a `MessageFilter`:

<!-- doctest
# async fn example(client: cicada::client::ActorClient) -> Result<(), Box<dyn std::error::Error>> {
@@6
# Ok(()) }
-->
```rust,no_run
use cicada::MessageFilter;

let waiting = client.list_pending(MessageFilter::prefix("order/").overdue(), None, Some(10)).await?;
for message in &waiting.items {
    println!("{} waits since {}", message.to, message.deliver_at);
}
```

### Errors and limits

Errors are RFC 9457 `application/problem+json`, with `type: urn:cicada:problem:<slug>`.

| Status | Meaning |
| --- | --- |
| 400 | Invalid envelope, query, path, order or cursor; unknown request keys; invalid policy; NUL or excessive depth |
| 404 | No such actor, message, type, node or running turn |
| 409 | An id belongs to another target/type, a flow run whose status does not allow the call, a contract the [version rule](#register-a-type-over-http) refuses, a state to replace while a turn runs or at another version, an agent run to stop that has no container yet, or operation cannot apply now |
| 413 | Body exceeds the configured byte limit |
| 422 | Schema/decoder refused the payload, state, address or contract |
| 503 | Store or output store unavailable; operations may be retried according to their idempotency rules |
| 500 | Unexpected server failure, including unreadable stored data |
| 401/403 | `urn:cicada:problem:unauthorized` (401) and `urn:cicada:problem:forbidden` (403) from the token check of `serve` ([`App::tokens`](app.md#authentication)); a node without auth answers the 403 to a request that may come from a [web page](app.md#web-pages-and-a-node-without-auth), and the detail names the header; a host's own layer may answer without these types. A token that is [limited to types](app.md#limit-a-worker-token-to-types) gets the 403 beyond them |

Ids and message type names are at most 200 characters; messages have at most 64 headers.
`pinnedTo` must be a non-blank string of at most 200 characters with no NUL, or null; invalid pins are `400`.
A label name matches `[a-z][a-z0-9._-]*`, at most 100 characters; a value has 1 to 100 characters and no control
character; an actor or a filter has at most 16. Labels beyond these bounds are `400`, on a create and in a `label`
filter, as is a filter `label` without `=` or with a name given twice.
Payload/state depth is at most 64; registered schemas at most 120. HTTP views can be up to 69 levels deep, so configure
client JSON parsers for at least 128. Older stored data can exceed this.

Times are ISO-8601 UTC; durations in answers are ISO-8601 strings such as `PT5S`. Listings use keyset cursors (`next`)
and a 1–1000 `limit` (default 100). Keep the filter while paging. Pages do not share a snapshot; a rescheduled message
can appear twice in a mailbox traversal, so deduplicate by id. Bulk calls affect at most 1000 messages and report
`more`. A bulk retry with a filter also stops after 5 seconds; call again while `more` is true.

Cancelling a pending message is distinct from cancelling a running turn. Running cancellation takes up to a heartbeat,
only wins before the handler ends, and produces no effects. A retry of a failed/cancelled message is a **new id**;
it can repeat external work. To an actor that is gone it does what [a send](core.md#create-an-actor) does. A bulk retry
with a filter skips a message that was [already retried](../operations.md#retry-after-an-incident) or dismissed. A purge leaves the
running message; a delete removes the entire actor tree. See [operations](../operations.md#on-call) before using
destructive controls.

### Register a type over HTTP

`PUT /types/{name}` accepts `{state, messages}` schemas and optional `version` and `baseVersion`
(absent: 1 and 0; 0 or more than 2147483647 is `400`). The optional `createOnSend` is the state in which a message to an
absent actor [creates it](core.md#create-an-actor), such as `{"total":0}`; absent or null, messages create none. It must
match the schema `state`, or the answer is `422 invalid-contract`. The server computes the hash, with `createOnSend` in
it:

| The body has | Answer |
| --- | --- |
| A new name, or the registered hash | `200` with the first stored descriptions |
| Another hash, a higher version or base version and neither lower | `200` with the new type: it replaces the registration ([change a type](core.md#change-a-type)) |
| Any other hash | `409 contract-conflict`, whose detail starts with the rule and names both hashes; nothing is replaced |

On a [`dev`](app.md#start-a-node-while-you-develop) node the last row is a `200` too: the new contract replaces the
registered one, with a warning in the node's log. Only a type that the node hosts itself, with another contract, is
still a `409`. `GET /types` of such a node has `"replacesContracts": true` beside `items`; any other node leaves the
field out.

`GET /types` and `GET /types/{name}` always write `version` and `baseVersion`; a view of an older server reads as 1
and 0. `paused` says whether [the whole type is paused](../operations.md#pause-a-type), which a new contract does not
change. They write `createOnSend` only for a type that has it. An older server refuses a body with that field.
`ActorClient::register_type` sends the versions only when they are not 1 and 0, so a contract at the defaults still
registers on an older server that does not know them. That server refuses a body with them: upgrade servers before
clients that send a raised version. Use the contract generated by `contract_of::<A>()`, rather than a second handwritten
definition.

Registration runs no handler. Creates and sends wait until a host of the type starts. Schema structure/depth is checked,
but schemas are not compiled at registration. This is a trusted write, available only on the full router.

### Run a worker over HTTP

The easiest path is [App’s `worker --server`](app.md#a-worker-over-http). A worker in another language keeps the
[rules for a worker](../worker-rules.md) and can [test them with the referee](../how-to/test-a-worker.md).
For an embedded worker, `ActorClient` implements `TurnSource`; the complete tested implementation is
[remote_worker.rs](../../examples/src/remote_worker.rs).

<!-- doctest
# use cicada_examples::singleton::TempFiles;
# async fn example<F: TempFiles>(files: F) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
@@5
# Ok(()) }
-->
```rust,no_run
use cicada_examples::remote_worker::start_cleanup_worker;

let worker = start_cleanup_worker("https://actors.internal", "token", files).await?;
tokio::signal::ctrl_c().await?;
worker.stop().await;
```

Set a stable, unique `WorkerConfig::worker_id` for pinned work. Leases use that id, never the server's: a worker
runs actors pinned to it and unpinned actors of its types. `Turn::node_id()` returns the worker's id. Returned creates
in a `/leases/complete` report accept optional `pinnedTo` and `labels`, with the same bounds and
absent/null rules as HTTP creates; a child create gets the leased actor's labels at the commit.

The [retry policy of a type](core.md#retry) goes with the failure, as the server may not know the type. This `failed`
report asks for a second run after five seconds, unless the message has a policy of its own:

```json
{ "kind": "failed", "cause": "handler", "retryable": true, "reason": "no answer from the mail server",
  "defaultRetry": { "maxAttempts": 2, "backoff": { "kind": "fixed", "delay": "PT5S" } } }
```

A `Worker` does this by itself. In a worker of your own, leave `defaultRetry` out for a type without a policy.

A worker leaves a row in `GET /workers` (`ActorClient::workers()`, [`cicada get workers`](../operations.md#worker-list))
from its first lease request on, also when it finds no work, so an operator can tell a worker that is down from one that
polls and finds nothing. Each row has the types of its latest request, `firstSeen`, `lastSeen`, `runningTurns` and a
status: `alive` under 30 s since `lastSeen` or while it holds a lease, `suspect` under 2 min, else `dead`. A server writes a worker's row at most once
per 10 s, so `lastSeen` lags by up to 10 s. The list is for display only: it grants nothing, and nothing reads it to
decide who runs what. A worker never deregisters; rows last seen more than a day ago go.

- A worker whose `poll_interval` is over about 20 s reads `suspect` while healthy: the 10 s throttle plus its poll gap
  reach 30 s.
- A dead worker reads `alive` until its leases expire.
- A worker id equal to a node id merges their running turns in both views, and `apply_to_worker` defaults the worker id
  to the host's `node_id`: give workers their own ids.
- A random worker id leaves a dead row for up to a day after each restart; a stable `worker_id` avoids that.
- An older server answers `404`, which `ActorClient::workers()` returns as an error.

Upgrade all servers before a client or a worker sends a new request field, such as `about`, `pinnedTo`, `labels` or
`defaultRetry`: an older server refuses a body or a report with a field it does not know.

When constructing your own HTTP client, disable redirects and transport retry layers. Each lease call must issue
one request; the worker controls completion retries with the same report. `turn_timeout` bounds all four calls through
the response body (10 s default), subject to any shorter client timeout.

| Response | Turn-source classification |
| --- | --- |
| 400, 413, 422 | Invalid |
| 408, 429, 502, 503, 504, transport/timeout | Unavailable; a mutation may have applied |
| Other error status, malformed complete body, unknown result | Fatal |

Lost leases, contract mismatches and rejected commits are **200 tagged results**, not HTTP error statuses. A worker
whose type a [newer version](core.md#change-a-type) replaced gets `contractMismatch` and leases nothing until it
restarts with the new code.
A completion whose answer was lost may have applied; `leaseLost` after a repeat does not settle it.
After `rejected`, submit only the returned failure. Never rerun a finished handler or release its lease. A turn whose
effects go beyond the types of a [limited token](app.md#limit-a-worker-token-to-types) is `rejected` too.

Protect the type-registration and all lease routes with authentication; a `worker` token of
`serve` with [`App::tokens`](app.md#authentication) covers exactly the routes a worker needs. It covers every type,
unless you [limit it](app.md#limit-a-worker-token-to-types). Epochs are fencing tokens, not secrets.
Workers need type reads as well as writes. No sticky session is required, but every selected server must support the
protocol. Size proxy/server body limits for a whole completion report, not one outgoing message:
repeated 413 responses can exhaust the [claim limit](core.md#claim-limit). `serve` takes `--max-body`
([settings](app.md#settings)), and `actor_api_with` its `ApiConfig`.

#### Say what the worker is

`GET /workers/{worker}` (`ActorClient::worker(&id)`) is one worker of that list with its running turns in `turns`, each
with its actor, its message and when it started. `404 no-such-worker` means that no worker with that id asked for work
in the last day.

`about` says what the worker is. It comes from the lease request and is optional there, as is each of its fields:

```json
{ "owner": "vm-1", "types": { "reports": "sha256:…" }, "limit": 4,
  "about": { "label": "scans", "hostname": "vm-1.internal", "runtime": "node 26.15.1",
             "clientVersion": "0.42.0", "appVersion": "2.1", "concurrency": 4 } }
```

| Field | What |
| --- | --- |
| `label` | A text of your choice, at most 200 characters |
| `hostname` | The machine or the container, at most 255 characters |
| `runtime` | What runs the worker, with its version, at most 100 characters |
| `clientVersion` | The version of the Cicada package that it uses, at most 100 characters |
| `appVersion` | The version of your application, at most 100 characters |
| `concurrency` | The most turns it runs at once, at least 1. Compare it with `runningTurns` |

The Rust `Worker` fills it in. Set `WorkerConfig::label` and `WorkerConfig::app_version` for the two that it cannot know.
A worker that sends no `about` runs the same, and its `about` is `null`. An unknown field or a value out of bounds
answers `400`. The list only displays it: nothing checks that it is true, and nothing decides by it.

A worker that starts again within 10 seconds under the same id shows its earlier `about` until a later request for work.

### The actor API over HTTP

`ActorClient` implements [`ActorCalls`](core.md#the-actor-api-of-start-up-code), so a function that takes a
`&dyn ActorCalls` runs with a client as with a node: `Permits::ensure`, `FlowRun::start`, or one of yours.
`cicada::client::HttpActorApi` ([ADR 0088](../adr/0088-start-hooks-in-workers-over-http.md)) is the
[actor API](core.md#the-actor-api-of-start-up-code) of a worker over HTTP, which App gives its hooks and tasks.
`HttpActorApi::new(client, &worker)` takes the worker's id and hosted types:

<!-- doctest
# use std::sync::Arc;
# async fn example(worker: &cicada::runtime::Worker) -> Result<(), Box<dyn std::error::Error>> {
@@8
# Ok(()) }
-->
```rust,no_run
use cicada::ActorApi;
use cicada::client::{ActorClient, HttpActorApi};

// No redirects: a redirect can send a POST again.
let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build()?;
let client = ActorClient::with_client("https://actors.internal", http);
let api: Arc<dyn ActorApi> = Arc::new(HttpActorApi::new(client, worker));
assert!(api.store_node().is_none());
```

`create_actor_with` is `PUT /actors/{address}` (`201` is `true`, `200` is `false`), `send_message` is
`POST /actors/{address}/messages` (`200` is a duplicate), and `watch` is `PUT /watches`, also for every type; the
watcher must exist and take `Failed` and `Stopped`. `read_state` is `GET /actors/{address}` and `delete_actor` is
`DELETE /actors/{address}` (`204` is `true`). A `worker` token alone reaches neither: they are `Fatal` with the `403`.
The read needs the scope `read`, the delete `operator`.
`node_id()` and `hosted_types()` are the worker's, without a request. Only a send is retried, with the same id, on
transport errors and `503` (`send_attempts`, 3 by default). Errors follow the response's status, never a problem body's,
and each detail names the call:

| Response | `ActorApiError` |
| --- | --- |
| 400, 409, 413, 422, a request the client cannot build | `Invalid` |
| 404 with `urn:cicada:problem:no-such-type` / `no-such-instance` | `NoSuchType` / `NoSuchInstance`; for an actor that does not exist, a read is `None` and a delete `false` |
| Any other 404, such as a wrong base URL | `Fatal` |
| 408, 429, 502, 503, 504, transport failure or timeout | `Unavailable` |
| 401, 403, 500, any other status, a success whose body does not decode | `Fatal` |

A `409` is `Invalid` here and `Fatal` in the turn source. Use a client without redirects: with a following client a
redirect resends a POST and is not `Fatal`, and too many redirects come out as `Unavailable`. The portable fixtures
classify these statuses under `actorApi` in `status.json`.

For a worker implementation in another language, test against the portable fixtures. Download the archive matching your
server version; for 0.42.1:

```sh
curl -fL https://github.com/helico-tech/cicada.rs/releases/download/v0.42.1/cicada-fixtures-v0.42.1.tar.gz | tar -xz
```

`cicada-fixtures/SOURCE.json` identifies the repository, tag, commit and version. The six files declare `format: 1`:

| File | Check |
| --- | --- |
| [canonical.json](../../fixtures/canonical.json) | Canonical text and hashes, including parser refusals and the tested dependency baseline, and child keys (`childKeys`, [ADR 0099](../adr/0099-a-child-key-from-a-parent-and-a-name.md)) |
| [contracts.json](../../fixtures/contracts.json) | Contract hashes after removing schema descriptions; also contracts with a version and a base version, which are part of the hash only when they are not 1 and 0 |
| [flows.json](../../fixtures/flows.json) | The rules of the flow engine, for a second engine: one turn of a flow in each case ([how to run them](../flow-cases.md)) |
| [leases.json](../../fixtures/leases.json) | Bodies for the four lease operations: valid, accepted-and-normalized, and refused at decode or conversion |
| [status.json](../../fixtures/status.json) | Success statuses, error classification and type-registration exceptions |
| [worker.json](../../fixtures/worker.json) | The rules W1–W12 of a worker over HTTP (ADR 0089) and the conformance app: the contract and hash of `conformance.probe`, what each message does, and the start-up steps |

To run the [referee](../how-to/test-a-worker.md) against a worker, implement `conformance.probe` as `app` in
`worker.json` describes, register the text of `app.contract` as it is and lease with `app.hash`, and optionally run
`app.start` as start-up code; `cicada-conformance-app` is a reference worker that passes every rule.

JSON inputs and bodies are strings inside the files, except in `flows.json`. Parse those strings with a parser that
distinguishes integers from floats. Match canonical text and hashes byte for byte using the [canonical
rules](../architecture.md#http-contract). Compare lease bodies by meaning: Rust's member order and numeric spelling are
examples. Successful decoding does not establish that a server admits a lease or applies a report's effects.

The registration exceptions include `422 invalid-contract` and `409 contract-conflict` with one `GET /types/{name}`;
a `404 no-such-type` on that follow-up is Unavailable. Case names are stable; format 1 can gain cases, while changed
field meanings need a new format. Finite fixtures do not prove compatibility for every number or dependency graph.

### List actors with their state

`ActorClient::list_actors_with_state` / `GET /actors/states` returns full actor snapshots in one store read per page.
Use this for dashboards instead of listing addresses then fetching each actor. Keep pages small for large states;
one unreadable row fails the page. Each row, like `GET /actors/{type}/{key}`, includes `pinnedTo` (`null` when
unpinned) and `lastTurnAt` (`null` before the first turn): the store time of the commit of the actor's
latest turn, also of one a worker completed through `POST /leases/complete`. A turn given back through
`POST /leases/release` leaves it. Dashboards read it here instead of reading outcomes per actor. New clients read an
older server's missing fields as `None`; for `lastTurnAt` that looks the same as no turn yet.
See [the core guide](core.md#list-actors-with-their-state) for paging and for what sets the last turn.

Each row also has `labels`, and both listings filter by them ([list actors by labels](core.md#list-actors-by-labels)):

```text
GET /actors?prefix=runs.run/&label=repo=monorepo&label=finding=fafe3eb5
```

This lists the actors under the prefix with every label. Each `label` is `name=value`, split at the first `=` and
percent-encoded as any query value, so `label=expr=a%3Db` means `expr` = `a=b`. A server that applied the filter
answers with the header `Cicada-Label-Filter: applied`. In Rust,
`client.list_actors(ActorFilter::new().label("repo", "monorepo"), None, None)` sends the labels and fails with
`ClientError::Body` ("the server ignored the label filter") when the answer lacks that header.

**Upgrade every server before a client filters by labels.** An older server ignores `label` and lists every
actor under the prefix, and so may an old node behind a load balancer during a rolling deploy. `ActorClient` refuses
such an answer, but a hand-written HTTP caller checks the header itself before it acts on the list, for example by
deleting what it lists.

### List the paused actors

A paused actor takes messages and runs none until somebody resumes it. `paused=true` finds the actors that were paused
by themselves, not those of [a paused type](../operations.md#pause-a-type), which `GET /types` shows. It works on both
listings and together with a prefix and labels; `paused=false` lists the others:

```text
GET /actors?prefix=order/&paused=true
```

```json
{"items": ["order/1042"], "next": null}
```

In Rust, `client.list_actors(ActorFilter::prefix("order/").paused(true), None, None)`. The server reads the paused
actors from an index of their own, so this is fast on a large store too.

An older server ignores `paused` and lists every actor. One that applied it answers with the header
`Cicada-Paused-Filter: applied`. `ActorClient` and the TypeScript client fail without it; check it yourself in a client
of your own. Upgrade every server first.

### Follow changes over HTTP

Subscribe to `GET /changes?prefix=…`, then reload the prefix on `resync` and reread each address on `changed`:

```text
event: resync
data: {}

event: changed
data: {"address":"orders/a"}
```

The first event is `resync`. Reconnect with a new full read; there are no event ids, history or replay.
A keep-alive comment after 15 s of silence is not a readiness signal. Subscribe before listing, process queued hints
after the read, and replace your view on every resync. The [core guide](core.md#follow-changes) explains coverage.

Disable proxy buffering/compression for this route and allow timeouts longer than 15 s. Browser `EventSource` cannot set
an Authorization header: use the host’s session cookies and appropriate credentialed CORS. From Rust, read it with
[`ActorClient::changes`](#the-client). A node stop leaves streams open; store close ends them. A request after store
close is the special case of an empty 200 response.

### Read projections over HTTP

A screen reads the rows of a [projection](core.md#projections-lists-for-a-screen) over HTTP. A node
serves the projections it declares (`App::project` or `ActorSystemBuilder::project`), on both routers with the
`read` scope; any other name is `404 no-such-projection`.

```text
GET /projections/code-findings?filter=repo=monorepo&filter=state=proposed&limit=50
```

```json
{
  "version": 1,
  "complete": true,
  "items": [
    { "source": "sigrid.repo/monorepo", "key": "f-1042", "ord": 3, "row": { "repo": "monorepo", "state": "proposed" } }
  ],
  "next": null
}
```

- `filter` is `field=value`, split at the first `=`, and repeats for more fields, all of which must match. Only the
  declared filters count: another field is `400`, and the detail names the declared ones. A `filter` without `=` or a
  field given twice is `400` too.
- `order=desc` reverses the order. `limit` is 1 to 1,000, 100 by default.
- Pass `next` back as `cursor`, with the same filters and order. A cursor of a version no longer read is
  `409 projection-version-changed`: read again from the first page.
- `complete: false` says the version's rows are still being built, so rows may be missing.
- `GET /projections/{name}/schema` gives `{version, schema}`: the JSON Schema (draft 2020-12) of a row, to generate a
  frontend's row type from. Compare its `version` with a page's.
- `GET /projections` lists each declared projection with its status: `name`, `version` (this node's),
  `servedVersion` (the complete version reads serve, any node's, or `null`), `filters`, `sources`, `state`
  (`building`, `complete` or `stopped`), `behind`, `failing` (`count` and up to 10 `actors`, each with `source`,
  `error` and `nextTry`) and `lastScanAt`. `sources` are the types it names and those the last scan found that it
  [takes by their contract](core.md#types-found-by-their-contract).
  `undeclared` lists what is stored and that this node does not declare: `name` and `versions`, each with `version`,
  `complete` and `createdAt`. Another node may still declare it; if none does, [remove it](#remove-a-projection).

From Rust, `ActorClient::rows` reads a page, with `cicada::client::RowsQuery`; it answers `None` for
`no-such-projection`, and a plain `404` (a server without the routes) is an error. `ActorClient::projections`,
`undeclared_projections` and `projection_schema` read the other two routes; `projection_list` gives the first two of one
answer.

<!-- doctest
# async fn example(actors: cicada::client::ActorClient) -> cicada::client::ClientResult<()> {
@@8
# Ok(()) }
-->
```rust,no_run
use cicada::client::RowsQuery;

let query = RowsQuery::new().filter("repo", "monorepo").limit(50);
if let Some(page) = actors.rows("code-findings", &query).await? {
    if let Some(next) = page.next {
        let more = actors.rows("code-findings", &query.after(next)).await?;
    }
}
```

**Whose view.** The filters, the schema, the status and the `404` are the serving node's declaration; the rows are
those of the version reads serve, which another node may have built. During a rolling upgrade that adds a filter, a
newer node takes `filter=owner=x` and answers an empty page of the older version, while an older node answers `400`.
During a first build, while no version is complete, nodes with different `VERSION`s behind one address each serve
their own, so paging through a load balancer can meet the `409` again and again until one version completes.

### Follow a projection

A page that shows a projection's rows opens `GET /projections/{name}/changes` and reads its rows again on every event:

```text
GET /projections/code-findings/changes

event: resync
data: {}

event: changed
data: {"source":"sigrid.repo/monorepo"}
```

`changed` names the source actor whose rows changed in the version reads serve. A deleted one is named too, also when
the projection no longer takes its type. `resync` asks for a full read and is always the first event. The serving node's
own runner sends them, only after the rows a read returns changed, so a read after an event sees the change; a hint of
`GET /changes` can come before the rows. A commit that leaves a source's rows as they were sends none, but now and then
an event comes though nothing changed. The stream has the framing of `GET /changes`: no `id`, no replay, a keep-alive
comment after 15 seconds without output.

- Read again after a short pause (debounce): one commit can send several events, and right after a node starts a reader
  may get up to three `resync` events in a row (the stream's first, the first scan's, and the one after the scan that
  follows the change feed's first `resync`).
- When the stream closes, open it again after a few seconds, also after a `404`, which a rolling deploy that adds the
  projection can answer for a while. A page that connects again reads its rows.
- Stopping the node ends the stream at the start of the stop, and so does a newer version completing (this node's
  runner then stops), after a last `resync`. A node that is not started, or whose runner stopped, answers a `200` that
  ends at once without an event, so a browser's `EventSource` connects again every few seconds, possibly to another
  node.
- During a rolling upgrade that raises `VERSION`, a page on a newer node gets no `changed` while the new version builds
  beside the old one, then one `resync` when it completes.
- Not promised: a hint when one commit deletes an actor and creates it again at the same address while the node builds
  beside an older complete version. The served version loses the old life's rows without a `changed` until the next
  `resync`.
- Not promised with more than one node: the hint of an actor that is deleted within a minute after a new contract made
  the projection take its type again. Another node may have made its rows already, while this one learns of the type at
  its next look at all types, at most 60 seconds later. So read the rows again now and then, also without a hint.

From Rust, `ActorClient::projection_changes(name)` gives the same stream as `cicada::client::ProjectionChange` items,
`None` for the `404`, with the time-outs and errors of [`ActorClient::changes`](#the-client); its rustdoc shows the
loop with a debounce.

### Remove a projection

`DELETE /projections/{name}`, on the full router only and with the `operator` scope, removes every stored version of a
projection the serving node does not declare: `200 {"versions": n}`; `404 no-such-projection` when nothing is stored;
`409 projection-declared` while the serving node declares it; `503` when the store is unavailable, which removes
nothing. For a read, `no-such-projection` means the node declares no such projection; for a delete, that nothing is
stored. From Rust, `ActorClient::remove_projection(name)` answers `RemoveProjectionResult::Removed { versions }`,
`Absent` or `Declared`. Another node that still declares the projection builds it again: remove it only after every
node runs without it ([remove a projection](../operations.md#remove-a-projection)).

### The schema check

Every node checks HTTP creates/sends against the registered schema, even without the actor’s handler. A node that hosts
the type with the registered contract also decodes with serde; one whose contract was replaced does not ([roll out a
changed type](../how-to/upgrading.md#roll-out-a-changed-type)). Limits are checked before deduplication; an accepted
duplicate is answered before schema validation. Code sends skip JSON Schema validation; serde remains authoritative at
the turn.

Test representative client data with `cicada::axum::assert_message_sample` and `assert_state_sample`.
Test both the serializer’s output and alternate forms clients use (for example aliases).
No `format` is asserted and no external reference is fetched. If a schema cannot compile, it is **not enforced**:
the node warns once and sample tests fail. Correcting a schema can change the contract; follow the
[contract deployment procedure](../operations.md#changing-a-contract).
