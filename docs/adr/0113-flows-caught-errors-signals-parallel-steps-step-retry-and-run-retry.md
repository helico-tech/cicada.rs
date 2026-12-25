# 0113. Flows: caught errors, signals, parallel steps, step retry and run retry

Date: 2026-12-24

## Status

Accepted (0.41.0), in five parts, F03 to F07, and F10 in the fifth. Changes
[ADR 0080](0080-flow-runs-end-with-an-output-or-a-failure.md): the last failure of a step no longer ends the main code
by itself. Changes [ADR 0081](0081-a-flow-run-as-the-target-of-a-request.md): a run sends its outcome once per end, and
a retried run ends again. Changes [ADR 0092](0092-a-flow-step-knows-it-may-have-run.md): a turn that commits also sets
`rerun`, when it saves a part of a parallel step, counts a failed attempt of a step with a policy of its own or retries
a run. No guarantee changes.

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
  the lookups of `Cleanup`, which do not wait, still return their refusal, and `Step::take_place` returns a permanent
  error for needs out of bounds, before it sends anything.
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
  no new kind of entry. The entries of one step are together, in list order within a turn, the results before the final
  errors.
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

## Step retry

### Context

One retry policy covered every step of a flow, so a charge that may be tried twice and a webhook that may be tried for
an hour could not differ. The closure of a step had to return a `HandlerError`, so each call of a real service ended in
a conversion.

### Decision

- `Step::run_with`, `all_with` and `both_with` take `StepOptions`, whose `retry` is a policy for that step alone. In a
  parallel step each call has its attempts for itself.
- The executing `Continue` was sent with the flow's policy before the step was known. So an error with an attempt left
  under a policy of the step's own does not fail the turn: the turn commits, counts the attempt in `tries`, sets `rerun`
  and arms a `Continue` after the policy's pause. This is what a turn that saves a part of a parallel step does already,
  and nothing new is on the wire. `tries` counts for any unfinished step now.
- The policy is not saved. The code gives it at each attempt.
- The policy covers the errors that a closure returns. A panic, a turn past its maximum duration and a lost claim follow
  the flow's policy or the claim limit, as before; the first two count as attempts of the step. A closure that blocks
  its thread past the maximum and then returns is the exception: its turn fails without another try, and the run stays
  `running` with nothing armed. Blocking code belongs in `spawn_blocking`.
- An attempt that fails in a turn that commits is a warning in the log, the final one of every step included.
- A closure may return any `std::error::Error`, a `HandlerError`, an `anyhow::Error`, a boxed error or a text
  (`StepFailure`), with its causes in the reason. Only a `HandlerError` can be permanent.
- `HandlerError::context` adds a text and keeps the error as the cause, so the step's error with a context still ends
  the run at once. The reason of a permanent error holds its causes, as that of an ordinary one does.
- `FLOW_VERSION` stays 3, which no release has had.

### Consequences

- A closure whose body ends in `Ok(value)` without an error type no longer compiles: it needs
  `Ok::<_, HandlerError>(value)`. The usual step, one call, gets shorter.
- `failures` and `lastError` of the `Continue` do not show the attempts of a step with its own policy; `tries` and the
  log do.
- One commit more for each failed attempt of such a step.
- `RetryPolicy::none()` is one attempt, not "at most once".

### Rejected

- A second method for closures of any error type: nothing breaks, but there are two names to choose from, and twice the
  variants of `all` and `both`.
- `E: Display`: it takes everything, but loses the causes, so a failed request says only "error sending request".
- An error with its own retry delay, which the core obeys: `lastError` stays, but it changes the lease routes and every
  worker, for the flows alone.
- A predicate in the options that says which errors are permanent: a second way to say what
  `HandlerError::permanent_from` says.

## Run retry

### Context

A failed run was final. After the fix of a bug in a step, the developer started a new run and repeated every step that
had worked. A failed run also logged nothing, as the turn that ends it succeeds.

### Decision

- `FlowMsg::Retry`, `{"type": "Retry"}`, runs a failed run again from where it failed: a resume, not a restart.
- The run keeps with its failure what a retry needs, each field written only when set:

  ```json
  {"status": "failed", "failure": "no template", "mainFailed": true, "failedStep": "welcome", "retries": 1}
  ```

  `failedStep` is the step whose error the main code returned, as it is or as a cause; for a parallel step the first
  call that failed. When the code returned an error of its own, it is the first failed entry of the failed steps and
  closed waits that end the journal: an error made of their text is about them. A wait is a failed one when it got the
  `FlowFailed` of a run ([below](#a-child-run-that-failed)). Otherwise there is none. `mainFailed` tells a failed main
  code from a cancelled run whose cleanup failed. A state is refused when `failedStep` names no such entry of the main
  journal, or when it has either field and its main code did not fail.
- The turn of a `Retry` runs no flow code. It cuts the main journal at `failedStep`, or keeps all of it without one. It
  clears `failure`, `failedStep`, `mainFailed`, `endedAt`, `removesAt` and `replied`, sets `rerun`, as the step may have
  acted, adds one to `retries`, and arms a `Continue` in place of the armed one. The step gets the key it had and all
  its attempts. Kept signals and replies stay.
- What closed a wait that the cut drops is there for the new one. A reply, such as a pool's grant, is in `replies` and
  the request before it stays saved, so nothing is asked twice. The value of a signal is in the entry alone, so it goes
  back to `signals`, before those that came later. A wait that timed out gets its whole time again.
- A turn of a parallel step that ends with a final error saves the results before the errors, so the cut keeps the calls
  that worked.
- A failed run can be retried when three things hold: its cleanup saved nothing, only failed steps and waits were
  saved after its `failedStep`, if it has one, and the run has room for the signals of those waits, as it keeps at most
  100. So a retry drops only what had no effect outside the run. Anything else, such as a step that worked or a send,
  may have undone what the journal holds as done, and a child that was started for it refuses a second start.
- A run without a `failedStep` drops nothing, whatever it saved after a failure that it handled. Its code runs again
  over the saved journal: it goes on when the code was wrong, and ends the same way, without calling a step, when it was
  not, such as after a refund and an error in the flow's own words.
- The run refuses the message for good, unchanged, and names the entry that is in the way. It refuses it too when it has
  not failed, and when it was cancelled: main code never resumes after a `Cancel`. A run that failed before 0.41.0 has
  no `mainFailed`, so its reason tells: that of a cancelled run started with `cleanup: `. One that starts so for another
  cause is refused too, not guessed.
- The outcome goes to the caller again at the new end. An actor gets a second message. The wait of a flow is decided, so
  it ignores the second reply until it is retried itself. An outcome not sent before the retry is never sent.
- A failed run that can be retried keeps a reply to its request, with the checks of a running run, but for the closed
  waits that its retry drops: the reply that came too late for a join is there for the new one. Every other ended run
  ignores replies, but gives back a pool's grant that it has no use for.
- `FlowHandle::retry` reads the run, gives a refusal at once and else sends the message. The handle then takes the
  failure it retried, told by its `retries` and `endedAt`, as not ended yet. A time alone does not tell it: a run can
  fail twice at one instant. The count alone would hide the failure of a new run under the same key.
- Main code that fails for good, and a cleanup that does, each log one warning with the run, the step and the reason,
  besides the warning of the step's last attempt. A retry logs where it goes on.
- `FLOW_VERSION` stays 3, which no release has had.

#### A child run that failed

A flow that waited with `request_flow` for a run that failed usually fails with it, and the failure is in its journal.
Its retry goes on where the work stopped, which is in that run.

- The turn of the `Retry` marks the kept reply of each requested run that failed, unless a closed wait that stays in the
  journal names it: `{"request": "m1", "value": {"type": "FlowFailed", ...}, "retry": true}`. A reply is one when its
  `run` is the address that the request went to.
- When the replay reaches a marked request, that turn builds its target and message from the flow's code again. It
  sends the create and the message under a fresh message id, with the request id that the journal has, and then a
  `Retry` with the crate's retry policy. It drops the reply and saves no entry. A target with another address fails the
  turn for good.
- A run answers a `Retry` from the flow of its saved route, which the store names as the sender, in place of a refusal.
  A failed one goes on when it can, and so asks its own failed runs. A running or cancelling one has its end to come. A
  done or cancelled one sends its outcome again. A failed one that cannot be retried sends `FlowFailed` with the refusal
  and then its own reason, which the caller's code gets like any outcome.
- A run that was deleted meanwhile is created again from the same input and starts at its first step, with the step keys
  it had.
- The mark goes with the reply, so until the request goes out again a cancel finds a run that has ended.

### Consequences

- A flow that sends a notice about its own failure, or undoes work after it, gives up the retry: it is refused, or ends
  the same way. The actor that started the run gets the outcome and can send it, and `FlowRuns` lists the failed runs.
- A flow whose cleanup always saves something cannot be retried. A cleanup that reads `Cleanup::failure` can leave a
  failed run open to it.
- A run that failed because a container or another actor it waited for failed ends the same way again: the reply is in
  its journal.
- A run that did something after it got the failure of a run, such as a notice, and then fails in its own words, ends the
  same way again too, and the other run is left alone.
- A failure that a requested run sent just before the retry of its caller asks for the new end can be taken for that
  end. The caller then fails once more, and the next retry gets the right one.
- A run whose cleanup had to stop the work of a request (`Target::on_cancel`, ADR 0116) refuses a retry, as that is an
  entry of the cleanup.
- An actor that takes the first outcome of a run as its last must accept another, after somebody retried the run.

### Rejected

- A restart in the same run, with new step keys: its children and pool requests are named by the run and refuse a second
  start, and a new run key does the same without that.
- A flow that stays failed without its cleanup until a retry or a cancel: it holds its permits and containers until a
  person looks. It can be added later.
- Forgetting what the flow saved after the failed step: a refund is then forgotten, and the order ships with the card
  refunded.
- Going back to the last failed step, whatever came after it: a failure that the flow handled long before would run
  again beside the work done in its place.
- A `retry` that waits until the run handled it: on a `TestActors` node, whose turns run on demand, it would hang.
- The turn of the `Retry` sends to the failed runs itself: a send to one that was deleted rejects the commit, and when
  that is a run further down, everything above it waits for ever. The replay has the initial state, so it can create it.
- A caller that only asks for the outcome again: the user must first find the run that failed at the bottom of the tree
  and retry it by hand.
