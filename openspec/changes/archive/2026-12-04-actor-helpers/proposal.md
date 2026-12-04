# Proposal

## Why

The joint investigation with Factory (2026-12-04, its session and ours, read-only) found six small gaps in
`cicada-actors` that Factory works around or copies: a flow parses its own address out of a step key; starting a run
takes two calls and a turbofish, and a wrong output type compiles; a cleanup cannot tell a cancel from a failure;
only Cicada can turn a run's state into its outcome; and the guide's set-up recipes for a scheduler and for dead letters
are copied by hand. The owner chose to add them (H1, H2).

## What Changes

- `Step::address()`: the run's address.
- `FlowRun::<F>::initial(input)`: the initial state, typed by the flow; `run.start(api, input)` and
  `run.start_in(turn, input)`: create the run and send `Continue`, both safe to repeat.
- `Cleanup::failure()`: the failure reason, `None` for a cancel.
- `FlowState::outcome(run)`: the outcome of an ended run, as the run's reply would carry it.
- `Scheduler::ensure(api, state)`: create the scheduler or update it to `state`, then `Start`.
- `DeadLetters::ensure(api)`: create the dead-letters actor and watch every actor from it.

## Out of scope

- A polling actor (stays in Factory), `call_flow`, `step.poll`, hosting a type twice, timestamps (declined), a macro
  (ADR 0003).
- A wait for a flow's end in `ActorClient`.

## Order

After `serve-requires-auth`. Before `turn-log-observer`.

## Impact

Crates: cicada-actors.

Additive public API of `cicada-actors`; the actors guide through the handoff.
