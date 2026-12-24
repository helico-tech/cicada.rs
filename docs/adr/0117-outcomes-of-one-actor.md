# 0117. The outcomes of one actor, and one query for the listing

Date: 2026-12-24

## Status

Accepted (2026-12-24, task A35). Adds a parameter to the listing of
[ADR 0014](0014-management-reads-and-type-removal.md) and replaces the Rust half of
[ADR 0115](0115-outcomes-newest-first.md). No guarantee and no schema changes.

## Context

`GET /outcomes` filtered by a prefix of the address only, so "the last ten outcomes of `order/7`" also gave those of
`order/71`. The terminal UI dropped these itself: for a quiet actor beside a busy one with a longer key it read up to 10
pages of full outcomes every 2 seconds, and showed nothing when the busy one had more. In Rust the read had two methods
with five positional arguments each, most of them `None`.

## Decision

- `GET /outcomes` takes `address`, the one actor at that address. A value that is no address is `400`, and so is
  `address` together with a non-empty `prefix`; the detail says why. Cursor, order and the other filters stay as they
  are.
- In Rust `outcomes` of `ActorSystem` and `ActorClient` takes one value, `&OutcomesQuery`, with the filters, the order,
  the cursor and the page size. `outcomes_newest_first` goes. The TypeScript client has `actor` in its filter, which
  takes a reference or an address as its other calls do, and `cicada get outcomes` has `--address`.
- The stores read one actor through the index `outcomes_by_actor`, in order, so a page of a busy actor reads a page of
  rows and sorts nothing. With a status SQLite goes by status when the actor has more than 10,000 outcomes, or when the
  status is `failed`, as for a prefix. PostgreSQL's planner chooses, and may read and sort the rows of an actor that has
  few.
- An older server ignores `address`. The clients refuse an answer that holds an outcome of another actor and say which
  version the server needs. The terminal UI then reads by prefix and drops the longer addresses.

## Not chosen

- `GET /actors/{type}/{key}/outcomes`: outcomes outlive their actor, and the filters and pages are those of `/outcomes`.
- A response header as for the label filter (ADR 0098): each outcome names its actor, so the answer itself shows whether
  the filter was applied.
- `address` as the winner over `prefix`: a client that sends both has a mistake, and would not learn of it.

## Consequences

- Every Rust caller of `outcomes` changes ([upgrading](../how-to/upgrading.md#upgrade-to-0410)).
- Turns and messages still filter by prefix only.
