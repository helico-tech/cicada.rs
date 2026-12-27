# Drain a node, and browsers

Two held parts of the [management API](README.md). Nothing here is built. The settings of a node, which this note once
added too, are in `GET /nodes` ([ADR 0127](../../../docs/adr/0127-what-a-node-is.md)).

## `POST /nodes/{node}/drain` and `/resume`

**For.** Emptying a node before a deploy or a reboot, or to look at a node that misbehaves, without killing turns. Then
wait until `GET /nodes/{node}` says `drained`.

**How.** A request reaches any node, and nodes share only the store. So the request is written in the row of the node, and
the node reads it at its own heartbeat, every 10 s (`NODE_HEARTBEAT` in `crates/cicada-core/src/runtime/system.rs`).

- **Migration** (the next free number), additive, on both stores:
  - SQLite: `ALTER TABLE nodes ADD COLUMN drain_at INTEGER`
  - PostgreSQL: `ALTER TABLE {s}.nodes ADD COLUMN drain_at timestamptz`
- **New store method** `set_drain(id, on) -> bool`, by primary key, so it needs no index. On sets
  `drain_at = coalesce(drain_at, greatest(now, last_seen + 1 µs))`; SQLite writes `max(…)`. Off sets null. No row changed
  is `404 no-such-node`.
- **`heartbeat_node`** ends with `RETURNING drain_at`. Both databases have that. The first heartbeat of a process clears
  `drain_at`.
- **The node** keeps the answer in an atomic flag. In `dispatch_loop` `free` is then 0. The loop goes on and sleeps its
  poll interval; the slots just stay empty.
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

A drained node says so in three views: `drain` in `GET /nodes` and `GET /nodes/{node}`, and `draining` in `GET /node`.
On the command line: `drain node <id>`, `resume node <id>` and a column in `get nodes`. It needs an ADR, as the node
table is display only and would then also carry a request. It still decides no lease, so no guarantee changes.

## Browsers: allowed origins

`--allowed-origins https://admin.example.com,http://localhost:5173`, or `CICADA_ALLOWED_ORIGINS`, on `serve`. `dev` gets the
flag and, as for its other settings, no variable. None by default. Entries are exact origins. `*` and
`null` are refused.

- `CorsLayer` of `tower-http` (feature `cors`; the crate is in `Cargo.lock` already) goes around everything but
  `/ready`, in `routes` (`crates/cicada-app/src/node.rs`). It must be outside the token check: a preflight carries no
  token. Outside also lets the page read the `401` and `403` answers.
- It allows the methods `GET`, `HEAD`, `POST`, `PUT` and `DELETE` (`CorsLayer` allows none by itself, and a browser then refuses
  `PUT` and `DELETE`) and the headers `Authorization` and `Content-Type`, exposes `Cicada-Label-Filter` and
  `Cicada-Paused-Filter`, sends `Vary: Origin`, and never
  allows credentials. The token goes in a header, so there is no cookie that a page could misuse. Live data works with
  `fetch` and the same header; `EventSource` cannot send it.
- **With ADR 0112** (a node without auth refuses web pages; `web_check.rs`): a request whose `Origin` is listed skips
  the comparison of `Origin` with `Host` and the check of `Sec-Fetch-Site`. **`Host` must still be a local or an allowed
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

## Left out

- **Draining a worker over HTTP.** Its rows are display (ADR 0084). Each lease request would need one more read, and
  whoever runs the worker can stop it with SIGTERM, which drains it.
- **A wait in the drain call.** A script polls `GET /nodes/{node}`.
