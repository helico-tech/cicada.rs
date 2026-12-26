# Node and access

Fragment: `node.json`. Four new operations and two changed ones. All are in `cicada-axum`.

| Operation | Status | Scope | Closes |
| --- | --- | --- | --- |
| `GET /node` | new | read or worker | core-10, part of surface-10 |
| `GET /openapi.json` | new in the document; the route exists | read or worker | surface-10, flows-5 |
| `POST /nodes/{node}/drain` | new | operator | core-9 |
| `POST /nodes/{node}/resume` | new | operator | core-9 |
| `GET /nodes`, `GET /nodes/{node}` | changed: `drain`, `settings` | read | core-9, core-10 |

The scopes, token names, the log line and the allowed origins are no operations. They have their own sections below.
They close surface-1, surface-2, surface-4 and surface-12 (rotation only).

## For who merges the fragments

**The scope change touches every existing operation.** I did not copy them all, as other areas change some of them too.
Apply this rule to the merged document:

1. A `GET` whose security is `operator` today becomes `[{"bearer":["read"]}]`. These are `listActors`,
   `listActorStates`, `getActor`, `listChildren`, `listMailbox`, `getTurn`, `streamActorChanges`, `listMessages`,
   `getMessage`, `listCaused`, `listOutcomes`, `getStats`, `listNodes`, `getNode`, `listWorkers`, `listTurns`,
   `listProjections`, `listProjectionRows`, `getProjectionSchema`, `streamProjectionChanges` and `listWatches`.
2. A `GET` that a `worker` token reaches today becomes `[{"bearer":["read"]},{"bearer":["worker"]}]`: `listTypes`,
   `getType` and `getFlowRun`.
3. Every other operation keeps its scope. `getHealth` stays open.
4. An operation with only `worker` gets the `403` response too. A `read` token can now be refused there.
5. The description of the security scheme `bearer` becomes: "A bearer token, needed when the server checks tokens. Its
   scopes decide what it reaches: `read` every route that reads, `worker` what a worker or a program that starts work
   needs, `operator` every route. Each operation names the lowest scopes that suffice; one of them is enough. A host that
   mounts the routers itself applies its own check."

## Operations

### `GET /node`: the node that answers

**For.** The first call of a UI, a script or the TypeScript client. It says which version answers, which optional parts
the node has, its settings, and what the caller's token may do. A UI shows an action when `operations` has it and
`caller.scopes` has `operator` or a scope that the operation names in `GET /openapi.json`; starting, retrying and cancelling
a run need only `worker`. It hides flows when `operations` has no `startFlowRun`.

**How.** A new handler next to `nodes` (`crates/cicada-axum/src/handlers.rs:608`).
- Id, state, label and settings come from `ActorSystem::config()` and `state()` (`system.rs:687`, `:699`).
- `dev` is `replaces_contracts()` (`system.rs:2123`), which `GET /types` already serves.
- `projections` are the names of the declared projections, in memory.
- `appVersion` is the text of `App::version` (`cicada-app/src/lib.rs:493`). It needs a field in `ApiConfig`.
- `operations` are the ids in the merged document, collected once when the router is built.
- `caller` is a value that the token check puts in the request's extensions (`tokens.rs`, `check`). Without that value the
  answer is `auth: "host"`.
- `outcomeRetention` and `store` need two small getters on the private `Backend` trait, as `pool_size` is one
  (`store/mod.rs:531`). SQLite, PostgreSQL and the in-memory store all keep the retention already.

No migration. **Cost:** no store read, so it answers during an outage too. **Failures:** only `401`.

Behind a load balancer it describes the node that happened to answer. The settings of all nodes are in `GET /nodes`.

### `GET /openapi.json`: the merged document

**For.** Generating a client from a live node, and finding out what it serves. The route is there today
(`routes.rs:820-826`) but describes only the actor API, and it needs `operator`.

**How it is merged.** The crates do not know each other. `App::routes` takes a function that returns a plain axum
`Router`, and axum keeps no description of a route (`node.rs:173`, `:795-815`). `flow_routes` builds its document and
drops it (`flow/routes.rs:64`). So the document must travel with the router:

```rust
// cicada-axum
pub struct ApiRoutes { router: Router, document: serde_json::Value }   // an OpenAPI document: paths and schemas
impl From<Router> for ApiRoutes    // no document: works, needs `operator`, is in no document
impl From<ApiRoutes> for Router    // so `router.merge(flow_routes(system))` still compiles
// cicada-app
pub fn routes<R: Into<ApiRoutes>>(self, f: impl FnOnce(ActorSystem) -> R + Send + 'static) -> Self
```

- `flow_routes` and the routers of containers and agents return `ApiRoutes`. Each crate generates its part with aide, as
  `flow_openapi_document` does now. `App::new().routes(flow_routes)` stays the same line.
- `App` gives the parts to `cicada-axum`, which merges them as JSON: the union of `paths`, and the union of
  `components.schemas`.
- **Unused schemas go first.** Aide writes a schema for each path and query type, such as `PageQuery` and `ListQuery`.
  Nothing refers to them: 15 of those in today's document are unused. Two crates would soon use the same name for
  different ones.
- **The same name with the same content is one schema.** `SendResponse` is equal in both documents today. `Problem`
  differs only in the examples of `type`, as flows add `flow-run-conflict`. The merge joins those examples.
- **The same name with other content fails `serve` before the node starts**, with the name in the error. Two routes on one
  path do the same today. A test in `crates/cicada`, which can depend on every crate, merges all parts, so a clash
  between our own crates fails there and not at a user.
- Each operation states its own scopes, next to its description. Aide has `security_requirement_scopes`. The token check
  builds its table from the document. `WORKER_ROUTES`, `FLOW_ROUTES` and `route_scope` (`scopes.rs`) go away, so
  `cicada-axum` no longer knows the paths of flows. A route without a description needs `operator`, also a `GET`.
- `App` keeps one check per part, as it has two today (`tokens.rs:178-186`). A template is matched by its end, because a
  host may nest the API under a prefix. One table for all parts would let a host's `/tenants/health` pass as `/health`.

**In the repository.** `docs/openapi.json` becomes the merged document, written by the test in `crates/cicada`.
`docs/openapi-flows.json` and `wire-flows.gen.ts` go. `typescript/gen.mjs` then reads one file. The paths of agent runs
hold a type name of the host (`cicada-agents/src/route.rs:52`), so that area must choose how the committed file shows them.

No migration. **Cost:** built once at the start and served from memory. **Failures:** `401`.

**Limits.** A route that a host merges in `App::http` is not in the document, because `App` sees only a finished router
there. When a host nests the API under `/api`, the paths in the document lack that prefix, as today.

### `POST /nodes/{node}/drain` and `/resume`

**For.** Emptying a node before a deploy or a reboot, or to look at a node that misbehaves, without killing turns. Then
wait until `GET /nodes/{node}` says `drained`.

**How.** A request reaches any node, and nodes share only the store. So the request is written in the row of the node, and
the node reads it at its own heartbeat, every 10 s (`NODE_HEARTBEAT`, `system.rs:54`; the loop is at `:848-868`).

- **Migration** (the next number, 19 as the code is now), additive, on both stores:
  - SQLite: `ALTER TABLE nodes ADD COLUMN drain_at INTEGER`, `ALTER TABLE nodes ADD COLUMN settings TEXT`
  - PostgreSQL: `ALTER TABLE {s}.nodes ADD COLUMN drain_at timestamptz`, `… ADD COLUMN settings jsonb`
- **New store method** `set_drain(id, on) -> bool`, by primary key, so it needs no index. On sets
  `drain_at = coalesce(drain_at, greatest(now, last_seen + 1 µs))`; SQLite writes `max(…)`. Off sets null. No row changed
  is `404 no-such-node`.
- **`heartbeat_node`** (`sqlite/store.rs:2688`, `postgres/store.rs:2721`) also writes `settings` and ends with
  `RETURNING drain_at`. Both databases have that. The first heartbeat of a process clears `drain_at`.
- **The node** keeps the answer in an atomic flag. In `dispatch_loop` (`system.rs:1042`) `free` is then 0. The loop goes on
  and sleeps its poll interval; the slots just stay empty.
- A node that is asked about itself sets the flag at once and wakes its heartbeat. Any other node follows within 10 s.
- **`drain` in the view** needs no column of its own. The node has read the request when `last_seen >= drain_at`. That is
  why `drain_at` is always later than the last heartbeat: a heartbeat that ran at the same time cannot count as an answer.
  `requested`: not read yet. `draining`: read, and turns run. `drained`: read, and no turn runs.

The in-memory store and the two fault stores of the tests get the same method. The conformance suite gets the cases.

**Cost:** one write by key. The heartbeat keeps its one transaction. **Failures:** `404` without a row, `503` when the
store is away. While the store is away a node keeps the last answer it read.

**What it does not do. The guide must say this:**
- **It covers the node's own turns only.** The node still serves HTTP and `/ready`, leases turns to workers over HTTP, runs
  its projections and sweeps. On a stock server with workers, draining the server does not stop the workers.
- **Actors pinned to the node wait** until it resumes or restarts. Nobody takes them over.
- **A restart ends a drain**, also after a crash with a fixed node id. Else a new process would sit idle with no sign why.
- **`drained` is display.** A claim can be in flight for a moment around the heartbeat. Stop the node with SIGTERM, which
  also lets turns finish.
- After `resume` the view shows no drain at once, while the node may take 10 s more to claim.
- A node of an older version ignores the request. The view then stays `requested`: a row without `settings` is from such a
  node.

### `GET /nodes`, `GET /nodes/{node}`

Two new optional fields. `drain` is above. `settings` answers "is `maxLostClaims` the same on every node", which
`docs/operations.md` asks for, and "how full is this node": `runningTurns` against `concurrency`. The
settings are written with each heartbeat, as hostname and version are (ADR 0048). They are fixed at the start of the node.
Rows of older nodes lack them. The cost is one JSON text per row; no extra read.

Rust: `NodeInfo`, `NodeRecord` and `NodeDetails` get fields, so code that builds them breaks (`node_down.rs:489`).
Command line: `drain node <id>`, `resume node <id>` and a column in `get nodes`.

### `GET /workers` (changed), `GET /workers/{worker}` (new, read)

**For.** Seeing which workers there are, what each one is, and what it does now. 0.41.0 lists the id, the types, the first and last
time seen, the status and the number of running turns. A worker's id is random unless it is set, so that list does not say
which machine or program a worker is.

**How.**
- `POST /leases` gets an optional `about`: label, host name, runtime, package version, app version and concurrency. Both workers
  fill in what they know, and take the label and the app version as options.
- `lease_turns` already writes the row of a worker at most once per 10 s (ADR 0084). It writes `about` with it. A migration adds
  `workers.about` (SQLite TEXT, PostgreSQL jsonb), nullable and additive.
- `GET /workers/{worker}` is the row and its turns, as `GET /nodes/{node}` is for a node.

**What a worker did.** `GET /outcomes?node=<id>` lists the messages it handled, and with `status=failed` what failed on it. It uses
the new column `outcomes.node` and the bounded pages of actors.md, without an index.

**Cost:** none that is new for a lease. **Failures:** `404 no-such-worker`; a row goes a day after the worker was last seen.

**Limits.** A node refuses fields it does not know, so nodes are upgraded before workers, as `docs/how-to/upgrading.md` says already.
A worker says these things itself: they are for display, and no decision reads them. A worker serves no HTTP and sends no
logs, CPU or memory figures: those stay with the platform that runs it.

## Access

### Scopes and names

A line of `App::tokens` becomes `<scopes> sha256:<64 hex digits> [name]`:

```
operator     sha256:9f86…  arjan
read         sha256:60303a…  grafana
read,worker  sha256:fd61…  shop-backend
```

- **Scopes** are one or more of `read`, `worker` and `operator`, with commas. `read` and `worker` do not include each other.
  A program that sends a message and waits for its outcome needs both: `sendMessage` is `worker` and `getMessage` is
  `read`. Today it needs `operator`. `scope_of` (`tokens.rs:119`) returns a set in place of one scope, and still compares
  every hash in constant time.
- **Name** is optional: 1 to 64 of `A-Z a-z 0-9 . _ - @`. Two lines may have one name; that is how a token is rotated. A
  hash given twice stays an error. The lines of today stay valid.
- `HEAD` needs what `GET` needs. Today a `worker` token gets `403` for `HEAD /types`.
- A `read` token sees all data: the state of every actor and the payload of every message. It is not a token for guests.

**The stock server** (`cicada-server/src/settings.rs:12`):

| Variable | Change |
| --- | --- |
| `CICADA_OPERATOR_TOKEN`, `CICADA_WORKER_TOKEN` | one or more entries with commas, each `token` or `name:token` |
| `CICADA_READ_TOKEN` | new, the same form |

- **Rotation:** `CICADA_WORKER_TOKEN=vm1:<new>,vm1:<old>`, restart, move the clients, remove the old one, restart. With
  several nodes restart them one by one, and nobody notices.
- The same token in the read and the worker variable gets both scopes. Today equal tokens are refused; next to `operator`
  that stays.
- **This breaks a token with a comma or a colon in it.** Tokens of `openssl rand -hex 32` or base64 have neither. An error
  can catch only some of them, so the upgrade notes must say it.
- `CICADA_TOKENS_FILE` stays refused (ADR 0090).

### One line per operator write

The token check already knows the token, the method and the path. After the answer it logs one line for each request that
is no `GET` or `HEAD` and whose only scope is `operator`:

`INFO cicada::audit token=arjan method=POST path=/actors/order/42/mailbox/purge status=200`

A token without a name logs `unnamed`; a node without auth logs `none`. The body is never logged. Sends, creates, leases and
flow actions are not logged here: there are many, and the turn log shows them. A bulk call logs its path and not what it
touched. Two limits: a call in Rust on `ActorSystem` logs nothing, and with a login of the host's own the name is the
host's to log.

### Browsers: allowed origins

`--allowed-origins https://admin.example.com,http://localhost:5173`, or `CICADA_ALLOWED_ORIGINS`, on `serve`. `dev` gets the
flag and, as for its other settings, no variable (`settings.rs:32`). None by default. Entries are exact origins. `*` and
`null` are refused.

- `CorsLayer` of `tower-http` (feature `cors`; the crate is in `Cargo.lock` already) goes around everything but `/ready`, in
  `routes` (`node.rs:795`). It must be outside the token check: a preflight carries no token. Outside also lets the page read
  the `401` and `403` answers.
- It allows the methods `GET`, `HEAD`, `POST`, `PUT` and `DELETE` (`CorsLayer` allows none by itself, and a browser then refuses
  `PUT` and `DELETE`) and the headers `Authorization` and `Content-Type`, exposes `Cicada-Label-Filter`, sends `Vary: Origin`, and never
  allows credentials. The token goes in a header, so there is no cookie that a page could misuse. Live data works with
  `fetch` and the same header; `EventSource` cannot send it.
- **With ADR 0112** (a node without auth refuses web pages; `web_check.rs:78`): a request whose `Origin` is listed skips the
  comparison of `Origin` with `Host` and the check of `Sec-Fetch-Site`. **`Host` must still be a local or an allowed
  name.** So DNS rebinding stays closed, and a page that is not listed is refused as today. The check stays on; ADR 0112
  gets an amendment.
- On a node without auth a listed page can do everything. That is the wish for `dev` with a UI on another port. The help
  text must say it.
- What it does not solve: a node ends no TLS, so a page on `https` cannot call a node on plain `http` on another machine.
  And the node has no login; the page asks for a token and keeps it.
- A host with a CORS layer of its own leaves the flag unset. Else both write the headers.

## Decisions

1. **Drain through the row of the node.** Not chosen: forwarding the request to the node, which needs addresses that nodes
   do not have (ADR 0048 left them out). Not chosen: a drain only of the node that answers, which fails behind a balancer.
   Not chosen: a PostgreSQL `NOTIFY` for speed; 10 s is also what a turn cancel takes, and SQLite has no such thing.
2. **A restart ends a drain.** Not chosen: a drain that lasts, which leaves a node with a fixed id idle after a crash.
3. **`operations` in `GET /node`.** Not chosen: a list of group names. It would be a second list to keep, and it says
   nothing about a node of an older version that has half of a group.
4. **Settings in the node row and in `GET /node`.** Not chosen: only in `GET /node`, as a caller cannot choose the node
   that answers, so it cannot compare nodes.
5. **A scope is stated next to the route.** Not chosen: more tables in `cicada-axum`, which would know the paths of flows,
   containers and agents.
6. **Merging JSON, not aide's routers.** `ApiRouter::merge` could do it, but then a pinned alpha of aide is in the public
   API of three crates and of `App`.
7. **Several scopes on one token.** Not chosen: `worker` that may also read messages. A leaked worker token would then list
   everything, which ADR 0087 set out to prevent.
8. **No metrics route.** See below.

## Left out

- **`GET /metrics`** (core-11). The numbers that only the store knows are in `GET /stats`, which a `read` token now reaches.
  Durations and lag are histograms that a node measures itself; `cicada-otel` exports them from a Rust host. A second
  format for the same numbers helps only who runs Prometheus. The stock server still exports no telemetry. The fix for that
  is a setting that starts an OTLP exporter, not a route. It can be a task of its own.
- **Tokens over HTTP** (surface-12): list, add, revoke, expiry. They need a table for tokens and a first token to begin
  with. Names, commas and a restart cover the need.
- **Reading the tokens again without a restart.** A node restarts in seconds and workers retry.
- **Draining a worker over HTTP.** Its rows are display (ADR 0084). Each lease request would need one more read, and
  whoever runs the worker can stop it with SIGTERM, which drains it.
- **Stopping or restarting a node, or changing its concurrency, over HTTP.** The platform stops and starts processes. A
  concurrency changed at run time would be gone after the next restart.
- **A wait in the drain call.** A script polls `GET /nodes/{node}`.
- **Poll and sweep intervals in the settings.** They explain nothing that an operator sees.
- **A stored audit table, per-type tokens, accounts and OAuth:** decided before.

## Order and size

1. `ApiRoutes`, the merged document and the scopes next to the routes: medium. Every other area builds on it.
2. Scopes, names and the log line: small to medium.
3. `GET /node`: small, after 1 and 2.
4. Drain and settings, with the migration: medium. It needs an ADR, as the node table was display only and now also
   carries a request. It still decides no lease, so no guarantee changes.
5. Allowed origins: small.
