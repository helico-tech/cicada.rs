# 0084. A worker list from lease requests

Date: 2026-11-29

## Status

Proposed for `worker-view`. Amends [ADR 0048](0048-node-details.md) ("no remote-worker row is added") and the
consequence of [ADR 0040](0040-remote-turns-over-http.md) "no node presence, database migration"; no guarantee changes.

## Context

A worker over HTTP leaves no trace while it is idle: `GET /nodes` never lists it, and `GET /turns?node=<id>` shows it
only while it holds a lease. An operator cannot tell a worker that is down from one that finds no work, which matters
most for work pinned to a worker id (ADR 0052). Each `POST /leases` already names the worker and its types. The owner
picked a store-backed list on 2026-11-28 (W1).

## Decision

- `ActorSystem::lease_turns` records the owner and its type names in a new `workers` table after the claim, stamped
  with store time (`first_seen`, `last_seen`), in a task of its own that the answer does not wait for, so a slow write
  never shortens the lease deadline and a cancelled request never strands its claims. A refused request
  records nothing; a failed write is logged and the lease still returns its turns. The lease request does not change.
- Each serving system writes a worker's row at most once per 10 s, kept in memory; polling never means a write per
  request. It reserves the worker's slot before the write, so concurrent requests write once, and restores the old
  slot when the write fails, so the next poll tries again. The latest type set replaces the earlier one.
- An appended migration 9 adds the table on SQLite and PostgreSQL. Each write removes worker rows last seen more than
  a day ago, except those of owners that hold a valid lease. A worker never deregisters; its row turns `suspect`, then
  `dead`.
- `GET /workers` (both API routers), `ActorSystem::workers` and `ActorClient::workers` list the workers by id with
  their types, times, running turn count and the node status rule (30 s, 2 min), with one addition: a worker that
  holds a valid lease is `alive`, since a full worker sends no lease request and renewals name no owner.
- The list is display only. Leases, renewals, sweeps, node liveness, node-down alerts and placement never read it.
  Worker rows and node rows stay in separate tables and views.

## Consequences

- An operator sees idle and gone workers. A dead worker may read `alive` until its leases expire.
- A version-8 binary refuses the migrated database on restart, as for every migration; running version-8 nodes keep
  working, since the table is new.
- With N serving systems a worker costs up to N writes per 10 s. Random worker ids leave up to a day of dead rows.
- A `cicada workers` command and its terminal UI table are a follow-up change; the docs session updates the prose
  that says workers over HTTP leave no trace.
