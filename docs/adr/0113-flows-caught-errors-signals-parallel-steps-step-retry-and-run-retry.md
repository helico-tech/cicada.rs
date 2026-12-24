# 0113. Flows: caught errors, signals, parallel steps, step retry and run retry

Date: 2026-12-24

## Status

Accepted (0.41.0) for the part below, F03. The tasks F04 to F07 each add a part here. Changes
[ADR 0080](0080-flow-runs-end-with-an-output-or-a-failure.md): the last failure of a step no longer ends the main code
by itself. No guarantee changes.

## Caught errors

### Context

A flow could not handle the error of its own step. The first error of a step decided the run, whatever the flow
returned, so `match step.run(…).await { Err(_) => … }` compiled and did nothing. The way out, a business error returned
as a successful value, was one that each author had to find. A step that had just run also returned an `Err`, which
meant "suspended": an `Err` said nothing about the step.

### Decision

- An `Err` of `Step::run` is the final error of that step: a permanent one, or the one of its last attempt under the
  flow's retry policy. An error with an attempt left fails the turn, as before.
- A final error is saved in place of a result, in the turn that failed, which succeeds and arms the next `Continue`. The
  journal entry is `{"kind": "stepFailed", "id": "charge", "error": "card declined", "permanent": true, "at": …}`,
  `JournalEntry::StepFailed`. `error` is the text without NUL, cut at 1,000 characters. Replay returns it to the flow
  as a `HandlerError` and does not call the closure, so a restart takes the same branch.
- The flow handles the error and goes on, or returns it. When what it returns is that error, or was caused by it (found
  along the `source` chain), the main code ends at once: the step's attempts are used up. The reason is the same text
  as before. An error that the flow makes of the text alone is one of the flow code, and follows the retry policy.
- A helper that starts something new or has to wait no longer returns to the flow. It stays pending, and the runner
  drops the flow's future as soon as a helper has decided the turn. Misuse, such as a repeated id, does the same. Only
  the lookups of `Cleanup`, which do not wait, still return their refusal.
- A cleanup follows the same rules over its own journal. `Cleanup::main_result` and `FlowState::result` are `None` for
  a failed step; the main journal shows its entry. `Cleanup::failure` is the error that ended the run, never one that
  was handled.
- `FLOW_VERSION` becomes 3 and reads every flow state saved since 0.17.

### Consequences

- A flow that ignored a step's error, for example with `let _ =`, failed before and goes on now.
- A run that fails on a step takes one turn and one journal entry more.
- A step that failed may still have acted. The guide says so next to the example.
- Panics and turns past their maximum duration are no errors of a step. They fail the turn as before.

### Rejected

- A typed `StepError` as the error of `Step::run`: every `step.run(…).await` at the end of a flow stops compiling, to
  gain the step's id.
- `error` and `permanent` as fields of `JournalEntry::Step`: an entry could hold a result and an error, and a reader of
  `result` would take a failure for a `null`.
- An `Err` that says it is a suspension: every `match` would have to ask.
- Giving the error to the flow in the turn that failed, before it is saved: after a crash the closure would run again,
  and the flow could take the other branch.
- A separate `Step::try_run`: `match` on `Step::run` would still do nothing.
