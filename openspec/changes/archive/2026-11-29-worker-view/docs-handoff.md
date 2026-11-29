# Docs handoff for worker-view

Version: 0.28.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- Each accepted `ActorSystem::lease_turns` (and so each `POST /leases`, and each in-process `Worker` over a system)
  records its `owner` and the names of its types in a new store table `workers`, after the claim, also when the batch
  is empty. The write runs in a task of its own: the lease answers without waiting for it, so a row can appear a moment
  after the first lease returns. Stamps are store time: `first_seen` on insert, `last_seen` on each write. The latest
  type set replaces the earlier one. A refused request (invalid, contract mismatch, stopping or stopped system)
  records nothing. A failed write is logged (`Recording worker … failed`) and the lease still returns its turns; the
  next request tries again.
- One serving system writes a worker's row at most once per 10 s (in memory, per system); concurrent requests of one
  worker write once. With N servers a worker costs up to N writes per 10 s. So `lastSeen` lags a polling worker by up
  to 10 s.
- `ActorSystem::workers() -> Result<Vec<WorkerInfo>, OpError>` (`id`, `hosted`, `first_seen`, `last_seen`,
  `status: NodeHealth`, `running_turns: usize`), `GET /workers` (operation `listWorkers`, on `actor_api` and
  `actor_api_read`, `200 {"items": [{id, hosted, firstSeen, lastSeen, status, runningTurns}]}`) and
  `ActorClient::workers() -> Vec<WorkerView>`. Ordered by id.
- Status: `alive` while the worker holds a lease valid at store now, whatever `lastSeen` says (a full worker sends no
  lease request and renewals name no owner); otherwise the node rule from `lastSeen`: `alive` under 30 s, `suspect`
  under 2 min, else `dead`. A worker that is gone reads `alive` until its leases expire (one TTL).
- Rows last seen more than a day ago are removed by any worker record, except rows whose id owns a valid lease. A
  worker never deregisters; there is no removal on stop.
- Display only: leases, renewals, sweeps, node liveness, node-down alerts and placement never read it. Worker rows
  never show in `GET /nodes`, node rows never in `GET /workers`.
- Schema migration 9 (SQLite and PostgreSQL) adds the table. It is additive: running 0.28.0 nodes keep working, but a
  0.28.0 binary refuses the migrated database on restart, as for every migration.
- An older server answers `ActorClient::workers()` with `404`, an error.

Proof: `crates/cicada/src/tests/runtime/workers.rs` (in-process worker listed alive with its types and no node row,
throttle at 5 s and 10 s, concurrent requests, refused requests, suspect at 30 s and dead at 2 min, a busy worker alive
with one running turn, per-system throttle, a lease that does not wait for a slow write);
`crates/cicada/src/tests/runtime/lease.rs`
(`a_lease_whose_worker_record_fails_still_returns_its_turns_and_the_next_lease_writes_the_row`); the conformance cases
`workers_*` in `crates/cicada/src/tests/conformance/operator.rs`; the upgrade tests
`a_database_of_schema_version_8_keeps_its_nodes_and_gets_an_empty_worker_table` (SQLite and PostgreSQL);
`get_workers_lists_a_worker_that_leased_and_get_nodes_only_the_node` in `crates/cicada-axum/tests/leases.rs`;
`workers_lists_a_worker_that_leased_through_the_server` in `crates/cicada-client/tests/client.rs`.

## 1. The route table of the HTTP guide

**Where.** `docs/guide/http.md`, `HTTP API`, the task table.
**Text.** A row `| Inspect workers | GET /workers |` after `Inspect nodes/counts`, or `GET /workers` added to that row.
**Caveats.** None.

## 2. Seeing idle workers

**Where.** `docs/guide/http.md`, `Run a worker over HTTP`, after the paragraph on `WorkerConfig::worker_id`.
**Text.** A worker leaves a row in `GET /workers` (`ActorClient::workers()`) from its first lease request on, also
when it finds no work, so an operator can tell a worker that is down from one that polls and finds nothing. Each row
has the types of its latest request, `firstSeen`, `lastSeen`, `runningTurns` and a status: `alive` under 30 s since
`lastSeen` or while it holds a lease, `suspect` under 2 min, else `dead`. A server writes a worker's row at most once
per 10 s. The list is for display only: it grants nothing and nothing reads it to decide who runs what.
**Caveats.**
- A worker whose `poll_interval` is over about 20 s reads `suspect` while healthy (10 s throttle plus its poll gap
  reach 30 s).
- A worker id equal to a node id merges their running turns in both views (`apply_to_worker` defaults the worker id to
  the host's `node_id`); give workers their own ids.
- A random worker id leaves a dead row for up to a day after each restart; a stable `worker_id` avoids that.
- A dead worker reads `alive` until its leases expire.
- A 0.28.0 server answers `404`.

## 3. Architecture: leases outside the node

**Where.** `docs/architecture.md`, `Leases outside the node` ("with no node row and no count in the local
concurrency", "it needs no node row") and the worker section's `Life cycle.` bullet (line ~373, "without a node row").
**Text.** Keep "no node row", and add: each accepted `lease_turns` records `owner` and its type names in the
display-only `workers` table (ADR 0084), after the claim, at most once per 10 s per serving system, in store time; a
refused request records nothing and a failed write never fails the lease. `ActorSystem::workers` lists them with the
node status rule plus "alive while holding a valid lease"; rows older than a day go unless the worker holds a lease.
Leases, sweeps, node liveness and placement never read it. If the architecture lists the tables or the schema
version, add `workers` and schema 9.
**Caveats.** No guarantee changes.

## 4. Core guide

**Where.** `docs/guide/core.md`, line ~328, "Workers have no node row, retention sweep or claim limit of their own."
**Text.** Add: "A worker does get a row in the worker list (`ActorSystem::workers`, `GET /workers`) from its lease
requests: display only, written at most once per 10 s per serving system."
**Caveats.** None.

## 5. App guide

**Where.** `docs/guide/app.md`, lines ~178 and ~187 ("An HTTP worker has no node row", "It has no node row or
readiness endpoint").
**Text.** Keep both, and add that the worker appears in `GET /workers` on its server (by its worker id) from its first
lease request, so `--node-label` still has nothing to label. A `cicada workers` command is a later change.
**Caveats.** None.

## 6. Operations

**Where.** `docs/operations.md`, line ~175, "workers over HTTP have no node row", in the placement text; and the
migration notes near line ~118.
**Text.** "workers over HTTP have no node row, but `GET /workers` shows when each last asked for work, which tells an
owner that is away from one that finds no work; it does not prove eligibility either." For migrations: schema 9 (0.28.1)
only adds the `workers` table and is additive: start new nodes first, then stop old ones; do not restart 0.28.0 nodes
against the migrated schema.
**Caveats.** The worker list is not a liveness signal for alerts; the node-down monitor still watches nodes only.

## Blocking

None. The change only adds items; no doctest, link, guarantee row or skill route needs new prose.

## Status

Checks run, all passing. Build: `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-axum -p cicada-client -p
cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test --workspace` with PostgreSQL (3937 passed);
`cargo test -p cicada-examples --test docs`; `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest` (4 passed);
`openspec validate worker-view --strict`. Fix round 1 (the worker row written in a task of its own): fmt, the same
clippy, `cargo test -p cicada --all-features` with PostgreSQL (1913 passed) and `cargo test -p cicada-axum -p
cicada-client --all-features` (278 passed). All text above is proposed; no protected file was edited.
`docs/openapi.json` was regenerated by the change (`CICADA_UPDATE_OPENAPI=true`).
