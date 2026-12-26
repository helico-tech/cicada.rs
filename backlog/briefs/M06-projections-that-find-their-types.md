# M06 — Projections find their types by contract, and rows can be filtered and counted

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: flows.md, points 1 and 5, GET /flows/stats; containers.md, GET /containers.

## Problem

A projection names its source types once. So the list of flow runs shows only the flows that a host named, without a
sign of the others. And rows can be filtered only by one value per field: no prefix, no labels, no time window, no
counts.

## Change

- `Projection::takes(&Contract) -> bool`, false by default: every registered type it takes is a source too. A hint of
  a type that the runner has not seen starts a scan at once.
- `RowsQuery` and `read_rows` get: several values per filter field, an address prefix, labels and the parent (by
  `EXISTS` on `actors`), a range of the order, and a read of one given version, complete or not. A new read counts the
  rows by filter fields.
- `replace_rows` compares: when the rows are the same it writes only the version of the source and sends no hint. A
  container's actor commits a turn every 2 seconds and needs this.
- All of it on SQLite, PostgreSQL and in memory, with cases in the conformance suite. An amendment to ADR 0102, as an
  ADR.

## Done when

- [ ] Tests of the runner: a type registered late appears without waiting for the next scan; one that is removed or
      changes its contract; two projections that take the same type.
- [ ] Conformance cases for each filter alone and together, with pages, on every store.
- [ ] A test: an actor whose rows stay the same sends no hint of the projection.
- [ ] The query plans of a page and of a count are checked on PostgreSQL and SQLite with some thousand rows; the
      numbers are in the report.
- [ ] `docs/architecture.md` and `docs/guide/core.md` say how a projection finds its types.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core
cargo test -p cicada-core --all-features
```

## Out of scope

Any route, and `FlowRuns` itself: M07.
