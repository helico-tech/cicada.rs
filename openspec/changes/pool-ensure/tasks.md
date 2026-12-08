# Tasks

Normal lane. Version: 0.32.0. Grouped (ADR 0083): these tasks build `pool-ensure`, `scheduler-slot` and
`member-probe-timeout`, all in `crates/cicada-actors`. Follow `design.md`; the specs are `specs/permit-pool` and
`specs/placement-pool` here, `../scheduler-slot/specs/scheduler` and `../member-probe-timeout/specs/placement-pool`.
From Factory's ask of 2026-12-08 (owner: J7, J8; Q1 and the design review's notes decided the same day).

- [x] 1. **`Permits::ensure`.** Decisions 1 to 3 and 5 in `crates/cicada-actors/src/permits.rs`: create, else one
  `Resize` with the state's capacity; `true` when created. Rustdoc with an example as `Scheduler::ensure` has: any
  `ActorApi`, build the state with `PermitsState::new`, a shrink revokes nothing, the `maxWaiting` the pool was created
  with stays (no advice to delete and create), every node start resets the capacity (a rolling deploy undoes an
  operator's `Resize { capacity: 0 }` pause), give every node the same settings, safe to repeat. Verify: virtual-time
  tests with `TestActors` in `tests/permits.rs` for every scenario of `specs/permit-pool` (two calls joined at once
  give one `true`); `cargo test -p cicada-actors --test permits` and `--doc permits`.
- [x] 2. **`Placement::ensure`.** Decisions 1, 2, 4 and 5 in `crates/cicada-actors/src/placement.rs`: create, else
  `Configure` with all four settings of the state, then always `Rearm`; `true` when created; no `Alerts`. Rustdoc with
  an example: every node start resets the four settings (a rolling deploy undoes an operator's `Configure`), a state's
  `alerts` counts only when `ensure` creates the pool (change it later with `PlacementMsg::alerts`), `Rearm` repairs a
  lost check, safe to repeat. Verify: virtual-time tests with `TestActors` in `tests/placement.rs` for every scenario
  of `specs/placement-pool` (a purged check armed again at its old time); `cargo test -p cicada-actors --test
  placement` and `--doc placement`.
- [x] 3. **`SLOT_HEADER` and `Scheduler::slot`.** Decisions 6 to 8 in `crates/cicada-actors/src/scheduler.rs`: make the
  const public and re-export it in `lib.rs` next to `Scheduler`; `slot` parses with `cicada::time::parse_instant` and
  accepts only when formatting back with the scheduler's format gives the header exactly and the sub-second part is
  zero. Rustdoc: "the slot a message carries", whoever set it, and `CopyHeaders` that names `cicada-slot` carries it
  onward. Verify: a unit test in `scheduler.rs` for the forms of "Another form" and the round trip of the written
  form; a virtual-time test with `TestActors` in `tests/scheduler.rs` where the target records
  `Scheduler::slot(turn.message())` for a tick's delivery and a manual `Run`; `cargo test -p cicada-actors --lib
  scheduler` and `--test scheduler`.
- [x] 4. **`MemberSettings::with_probe_timeout`.** Decisions 9 to 12 in `crates/cicada-actors/src/placement/member.rs`:
  the setting (zero refused) and `probe_timeout()`, `tokio::time::timeout` around the probe, a timed-out probe as
  `None`, the in-memory flag: one warning when probes start to time out, one info line when one answers in time again.
  Rustdoc: no timeout by default, the future is dropped, a probe that blocks its thread is not stopped, keep the
  timeout below the interval. Verify: virtual-time tests with `TestActors` in `tests/placement_member.rs` for every
  scenario of `../member-probe-timeout/specs/placement-pool` (the first round answers, then the probe hangs; the log
  capture of `tests/placement_duplicate.rs`); `cargo test -p cicada-actors --test placement_member`.
- [x] 5. **Changelog and handoffs.** Lines under the `0.32.0` section of `CHANGELOG.md`, Added (see builder.md,
  Version): the two `ensure` calls, `SLOT_HEADER` with `Scheduler::slot`, and the probe timeout. A `docs-handoff.md` in
  each of `openspec/changes/pool-ensure/`, `scheduler-slot/` and `member-probe-timeout/`, from the design's Docs
  section and in the template of `.claude/skills/change-loop/builder.md`. No edit to `README.md`, `AGENTS.md` or the
  handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [x] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-actors --all-features`; `cargo test -p cicada-examples --doc`; `cargo test --workspace`;
  `openspec validate pool-ensure --strict`; `openspec validate scheduler-slot --strict`;
  `openspec validate member-probe-timeout --strict`; commit. No contract changes, so `docs/reference/contracts` must
  stay as it is; no E2E class uses these calls.

## Finishing checks (2026-12-08)

`cargo fmt --all --check`: clean. `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo clippy -p cicada-actors --all-targets --all-features -- -D warnings`: clean. `cargo test -p cicada-actors
--all-features`: 961 passed, 0 failed. `cargo test -p cicada-examples --doc`: 67 passed; `--test docs`: 11 passed;
`--test skill`: 18 passed. `CICADA_PG_URL=… cargo test --workspace`: 4,289 passed, 0 failed. `openspec validate
--strict` of the three changes: valid. `docs/reference/contracts` unchanged. Departure from task 4: the log test
(`probe_timeouts_are_logged_once_when_they_start_and_once_when_the_probe_answers_again`) lives in
`tests/placement_duplicate.rs`, the binary that reads what the member logs: beside the other tests of
`placement_member.rs`, which hit the same log call sites without a subscriber, it failed one run in two.
