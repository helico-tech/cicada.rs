# A23 — The conformance suite in real time holds on a busy machine

Source: the builders of F05 and A16, 2026-12-24.

## Problem

The conformance suite runs on virtual time and, for SQLite, PostgreSQL and the in-memory store, once more on the real
clock. There a case counts in ticks: 150 ms on SQLite (`crates/cicada/src/tests/conformance/sqlite.rs:161`), 50 ms in
memory (`in_memory_real_time.rs:24`), and PostgreSQL's own (`postgres.rs:41`). A case assumes that a few calls of the
store take less than some ticks. On a busy machine they do not.

In one run of the workspace at a load of about 50 on 18 cores, five cases of SQLite failed, all in real time:
`s1_to_s10.rs:1399` (a message due in 10 ticks was already due), `:1865` (an outcome was already past its retention),
`:1949` (a listing missed failures that retention had taken), `:2098` and `robustness.rs:359`. Alone they pass. A16's
builder saw `s10_failures_are_listed_by_prefix_and_since_with_paging_within_retention` fail once in the same way.

The gate runs beside builders and reviewers. A test that fails for want of time makes it red and hides what comes after.

## Change

A real-time case tells "the store is wrong" from "the machine was too slow", and only the first is a failure. Ways to
look at:

- the environment measures how long a case took between two of its waits; when that is more than the ticks it relied on,
  the case runs again on a fresh store with a longer tick, a few times at most;
- or a longer tick for the few cases that assume that something has *not* happened yet.

A longer tick for all of them is not wanted: the suite in real time would take that much longer.

## Done when

- [ ] The conformance suite passes 20 times in a row on SQLite, in memory and on PostgreSQL beside a load that at least
      doubles its time.
- [ ] A fault in the store still fails a real-time case, shown with one put in on purpose (not committed): an outcome
      removed too early, a message claimed too early.
- [ ] Alone, the suite takes no longer than before; both times are in the report.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features conformance
```

## Out of scope

The tests on virtual time. Other crates.
