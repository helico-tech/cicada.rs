# Proposal

## Why

The batch gate of 0.35.0 (2026-12-12) failed once in `a_worker_on_the_store_does_not_read_the_config_file`
(`crates/cicada-app/tests/worker_http.rs`): "timed out waiting for the store worker registered its type" after 10 s of
real time. Alone, and in five runs of its whole file, it passes in well under a second. The test opens a new SQLite
`Store` every 20 ms while the worker registers on the same file, under the gate's full load; the same file held the
flaky `a_hook_error_stops_the_worker_and_exits_1` before. A gate that fails on a flake costs a whole run.

## What Changes

- Find why the registration can take over 10 s under load (likely the poll's repeated opens and closes of the SQLite
  file contending with the worker's write), and fix that cause in the test: for example one store opened once and
  polled, or a wait on what the worker reports. No change to `cicada-app` itself unless the cause is there.
- Check the other tests of `worker_http.rs` that poll a SQLite file the same way.

## Lane

Lane: fast

## Out of scope

- Raising the time limit alone.

## Order

After `sandbox-process-group`. Before `sandbox-runner`.

## Impact

Crates: cicada-app.

Tests only.
