# Design

An HTTP worker leaves no trace while it is idle, so an operator cannot tell a worker that is down from one that finds
no work. Every `POST /leases` already names the worker (`owner`) and its types. The core records them, throttled, in a
new table, and `GET /workers` lists that table. The owner picked a store-backed list (W1, 2026-11-28), and the open
points of design review 1 (2026-11-29); the standing autonomy covers the rest.

## Decisions

1. **The record is written in `ActorSystem::lease_turns`, after the claim** and its admission checks, so HTTP and
   in-process sources both record, a refused request (invalid, mismatch, stopping) records nothing, and a slow write
   never shortens the lease deadline (counted from `sent`). A failed write logs a warning and the lease still returns
   its turns: the list is display only. Not taken: before the claim (a slow write eats the deadline); in the axum
   handler (misses in-process sources); in the claim transaction (couples display data to exclusivity).
2. **Throttle in memory, 10 s per worker per serving system.** `Inner` keeps `Mutex<HashMap<NodeId, Instant>>`. A
   request whose worker has no entry, or one 10 s old, reserves the slot under the lock (sets the entry to now) and
   then writes, so two concurrent requests of one worker (polling and `run_due_turns`) write once. A failed write
   restores the old entry, if the slot is still its own, so the next poll tries again. Each reservation drops entries
   older than 10 s. 10 s is the node heartbeat, so the node thresholds mean the same here. With N servers a worker
   costs at most N writes per 10 s. Not taken: keep the slot on failure (a store hiccup hides a worker for 10 s); a
   SQL condition (still a statement per poll); write at once when the type set changes (shared ids would flap).
3. **Store time for the stamps, local monotonic time for the throttle.** `first_seen` and `last_seen` come from the
   store's clock in SQL, like node heartbeats, so skewed servers agree. The throttle only decides when to write. Not
   taken: the server's or the worker's wall clock (skew between machines).
4. **Table `workers` in an appended migration 9, both backends:** `id` (text, `COLLATE "C"` on PostgreSQL, primary
   key), `hosted` (JSON array of names; `jsonb` / `TEXT`), `first_seen`, `last_seen` (`timestamptz` / `INTEGER`), as
   `nodes`. Additive: a version-8 node keeps running against it; as always, a version-8 binary refuses the migrated
   database on restart. The in-memory store follows. Not taken: rows in `nodes` with a kind column (node rules such as
   clean-stop removal and node-down alerts would have to skip them; ADR 0048 keeps workers out).
5. **Private `Backend` gains `record_worker(id, hosted)` and `list_workers()`.** `record_worker` upserts with store
   time (`first_seen` only on insert; the latest type set replaces `hosted`) and removes worker rows last seen more
   than a day ago, except rows whose id owns a valid lease, so a worker busy for over a day (long container jobs) keeps
   its row. Not taken: the node heartbeat removing worker rows too (couples the two).
6. **No removal on stop.** A worker never says it stopped; its row turns `suspect`, then `dead`, then goes after a
   day once any worker records. Not taken: a new deregister route (a wire change for little gain).
7. **Status: the node rules, plus a valid lease.** `alive` under 30 s, `suspect` under 2 min, else `dead`, from
   `last_seen` at store now; a worker that holds a valid lease now is `alive` whatever `last_seen` says. A full
   worker sends no lease request and renewals name no owner, so without this a busy worker would read `dead`. A dead
   worker may show `alive` until its leases expire (one TTL). Reuses the `NodeHealth` values; `WorkerInfo.status` and
   `WorkerView.status` get their own rustdoc with the lease rule, and `NodeHealth`'s doc stops saying "a node" only.
   Not taken: record on renew (the renewal has no owner); a new enum with the same values.
8. **Core API:** `ActorSystem::workers() -> Result<Vec<WorkerInfo>, OpError>`, ordered by id. `WorkerInfo` has `id`,
   `hosted`, `first_seen`, `last_seen`, `status` and `running_turns: usize` (the count of valid leases under that
   owner, from the same scan `nodes()` uses). Rustdoc says: display only, grants no authority, leases decide who runs
   what. Not taken: a `Vec<RunningTurn>` as `NodeInfo` (`GET /turns?node=<id>` lists them).
9. **Route `GET /workers`** on `actor_api` and `actor_api_read`, operation `listWorkers`, `200` with
   `WorkerListView { items: [WorkerView] }`; `WorkerView` has `id`, `hosted`, `firstSeen`, `lastSeen`, `status`,
   `runningTurns` (a count). Not taken: `GET /workers/{id}` (`GET /turns?node=<id>` already lists its turns).
10. **Client:** `ActorClient::workers() -> ClientResult<Vec<WorkerView>>`. An older server answers `404`, a failure.
11. **ADR 0084** records the rule: a store-backed, display-only worker list from lease requests, amending ADR 0048's
    "no remote-worker row" and ADR 0040's "no node presence, database migration". No guarantee changes; the lease
    request is unchanged. It stays "Proposed" here; the landing task sets it Accepted. CHANGELOG: an Added line.

Out of scope, as the proposal says: a `cicada workers` command and its TUI table (one follow-up change), new lease
request fields, a stable default worker id, and any use of the list for liveness, fencing or placement.

## Tests

- Conformance (`tests/conformance/operator.rs`): `record_worker` inserts with store time, keeps `first_seen` and
  replaces `hosted` on repeat; `list_workers` orders by id; a row exactly a day old stays, an older one goes, an older
  one whose id owns a valid lease stays; worker rows never show in `list_nodes`, node rows never in `list_workers`.
- Upgrade tests, SQLite and PostgreSQL: a schema-8 database migrates to 9 with its node rows intact.
- Runtime, virtual time with `TestActors`: a Worker over the in-process source is listed `alive` with its types;
  two leases 5 s apart write once (`last_seen` unchanged), one 10 s later writes; two concurrent leases write once; a
  mismatched or invalid request records nothing; without requests it turns `suspect` at 30 s and `dead` at 2 min;
  holding a lease keeps it `alive`; `nodes()` stays without it.
- Runtime, failed write (`tests/runtime/lease.rs`): a `Faulty` wrapper whose `record_worker` fails once; the lease
  still returns its turns, and the next lease, at once, writes the row.
- HTTP (`cicada-axum`, `cicada-client`): `GET /workers` after a `POST /leases` lists the worker on both routers;
  `ActorClient::workers()` decodes it; `docs/openapi.json` regenerated (`CICADA_UPDATE_OPENAPI=true`).
- E2E: the remote worker class shows the sample worker in `GET /workers`.

Size: four tasks plus the finishing checks (store and migration; core record and view; route and OpenAPI; client).

## Docs this breaks

No doctest, link, guarantee row or skill route breaks: the change only adds items. Stale prose for the docs session:
`docs/architecture.md` "Leases outside the node" ("with no node row"; add the worker list) and line 373 ("without a
node row"), `docs/guide/core.md:328`, `docs/guide/app.md:178,187`, `docs/operations.md:175` (workers over HTTP have no
node row, but now a worker row), and the HTTP guide's route table and "Run a worker over HTTP" (how to see idle
workers). The handoff gives the status rule, the 10 s throttle, the one-day retention, the busy-worker case, and:
a worker with `poll_interval` over about 20 s reads `suspect` while healthy; a worker id equal to a node id merges
their running turns (`apply_to_worker` defaults to the host's `node_id`); random worker ids leave a dead row for a day
after each restart (accepted; a stable default id may come later).
