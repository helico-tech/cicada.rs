# Docs handoff for flow-over-http-e2e

Version: none; this change is not released on its own.

## What changed

None for users: no public library API, wire format, guarantee or command line changes. The change adds test types and
a test only:

- The sample service's E2E types gain the test flow `e2e.flow` (`E2eFlow`, input `E2eFlowInput { counter, child }`,
  output `u32`, the constant `FLOW_SLEEP` of 2 s) in `sample-service/src/e2e.rs`, in the catalog of both sample
  binaries, with its contract snapshot `sample-service/tests/contracts/e2e.flow.json`.
- `SampleExecutorTest` gains the step `a_flow_runs_in_the_worker_over_http`: a durable flow with a sleep and a child
  run runs entirely in `cicada-sample-executor worker --server`. `e2e/README.md` describes it.

## Blocking

None.

## Status

No prose to write. Checks run on the final code: `cargo fmt --all --check`; `cargo clippy -p cicada-sample-service
-p cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test -p cicada-sample-service --all-features` (41
passed); `cargo test -p cicada-e2e` without Docker (1 passed); `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo
test -p cicada-e2e` (7 of 7 steps passed, twice).
