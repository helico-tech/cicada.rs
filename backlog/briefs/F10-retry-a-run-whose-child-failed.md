# F10 — A retry reaches the child run that failed

Source: the builder of F07, 2026-12-24. This task needs a design first. It adds its part to the ADR of F03.

## Problem

A flow that waits for another flow with `request_flow` gets the child's failure as a reply, and the reply is saved in its
journal. When the child fails, the parent usually fails with it. `run.retry()` (F07) on the parent then runs into the same
saved failure and fails again, and a retry of the child alone does not help either: the parent's wait is decided, so it
ignores the second outcome. The developer has to start both under a new key and repeats every step that had worked,
which is what F07 took away for a flow without children.

## Change

A retry of the parent goes on where the work stopped, which is in the child. The design decides how; two ways to look at:

- the parent's retry forgets the decided wait and the failed reply, sends the child a `Retry`, and waits again;
- the parent asks the child for its outcome again: a child that was retried by hand meanwhile answers with its new end.

Settle what happens when the child was deleted, was cancelled, or cannot be retried because its cleanup ran; when the
parent waited for several children and one failed; and when a child has a failed child of its own.

Take along, found in the last review of F07: the doc of `FlowMsg::Reply` (`crates/cicada-actors/src/flow.rs`) does not say
that an ended run that cannot be retried also gives back a late grant for its own request; the index row of ADR 0113
leaves out that it changes 0092; and the warning of a failed step in the log prints a reason of more than one line over
several lines.

## Done when

- [x] A test on virtual time: a parent of three steps waits for a child that fails in its second step; one retry of the
      parent runs the child's second step again, and both end done; every step that had worked was called once.
- [x] The same with a child of a child.
- [x] A test for a child that cannot be retried: the parent fails with a reason that names the child and says why.
- [x] `docs/guide/actors.md` says what a retry does with children; F07's sentence that names this limit goes.

## Check

```sh
cargo test -p cicada-actors --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A container job or another actor that failed: a step that starts it again is the flow's own code.

## Design

**A wait that got a failed run counts as a failed step.** A retry of the parent goes back to that wait and sends the
request behind it again, and the child then retries itself by the same rules. No new call and no new message.

**What a user writes.** The flow as the guide shows it today:

```rust
let paid: String = step.run("charge", |key| …).await?;
let child = FlowRun::<Ship>::named(format!("{order}-ship"));
let ship = step.request_flow::<Ship>("ship", Target::child(&child, &FlowRun::<Ship>::initial(paid))).await?;
let label = match step.wait("shipped", &ship).await? {
    FlowOutcome::FlowDone { output, .. } => output,
    other => return Err(HandlerError::permanent(format!("not shipped: {other:?}"))),
};
```

`ship/o1-ship` failed in its second step, so `order/o1` failed. After the fix one call on the parent does it:

```rust
let run = FlowRun::<Order>::named("o1").handle(&client);
run.retry().await?;                                     // `charge` and the child's first step are not called again
let end = run.result(Duration::from_secs(30)).await?;   // FlowDone
```

**Where the parent goes back to.** F07's row "an error of your own right after failed steps" now also takes a wait that
got `FlowFailed`; `failed_step` then names the wait. Waits that ended well in between do not stop the search, so
`wait a` (failed), `wait b` (done), then an error goes back to `a`. Anything else after it does, as in F07: a step that
worked, a sleep, a message sent, a child started, a signal sent to another run. So a flow that made a refund after the
failed wait keeps its journal and ends the same way.

**What closed a dropped wait stays**, so nobody has to send it twice:

- A reply stays in `replies`, and the wait closes with it at once. That holds for a permit or a place too: the request
  before it is saved, so the run asks no second time, and the grant is still there.
- The value of a signal is in the entry of its wait. The `Retry` turn moves it back to `signals`, before those that came
  later. A run keeps at most 100 signals: a retry that would make it more is refused with that reason.
- A wait that timed out gets its whole time again.

**How the child hears of it.** The `Retry` turn marks every kept `FlowFailed` that no wait left in the journal has
decided on, also that of a child whose wait was not reached. When the replay reaches a marked request, that turn drops
the reply and sends the `create` and the `Start` once more, with the request id they had, and then a `Retry`. What the
child does with a `Retry` from its caller:

| The child | What the parent gets |
| --- | --- |
| Failed, and can be retried | The end of its retry; a failed child of its own is asked in the same way |
| Runs, as somebody retried it by hand | Its end |
| Done or cancelled since then | That end, sent again |
| Failed, and cannot be retried | `FlowFailed` with the reason `ship/o1-ship cannot be retried: its cleanup ran (`undo`) and may have undone earlier steps; start a new run under another key; it failed with: no address` |
| Deleted | A new child from the same input, which starts at its first step with the same step keys |

The parent's code gets the refusal as an ordinary outcome, so it fails with that reason when it passes `reason` on, and
can handle it. A `Retry` from anybody but the caller is refused as today. A child that was cancelled before the parent
failed is no failed run: the parent ends the same way.

**Several children.** Only those that failed are asked again. `wait_all` keeps the outcomes of the others. While the
parent is failed it also keeps a late reply to a request whose wait a retry drops: after a `wait_first` or a timeout,
the end of the slower child is there.

**On the wire.** `FLOW_VERSION` stays 3, which no release has had. ADR 0113 gets a paragraph in "Run retry".

```json
{"request": "m1", "value": {"type": "FlowFailed", "run": "ship/o1-ship", "reason": "no address"}, "retry": true}
```

`FlowReply::retry`, written only when true, is the mark. The reply stays until the request goes out again, so a `Cancel`
in between finds a child that has ended and does not wait for it. The message to the child has the crate's retry policy.

**The log.** `INFO The flow run order/o1 goes on at wait `shipped`, retry 1`, then `INFO The flow run order/o1 asks
ship/o1-ship to go on`.

**What breaks for users.** A `FlowReply` literal needs `retry: false`. `failed_step` can name a wait. A parent whose
child failed was retried in vain before; now its child runs again. The flow contracts change, as 0.41.0 does already.

**Not taken.**

- The `Retry` turn sends to the child itself: a send to a deleted child rejects the commit, and a grandchild that is
  gone would leave the parent waiting for ever. The replay has the child's initial state, so it can create it.
- Asking the child only for its outcome: the user must then find and retry the deepest child by hand first.
- `run.retry()` reads all children first and refuses: more calls, and a `Retry` from an actor would not have it.
- A message `RetryFor { reply }`: the store already says who sent a `Retry`.
- `outcome.into_output()?`, a typed error for a failed child: nice to have, but the rule above needs no new call.
