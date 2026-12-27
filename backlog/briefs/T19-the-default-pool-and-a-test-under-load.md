# T19 — No false warning about the pool, and no race in the tests of the flow commands

Source: the work loop, 2026-12-27: the trial of T18, and the red gate on `66f5f1e5`. Both stand before the release of
0.42.0.

## Problem

1. Every stock server on PostgreSQL logs at its start that its pool has 20 connections and needs 22. The default
   (`Settings::pool_size` in `crates/cicada-app/src/settings.rs`) is the larger of 20 and the concurrency plus 4; what a
   node needs, and warns about (`crates/cicada-core/src/runtime/system.rs:111`), counts its projections too. A user who
   set nothing gets a warning about it.
2. `a_run_is_read_signalled_and_cancelled_from_the_command_line` in `crates/cicada-app/tests/flow_routes.rs:105` gives a
   run 500 ms to come to its first `step.signal`. On a busy disk that takes longer: the gate was red with
   `… is still running` in place of `…, waiting for approval`. With eight runs of the whole file at once it fails on the
   commits before the batch as well, so the test is wrong and not the code.

## Change

- The default pool is what the node needs by the same count that the warning uses, and at least the default of the store.
  One function counts, for the default and for the warning. A pool that the user set stays as it is, with the warning.
- The test waits until the run waits for `approval`, and then checks the text of a wait that times out. The other tests
  of the file that hang on a time of the machine in the same way are mended too: run the whole file 16 times at once and
  look at what fails. No check is weakened, and no limit is only made longer where a condition can be awaited.

## Done when

- [x] A test: a node with default settings, with the lists of the stock server, does not warn; the pool grows with the
      concurrency and with the projections; a smaller pool that was set still warns.
- [x] The stock server on PostgreSQL, started by hand with its defaults, logs no warning.
- [x] The whole file `flow_routes.rs`, 16 at once, five times over, passes; the report has the counts before and after.
- [x] `docs/operations.md` (Sizing), `docs/reference/stores.md`, the help of the setting and what T18 wrote on the pool
      in `docs/how-to/upgrading.md` say what is so. `docs/reference/stores.md` on `socket_timeout`: the work and the
      commit of a transaction are timed apart.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-app --all-features
cargo test -p cicada-server
CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui
CICADA_UPDATE_CLI=true cargo test -p cicada-server
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

A pool shared by several nodes. The default of the store itself.
