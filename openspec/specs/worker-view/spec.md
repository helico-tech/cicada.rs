# worker-view Specification

## Purpose
TBD - created by archiving change worker-view. Update Purpose after archive.

## Requirements

### Requirement: Lease requests record their worker

After its claim, an accepted lease request SHALL record its owner and the names of its types in a worker table,
stamped with store time: first seen on insert, last seen on each write. The latest type set SHALL replace the earlier
one. A refused request SHALL record nothing. A failed write SHALL be logged and SHALL not fail the lease.

#### Scenario: A refused request records nothing

- **WHEN** a lease request is invalid, its contract does not match, or the serving system is stopping
- **THEN** no worker row is written for its owner

#### Scenario: A record that fails to write

- **WHEN** a worker leases while writing its row fails
- **THEN** the lease still returns its turns, and the worker's next lease writes the row

### Requirement: Worker writes are throttled and pruned

A serving system SHALL write a worker's row at most once per 10 s. It SHALL reserve the worker's slot before the
write, so concurrent requests of one worker write once, and SHALL restore the earlier slot when the write fails, so
the next request tries again. Each write SHALL remove worker rows last seen more than a day ago, except rows whose id
owns a valid lease.

#### Scenario: A polling worker is recorded once per interval

- **WHEN** a worker leases twice 5 s apart and again 10 s after the first write
- **THEN** the first and third requests write its row and the second leaves `lastSeen` unchanged

#### Scenario: Concurrent requests write once

- **WHEN** two lease requests of one worker arrive together
- **THEN** its row is written once

#### Scenario: Old worker rows are removed

- **WHEN** a worker's row is written and another worker row was last seen more than a day ago
- **THEN** that row is removed, unless that worker owns a valid lease

### Requirement: Workers are listed with a status

`ActorSystem::workers` and `GET /workers` SHALL list every recorded worker by id with its hosted types, `firstSeen`,
`lastSeen`, running turn count and a status in store time: `alive` under 30 s since last seen or while it holds a
valid lease, `suspect` under 2 minutes, otherwise `dead`. Both API routers SHALL serve the route, and
`ActorClient::workers` SHALL call it.

#### Scenario: An idle worker

- **WHEN** a worker last leased 90 seconds ago and holds no lease
- **THEN** `GET /workers` reports it `suspect`, and `dead` once 2 minutes have passed

#### Scenario: A busy worker

- **WHEN** a worker last leased 5 minutes ago and holds a valid lease
- **THEN** `GET /workers` reports it `alive` with one running turn

#### Scenario: The client lists workers

- **WHEN** a client calls `workers()` after a worker leased through the server
- **THEN** it returns that worker with its hosted types

### Requirement: The worker list is display only

The worker table SHALL be for display only: no lease, renewal, sweep, node liveness, alert or placement decision SHALL
read it. Worker rows SHALL not appear in the node view, and node rows SHALL not appear in the worker view.

#### Scenario: Workers and nodes stay apart

- **WHEN** a worker over HTTP leases through a started node
- **THEN** `GET /workers` lists the worker and `GET /nodes` lists only the node
