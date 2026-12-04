# Tasks

Normal lane. Version: 0.30.1. Follow `design.md`; the specs are `specs/flows`, `specs/flow-cancellation`,
`specs/scheduler` and `specs/dead-letters`. From the Factory investigation of 2026-12-04 (owner: H1, H2).

- [x] 1. **`Step::address` and `Cleanup::failure`.** Decisions 1 and 3 in `crates/cicada-actors/src/flow.rs`: the
  getter on `Step`, and the cleanup's copy of the run's `failure` (`None` for a cancel), each with rustdoc. Verify:
  `cargo test -p cicada-actors --test flow` with virtual-time tests that `address()` equals the run's address in main
  code and in a cleanup, and that `failure()` is `None` after a `Cancel` and the reason after a failure for good.
- [x] 2. **`FlowState::outcome`.** Decision 4: borrows the output, no new bound on `Flow::Output`; `send_outcome`
  builds its reply from it. Verify: `cargo test -p cicada-actors --lib flow` (the existing outcome tests stay green) and
  a test in `tests/flow.rs` that for a done, a failed and a cancelled run `outcome(run)` equals what a reply route got,
  and is `None` while running.
- [x] 3. **`FlowRun::initial`, `start` and `start_in`.** Decision 2, with the rustdoc it names (re-arming a running run,
  `FlowMsg::start` as the start with a reply route). Verify: `cargo test -p cicada-actors --test flow` with tests that
  `start` twice creates once, reports the second call as existing and the run ends once; and that `start_in` from a
  test actor's turn starts an independent run.
- [x] 4. **`Scheduler::ensure` and `DeadLetters::ensure`.** Decisions 5 to 7, in `scheduler.rs` and
  `dead_letters.rs`, with rustdoc (build the state with `SchedulerState::new`). Verify: `cargo test -p cicada-actors`
  with virtual-time tests for the scheduler spec's scenarios (create and start; a second `ensure` with another target
  sends the next `Run` there; a state without retry turns an old policy off) and the dead-letters scenario (twice keeps
  one actor and one watch, a failure reaches it).
- [ ] 5. **Changelog and handoff.** Added lines under `## 0.30.1 — unreleased` in `CHANGELOG.md` (start the section;
  see builder.md, Version); `docs-handoff.md` from the design's "Docs this breaks". No edit to `README.md`,
  `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-actors
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-actors --all-features`; `cargo test -p
  cicada-examples --doc`; `openspec validate actor-helpers --strict`; commit.
