# Proposal

## Why

Durable flows (`FlowActor<F>`) run in any worker, also in a worker over HTTP (`cicada worker --server`), since a flow
is one more actor type. But only the in-process `TurnSource` tests them: no test runs a flow's journal, its durable
sleep, a request and its `Reply`, or the outcome sent to a caller, through the HTTP turn routes. The E2E suite has no
flow at all; the sample's `flows.onboarding` waits a minute, too long for E2E.

## What Changes

- A small test flow `e2e.flow` in the sample service's E2E types (`sample-service/src/e2e.rs`), in the catalog of
  both binaries. Its input names a counter and, optionally, a child run. A run sends one `Step` to its counter
  (`e2e.counter`, created by the send), sleeps 2 s durably, then, when it has a child, starts the child with
  `Step::request_flow` and waits for the child's outcome. It returns the number of runs in its chain: 1 without a
  child, the child's output + 1 with one.
- A new step of `SampleExecutorTest` (`e2e/tests/suite/sample_executor.rs`): the executor also hosts `e2e.flow`; the
  harness creates a parent run with a child and sends it `Continue`. The parent and the child end `done`, the parent
  with output 2, so the child's `FlowDone` reached the parent as its `Reply`; both counters hold one step run under
  the worker id; and the parent took at least 4 s (two sleeps of 2 s), so no sleep woke early. Only the executor hosts
  `e2e.flow` (the server has `--types none`), so every flow turn ran in the worker over HTTP.

## Out of scope

- Flow behaviour itself, flows on store nodes, and `flows.onboarding`.
- A flow in the referee `cicada-conformance` or the worker rules (ADR 0089).

## Lane

Lane: fast

## Order

After `container-ulimits`.

## Impact

Crates: cicada-sample-service, cicada-e2e.

`sample-service/src/e2e.rs` and `catalog.rs`, the sample's contract snapshots (`sample-service/tests/contracts`),
`e2e/tests/suite/sample_executor.rs` and `e2e/README.md`. No public library API, wire format or guarantee changes;
no release on its own.
