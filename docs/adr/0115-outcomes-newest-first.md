# 0115. Outcomes, the newest first

Date: 2026-12-24

## Status

Accepted (2026-12-24, task A21). Adds a parameter to the listing of
[ADR 0014](0014-management-reads-and-type-removal.md). No guarantee and no schema changes.
[ADR 0117](0117-outcomes-of-one-actor.md) replaces `outcomes_newest_first` in Rust by one query value, and gives the
terminal UI a filter on the address.

## Context

`GET /outcomes` lists from old to new. "The last ten outcomes of this actor" took a walk through all pages, and the
terminal UI showed the oldest 1,000 outcomes of a busy actor as if they were its newest.

## Decision

- `GET /outcomes` takes `order`: `asc`, the default, or `desc`, the exact reverse. Another value is `400`. The names are
  those of `GET /projections/{name}`.
- The cursor stays `micros:id`, a place without a direction or filters. A client sends the same `order` and filters with
  it, as for projection rows.
- In Rust it is a second method, `outcomes_newest_first`, on `ActorSystem` and `ActorClient`, so no caller of `outcomes`
  changes. The TypeScript client has `order` in its filter and `cicada get outcomes` has `--desc`.
- The stores read the actor at the very address apart from those with a longer one, in order through
  `outcomes_by_actor`, so without a status the first page of one actor reads a page of rows in either order.

## Not chosen

- An order in the cursor: a cursor sent without `order` would go on by itself, but one sent with the other `order` would
  need a refusal of its own, and the filters have the same trap already.
- A sixth parameter of `outcomes`: it breaks every caller for a value that nearly all leave at the default.
- The header that `GET /actors` answers for an applied label filter: a client that meets an older server gets the oldest
  outcomes, as it did before, and each has its time.

## Consequences

- An older server ignores `order` and answers the oldest first.
- The prefix still matches longer addresses. The terminal UI drops those itself and reads at most 10 pages for it.
