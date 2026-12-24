# F04 — A run waits for a named signal from outside

Source: developer-experience review, 2026-12-24. This task needs a design first. It adds its part to the ADR of F03.

## Problem

A run can wait only for the reply to a request it sent itself: `Step::request` (`flow.rs:2150`) sends a message
with a `ReplyTo`, and `Step::wait` (`:2257`) parks the run until that reply comes; the request must be one of the
run's own (`:2242-2244`). Nothing lets someone outside tell a run something. A human approval took the newcomer a
helper actor of about 90 lines.

## Change

As a user writes it (the design fixes the names):

```rust
// in the flow
let approval: Approval = step.signal("approval").await?;
let late = step.signal_timeout::<Approval>("approval", Duration::from_secs(3600)).await?;   // Waited<Approval>

// from outside, through the handle of F01
run.signal("approval", &Approval { ok: true }).await?;
```

A new message of the flow actor carries the name and the value.

The design decides:

- a signal that arrives before the run waits for it: kept in the state and taken by the next wait for that name
  (recommended), with a cap on how many and how large;
- two signals of one name: in order, one per wait;
- a signal to a run that has ended: answered how;
- how the wait is written in the journal, so that a replay takes the same signal;
- the same signal sent twice with one message id counts once.

## Done when

- [x] A test on virtual time: a run waits, the signal arrives, the run goes on with its value.
- [x] A test: the signal arrives before the run reaches the wait; the wait returns at once with it.
- [x] A test: `signal_timeout` returns the timed-out form when nothing arrives, and the value when it arrives in
      time.
- [x] A test: the node restarts after the signal was taken; the replay sees the same value.
- [x] A test: the cap on kept signals refuses one more with a clear reason and does not fail the run.
- [x] The contract snapshots and a state sample are updated. `docs/guide/actors.md` has a section on signals with a
      human approval as its example.

## Check

```sh
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-actors --all-features --test flow_signal
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A signal over HTTP and on the command line: F02.

## Design

**What a user writes.**

```rust
// in the flow
let approval: Approval = step.signal("approval").await?;
match step.signal_timeout::<Approval>("approval", Duration::from_secs(3600)).await? {
    Waited::Received(second) => …,
    Waited::TimedOut => …,
}
// from outside, on a node or over HTTP, through the handle of F01
let message: MessageId = run.signal("approval", &Approval { ok: true }).await?;
// from an actor's turn, or with a message id of the caller's own
turn.send(&run, FlowMsg::signal("approval", &Approval { ok: true })?)?;
api.send_with(&run, FlowMsg::signal("approval", &value)?, SendOptions::new().id(webhook_id)).await?;
```

`run.signal` returns once the message is queued, as `cancel` does. The id it returns names the message, whose outcome
says whether the run took it. A run must exist to be signalled: `NoSuchInstance` otherwise.

**One name, many signals.** The name is the id of the wait, so there is no second argument. The same name may be waited
for again, in a loop too: each wait takes the oldest kept signal of that name. A name may not be the id of a step,
sleep, send, request or other wait, so an id still names one thing. `state.at("approval")` gives the first.

**What happens, turn by turn.**

1. The `Signal` turn runs no flow code. It checks the signal and keeps it in the state, whatever the run does now. When
   the run waits for that name, it also arms a `Continue` due now, in place of a deadline's.
2. That `Continue` replays up to the wait, takes the signal out of the kept ones and saves it in the wait's journal entry.
   A signal kept from before the wait is taken in the turn that reaches it, without parking.
3. The next turn returns the value. Every later replay reads it from the journal.

A kept signal wins over a deadline that has passed, as a reply does. Kept signals are of the run, not of a phase: the
cleanup may wait for a signal too, and may take one that the main code left. A signal before the first `Continue` is kept.
Signals that nobody took stay in the state of the ended run and go with it: a failed run that goes on (F07) may want them.

**On the wire.** All with `FLOW_VERSION` 3, which no release has had; ADR 0113 gets the part "Signals".

```json
{"type": "Signal", "name": "approval", "value": {"ok": true}}
{"signals": [{"name": "approval", "value": {"ok": true}}]}
{"kind": "signal", "id": "approval", "until": null, "outcome": "received", "value": {"ok": true}, "at": "…"}
{"kind": "signal", "id": "approval", "until": null, "outcome": null, "dropped": "…: missing field `ok`", "at": "…"}
```

`FlowMsg::Signal`, `FlowState::signals` (written only when not empty) and `JournalEntry::Signal`. `outcome` is that of
a wait: absent or null is open. `value` is absent for `null`. `FlowState::open_wait` returns an open signal too, so `FlowRuns` shows `approval` in
`waiting` and lists the runs that wait for a person.

**What is refused.** The run is never changed by it. The message fails for good with the reason, cause `refused`, for
which no supervisor restarts a run.

- More than 100 kept signals: ``the run onboarding/u1 keeps 100 signals already, which is the most; `approval` is refused``.
- Kept signals over 1 MiB of JSON together, as every turn writes the state; the reason says which cap was hit.
- A value over 64 KiB of JSON, deeper than 61 levels or with a NUL, or a name that is no valid step id. `run.signal`
  and `FlowMsg::signal` say so at once, before anything is sent.
- A run that has ended: ``the run onboarding/u1 is done and takes no more signals``. `Reply` and `Cancel` are ignored
  there, but an approval that nobody reads must not look accepted.

**A value of the wrong shape.** Signals come from people and web forms, and the run learns the type only at the wait. A kept
signal that does not decode as the wait's `T` is dropped with a warning in the log that names the run, the signal and
the reason, and the wait goes on. The open wait keeps the reason of the last one too, in `dropped`, cut at 1000 characters:
`get actor` prints it. It is gone once the wait takes a value. The right signal can still be sent. A value that was taken and no longer decodes,
after a change of the code, fails the turn for good as for a step.

**The same message id twice** counts once: the store refuses the second within its dedup window (7 days by default).
`run.signal` makes a new id for each call, so a caller that tries again sends its own id, as above.

**What breaks for users.** An exhaustive `match` on `JournalEntry` or `FlowMsg` needs an arm. A `FlowState` built field by
field needs `signals`. The contract of every flow changes, which 0.41.0 does already.

**Tests** in `crates/cicada-actors/tests/flow_signal.rs` on virtual time: the lines of Done when, two signals of one name
in order, a loop over one name, a wrong shape and then a right one, an ended run, a cleanup that waits, one message id
twice, a deadline passed with a signal kept. A state sample with an open wait and a kept signal.

**Not taken.**

- `step.signal(id, name)`: two names where nearly every flow needs one.
- Close the wait in the `Signal` turn, as a `Reply` does: one turn less, but the type is not known there, so a typing
  error on the command line would stop the run for good.
- A wrong shape as an `Err` of `step.signal`: with `?`, a typing error by an approver would end the run.
- Run the flow in the `Signal` turn, so that the sender gets the decode error: only for a run that waits already, and a
  second way to run flow code.
- A `run.signal` that reads the status first: one more call, a race, and a 403 for a `worker` token.
- Message ids of taken signals in the state: a second dedup beside the store's.
- One wait for a signal or a reply, whichever comes first: not asked; `signal_timeout` covers the approval.
