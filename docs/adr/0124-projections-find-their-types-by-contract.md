# 0124. Projections find their types by contract, and rows are filtered and counted

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M06). Amends [ADR 0102](0102-projections-rows-an-app-shapes.md): where a projection finds its
sources, what a read can ask, and when a write writes rows and sends a hint. No guarantee, wire format or schema
changes.

## Context

A projection named its source types once, in its code. So the list of flow runs showed only the flows that a host
named, without a sign of the others, and a flow that a worker registers later was never in it. A read could filter by
one value per field: no prefix, no labels, no time window and no counts. And every commit of a source wrote all its rows
again and sent a hint, also when they were the same. A container's actor commits a turn every 2 seconds.

## Decision

- **Sources.** `Projection::takes(&Contract) -> bool`, false by default: every registered type it takes is a source too,
  whoever hosts it. Each scan reads the registered types first and asks for each of them.
- **A new type.** A hint of an actor whose type was not registered at the last scan starts a scan at once. A type is
  registered before any actor of it exists, so that scan sees it. A changed contract counts from the next scan, within
  60 seconds. The rows of a type that is no longer taken stay until its actors are deleted, as with a source dropped
  from the code.
- **Reads.** A read takes, besides one value of a filter field: up to 100 values of a field, a prefix of the address,
  labels and the parent of the source, a range of the order, and one version, complete or not. All conditions hold
  together. Labels and the parent are read from the actor itself, so they are never behind.
- **Counts.** A count gives the number of rows for each set of values of the filter fields it is by, at most 1,000
  groups. It reads the rows it counts.
- **Equal rows.** The store compares. When the actor has the same rows already, it records only the version of the
  source.
- **Hints.** A node sends no hint when a source's rows stayed the same. Another node may have written the rows first;
  then this node finds them equal, but its own readers have not heard of them. So each node remembers in memory the last
  rows it saw of up to 10,000 actors, as a hash, and is silent only when those rows were surely there all the time. When
  it does not know, it sends one: a hint too many costs a read, a missing one leaves a screen old.

## Consequences

- Each scan reads all registered types with their contracts, also for a projection that takes none.
- Nodes with different code of `takes` take different types. The rows are the sum of what each writes.
- An actor of a taken type whose `rows` fails keeps the version from completing, as an actor of a named type does.
- SQLite reads a page in the order of the index whatever the conditions, and passes over the rows that do not match. A
  page of a rare value at 10,000 rows takes about 10 ms. PostgreSQL chooses by its statistics.
- `GET /projections` lists as `sources` the types that are named and those the last scan took.
- The routes do not have the new conditions yet.

## Not chosen

- To store each type with its projections: every node would need to agree on them, and a scan finds them in one read.
- Labels and the parent as columns of the rows: a second copy, and a migration, for what one lookup per row gives.
- Counters that each write keeps up: they lock rows that every writer shares, and must be right after every failure.
- To send a hint only from the node that wrote the rows: readers of the other nodes would not hear of the change.
- To keep the last hash in the store: a write per source, where a hint too many after a restart does no harm.
