# Design

`Flow::run` replays from the top every turn. A flow author wants a log line once per run at a point between steps.
The owner chose `Step::replaying()` (R1) on 2026-12-02.

## Why it works

A new step, sleep, send, request or wait saves its entry and suspends the execution (`Err(Suspend)`, passed on with
`?`); a parked wait or an early sleep replays its saved entry and suspends again, saving nothing. So the code between
entry N and N+1 first runs in the execution after N was committed, with no saved entry ahead (`cursor ==
journal.len()`), and in every later execution entry N+1 is ahead of it. A turn that fails before its commit (a
retryable error of a step closure) runs that code again: at least once.

## Decisions

1. **`pub fn replaying(&self) -> bool { self.latch.is_some() || self.cursor < self.journal.len() }`.** The latch
   is set whenever a helper suspended this execution: a new entry, a sleep not over (`Waiting`), a parked wait
   (`Parked`), a wait's decision (`Close`), a failed step (`Failed`) or a misuse. A flow that ignores the suspension
   and goes on reaches code that nothing will commit, so it is replaying, not new. Not taken: `step.log(|| …)` (narrower name for the same test; the owner chose R1);
   `is_new()` (the inverse; "replaying" is the word the docs use).
2. **The cleanup too.** `Cleanup` dereferences to a `Step` over the cleanup journal, so `replaying()` works there over
   that journal; no extra code.
3. **The turn's span is kept**: the line runs inside `run` as any other code does.
4. **Rustdoc** with an example: a line before the first step and one between two steps, and two rules. At least once:
   a turn that fails before its commit repeats it; never put an effect that must not repeat here, use `step.run`.
   Never control flow: calling a `Step` helper only under `!replaying()`, or branching on it, makes the next replay
   miss the journal, and the run fails for good.

## Tests

In `crates/cicada-actors` on virtual time (`#[tokio::test(start_paused = true)]`, `TestActors`), a test flow that
counts how often each point runs when `!step.replaying()`: a point before the first step, one between a step and a
sleep, one after a wait and one at the end each count 1 over a run of several turns, an early `Continue` during the
sleep (the armed `Continue` delivered now, as a public unarmed `Continue` runs no flow code) and a public `Continue`
while parked included; a step closure that fails once with a retryable error makes the
point before it count 2. A unit test that `replaying()` is true after a new entry in the same execution.

## Docs this breaks

None. The handoff asks the actors guide's flow section to show `if !step.replaying() { info!(…) }` for a log line
once per run, with the at-least-once and no-control-flow rules, and to add the exception for such lines to "Code
outside steps must be deterministic and free of external effects" (`docs/guide/actors.md`, about line 1071).

## Review

Design review 1: the spec said "after a new entry or misuse", but the latch is set by every suspension; widened, with a
scenario for a sleep not over. Taken: the control-flow rule, deliver-now in the test, the guide line in the handoff.
