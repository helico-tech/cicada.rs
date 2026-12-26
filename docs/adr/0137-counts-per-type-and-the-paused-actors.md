# 0137. Counts per type, and the paused actors

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M13). Builds on [ADR 0098](0098-names-labels-and-parents.md), whose header it repeats for
a second filter, and on [ADR 0130](0130-find-open-failures-and-what-ran-where.md), whose open failures it counts. The
database moves to version 26. No guarantee changes.

## Context

`GET /stats` gave four numbers for one prefix. A dashboard that shows every type needed one request per type, and did not
find a type that nobody registers any more, though its failures are still kept. It did not say how many failures still
need work, how many turns run or how many messages are late.

A paused actor takes messages and runs none. Nothing listed the paused ones, so an actor that somebody forgot to resume
was found by reading every actor.

`GET /projections` lists what the serving node declares. The rows of a projection that the code dropped stay in the
store, and nothing named them.

## Decision

- **`GET /stats` counts per type.** `types` has an entry for every type with an actor, a pending message or a failure
  under the prefix, by name, whether it is registered or not. The top level has the same counts of all of them together,
  read in the same statement, so they add up.
- **The new counts** are `paused`, `running` (a turn with a lease that has not run out), `due` (pending messages whose
  delivery time has come, the one being handled and those of paused actors included) and `openFailed` (failures that
  were neither retried nor dismissed, as `GET /outcomes?status=failed&handled=false` lists them).
- **Every count is always there.** `failed` is no longer optional. A client that meets a server without the counts
  fails, as zeros would say that all is well.
- **`paused=true` and `paused=false` filter `GET /actors` and `GET /actors/states`**, together with the prefix and the
  labels. The partial index `actors_paused` holds the paused actors alone, so a page of them reads no other.
  `paused=false` reads the actors under the prefix in order, and needs no index.
- **The header `Cicada-Paused-Filter: applied`** says that the server applied it, as `Cicada-Label-Filter` does for
  labels. `GET /actors` returns addresses alone, so a client cannot see otherwise that an older server ignored the
  filter and listed every actor. A client that sent `paused` treats an answer without the header as an error.
- **`undeclared` in `GET /projections`** has each projection that is stored and that the serving node does not declare,
  with its versions, whether each was built completely and when it was first stored.

## Consequences

- `GET /stats` still reads every actor, pending message and failure under the prefix, and now groups them. With
  1,000,000 actors, 1,000,000 messages and about 100,000 failures the whole request went from 0.16 s to 0.50 s on
  SQLite. On PostgreSQL it went from 0.17 s to 0.39 s with fresh statistics, and from 0.51 s to 0.93 s without. So the
  terminal UI asks every 10 seconds, and a dashboard should not ask more often.
- Migration 26 builds the index. PostgreSQL holds writes to `actors` for one read of the table, SQLite all writes. A node
  of version 25 that runs on keeps the index current without knowing it.
- `undeclared` is the view of one node: another node can declare the projection. So a removal stays a decision of an
  operator.
- `StoreStats` in Rust holds a map and is no longer `Copy`.

## Not chosen

- A route of its own for the counts per type: a client would ask both, and the two answers would differ.
- Counts that the store keeps up to date: every send and every commit would write one row per type, and wait for it.
- A stream of counts: the change hints and a slow poll do for a screen.
- `400` for `paused` on a server that does not know it: older servers are already released.
