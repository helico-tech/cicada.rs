# Tasks

Fast lane (test types of the sample service and an E2E step). Version: none (leave every version place and
`CHANGELOG.md` alone).

- [x] 1. **The flow.** In `sample-service/src/e2e.rs`, add the flow `e2e.flow` (`E2eFlow`, run with `FlowActor`):
  input `E2eFlowInput { counter: String, child: Option<String> }` (camelCase JSON), output `u32`. Its code: send
  `CounterMsg::Step { seq: 1, hold_millis: 0 }` to `e2e.counter/<counter>`, creating it with its default state when
  absent (the flow's create target of a send); `sleep` 2 s (a public constant); when `child` is set, `request_flow`
  the run `e2e.flow/<child>` with the input `{ counter: "<counter>-child", child: None }` and return its output + 1,
  else return 1. Read `crates/cicada-actors/src/flow.rs` for the exact `Step` calls; give every step a fixed id.
  Update the module comment's list. Add it to `Catalog::build` in `catalog.rs` next to the other E2E types. Verify:
  `cargo test -p cicada-sample-service`, with the new contract snapshot written by `CICADA_UPDATE_CONTRACTS=true`
  and committed; a unit test with `TestActors` (virtual time) runs a parent with a child to `done` with output 2.
- [x] 2. **The E2E step.** In `e2e/tests/suite/sample_executor.rs`, add `e2e.flow` to the executor's `--types`, fix
  the type lists the class checks (registered types, the worker's hosted types), and add the step
  `a_flow_runs_in_the_worker_over_http` before the SIGTERM step: create `e2e.flow/flow-<run id>` with the input
  `{ counter: "flow-<run id>", child: "flow-<run id>-child" }`, send `FlowMsg::Continue`, wait (up to 60 s) until the
  run is `done`; assert the output is 2, the child run is `done` with output 1, both counters hold exactly one entry
  whose node is `WORKER_ID`, and at least 4 s passed between the send and the first poll that saw `done`. Update the
  class's description in `e2e/README.md`. Verify:
  `CICADA_E2E=1 CICADA_E2E_ONLY=SampleExecutorTest cargo test -p cicada-e2e -- --nocapture` (Docker).
- [ ] 3. **Handoff and finishing checks** (ADR 0083: no gate). `docs-handoff.md` says `None` (no user-visible
  change; test types only) and `Version: none`. Run `cargo fmt --all --check`, `cargo clippy -p cicada-sample-service
  -p cicada-e2e --all-targets --all-features -- -D warnings`, `cargo test -p cicada-sample-service --all-features`,
  `cargo test -p cicada-e2e` (without Docker) and the E2E class of task 2 once more; commit.
