# Proposal

## Why

`Flow::run` is replayed from the top on every turn, so a `tracing::info!("run started")` between steps repeats on each
turn. Factory wants lines such as "run started", "repo fetched (commit)" and "note posted" once per run, in the turn
where that point is first reached, and at-least-once is fine (Factory, 2026-12-02; the owner chose R1).

## What Changes

- `Step::replaying() -> bool`: true while the execution has saved journal entries ahead of it, or after any helper of
  the execution suspended it, so nothing more happens in it. `if !step.replaying() { tracing::info!(…) }` runs once per run,
  at least once.

## Out of scope

- A logging helper such as `step.log(|| …)`: one line of `if` on `replaying()`.
- Exactly-once side effects: those stay in `step.run`.

## Order

After `log-filter-caps-bollard`. Before nothing.

## Impact

Crates: cicada-actors.

A public method of `Step`; the actors guide's flow section through the handoff.
