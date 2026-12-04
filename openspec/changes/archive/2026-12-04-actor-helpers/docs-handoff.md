# Docs handoff for actor-helpers

Version: 0.30.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

Six additive helpers in `cicada-actors`; nothing existing changes behaviour.

- `Step::address() -> &ActorAddress`: the run's address, in main code and, through `Deref`, in a cleanup.
- `Cleanup::failure() -> Option<&str>`: the run's failure reason when the main code failed for good; `None` when a
  `Cancel` stopped it.
- `FlowRun::<F>::initial(input) -> FlowState<F::Input, F::Output>`: the initial state typed by the flow, so a state
  of the wrong output type does not compile (with `FlowState::<_>::new` it does).
- `run.start(api: &dyn ActorApi, input) -> Result<bool, ActorApiError>` (async): creates the run with `initial` and
  sends `FlowMsg::Continue`; `true` when it created the run. `run.start_in(turn, input) -> Result<MessageId,
  TurnError>`: the same in an actor's turn, as an independent run (a create, not a child create), returning the id of
  the `Continue`. Both are safe to repeat.
- `FlowState::outcome(&self, run) -> Option<FlowOutcome<&O>>`: the outcome of an ended run as its reply route gets
  it; `None` while running or cancelling. The runner builds its reply from it.
- `Scheduler::ensure(api, state) -> Result<bool, ActorApiError>`: creates the scheduler with `state`, or sends an
  existing one an `Update` with the schedule, target, message and retry of `state` (one attempt when it has none,
  which turns an old policy off), then `Start`.
- `DeadLetters::ensure(api) -> Result<bool, ActorApiError>`: creates the dead-letters actor (any name) with an empty
  state and watches `WatchTarget::Every` from it.

Proved by `main_code_and_cleanup_read_the_runs_address_and_the_cleanup_why_it_runs`,
`initial_builds_the_state_typed_by_the_flow`, `a_run_started_twice_is_created_once_and_ends_once` and
`start_in_starts_an_independent_run_from_a_turn` in `crates/cicada-actors/tests/flow.rs`;
`the_outcome_of_a_runs_state_is_what_its_reply_route_got` in `crates/cicada-actors/tests/flow_request.rs`;
`ensure_creates_and_starts_a_scheduler_and_a_second_one_updates_it` and
`ensure_with_a_state_without_retry_turns_an_old_policy_off` in `crates/cicada-actors/tests/scheduler.rs`;
`ensure_twice_keeps_one_actor_and_one_watch_and_records_a_failure` in `crates/cicada-actors/tests/dead_letters.rs`;
and the doctests of each item in `crates/cicada-actors/src/flow.rs`, `scheduler.rs` and `dead_letters.rs`.

## 1. Dead letters set up with one call

**Where.** `docs/guide/actors.md`, `Dead letters`, the setup block.
**Text.** Replace the `create` and `watch` lines with `DeadLetters::default().ensure(&system).await?;` (an
`ActorSystem` is an `ActorApi`; a hook gets an `Arc<dyn ActorApi>`). Say: "From 0.30.1 `DeadLetters::ensure` creates
the actor and watches every actor from it; both keep what exists, so call it at every start." The doc example of
`DeadLetters::ensure` in `crates/cicada-actors/src/dead_letters.rs` is the shape. A block that keeps
`system.create`/`system.watch` still compiles: this is not blocking. Keep a sentence that a watch on one type
(`WatchTarget::parse("billing.*")`) still needs the explicit `watch`.
**Caveats.** `ensure` watches every actor; a narrower watch is set by hand.

## 2. A scheduler set up with one call

**Where.** `docs/guide/actors.md`, `Scheduler`, the first sentence ("Build `SchedulerState::new(...)`, create the
actor, then send `SchedulerMsg::Start`.").
**Text.** "Build `SchedulerState::new(schedule, &target, message)` and call `Scheduler::named(name).ensure(api,
state)` from start-up code: it creates the scheduler, or updates an existing one to the state's schedule, target,
message and retry policy, then sends `Start`. Safe at every boot; a changed config takes effect." The doc example of
`Scheduler::ensure` in `crates/cicada-actors/src/scheduler.rs` is the shape.
**Caveats.** Of an existing scheduler only the configuration changes; its counts stay. A state without `retry` turns
an old retry policy off (it sends a policy of one attempt). Build the state with `SchedulerState::new`: its
`next_run`, `armed_tick`, `runs` and `last_run` are ignored for an existing scheduler. `ensure` sends its `Start`
without a correlation id, so after each boot the scheduler's deliveries carry none (from the code review's note 2).

## 3. Starting a flow run

**Where.** `docs/guide/actors.md`, `Flows`, the sentence "Create a `FlowRun<F>` with `FlowState::<_>::new(input)`, then
send `FlowMsg::Continue`." and the `<_>` remark after it; the `test.create(&run, &FlowState::<_>::new(...))` line of
the cancel example may stay.
**Text.** "From 0.30.1 start a run with one call: `FlowRun::<F>::named(key).start(api, input).await?` from start-up
code or a client of the node, or `run.start_in(turn, input)?` in an actor's turn. Both create the run with
`FlowRun::<F>::initial(input)`, the state typed by the flow, and send `Continue`. `initial` also replaces
`FlowState::<_>::new` where you create the run yourself: a wrong output type no longer compiles." The doc examples of
`FlowRun::start` and `FlowRun::start_in` in `crates/cicada-actors/src/flow.rs` are the shape.
**Caveats.** Both are safe to repeat: the create keeps an existing run and its first input, and an ended run ignores
`Continue`. But a `Continue` to a running run re-arms it and counts its failed attempts from zero again, so a host
that calls `start` at every boot of a crash loop restarts that count each time. `start_in` creates an independent
run, not a child: it outlives the actor that starts it, and a turn cannot tell whether the run existed.
`FlowMsg::start(route)` stays the start that asks for the outcome through a reply route.

## 4. The run's address in a flow

**Where.** `docs/guide/actors.md`, `Flows`, near the step keys (`<run address>/<id>`).
**Text.** "`step.address()` is the run's address, also in a cleanup: use it instead of parsing a step key."
**Caveats.** None.

## 5. Why a cleanup runs

**Where.** `docs/guide/actors.md`, `Cleaning up after a cancel`, after the paragraph that says the cleanup also runs
after the main code failed for good.
**Text.** "`cleanup.failure()` tells the two apart: the main code's failure reason, or `None` after a `Cancel`. It is
the same in every turn of the cleanup." The doc example of `Cleanup::failure` in `crates/cicada-actors/src/flow.rs`
is the shape.
**Caveats.** An error of the cleanup itself ends the run at once; it is never seen through `failure()`.

## 6. A run's outcome from its state

**Where.** `docs/guide/actors.md`, `Flows`, after the table of ends (`done`, `cancelled`, `failed`).
**Text.** "From 0.30.1 `state.outcome(&run_address)` gives the `FlowOutcome` a reply route would get, borrowing the
output: `FlowDone`, `FlowCancelled` or `FlowFailed`, or `None` while running or cancelling. A client that reads a
run's state uses it instead of matching on `status`, `output` and `failure`." The doc example of
`FlowState::outcome` in `crates/cicada-actors/src/flow.rs` is the shape.
**Caveats.** The state must be read with the flow's output type (`FlowState<Input, Output>`) to get a typed output.

## Blocking

None. No doctest, link, guarantee row or skill route depends on these items.

## Status

Ran `cargo test -p cicada-examples --test docs` (11 passed), `--doc` (59 passed) and `--test skill` (18 passed). The
text above is proposed; no protected prose is written yet.
