# 0102. Projections: rows an app shapes from its actors

Date: 2026-12-12

## Status

Proposed (`projection-store`, with `app-projections`). Adds tables to the store (migration 14). Every guarantee stays
as it is: a projection never takes part in a turn.

Amended 2026-12-25 (task `L02`): the store tells two lives of an actor apart by a number that it gives each life
(migration 18), next to the creation time. The creation time alone is the same for two lives when the clock stands still
or steps back; then a late result of a deleted actor was stored for the one created after it, and no scan found it.
Where the text below names the creation time, read the life.

Amended 2026-12-26 by [ADR 0124](0124-projections-find-their-types-by-contract.md): a projection also takes registered
types by their contract; a read has more conditions and can count; rows that stay the same are not written again and
send no hint.

## Context

An app with a screen needs lists that no single actor holds in the right shape: one actor that becomes many rows,
lists over several types, rows that need a file. Reading the full state of every actor per request costs about 0.5 s
at 5,000 runs. Factory kept such lists in memory from the change hints and removed them again: about 1,300 lines, and
the browser could hear of a change before the list had it. The owner chose on 2026-12-12 that the app shapes the rows
and Cicada stores them (P2), soon after the commit (T2), and that a removed actor's rows go with it (H1).

## Decision

- A projection is a named function from one actor of its source types to any number of rows, each with a key unique
  for that actor, an `i64` order and string filter fields. It has a version; raising it rebuilds.
- Cicada runs it outside the turn, after a commit changed a source actor, on every node with a store that declares it,
  and replaces that actor's rows in one transaction. The store writes only a result made from the actor's current
  life and not older than the last it wrote for it, and none for a version below a complete one: no lease. A busy
  actor's rows may lag by one call.
- Nothing is missed without a log: per projection version and source actor the store keeps the creation time and the
  actor version last handled, and a scan finds every actor that differs. A change hint only makes it sooner; a
  restart, a missed hint and a new version are the same case. An actor's delete removes its rows in its transaction.
- A new version builds beside the old one; readers take the newest complete version; completing it removes the older.
- An error for one actor keeps its old rows and is tried again later.
- Over HTTP (`projection-api`, `projection-changes`), a node serves the projections it declares:
  `GET /projections` with their status, `GET /projections/{name}?filter=<field>=<value>&order=&limit=&cursor=` with
  `{version, complete, items: [{source, key, ord, row}], next}`, `GET /projections/{name}/schema` with
  `{version, schema}`, and `GET /projections/{name}/changes`, Server-Sent Events of `resync` and
  `changed {source}`, sent by the node's own runner only after the rows that reads serve changed. The filters, the
  schema, the status and the hints are the serving node's; the rows are the version reads serve, which another node
  may have built, and a page says its version. A cursor of a version no longer read is `409`. An operator removes a
  projection the serving node does not declare with `DELETE /projections/{name}` (`projection-remove`).

Not promised: complete rows for a version completed by a scan that ran across an operator's removal of the projection
(until the next scan of a node that declares it), rows in the same commit as the actor, reading one's own write, any
order across actors, history after an actor is gone, rows made from several actors, sums and counts.

## Consequences

- Migration 14 adds `projections`, `projection_sources` and `projection_rows`; additive.
- Each node that declares a projection does its work; many nodes repeat it. A lease can come later.
- Every delete of an actor also deletes its projection data.
- A projection an app no longer declares keeps its rows until an operator removes them (`projection-remove`).
