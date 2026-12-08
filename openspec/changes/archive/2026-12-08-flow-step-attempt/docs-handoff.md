# Docs handoff for flow-step-attempt

Version: 0.32.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-actors` gets `Step::may_have_run(&self) -> bool`, also on a `Cleanup` through its `Deref`. It tells a step
whether the delivery running this execution may have run its new step before without a commit (ADR 0092). It is true
when the armed `Continue` was claimed before (`attempt > 1`: a retried error or panic, a cut-off turn, a lost claim, a
lease given back), or when the run's state holds the new mark `FlowState::rerun`. It is the same for the whole
execution and speaks of its one new step; in a cleanup it speaks of the cleanup's new step.

The mark (`FlowState::rerun: bool`, wire `rerun`, written only when true, absent reads false):

- set by a turn that re-arms the run in place of an armed `Continue`: a public `Continue` or `Start`, an operator retry
  (`retry_message`) or a dead-letter redrive of a `Continue` that failed for good. This covers a step whose closure ran
  but whose result could not be saved, a turn past its maximum duration, the claim limit and an admin cancel of the
  running turn: the fresh `Continue` has `attempt` 1, so only the mark tells;
- passed on by a turn that runs flow code, saves nothing and arms again (a replayed sleep or deadline not yet due);
- cleared by a turn that saves an entry, closes a wait (by a `Continue` or a `Reply`), parks, cancels, fails the main
  code for good or ends the run;
- kept as it is by a re-arm with nothing armed (a new or a parked run): nothing can have run past an open wait.

The promise: within one life of a run, `may_have_run()` is never false when an earlier execution reached the same new
step and did not commit. It may be true when nothing ran (a poke that replaced a `Continue` that never ran). It cannot
see a new life of a run (deleted and created again, as a supervisor restart does: an empty journal and the same keys),
nor a run created with saved progress unless that state sets `rerun`.

Breaking: the field is in the state schema, so every flow type's contract hash changes. Rust code that builds a
`FlowState` by all its fields adds `rerun: false`.

Proved by the tests of `crates/cicada-actors/tests/flow.rs` under "Whether a step may have run before (ADR 0092)":
`a_run_without_failures_sees_false_at_every_step`, `a_retried_step_sees_true_and_the_next_step_false`,
`the_claim_that_replaces_a_lost_claim_sees_true`, `a_recovery_after_a_refused_result_sees_true` (public `Continue` and
`retry_message`), `a_rearm_during_a_sleep_marks_the_step_after_it_until_that_step_commits`,
`a_continue_to_a_parked_run_marks_nothing`, `the_cleanup_sees_the_same_and_a_cancel_clears_the_mark`,
`a_new_life_of_a_run_sees_false` and `a_run_created_marked_with_progress_sees_true_at_its_first_new_step`;
`rerun_reads_false_when_absent_and_is_written_only_when_true` and the doctest of `Step::may_have_run` in
`crates/cicada-actors/src/flow.rs`; `the_contract_of_a_test_flow_matches_its_fixture` in
`crates/cicada-actors/tests/wire_formats.rs` (new hash `FLOW_HASH_OF_0_32_0`).

## 1. Find or create in another system

**Where.** `docs/guide/actors.md`, `Flows`, after the paragraph that starts "Each closure receives `<run address>/<step
id>` as an idempotency key." (or a new `### Find or create` subsection there).
**Text.** A short recipe, for example:

> A step that finds or creates something in another system, such as a note on a merge request found by a marker,
> must be careful when it runs again: the other system may hold the first create while its list does not show it yet.
> From 0.32.0 `step.may_have_run()` says when that can be. Read it before `step.run` and move it into the closure, which
> cannot reach the `Step`. Look the thing up by a marker (the step key). When it is true and nothing is found, wait the
> outside call's request timeout plus the other system's list delay, then look again before you create.

```rust
let unsure = step.may_have_run();
let _note: String = step.run("note", |key| async move {
    if let Some(note) = find_note(&key).await? {
        return Ok(note);
    }
    if unsure {
        // An earlier create may not be listed yet: wait out its request timeout and the list's delay.
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        if let Some(note) = find_note(&key).await? {
            return Ok(note);
        }
    }
    create_note(&key).await
}).await?;
```

It is compiled from the doctest of `Step::may_have_run` in `crates/cicada-actors/src/flow.rs`; as a guide block it
needs the `find_note` and `create_note` functions and the `Flow` items around it as hidden lines, as in that doctest.

**Caveats.** Never branch flow code on it: as with `replaying()`, a helper called on one side only makes the next
replay miss the journal. It is true on every new claim of the same `Continue` (each retry of the step, whatever the
cause, not only after a node restart) and after a re-arm that replaced an armed `Continue`; false on the first claim of
a `Continue` armed by progress. A false `true` only costs the slower path. It does not see a new life of a run (a run
deleted and created again, as a supervisor restart does) nor a run created with saved progress unless its state sets
`rerun`. The step still runs at least once (G4): exactly once outside the system is still the step's work.

## 2. The flows table

**Where.** `docs/guide/actors.md`, `Flows`, the table `| Concern | Rule |`.
**Text.** A row after `Timeouts`, for example: "| Find or create | Read `step.may_have_run()` before the step and move
it into the closure; when true and nothing is found, look again after the call's timeout and the list delay. Never
branch flow code on it |".

## 3. The architecture's flows line

**Where.** `docs/architecture.md`, the `cicada-actors` row of the crate table, in the durable flows part, after "a step
runs at least once with the key `<run address>/<step id>`".
**Text.** "; a step can ask whether its delivery may have run it before (`Step::may_have_run`: the armed `Continue`
was claimed before, or the run holds the `rerun` mark that a re-arm replacing an armed `Continue` sets and progress
clears, ADR 0092)".

## 4. Upgrade to 0.32.0

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.32.0` section above `Upgrade to 0.31.0` (shared with
`flow-journal-time`, which changes the same contracts later in 0.32.0).
**Text.** For example:

> **Version 0.32.0 changes the contract of every flow type.** The flow state gains the field `rerun`
> (ADR 0092), so each flow type's contract hash changes. Stored
> runs decode as before: a state without `rerun` reads false. The hash is checked when a node starts and on each lease
> request of a worker, not on each claim: a node started on the old contract keeps claiming until it stops. So stop
> every old node and worker of a flow type before the new contract is registered (the maintenance window of
> "Changing a contract" in the operations guide), or move new runs to a new type name that old code never
> runs; only then does `Step::may_have_run()` keep its promise. Rust code that builds a `FlowState` by all its fields
> adds `rerun: false`.

Link ADR 0092 (`docs/adr/0092-a-flow-step-knows-it-may-have-run.md`) and the `Changing a contract` section of
`docs/operations.md` with their real paths and anchors.

**Caveats.** A host that pokes running runs with `Continue` at every boot marks each run's next new step: a slower path
for that step, never a wrong one.

## Blocking

None. No doctest, link, guarantee row or skill route breaks: no doc block builds a `FlowState` by all its fields, and
`FlowState::new`'s JSON stays the same.

## Status

Ran `cargo test -p cicada-examples --test docs` (11 passed) and `--doc` (67 passed); `cargo test --workspace` with
PostgreSQL (4192 passed, 0 failed) includes the skill tests; `SampleExecutorTest` in Docker (7 passed). No doctest,
link, guarantee row or skill route breaks. The text above is proposed; no protected prose is written yet.
