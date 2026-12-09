# Proposal

## Why

Factory's answer of 2026-12-09 to the open request-cost question of ADR 0095: with the layout of 0.33.2, the log
archiver makes about one LIST request per second per running container (4 requests per 2 s round, 2 of them lists,
also when idle). Factory asks for a per-node cache of the last page key in the first version it uses, so that an
append without a conflict costs about 3 requests and no LIST. Factory runs at most 4 containers at once per node,
mostly for minutes, and moves to the object store only when a second node with Docker comes (Factory issue 0159).
This is part of the ask the owner took (E1); the picks are the loop's.

## What Changes

- `ObjectOutputStore` keeps, per container and in memory on its node, what it last learned of the log's end: the
  generation id, the last page key, its cursor and the line count. An `append_logs` whose `after` equals the cached
  cursor creates the next page directly, then re-reads the generation as today; a collision, a changed generation or
  a cache miss falls back to today's listing path, so the guard and every rule of ADR 0095 stay as they are.
- `log_end` and the idle round of the archiver cost fewer requests where the cache can answer safely.

## To decide

- What `log_end` may answer from the cache across nodes, where another node may have appended: a stale end must
  only ever lead to a `Conflict`, never to a lost or repeated line.
- How big the cache gets and when an entry goes: `remove`, a `Conflict`, a size bound.
- The new request table, and the request-count test.
- Whether ADR 0095 needs a new ADR beside it (the layout does not change).

## Out of scope

- `expire` (`object-output-store-expire`).

## Order

After `object-output-store-azure`. Before `object-output-store-expire`.

## Impact

Crates: cicada-containers.
