# 0113. Flows: caught errors, signals, parallel steps, step retry and run retry

Date: 2026-12-24

## Status

Accepted (0.41.0) for the parts below, F03, F04 and F05. The tasks F06 and F07 each add a part here. Changes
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

## Parallel steps

### Context

A flow ran one step at a time, so two calls that do not need each other took the sum of both. `wait_all` joins the
replies of other actors, not calls of the flow's own code.

### Decision

- `Step::all(id, calls)` runs up to 100 calls at the same time in one turn and returns their values in list order.
  `Step::both(id, first, second)` does it for two calls of different types.
- Call `i` is an ordinary step `<id>:<i>`, with its own key and its own `step` or `stepFailed` entry. The journal gets
  no new kind of entry. The entries of one step are together, in list order within a turn.
- A turn still has one commit, at its end. A node that stops while a call runs saves none of them, and the next turn
  calls all of them again with the same keys. Calls too costly to repeat belong in flows of their own, with
  `request_flow` and `wait_all`.
- A call that returns an error never stops one that runs; a panic fails the turn, which drops the other calls and saves
  none. A final error ends the step: it is saved with the results of the turn, no call is tried again, and the flow
  gets the error of the first call in the list that failed for good. When some calls ended and others failed with an
  attempt left, the turn saves the ended ones and arms a `Continue` after the policy's pause, which calls only the
  others. When none ended, the turn fails and is tried again as before.
- Every call has the attempts of the flow's retry policy. A turn that saves a part of the step arms a fresh `Continue`,
  which counts from zero, so the run keeps the attempts before it: `"tries": 1` in the state, `FlowState::tries`,
  written only when it is not zero. That turn also sets `rerun`, as the calls that are left ran before. A public
  `Continue` sets `tries` to zero.
- Replay takes the entries of the step in any order. Calls without an entry run only at the end of the journal and only
  when none of the others failed for good. A list that no longer fits the journal is refused as changed flow code.
- `FLOW_VERSION` stays 3, which no release has had.

### Consequences

- The turn's maximum duration covers all the calls together, and a turn over it saves nothing. A timeout belongs in
  each closure.
- After a turn that saved a part, a later turn that saves nothing pauses from the policy's first delay again. The
  number of attempts stays exact.
- The list must have the same order on every replay.

### Rejected

- A turn per call, on helper actors of the run: a helper would have to replay the flow to find its closure, and each
  call would cost a create and two more turns.
- Saving in the middle of a turn: it changes the guarantee that a turn commits once, in every store and in the lease
  routes.
- A `Vec` of results with an error for each call: every caller would collect it to get the usual case.
- Trying the other calls again after one failed for good: minutes of retries for a step that has failed.
- A tuple of calls: Rust does not infer the type of the key in a closure that borrows it, and the errors are hard to
  read.

## Signals

### Context

A run could wait only for the reply to a request of its own. A person's approval or a webhook needed a helper actor that
took the request, kept its route and answered it later.

### Decision

- `FlowMsg::Signal` tells a run something from outside, under a name. Its wire is
  `{"type": "Signal", "name": "approval", "value": {"ok": true}}`. Anyone who may send to the run may send it.
- The turn of a signal runs no flow code. It adds the signal to the kept ones,
  `"signals": [{"name": "approval", "value": {"ok": true}}]` in the state, written only when there are some. When the
  journal of the run's phase ends with an open wait for that name, it also arms a `Continue` due now in place of the
  armed one, a deadline's.
- `Step::signal(name)` and `Step::signal_timeout(name, timeout)` take the oldest kept signal of their name out of the
  state, in the turn of a `Continue`, and save its value in the wait's entry. The next turn, and every replay, returns
  it. A kept signal wins over a deadline that has passed. A new wait never times out in its own turn.
- The entry of a wait that took a value, and that of an open one:

  ```json
  {"kind": "signal", "id": "approval", "until": null, "outcome": "received", "value": {"ok": true}, "at": "2026-12-24T10:00:00Z"}
  {"kind": "signal", "id": "approval", "until": null, "outcome": null, "dropped": "…: missing field `ok`", "at": "2026-12-24T10:00:00Z"}
  ```

  `outcome` is `received`, `timedOut`, or null while it is open. `value` is left out when it is `null`, and only a
  received one has it. `until` is the deadline, saved once. `at` is the time of the turn that saved the entry, then of
  the one that closed it.
- The id of the entry is the name. Several signal entries of a journal may have one id; no entry of another kind may
  share it.
- A signal that does not decode as the type the flow asks for is dropped, and the wait goes on. The node logs a warning.
  The open entry keeps the reason of the last one in `dropped`, without NUL and cut at 1,000 characters, until the wait
  takes a value; one that timed out keeps it.
- A run refuses a signal for good, and does not change, when it has ended, when it would keep more than 100, when one is
  larger than 64 KiB of JSON or all kept ones together than 1 MiB, when the value holds a NUL or is more than 61 levels
  deep, and when the name is no valid step id. The cause is `refused`, for which a supervisor restarts nothing.
- Kept signals belong to the run, not to a phase: the cleanup may take what the main code left. An ended run keeps those
  that nobody took.
- One message id counts once, by the store's dedup window. The run keeps no ids of its own.
- `FLOW_VERSION` stays 3, which no release has had.

### Consequences

- A signal costs one turn more than a reply: keep, take, go on.
- The sender learns at once that a run has ended or is full, from the message's outcome. It learns of a wrong shape
  only from the state or the log.
- `FlowRuns` shows the name in `waiting`.

### Rejected

- Closing the wait in the signal's own turn, as a reply does: the type is not known there, so a typing error of a person
  would be saved and stop the run for good.
- A wrong shape as an error of `Step::signal`: with `?` a typing error would end the run.
- Running the flow in the signal's turn to check the shape: it works only for a run that waits already, and adds a
  second way to run flow code.
- An id for the wait besides the name: two names where nearly every flow needs one.
- Ignoring a signal to an ended run, as for a reply: an approval that nobody reads must not look accepted.
