# Docs handoff for flow-ends

Version: 0.27.0, released together with `flow-request-target`. Refresh the dependency pins of `docs/how-to/install.md`
once it is published.

## What changed

A flow run ends in one of three ways (ADR 0080): done with an output, cancelled, or failed with a reason.

- `Flow` has `type Output`, and `Flow::run` returns `Result<Self::Output, HandlerError>`. A flow without a result
  writes `type Output = ();` and keeps `Ok(())`. A done run saves the output in `FlowState::output`. An output that
  does not encode, holds a NUL or is more than 60 levels deep fails the turn for good; the run stays running.
- `FlowState<I>` is now `FlowState<I, O = ()>`, with `output: Option<O>` and `failure: Option<String>`. Both are left
  out of the JSON when `None`. A done run always has its output; an absent `output` reads as `null`.
- `FlowStatus::Failed` is a final status. An error of the flow code (one `run` returns, or a step's error, even one the
  flow catches) that is permanent, or on the last attempt of the `Continue`'s retry policy, no longer fails the turn.
  That turn keeps the error's text as `failure`, marks the run cancelling and arms the cleanup, as a `Cancel` does.
  When `on_cancel` succeeds, the run ends `failed`, not cancelled. Earlier attempts fail the turn as before.
- Cleanup code that fails the same way ends the run `failed` at once. The reason is `cleanup: <error>`, or
  `<main reason>; cleanup: <error>` when the main code failed first.
- The reason has NUL replaced by U+FFFD and is cut at 1,000 characters, ending in `…`.
- A failed run ignores `Continue`, `Reply` and `Cancel`, like done and cancelled runs. A new job needs a new run key.
- A flow-code failure no longer sends watchers a `Failed` notice and leaves no dead letter.
- These still fail the turn and leave the run in its phase, for a fix and a public `Continue`: the runner's refusals
  (replay mismatches, invalid saved state, values that fail the save check, misuse), failures while applying an entry,
  killed turns (maximum turn time) and panics.
- Every flow type's contract changes (status `failed`, fields `output` and `failure`).

Proof: the tests under "How a run ends (ADR 0080)" at the end of `crates/cicada-actors/tests/flow.rs`,
`the_last_attempt_of_a_failing_step_starts_the_cleanup_and_the_run_ends_failed`,
`cleanup_code_out_of_retries_ends_the_run_failed_at_once`, `outputs_and_reasons_belong_to_their_ends` in
`crates/cicada-actors/src/flow.rs`, and `a_run_that_fails_after_the_publication_leaves_it_done_and_ends_failed` in
`crates/cicada-actors/tests/event.rs`. The rustdoc of `Flow` shows a flow with an output (`Onboarding`, `type Output =
String`). In `examples/`, the onboarding flow returns the workspace id
(`examples/src/flow_onboarding.rs`); `examples/tests/flow_onboarding.rs` and `examples/tests/flow_events.rs` show the
failed end.

## 1. The cancel doctest (blocking)

**Where.** `docs/guide/actors.md`, `Cancelling a run`, the hidden setup of the `test.send(&run, FlowMsg::Cancel)` block.

**Text.** Two hidden lines change. After `#     type Input = String;` add `#     type Output = ();`. Replace
`# test.create(&run, &FlowState::new("n1".to_owned())).await;` with
`# test.create(&run, &FlowState::<_>::new("n1".to_owned())).await;`. The same block in the rustdoc of `FlowMsg` in
`crates/cicada-actors/src/flow.rs` already has both changes.

**Caveats.** None.

## 2. Starting a flow

**Where.** `docs/guide/actors.md`, `Flows`, the first paragraph ("Create a `FlowRun<F>` with `FlowState::new(input)`").

**Text.** A flow names its result type with `type Output`; `run` returns it once every step is done, and the run
saves it in `FlowState::output`. Use `type Output = ();` for a flow without a result. Create a run with
`FlowState::<_>::new(input)`; the `<_>` pins the output type to `()` when nothing else does (or write
`FlowState::<Input, Output>::new(input)`). `flow_onboarding.rs` now returns the workspace id it provisions.

**Caveats.** `FlowState::new(input)` with nothing that pins the output type no longer compiles.

## 3. The flow rules table

**Where.** `docs/guide/actors.md`, `Flows`, the `Concern | Rule` table, rows `Errors`, `Recovery` and `Completion`.

**Text.**
- Errors: "`?` propagates the first new step's suspension/error; catching it cannot continue the turn. A transient
  error fails the turn until the last attempt of the flow's retry policy; a permanent error, or the last attempt, ends
  the main code: the cleanup runs, then the run is `failed` with the error as its reason."
- Recovery: "Public Continue rearms a running or cancelling run in its active phase; never restarts a done, cancelled
  or failed run."
- Completion: "Done, cancelled and failed runs ignore all flow messages; cancelling runs ignore Cancel. Progress, the
  output of a done run and the reason of a failed run stay until deletion."

**Caveats.** Only the flow code's errors end a run. Replay mismatches, values that cannot be saved, failures while
applying an entry, killed turns and panics fail the turn as before; fix the cause and send a public Continue.

## 4. How a run ends (statuses)

**Where.** `docs/guide/actors.md`, a short new paragraph or table in `Flows`, before `Cancelling a run`.

**Text.** A run's `status` is `running`, `cancelling`, `done`, `cancelled` or `failed`.
- `done`: `run` returned its output; `output` holds it (`null` for `()`).
- `cancelled`: a `Cancel` reached the running run, and its cleanup succeeded.
- `failed`: the main code failed for good and the cleanup then succeeded, or the cleanup itself failed for good.
  `failure` holds the reason: the main code's error text, `cleanup: <error>`, or both joined by `; `. NUL becomes
  U+FFFD and the text is cut at 1,000 characters.
- `cancelling` with a `failure`: the main code failed and the cleanup has not finished yet.

**Caveats.** The turn that ends the main code succeeds, so its message ends done. With the default `on_cancel`, the
run is failed one turn later. A failed main code therefore still frees what the run holds, through `on_cancel`.

## 5. Cancel and cleanup texts

**Where.** `docs/guide/actors.md`, `Cancelling a run` and `Cleaning up after a cancel`.

**Text.**
- "A cancelled run is terminal…" paragraph: add that a failed run, like a done one, ignores Cancel.
- Control table, `FlowMsg::Continue` row: "Recovers the active main/cleanup phase; does nothing to done, cancelled or
  failed runs".
- `Cleaning up after a cancel`, first paragraph: `on_cancel` also runs after the main code failed for good, never after
  normal completion; its success then ends the run `failed`, not cancelled.
- Cleanup recovery table, first row: split it.
  - "Cleanup code fails for good (a permanent error, or on its last attempt)": "The run ends `failed` at once with
    `cleanup: <error>` in its reason; Continue and Cancel do nothing".
  - "Cleanup refused by the runner, killed, panicking, or its Continue lost": "Saved cleanup stays `cancelling`; fix the
    cause and send public Continue. Another Cancel does nothing".

**Caveats.** None.

## 6. The watch advice

**Where.** `docs/guide/actors.md`, the event section, near "Watch both events and flow types to see the two failure
paths.", and the next paragraph ("Recover a started run with Continue, not another publication.").

**Text.** A run whose flow code fails on every attempt does not notify watchers: it ends `failed`, and its status and
reason say why. Read the run's status for that. Watchers of a flow type still see turns that fail for good through a
refusal, a killed turn or a panic; recover those runs with Continue, not another publication.

**Caveats.** Dead letters keep no flow-code failure any more.

## 7. Architecture

**Where.** `docs/architecture.md`, the `cicada-actors` row, the durable flows part.

**Text.** In the status list, write "a status (running, cancelling, done, cancelled, failed)", and add: "a done run keeps
the output `Flow::run` returned; an error of the flow code that is permanent or on the last attempt of its `Continue`
keeps its text as the run's `failure`, marks the run cancelling and arms the cleanup in a turn that succeeds, and the
cleanup then ends the run failed; cleanup code that fails the same way ends it failed at once; refusals, apply
failures, killed turns and panics leave the run in its phase (ADR 0080)". Change "done/cancelled runs ignore
`Continue`, `Reply` and `Cancel`" to "done, cancelled and failed runs ignore …".

**Caveats.** None.

## 8. Upgrade note

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.27.0` section above `Upgrade to 0.26.0`.

**Text.**
- Every `Flow` impl adds `type Output`. Write `type Output = ();` and keep `Ok(())`, or return a real result.
- `FlowState::new(input)` needs its output type pinned: `FlowState::<_>::new(input)`, or a typed binding. Code that
  reads a flow's state as `FlowState<I>` keeps working for `type Output = ()`; use `FlowState<I, O>` otherwise.
- An exhaustive `match` on `FlowStatus` needs a `Failed` arm. `FlowState` literals need `output` and `failure`, or
  `..FlowState::<_>::new(input)`.
- Every flow type's contract hash changes. Nodes on the old code reject the new registration with a
  `ContractConflict`: follow `docs/operations.md`, "Changing a contract" (a new type name, or a maintenance window).
- Behaviour: a flow-code error on the last attempt, or a permanent one, now ends the run `failed` after its cleanup.
  It no longer stays `running` for a public Continue, no longer notifies watchers and leaves no dead letter. A host
  that relied on that recovery should raise `Flow::retry`. Code that cleaned up after a failed run outside the flow can
  move that into `on_cancel`, which now runs for failed runs too.

**Caveats.** Released with `flow-request-target`, so flow contracts break once.

## Blocking

1. `cargo test -p cicada-examples --doc`: `ActorsGuideDoctests` (the block at `examples/src/lib.rs` line 1317, built
   from `docs/guide/actors.md`, `Cancelling a run`) fails: `missing Output in implementation` for `impl Flow for
   Nightly`, and `cannot infer type of the type parameter O` for `FlowState::new("n1".to_owned())`. Proposed
   replacement: section 1 above. No other guide, README, operations or upgrade block fails.

## Status

Run on this branch: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` pass;
`cargo test --workspace` with PostgreSQL: 3919 passed, 1 failed (the blocking doctest above);
`cargo test -p cicada-examples --test docs` (11 passed) and `--test skill` (18 passed); `cargo test -p cicada-examples
--doc`: 54 passed, 1 failed (the same block); `openspec validate flow-ends --strict` is valid. The gate has not run:
it stops at the doctest until the owner's fix is integrated. All prose above is proposed text; none is written.
