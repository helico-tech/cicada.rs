# Docs handoff for worker-store-test-timing

Version: none. Tests only; it rides with the next batch and is not released on its own. No API, wire format, contract
hash, store schema, guarantee, CLI or HTTP route changes.

## What changed

None for users. The change fixes two flaky tests of `crates/cicada-app/tests/worker_http.rs`, not behaviour:

- `a_worker_on_the_store_does_not_read_the_config_file` sets up the SQLite file with one `Store` before the worker
  starts and polls the registered types through that store, instead of opening a new store every 20 ms while the
  worker opens the same new file. Two opens that set up a new SQLite file at the same time can fail at once with
  "database is locked" (an immediate `SQLITE_BUSY`, not after the busy timeout); when the worker's open lost, the worker
  ended and the poll ran out its 10 s. The wait now also ends when the worker ends, and the test then fails with the
  worker's error.
- `a_hook_error_stops_the_worker_and_exits_1` lets a lease request that was in flight when the worker stopped reach the
  server before it counts the leases; the stop ends the polling loop, but the server could record its last request
  after the command returned.

Why no prose: no guide, guarantee row, doctest, link or skill route names these tests or the race. `SqliteStore::open`
already documents `Unavailable` "when the file cannot be opened or is locked".

## Blocking

None. No protected file changes.

## Status

Under load (24 CPU hogs and 6 fsync loops): before the fix, the store test's worker failed at the open in about 1 of
1000 runs and two opens of a new file failed 2 to 5 times in 1000; the hook test failed 5 of 300 runs. After it: the
store test passed 3000 of 3000, the hook test 600 of 600, and the whole file 20 runs in a row and 200 of 200 more.
