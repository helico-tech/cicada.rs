# F07 — A failed run can be retried

Source: developer-experience review, 2026-12-24. This task needs a design first. It adds its part to the ADR of F03.

## Problem

A failed run is final: it ignores `Continue`, `Reply` and `Cancel`, and "a new job needs a new run key"
(`crates/cicada-actors/src/flow.rs:631-633`). A step that failed because of a bug in the flow's own code cannot be
tried again after the fix. The developer starts over under a new key and repeats every step that had already worked.

## Change

A way to run a failed run again: `run.retry().await?` on the handle of F01, and a message of the flow actor behind
it.

The design must settle what "again" means, because a run that fails in its main phase runs its cleanup before it
ends (`fail`, `flow.rs:3738-3760`, calls `cancel`, which arms `Flow::on_cancel`):

- **Resume**: keep the journal, clear the failure, run the failed step again. Right when the cleanup undid nothing.
  Wrong when it did: the earlier steps are in the journal as done, and their effects are gone.
- **Restart**: run from the first step with the same input. The steps' idempotency keys must then differ from the
  first attempt's, or the services will answer with the results of work that was undone.
- A flow could choose: stay failed without cleanup until someone retries or cancels it.

Pick the one that serves the case above with the least to learn, and say in the docs when it is the wrong tool.

Found by F01: `FlowHandle::result` right after `retry()` can still read the old `failed` state, as the message is only
queued. A caller must not get the old failure for a run that was just retried.

Found by D01: a run that ends `failed` commits a turn that went well (`fn fail` in `crates/cicada-actors/src/flow.rs`), so
the turn log, which D01 turns on by default, says nothing. Log one warning there with the run, the step and the reason:
the developer who broke a flow looks at the terminal first. D01's sentence on this in the guide changes with it.

## Done when

- [x] A test on virtual time: a flow of three steps fails in the third; after a retry the third runs again and the
      run ends done; the first two were called as often as the design says.
- [x] A test: retrying a run that is running, done or cancelled is refused with a clear answer and changes nothing.
- [x] A test: a parent that awaited the run with `request_flow` got its failure once; the design says what it gets
      after a retry, and the test shows it.
- [x] The contract snapshots are updated. `docs/guide/actors.md` says how to retry a run and when not to.

## Check

```sh
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-actors --all-features --test flow_retry --test flow_log
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

Editing a run's journal by hand. The route and the command for it: F02.

## Design

**Resume.** `retry` goes back to the step that ended the run and keeps what worked before it. A run whose cleanup saved
something is refused: its earlier work may be undone, and starting over is what a new run key does already.

**What a user writes.**

```rust
let run = FlowRun::<Onboarding>::named("user-42").handle(&client);
// The run failed at the step `welcome`. Deploy the fix, then:
run.retry().await?;
match run.result(Duration::from_secs(30)).await? { … }   // never the old failure
turn.send(&run, FlowMsg::Retry)?;                        // from an actor's turn
```

**Where it goes on.**

| What ended the run | What the retry does |
| --- | --- |
| A step's error passed on, with `?` or as a `source` | Calls the step again |
| Failed calls of `step.all` or `step.both` | Calls only those again; the results of the others stay |
| Another error, right after one or more failed steps, such as `permanent(format!("charge: {e}"))` | Goes back to the first of those failed steps |
| Any other error of the flow's code | Keeps the whole journal and runs the code again |

In a flow of three steps the first two are called once. The third keeps its key, `<run>/<step id>`: it failed, but may
have acted. `may_have_run` is true for it, and it has all its attempts again. Kept signals stay. A `Reply` that comes
while the run is failed is kept now instead of ignored, or its wait would hang after a retry. A run that can no longer
be retried ignores it as before, and gives a pool's late grant back.

**What is refused.** The run does not change. The handle reads the run first, sends nothing and returns
`ActorApiError::Invalid`; the message itself fails for good with the same text, for a race or another sender.

- `onboarding/u1 is done; only a failed run can be retried`, and so for running, cancelling and cancelled.
- `onboarding/u1 was cancelled, and its cleanup failed; a cancelled run does not go on: start a new run under another
  key`. A run from before 0.41 whose reason starts with `cleanup: ` gets this too: its state cannot tell.
- `onboarding/u1 cannot be retried: it went on after `ship` failed (`refund`) and may have undone earlier steps; start a
  new run under another key`. Only failed steps may follow a step whose error was passed on, so a retry drops nothing
  else. Without a failed step to go back to nothing is dropped: the code runs again, and ends the same way when it was
  not wrong.
- `onboarding/u1 cannot be retried: its cleanup ran (`release`) and may have undone earlier steps; start a new run under
  another key`. A cleanup that saved nothing, as the default, does not count.

**The old failure.** The state counts retries. The handle, and its clones, remember the failure they retried, by that
count and its end time, and `result` takes it as "not ended yet". If the retry is never handled, `result` times out and
says so. A time or the status alone cannot tell: a run can fail twice at one instant. Another handle can still read the
old failure until the message is handled.

**The caller.** The outcome is sent again at the new end. An actor caller gets a second message, so a ticket that says
"failed" can become "done". A flow that waited with `request_flow` keeps the failure it got: its wait is decided, and it
ignores the second reply. If the first outcome was not sent yet, the caller gets only the new one. A `keep` starts
again.

**On the wire.** `FLOW_VERSION` stays 3; ADR 0113 gets the part "Run retry".

```json
{"type": "Retry"}
{"status": "failed", "failure": "no template", "mainFailed": true, "failedStep": "welcome", "retries": 1}
```

`FlowState::failed_step` is the step a retry goes back to, saved when the main code fails; `retries` counts;
`mainFailed` tells it from a cancelled run whose cleanup failed. Each is written only when set. The turn of a `Retry`
cuts the journal, clears `failure`, `failedStep`, `mainFailed`, `endedAt`, `removesAt` and `replied`, sets `running` and
arms a `Continue`. Runs that failed before 0.41 can be retried too. A turn of `step.all` that ends with a final error
saves the results first and the errors after them.

**The log.** `WARN The flow run onboarding/u1 failed at step `welcome`: no template`, once, when the main code fails for
good, and one line for a cleanup that fails. The retry logs the step it goes back to. D01's sentence in
`docs/guide/app.md` changes with it, once D01 is in.

**When it is the wrong tool** (guide): the flow, or its cleanup, did something after the failure; the input is wrong;
the fix changes the steps before the failed one; a service keeps its error under the idempotency key; the run failed
because a run it waited for failed, as that failure is saved in its journal: start both under a new key.

**What breaks for users.** A `match` on `FlowMsg` needs an arm, a `FlowState` literal three fields. An actor caller may
get a second outcome for one run, only after somebody retried it. The contract changes, as 0.41.0 does already.

**Not taken.**

- Restart in the same run: new step keys, but the same children and pool requests by name, which refuse a second start.
- A flow that stays failed without its cleanup until a retry or a cancel: it holds permits and containers until a person
  looks, and is one more setting. It can be added later without a break.
- `retry()` that waits until the message is handled: it would hang in a `TestActors` test, where turns run on demand.
- Only the last journal entry decides where to go on: it runs a handled step again when the code fails after it.
- Retrying a parent also retries the child run whose failure ended it: worth a task of its own.
- A retry that the runner does by itself: the retry policy of the flow is that.
