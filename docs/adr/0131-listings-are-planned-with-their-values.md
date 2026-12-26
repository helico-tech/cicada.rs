# 0131. Listings on PostgreSQL are planned with their values

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M26). Extends the plans of
[ADR 0130](0130-find-open-failures-and-what-ran-where.md) from two listings to all of them. No guarantee, wire format or
schema changes.

## Context

A connection keeps the statements that it ran, so that PostgreSQL does not parse and plan them each time. PostgreSQL
plans such a statement with its values for the first five executions. Then it may keep one plan for all values. That plan
knows neither how small the limit is nor how rare a value is. So a listing could be fast on a new connection and slow a
minute later. ADR 0130 found this for the outcomes and the pending messages, where a page went from 4 ms to 2 s.

## Decision

- **Every listing and count is planned with its values, at every execution.** The transaction asks for it:
  `SET LOCAL plan_cache_mode = force_custom_plan`, sent together with its `BEGIN`, so it costs no round trip.
- **A transaction states what it does.** `Access::Write` writes, `Access::Lookup` reads rows by their key or a small
  table, and `Access::Listing` is every other read. A new listing cannot start without this choice, and its statements
  need nothing of their own. The two listings of ADR 0130 use it too, in place of statements that are never kept.
- **A turn stays as it was.** Send, claim and commit are writes, and the reads of a node between turns are lookups. Their
  statements keep one plan. The messages caused by a message are found as a listing, and then read by their ids as
  lookups.
- **The tests look at the plan after many executions.** One test opens connections that ask PostgreSQL for one plan for
  all values, and fails for each listing that gets it. The tests that explain a statement run it eight times first.

## Measurements

PostgreSQL 17.12, a server for these measurements alone, on a laptop that did other work too, so differences of a few
milliseconds are noise. Each table has 100,000 or 1,000,000 rows, and a page has 100. *First* is a page on a new
connection, before the change; with the change it takes the same. *Before* and *after* are the same page after 20
executions of the statement on one connection, with these or with other values, whichever was slower. Each number is the
best of five, in milliseconds. Each listing shows the values that gained most.

| Listing | First, 100,000 | Before | After | First, 1,000,000 | Before | After |
| --- | --- | --- | --- | --- | --- | --- |
| Actors | 0.6 | 0.6 | 0.6 | 0.6 | 0.6 | 0.6 |
| Actors with their state | 1.4 | 1.5 | 1.2 | 1.3 | 1.6 | 1.2 |
| Actors with a common label | 2.1 | **7.5** | 1.4 | 1.7 | 1.6 | 1.3 |
| Children of an actor | 0.4 | 0.5 | 0.3 | 0.5 | 0.3 | 0.3 |
| Watches of a watcher | 0.6 | 0.9 | 0.6 | 0.8 | 0.9 | 0.6 |
| Mailbox of an actor | 0.4 | 0.3 | 0.4 | 0.3 | 0.6 | 0.3 |
| Messages caused by a message | 15 | 21 | 28 | 74 | 80 | 64 |
| Running turns of a node | 0.4 | 0.6 | 0.6 | 1.9 | 2.2 | 1.2 |
| Stats | 19 | 17 | 21 | 151 | 176 | 127 |
| Rows of a projection | 1.2 | 1.1 | 1.2 | 1.1 | 1.2 | 1.0 |
| Rows, a value that no row has | 0.6 | **22** | 0.6 | 0.5 | 0.5 | 0.4 |
| Rows, one of two values | 3.5 | 3.7 | 3.8 | 3.6 | 6.2 | 2.6 |
| Rows under a prefix | 1.2 | 1.5 | 1.4 | 1.3 | 1.4 | 1.2 |
| Rows with a common label | 2.1 | 2.3 | 2.4 | 4.1 | 4.0 | 1.9 |
| Rows of a parent with many children | 3.1 | **10** | 2.8 | 3.9 | **63** | 2.4 |
| Rows in a range | 1.2 | 1.3 | 1.2 | 1.1 | 1.0 | 0.9 |
| Count of all rows | 19 | 18 | 17 | 114 | 109 | 113 |
| Count, a common value | 22 | **40** | 20 | 123 | **338** | 116 |
| Count, one of two values | 18 | **45** | 18 | 112 | **164** | 117 |
| Count under a prefix | 21 | **53** | 19 | 120 | **531** | 166 |
| Count, a rare label | 0.9 | **11** | 0.8 | 0.6 | **4.1** | 0.5 |
| Count, a parent with many children | 14 | 8 | 11 | 73 | 63 | 74 |
| Count in a range | 17 | **38** | 17 | 103 | **363** | 127 |
| Actors a projection has to read | 17 | 27 | 21 | 180 | 202 | 153 |
| Types a projection has handled | 0.4 | 0.6 | 0.4 | 0.5 | 0.4 | 0.4 |
| Outcomes (ADR 0130) | 2.3 | 2.2 | 2.6 | 2.4 | 2.5 | 1.7 |
| Open failures (ADR 0130) | 2.6 | 2.0 | 2.1 | 2.3 | 2.3 | 1.7 |
| Pending messages of a type (ADR 0130) | 3.6 | 3.8 | 3.7 | 4.1 | 4.0 | 2.7 |

The list of flow runs and its counts are reads of the rows of a projection.

A turn costs the same: 8,020 round trips for 200 turns, before and after. The medians of 5,000 turns, in three runs that
took turns, in milliseconds:

| | Send | Claim | Commit |
| --- | --- | --- | --- |
| Before | 0.39, 0.83, 0.72 | 0.41, 0.89, 0.76 | 0.72, 1.56, 1.36 |
| After | 0.44, 0.64, 0.41 | 0.46, 0.69, 0.43 | 0.84, 1.24, 0.76 |

## Consequences

- PostgreSQL plans each statement of a listing each time. In the table that is too little to see.
- For one count, the rows of a parent with many children, the one plan was the better one, by about a tenth.
- The setting exists from PostgreSQL 12 on, so the store needs that version. It refuses an older server when it opens,
  before any migration: the migrations would work there, every listing would fail, and an older node could not open the
  database again. The version is what the server tells at the connect, so the check costs no round trip.
- The setting ends with the transaction, so a connection pooler that hands out connections per transaction can stay.

## Not chosen

- Only the listings that got slower: which ones do depends on the data and its statistics. At 100,000 rows other ones
  got slow than at 1,000,000.
- Statements that are never kept, as ADR 0130 had them: each one costs a round trip more, and each new statement has to
  remember it.
- `plan_cache_mode` for the whole connection: every statement of a turn would be planned each time.
- A check in the code for the word `LIMIT` in kept statements: a count has none.
