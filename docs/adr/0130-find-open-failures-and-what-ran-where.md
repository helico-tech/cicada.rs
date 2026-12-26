# 0130. Find the open failures, and what ran where

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M11). Adds filters to the listing of
[ADR 0117](0117-outcomes-of-one-actor.md) and to `GET /messages`, and fields to outcomes, messages and turns. The schema
moves to version 25. No guarantee changes.

## Context

Somebody on call has three questions that the API could not answer. Which failures still need work? The store marks a
failure that was retried, but no answer showed it, and no filter asked for it. Which node ran this message, and how
long did it take? The outcome did not say. What waits because there are too few nodes? `GET /messages` lists every
pending message in the order of address. A request that went through ten actors could not be followed by its correlation
id without reading everything.

## Decision

- **The marks.** An outcome shows `retriedBy`, the latest copy that a retry sent, and `dismissedAt`, the time at which
  an operator set the failure aside. An outcome is *handled* when it has one of the two; a failure without them is
  *open*. The call that sets `dismissedAt` is that of
  [ADR 0135](0135-dismiss-failures-and-retry-by-the-list.md). An outcome made again under an old id, after
  the retention of the earlier one, starts without marks.
- **What ran where.** A claim writes its time to `actors.claimed_at`. The commit writes that time and the owner of the
  lease to the outcome of the turn's own message, as `startedAt` and `node`. A message that no turn ended has neither:
  one cancelled while it waited, a purged one, and one that failed at the claim limit. The node that finds the limit is
  healthy and ran nothing, so its name would send an operator to the wrong machine. A renewal does not move the start.
  After a lost lease the start is that of the claim that ended the message. Every end of a lease clears
  `actors.claimed_at`.
- **Filters of `GET /outcomes`:** `until`, `handled`, `correlationId`, `messageType`, `errorContains` and `node`.
  `errorContains` compares the text as it is, with upper and lower case, and has no pattern characters.
- **Filters of `GET /messages`:** `messageType`, `correlationId` and `overdue`. `overdue=true` gives the first message
  of each actor that is due while no turn runs and the actor is not paused, the longest due first. The messages behind
  it wait for it anyway. This order has cursors of its own, `micros:address`; the cursor of the other order is `400`,
  and the other way round.
- **Bounded pages.** A filter without an index would read the whole history for one rare hit. So a page looks at no
  more than 10,000 rows, and then ends with what it found and a `next` after the last row it looked at. A page may be
  short or empty while `next` is set. This holds for `messageType`, `errorContains`, `node`, `handled` in every form but
  the open failures, and `overdue` with `correlationId`. The bound counts the rows that the other filters leave.
- **Indexes.** `outcomes_open` holds only the open failures, in the order of the listing. The correlation id has an
  index on `messages` and one on `outcomes`. On PostgreSQL these are B-trees on a digest of the id,
  `hashtextextended(id, 0)`: a correlation id may have 1000 characters of 4 bytes, and a B-tree refuses such an entry
  and with it the commit of the turn. A statement compares the digest and the id, as two ids can share a digest. The
  index gives no order, so the rows of one id are read and sorted.
- **Plans.** PostgreSQL plans the statements of the two listings with their values at every execution. A statement that
  stays prepared gets one plan for all values after some executions on a connection. That plan does not know the limit,
  so it reads and sorts the whole table for a page: with 1,000,000 outcomes a page went from some milliseconds to
  seconds.
- **The clients check the answer.** An older server ignores a filter it does not know. The clients in Rust and
  TypeScript refuse an answer that shows it: an item which the filter leaves out, outcomes without the marks when
  `handled` was asked for, and for `overdue` two messages of one actor or not the longest overdue first. An answer that
  a newer server could have given as well, such as one message, passes.
- **An empty text filter is refused** by the server, as leaving it out would list everything. The TypeScript client
  leaves empty values out of a query, so it refuses one of these filters itself.

## Not chosen

- A hash index on the correlation id: PostgreSQL searches all rows of an id at every insert of another one, and a chain
  of messages shares one id. See the numbers below.
- An index of the digest with the time and the id of the message, to read the outcomes of one id in order: it is more
  than twice as large, and PostgreSQL did not use the order before it had statistics.
- `md5` as the digest: it fails on a PostgreSQL in FIPS mode.
- The start of a turn with its epoch, so that the start of an earlier turn never shows: one more column for one rare
  case during a rolling deploy.
- An index for the message type, the error or the node: each costs a write in every commit, for a question that is
  asked now and then. A type and an error are mostly asked of the open failures, which are few.
- The 10,000 rows as a setting: nobody has a reason to change it yet.
- A field in the answer that says why a page is short: `next` says all that a client needs.
- `CREATE INDEX CONCURRENTLY` on PostgreSQL: it cannot run in the transaction of a migration, and leaves an invalid
  index when it fails, which a node would have to find and repair at its start.
- `overdue` for every overdue message: it would need an index on the delivery time, written at every send.
- The duration as a field: it is `finishedAt` minus `startedAt`.

## Consequences

- Migrations 21, 24 and 25 build one index each while writes to the table wait and reads go on. The columns have
  migrations of their own, 20, 22 and 23: `ALTER TABLE` keeps out the reads too, and in one transaction with an index it
  would do so until that is built ([upgrading](../how-to/upgrading.md#upgrade-to-0420)). None locks two tables, as it
  can then deadlock with a read that takes them in the other order, and the first new node would not start.
- The build on PostgreSQL 17.5 in a container on a laptop, for 1,000,000 outcomes of about 400 bytes:

  | Index of the correlation id | Each outcome its own id | One id for all |
  | --- | --- | --- |
  | B-tree on the digest (chosen) | 0.4 s, 21 MB | 0.4 s, 7 MB |
  | Hash index | 1.0 s, 32 MB | 322 s, 47 MB |

- The first page of an id with 1,000,000 outcomes takes 2 to 4 seconds, as all of them are read and sorted. A time does
  not help, as the index has none; an id with few rows takes less than a millisecond.
- A client that stops at the first page with fewer items than `limit` misses items. It must stop when `next` is null.
- A running node of schema version 19 writes neither a node nor a start to an outcome. While nodes older than 0.42.0
  still run, a turn that such a node claimed has no start, or the start of an earlier turn of that actor; from the
  moment that every node is on 0.42.0, each turn that starts has its own. An example is a turn whose lease ran out on a
  newer node: the start stays in the row when an older node is the next to claim the actor.
