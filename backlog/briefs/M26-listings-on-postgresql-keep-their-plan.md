# M26 — Listings on PostgreSQL keep their plan

Source: found by the reviewer of M11 on 2026-12-26, measured at 1,000,000 outcomes.
Read first: `crates/cicada-core/src/store/postgres/store.rs` and `read_tests.rs`; ADR 0124, 0128 and 0130.

## Problem

PostgreSQL plans a prepared statement with its values for the first five executions, and then may keep one generic plan
for all values. For a listing with a limit and a filter that generic plan can read and sort the whole table: pages of
the outcomes went from 4 ms to 2 s, and one failed on the 30 s timeout. M11 mends the outcomes and the pending
messages. The other listings are built the same way: the actors, the rows of a projection and their counts, and with
them the list of flow runs, the watches and the stats. The plan tests explain a statement with the values of one
execution, so they never see the generic plan.

## Change

- Measure every other listing and count of the PostgreSQL store at 100,000 rows or more, after more than five
  executions on one connection. The ones that get slower are planned with their values, as M11 does it.
- One helper runs such statements, so that a new listing cannot forget it.
- The plan tests look at the plan that a statement has after many executions.

The statements of a turn (claim, commit, send) stay prepared: planning them each time would cost every message.

## Done when

- [ ] A table in ADR 0130 or a new ADR: each listing, its time on the first pages and after 20 executions, before and
      after the change.
- [ ] A test for each changed listing that fails before the change.
- [ ] The cost of a turn is the same as before, measured.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core --all-features
cargo test -p cicada-examples --test docs
```

## Out of scope

SQLite, which plans once and without the values; new indexes, unless a listing has none that fits: then a finding.
