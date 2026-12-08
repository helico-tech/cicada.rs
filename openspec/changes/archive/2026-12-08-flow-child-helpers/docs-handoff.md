# Docs handoff for flow-child-helpers

Version: 0.32.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

Built together with `flow-pool-steps` (ADR 0083, one builder; the design and tasks are in
`openspec/changes/flow-pool-steps/`).

## What changed

`cicada-actors` gets three helpers around child flows (ADR 0081, no contract change):

- `FlowOutcome::run(&self) -> &ActorAddress`: the run's address of every variant (`FlowDone`, `FlowCancelled`,
  `FlowFailed`); the wire is unchanged.
- `FlowRun::start_child_in(turn, input) -> Result<MessageId, TurnError>`: in an actor's turn, a child create of the
  run with `FlowRun::initial(input)` and a `FlowMsg::start` whose route is the turn's actor, without a correlation id,
  both committed with the turn; returns the `Start`'s id. Deleting the actor deletes the run. The outcome comes as a
  message of the actor's family (the three outcome variants, checked when the outcome is sent) without a correlation
  id, so the actor tells its runs apart with `outcome.run()`. Repeating is safe: the child keeps its state and the
  same route only restarts it. A run that exists with another parent, or none, rejects the commit. `FlowMsg::start`
  with an actor route of its own stays for a correlation id. `start_in`'s rustdoc names it.
- `Cleanup::cancel_flow::<O>(id, timeout) -> Result<Option<Waited<FlowOutcome<O>>>, HandlerError>`, `id` the main
  request of `step.request_flow`, by the main journal alone:
  - no main entry `id`: `None`, nothing sent (no run was asked for);
  - a closed main wait has the outcome: `Some(Received(outcome))`, nothing sent; this includes a first wait's loser
    whose outcome came before that wait closed;
  - no closed main wait names the request: `FlowMsg::Cancel` to the child under `{id}:cancel`, then a wait with
    `timeout` under `{id}:wait`: `Some(Received(outcome))`, any of the three (a child that ended first ignores the
    `Cancel`), or `Some(TimedOut)`;
  - a closed main wait names it without the outcome (the main wait timed out, or lost a first join): the `Cancel`,
    then `Some(TimedOut)` without a wait.

  A main entry `id` that is no request, or whose send did not create its run as a child (`Target::create`, or a run
  that existed), fails the turn for good with nothing sent: such a run may have another caller. So does an `id` over 93
  characters (100 minus `:cancel`). On a timeout the child goes on and its late outcome is dropped. A child deleted by
  hand makes the `Cancel`'s commit fail, as any send to a missing actor. The suffixes are stored in saved journals and
  never change.

Proved by `an_outcome_names_its_run_whatever_its_end` in `crates/cicada-actors/src/flow.rs`; in
`crates/cicada-actors/tests/flow_request.rs`: `an_actor_starts_a_child_run_with_itself_as_the_caller`,
`a_child_run_started_by_an_actor_is_deleted_with_it` (the actor's family `CallerMsg::Adopt`), and, with the test flow
`Overseer`, `cancel_flow_cancels_a_running_child_and_returns_its_end`,
`cancel_flow_times_out_on_a_slow_child_cleanup_and_the_child_goes_on`,
`cancel_flow_after_the_main_code_saw_the_end_returns_it_and_sends_nothing`,
`cancel_flow_of_a_first_waits_loser_that_ended_early_returns_its_outcome`,
`cancel_flow_before_the_request_returns_none`,
`cancel_flow_after_a_timed_out_main_wait_sends_cancel_and_returns_timed_out` and
`cancel_flow_of_a_run_that_is_no_child_or_of_a_long_id_fails_for_good`; and the doctests of `FlowOutcome::run`,
`FlowRun::start_child_in` and `Cleanup::cancel_flow`.

## 1. Flows, the start paragraph

**Where.** `docs/guide/actors.md`, `Flows`, the first paragraph (the one on `start` and `start_in`: "`start_in`
creates an independent run, not a child ...").
**Text.** Add after the `start_in` sentence, for example:

> From 0.32.0 `run.start_child_in(turn, input)?` starts the run as a child of the actor instead, with the actor as its
> caller: deleting the actor deletes the run, and the run's outcome comes to the actor as a message (see waiting for
> another run).

## 2. Waiting for another run

**Where.** `docs/guide/actors.md`, `Waiting for another run`, the sentence "From an actor, create the run and send
`FlowMsg::start(ReplyRoute::actor(turn.self_address().clone()).correlation(id))` in the same turn; ...".
**Text.** For example:

> From an actor, `run.start_child_in(turn, input)?` (from 0.32.0) creates the run as the actor's child and starts it
> with the actor as its route, in the actor's turn. The actor's message family holds the three outcome variants with
> the same names and fields. The outcome carries no correlation id: tell runs apart with `outcome.run()`, the run's
> address of every variant. For a correlation id, or a run that is not a child, create the run yourself and send
> `FlowMsg::start(ReplyRoute::actor(turn.self_address().clone()).correlation(id))` in the same turn.

```rust
TicketMsg::Verify { build } => {
    FlowRun::<Verify>::named(build.clone()).start_child_in(turn, build)?;
}
TicketMsg::FlowDone { run, output } => turn.state_mut().passed.push((run.to_string(), output)),
```

From the doctest of `FlowRun::start_child_in` in `crates/cicada-actors/src/flow.rs`. Point to `CallerActor`
(`CallerMsg::Adopt`) in `crates/cicada-actors/tests/flow_request.rs` as the tested actor caller.

**Caveats.** A run that exists with another parent, or none, rejects the actor's commit. Repeating keeps the child's
state and only restarts it.

## 3. Cleaning up after a cancel

**Where.** `docs/guide/actors.md`, `Cleaning up after a cancel`, after the paragraph on `cleanup.failure()`, or near
the line "Cancel itself stops no target or child: release resources in `Flow::on_cancel` below." of `Cancelling a run`.
**Text.** For example:

> A parent's `Cancel` stops no child run: deleting the parent deletes a `Target::child` run at once, and a deleted run
> runs no cleanup. From 0.32.0 `cleanup.cancel_flow::<O>(id, timeout)` cancels the child that the main request `id` of
> `step.request_flow` started, and waits up to `timeout` for its end. It returns `None` when the run was cancelled
> before that request, `Some(Waited::Received(outcome))` when the child ended (seen by the main code, or after the
> `Cancel` ran its cleanup), and `Some(Waited::TimedOut)` when it did not end in time, or when the main code's wait had
> timed out: the `Cancel` is sent, and the child goes on. Only a child of the run: a request made with
> `Target::create`, or to a run that existed, fails the turn for good. `id` is at most 93 characters.

```rust
match cleanup.cancel_flow::<u32>("verify", Duration::from_secs(300)).await? {
    None => {}                                          // never started
    Some(Waited::Received(FlowOutcome::FlowDone { .. })) => {} // it ended first
    Some(Waited::Received(_)) => {}                     // cancelled, or failed
    Some(Waited::TimedOut) => {}                        // still running: it goes on
}
```

From the doctest of `Cleanup::cancel_flow` in `crates/cicada-actors/src/flow.rs`.

**Caveats.** On a timeout the child's late outcome is dropped, which is harmless for a flow (unlike a pool grant). A
child deleted by hand makes the `Cancel`'s commit fail, as any send to a missing actor. The ids `{id}:cancel` and
`{id}:wait` are stored in saved journals and never change.

## Blocking

None. No doctest, link, guarantee row or skill route breaks.

## Status

See `openspec/changes/flow-pool-steps/docs-handoff.md`, Status: the same branch and checks. All the text above is
proposed; no prose is written yet.
