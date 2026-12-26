# 0133. Why a flow run is stuck, and what it did

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M08). Amends [ADR 0122](0122-routes-for-flow-runs.md): what a `worker` token reads of a run,
and what `retry` does. Builds on [ADR 0128](0128-the-list-of-flow-runs.md) and
[ADR 0130](0130-find-open-failures-and-what-ran-where.md). No guarantee, stored format or schema changes.

## Context

A turn that fails for good writes no state (G1). So a run whose turn panicked, or whose code no longer fits its saved
steps, still says `running`, and nothing will run it again. The routes did not say so, and `retry` answered `409`. What
a run had done was only in the raw journal of its state, which needs an `operator` or a `read` token and knowledge of
its form.

## Decision

- **A run is `stuck` when nothing in the store will run its next turn.** It has not ended, and its mailbox holds no
  message that does: no `Continue`, no `Start`, and while it is `running` no `Cancel`, which a run that is `cancelling`
  ignores. A run in a wait is stuck only when the timer of its deadline is gone.
- **The reason is how the run's newest `Continue` ended**: `failed`, `cancelled` or `purged`, with its error, its time
  and its id. For a run that no turn began it is the newest `Start`, which holds the reply route of the caller, and
  without one the newest `Continue`. Newest is by the time of the outcome, of those that are still kept. So the copy
  that a retry sent, and the turn that this copy arms, take the place of the first failure. When no such outcome
  explains it, the reason is `unknown`, and `notStarted` for a run that no turn began: its message is past its
  retention, or was never sent.
- **Only messages to the run itself count**, since it was created. The state names its next message too, in `armed`,
  but a `worker` token may write a state. An id that comes from it is never looked up and never sent again.
- **The view says what comes next too**: `nextTurnAt`, `turnRunning`, `failures` and `lastError` of the step it is at,
  and `paused`. They stand on one run and on each run of the list.
- **One internal read of the store**, `next_turns`, gives this for a page of runs in one statement: by the addresses,
  the mailbox index and the index of the outcomes of one actor. No new index and no migration. PostgreSQL may use only
  indexes in this read, as it otherwise collects and sorts every kept outcome of each run.
- **A verdict counts only when the state and that read are of one version of the actor.** Between two turns the state
  names a message that is done. A run is then read again; one that moves on during every read is not stuck.
- **`GET /flows?stuck=true`** looks through at most 1000 runs that have not ended for each page, as the list does not
  know which are stuck.
- **`include=input,steps,results`** adds the input and the steps to one run. A step has a form of its own: an id, a
  phase, a kind, a status, times, and where a message went. It is not the journal, whose form stays private.
- **All of it takes a `worker` token**, also the input and the results. Such a token can lease the turn of the run and
  gets the whole state with it (ADR 0040). It must know the key: the list still needs `read`.
- **`retry` moves a stuck run on.** It sends the message behind the reason again as it was, a purged one too, and marks
  its outcome with `retriedBy`, so a failure leaves the open failures. A child whose `Start` was lost thus still answers
  its parent, as long as the outcome of that `Start` is kept (7 days by default). The core sends it only when it is a
  message to this run, and once: the mark and the copy are one commit. Without such an outcome the run gets a new
  `Continue`. `retries` counts retries after a failed end only, so it stays as it was.
- **`PUT` on a run that no turn began does the same**, as somebody who starts a run wants it to run.
- **A start takes `labels`**, fixed as those of every actor (ADR 0098).

## Consequences

- A run that waits for a node, a paused run and a run between two attempts are not stuck: their message is there.
- A retry of a run whose fault is not mended makes it stuck again, with a new error.
- The step that runs now is not among the steps, as its id is saved only once it ended.
- `lastError` is null for a step with a retry policy of its own: its attempts are turns that succeed, and their errors
  are only in the log.
- A second retry is a `409`: the run goes on, or, for two at the same moment, the outcome is marked already. Only for
  `unknown` and `notStarted` there is no outcome to mark, so two retries at the same moment both send a `Continue`. The
  run takes them one after the other, and the second replaces what the first armed.
- **A child whose `Start` is no longer kept does not answer its parent.** It says `notStarted`, a retry sends a bare
  `Continue`, the child ends, and the parent waits for ever and is not stuck. The way out is a `Start` to the child with
  `reply: {run, request}`, where `request` is the message id of the parent's request step. It works also once the child
  has ended, until a child with a `Flow::keep` has removed itself.
- A run in a wait whose `Reply` or `Signal` failed for good is not stuck: it still waits. That message is among the open
  failures. A retry of the `Signal` brings it. A retry of the `Reply` does not: the copy has no sender, and a run takes
  a reply only from the target of its request.
- The search for the reason starts at the newest outcome of the run and reads each one until it finds the type. So it
  is slow for a run that got very many messages after its last turn: about 0.3 s after 200,000 signals.
- An outcome that is marked while its copy is gone gives `unknown`. A retry sends that message once more.
- A page of the list costs one read more, whatever its size, and two more when some of its runs look stuck. Those two
  load the whole state of every run that looks stuck, as the row can be a moment behind it.

## Not chosen

- The outcome of the message that `armed` names: with a state of its own a `worker` token could read the end of any
  message by its id, and have it sent again.
- To follow `retriedBy` from the first failure: a `Continue` that is sent again arms the next one, so the chain ends at
  a message that is done.
- `stuck` as a status: the state says `running`, and a program that handles five statuses would meet a sixth.
- `stuck` in the row of the list: a failed turn writes no state, so it writes no row either.
- A run that ends as `failed` when its turn fails for good: it could not go on after a fix, and a panic would count as
  the end of the work.
- `FlowHandle::retry` for a stuck run: the handle sends a message to the run and has no store to mark an outcome in.
- Attempts and duration of each step: they need new fields in the journal.
